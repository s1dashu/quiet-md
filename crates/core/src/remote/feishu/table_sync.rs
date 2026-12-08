//! A 数据表 file synced with a Feishu 多维表格 app, both ways (docs/design/feishu-sync.md §5.3,
//! §9 L7): tables, fields, records and views, against a base snapshot kept on this device.
//!
//! One round ([`sync_base`]):
//! 1. tables matched through the links in [`BaseState`] (new ones made on the other side, a
//!    table deleted on one side and untouched on the other deleted there too, edited: kept);
//! 2. fields of each table three-way: names, type and settings (the side that changed wins; both:
//!    Quiet's), new ones across, deletions as for tables; select options keep their ids through
//!    renames (`FieldLink::options`);
//! 3. records paired by id (new on either side made on the other first, so links can name them),
//!    then each cell three-way against the base in a form both sides read alike
//!    ([`bitable::Canon`]): one side changed, it wins; both changed alike, nothing to do; both
//!    differently, the cell is a [`CellConflict`]: Quiet keeps its own, Feishu keeps its own, the
//!    base stays, so it comes back each round until [`resolve`]d or edited alike. A record deleted
//!    on one side and edited on the other comes back; deleted and untouched, it goes;
//! 4. views best effort: name, kind, hidden fields and 筛选 (Feishu's API has no sort, group or
//!    colour rules: those stay Quiet's and are listed as lost).
//!
//! What Feishu computes (公式, 查找引用, 创建人…) comes down only; what Quiet computes from the
//! cells (a formula it could read, created/modified time, 自动编号) doesn't cross at all. A table
//! whose revision on Feishu and content here are both as the last round left them is skipped
//! without reading its records.
//!
//! The two places a 数据表 meets Feishu, both through [`sync_base`] on the file:
//! - a page's `<datatable src=…>` and a Feishu document's embedded `<bitable token table-id>`
//!   ([`block_for`], [`table_ref_for`]; the document sync puts one for the other);
//! - a table file in a synced folder and a 多维表格 node of the wiki ([`bitable::create_in_wiki`]
//!   for a file new here, [`pull_new`] for a node new there).

use super::bitable::{self, BField, BRecord, BTable, BView, Canon, Cells, FeishuBase, Loss, Names, canon, cell_in, cell_out, field_in, field_out, shape, uncanon};
use super::engine::LocalAssets;
use super::{Error, Result};
use crate::table::{Base, BaseOp, Cond, Dirty, Field, FieldId, FieldType, Filter, Op, RecId, Record, Table, TableId, Value, View, ViewKind, ViewOpts, Writer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------ state

/// What this device knows of one file's sync with one app (kept per device, never synced).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BaseState {
    pub app: String,
    #[serde(default)]
    pub tables: Vec<TableLink>,
    /// People seen on Feishu: name → open id (a 人员 cell holds names here).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub people: BTreeMap<String, String>,
    /// Attachments: Feishu file token → the library file it came down as or went up from.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub synced_at: i64,
}

impl BaseState {
    pub fn new(app: &str) -> BaseState { BaseState { app: app.into(), ..Default::default() } }
    fn link(&self, local: TableId) -> Option<&TableLink> { self.tables.iter().find(|l| l.local == local) }
}

/// A local table and the Feishu table it syncs with, as the last round left them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableLink {
    pub local: TableId,
    pub remote: String,
    pub name: String,
    /// Feishu's revision of the table after the last round.
    #[serde(default)]
    pub revision: i64,
    /// What the local table was after the last round ([`fingerprint`]).
    #[serde(default)]
    pub print: u64,
    #[serde(default)]
    pub fields: Vec<FieldLink>,
    /// Feishu record id → the local record and its cells as both sides had them.
    #[serde(default)]
    pub records: BTreeMap<String, RecLink>,
    #[serde(default)]
    pub views: Vec<ViewLink>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldLink {
    pub local: FieldId,
    pub remote: String,
    pub name: String,
    /// The field's shape on each side after the last round (`local_shape`, [`bitable::shape`]).
    #[serde(default)]
    pub here: Json,
    #[serde(default)]
    pub there: Json,
    /// Feishu option id → local option id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecLink {
    pub local: RecId,
    /// Local field id → the cell (canonical) both sides agreed on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cells: BTreeMap<String, Canon>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewLink {
    pub local: u64,
    pub remote: String,
    pub name: String,
    /// Hidden fields and 筛选 in Feishu's terms (field ids), as both sides had them.
    #[serde(default)]
    pub hidden: BTreeSet<String>,
    #[serde(default)]
    pub filter: Json,
}

/// Where a file's sync state lives: `<state dir>/tables/<app>.json` (the connection's
/// [`super::state::StateDir`]).
pub fn state_path(dir: &Path, app: &str) -> PathBuf { dir.join("tables").join(format!("{}.json", app.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect::<String>())) }

pub fn load_state(dir: &Path, app: &str) -> Result<BaseState> {
    let p = state_path(dir, app);
    match crate::vfs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| Error::Local(format!("{}: {e}", p.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BaseState::new(app)),
        Err(e) => Err(Error::Local(format!("{}: {e}", p.display()))),
    }
}

pub fn save_state(dir: &Path, st: &BaseState) -> Result<()> {
    let p = state_path(dir, &st.app);
    let local = |e: &dyn std::fmt::Display| Error::Local(format!("{}: {e}", p.display()));
    if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(&e))? }
    let bytes = serde_json::to_vec_pretty(st).map_err(|e| local(&e))?;
    crate::store::write_atomic(&p, &bytes).map_err(|e| local(&e))
}

// ------------------------------------------------------------ a round

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Wall-clock milliseconds now.
    pub now: i64,
    /// Milliseconds east of UTC Feishu's times are shown in: Quiet's dates are wall-clock.
    pub offset_ms: i64,
    /// Only take Feishu's changes (a table the person may only read).
    pub pull_only: bool,
}

impl Default for Options {
    fn default() -> Self { Options { now: crate::table::field::now(), offset_ms: crate::time::local_offset() * 1000, pull_only: false } }
}

/// One cell changed on both sides since the last round.
#[derive(Clone, Debug, PartialEq)]
pub struct CellConflict {
    pub table: TableId,
    pub record: RecId,
    pub field: FieldId,
    /// For the bar: the record's title, the field's name, both values as text.
    pub title: String,
    pub field_name: String,
    pub ours: String,
    pub theirs: String,
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// What changed in the base here, for `sqlite::save`.
    pub dirty: Dirty,
    /// Cells, records, fields, views, tables changed on Feishu / here.
    pub pushed: usize,
    pub pulled: usize,
    pub conflicts: Vec<CellConflict>,
    /// What didn't cross, each once (the loss list).
    pub losses: Vec<Loss>,
    /// Tables skipped as unchanged on both sides.
    pub skipped: usize,
}

impl Outcome {
    pub fn changed(&self) -> bool { !self.dirty.is_clean() }
    fn lose(&mut self, l: Loss) { if !self.losses.contains(&l) { self.losses.push(l) } }
}

/// Which side a conflicting cell keeps ([`resolve`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep { Ours, Theirs }

/// The person picked a side for a conflicting cell: the next round takes it. Ours: the base
/// becomes Feishu's value, so ours reads as the change and goes up. Theirs: the base becomes
/// ours, so Feishu's comes down.
pub fn resolve(st: &mut BaseState, base: &Base, c: &CellConflict, theirs: &Canon, keep: Keep) {
    let Some(link) = st.tables.iter_mut().find(|l| l.local == c.table) else { return };
    let Some(rec) = link.records.values_mut().find(|r| r.local == c.record) else { return };
    let value = match keep {
        Keep::Ours => theirs.clone(),
        Keep::Theirs => base.table(c.table).and_then(|t| Some(canon(t.field(c.field)?, t.record(c.record)?.get(c.field)))).unwrap_or(Json::Null),
    };
    rec.cells.insert(c.field.to_string(), value);
    // read again next round, however unchanged it looks
    link.print = 0;
}

/// A local field's shape: its type and settings (option ids left out: they're the link's).
pub fn local_shape(f: &Field) -> Json {
    let mut o = serde_json::to_value(&f.opts).unwrap_or(Json::Null);
    if let Some(opts) = o.get_mut("options").and_then(Json::as_array_mut) { for x in opts { if let Some(m) = x.as_object_mut() { m.remove("id"); } } }
    json!({ "ty": f.ty.key(), "opts": o })
}

/// A cheap print of a table's content (fields, records' cells, views), to tell it changed.
pub fn fingerprint(t: &Table) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |s: &str| { for b in s.bytes() { h ^= u64::from(b); h = h.wrapping_mul(0x0000_0100_0000_01b3) } h ^= 0xff; };
    eat(&t.name);
    for f in &t.fields { eat(&f.id.to_string()); eat(&f.name); eat(&local_shape(f).to_string()) }
    for r in &t.records {
        eat(&r.id.to_string());
        let mut cells: Vec<(&FieldId, &Value)> = r.cells.iter().collect();
        cells.sort_by_key(|(k, _)| **k);
        for (k, v) in cells { if let Some(f) = t.field(*k) { eat(&k.to_string()); eat(&canon(f, v).to_string()) } }
    }
    for v in &t.views { eat(&v.id.to_string()); eat(&v.name); eat(&serde_json::to_string(&v.opts).unwrap_or_default()) }
    h
}

/// Feishu's names for the base's tables and fields while a round goes.
struct NameCx<'a> { links: &'a [TableLink], cur: String }

impl Names for NameCx<'_> {
    fn table(&self, feishu: &str) -> Option<u64> { self.links.iter().find(|l| l.remote == feishu).map(|l| l.local) }
    fn field(&self, table: &str, feishu: &str) -> Option<(u64, String)> {
        let t = if table.is_empty() { self.cur.as_str() } else { table };
        self.links.iter().find(|l| l.remote == t)?.fields.iter().find(|f| f.remote == feishu).map(|f| (f.local, f.name.clone()))
    }
    fn table_out(&self, local: u64) -> Option<String> { self.links.iter().find(|l| l.local == local).map(|l| l.remote.clone()) }
    fn field_out(&self, table: u64, local: u64) -> Option<String> { self.links.iter().find(|l| l.local == table)?.fields.iter().find(|f| f.local == local).map(|f| f.remote.clone()) }
}

/// Records, people and files across, while cells are turned around.
struct CellCx<'a> {
    fb: &'a dyn FeishuBase,
    app: &'a str,
    assets: Option<&'a dyn LocalAssets>,
    /// Feishu table → (Feishu record → local record), and local table → (local record → Feishu record).
    ins: HashMap<String, HashMap<String, RecId>>,
    outs: HashMap<TableId, HashMap<RecId, String>>,
    people: &'a mut BTreeMap<String, String>,
    files: &'a mut BTreeMap<String, String>,
    offset: i64,
    errors: Vec<String>,
}

impl Cells for CellCx<'_> {
    fn record_in(&self, t: &str, r: &str) -> Option<u64> { self.ins.get(t)?.get(r).copied() }
    fn record_out(&self, t: u64, r: u64) -> Option<String> { self.outs.get(&t)?.get(&r).cloned() }
    fn person_id(&self, name: &str) -> Option<String> { self.people.get(name).cloned() }
    fn saw_person(&mut self, name: &str, id: &str) { self.people.insert(name.into(), id.into()); }
    fn file_in(&mut self, token: &str, name: &str) -> Option<String> {
        if let Some(p) = self.files.get(token) { return Some(p.clone()) }
        let assets = self.assets?;
        let got = self.fb.download(token).and_then(|b| assets.save(name, &b));
        match got { Ok(p) => { self.files.insert(token.into(), p.clone()); Some(p) } Err(e) => { self.errors.push(format!("{name}: {e}")); None } }
    }
    fn file_out(&mut self, path: &str, name: &str) -> Option<String> {
        if let Some((t, _)) = self.files.iter().find(|(_, p)| *p == path) { return Some(t.clone()) }
        let assets = self.assets?;
        let got = assets.read(path).and_then(|b| self.fb.upload(self.app, name, &b));
        match got { Ok(t) => { self.files.insert(t.clone(), path.into()); Some(t) } Err(e) => { self.errors.push(format!("{name}: {e}")); None } }
    }
    fn offset_ms(&self) -> i64 { self.offset }
}

/// Feishu's side of one table, read once a round.
struct There { table: BTable, fields: Vec<BField>, records: Vec<BRecord>, views: Vec<BView> }

/// One table's round, between the phases. A field whose type changed takes the cells of the side
/// that changed it (`here_wins`: Quiet's, `there_wins`: Feishu's conversion).
struct Work { link: usize, there: There, skip: bool, here_wins: HashSet<FieldId>, there_wins: HashSet<FieldId> }

fn apply(base: &mut Base, out: &mut Outcome, op: BaseOp) -> bool { !base.apply(op, &mut out.dirty).is_empty() }

fn op(base: &mut Base, out: &mut Outcome, t: TableId, o: Op) -> bool { apply(base, out, BaseOp::Table(t, o)) }

/// Syncs `base` (one 数据表 file's content) with the app in `st` one round; `st` is updated to what
/// both sides now agree on. Save the base with `out.dirty` and the state after, even on a conflict.
pub fn sync_base(fb: &dyn FeishuBase, assets: Option<&dyn LocalAssets>, base: &mut Base, st: &mut BaseState, o: &Options) -> Result<Outcome> {
    let writer = std::mem::replace(&mut base.writer, Writer("feishu".into()));
    let r = round(fb, assets, base, st, o);
    base.writer = writer;
    r
}

fn round(fb: &dyn FeishuBase, assets: Option<&dyn LocalAssets>, base: &mut Base, st: &mut BaseState, o: &Options) -> Result<Outcome> {
    let mut out = Outcome::default();
    let app = st.app.clone();
    let push = !o.pull_only;
    let remote_tables = fb.tables(&app)?;

    // 1. tables
    let first = st.tables.is_empty() && st.synced_at == 0;
    let mut links = std::mem::take(&mut st.tables);
    let mut kept = vec![];
    for l in links.drain(..) {
        let here = base.table(l.local).is_some();
        let there = remote_tables.iter().find(|t| t.table_id == l.remote);
        match (here, there) {
            (true, Some(_)) => kept.push(l),
            (false, Some(t)) => {
                // deleted here: there too, unless it changed there (then it comes back as new)
                if t.revision == l.revision && push && remote_tables.len() > 1 { fb.delete_table(&app, &l.remote)?; out.pushed += 1 }
            }
            (true, None) => {
                let untouched = base.table(l.local).is_some_and(|t| fingerprint(t) == l.print);
                if untouched { apply(base, &mut out, BaseOp::RemoveTable(l.local)); out.pulled += 1 }
            }
            (false, None) => {}
        }
    }
    st.tables = kept;
    // the first round: a blank table Feishu made with the app (or an embedded block) takes the
    // place of a local table of no other name, rather than coming down as an empty one
    if first && push {
        for t in &remote_tables {
            if base.tables.iter().any(|x| x.name == t.name) { continue }
            let Some(local) = base.tables.iter().find(|x| st.link(x.id).is_none() && !remote_tables.iter().any(|r| r.name == x.name)).map(|x| x.id) else { break };
            if let Some(l) = adopt(fb, &app, base, local, t, &mut out)? { st.tables.push(l) }
        }
    }
    for t in &remote_tables {
        if st.tables.iter().any(|l| l.remote == t.table_id) { continue }
        let unlinked = base.tables.iter().find(|x| x.name == t.name && st.link(x.id).is_none()).map(|x| x.id);
        let local = match unlinked {
            Some(id) => id,
            None => {
                let name = base.free_table_name(&t.name, None);
                let table = Table { id: base.new_id(), name, next_auto: 1, views: vec![], ..Default::default() };
                let id = table.id;
                apply(base, &mut out, BaseOp::InsertTable { at: base.tables.len(), table: Box::new(table) });
                out.pulled += 1;
                id
            }
        };
        let mut link = TableLink { local, remote: t.table_id.clone(), name: t.name.clone(), revision: -1, ..Default::default() };
        // a local table of its name (a round that made or took it over and broke off before keeping
        // that): their first views are the same view too, not one more on each side
        if unlinked.is_some() && let Some(lt) = base.table(local).cloned() { link_default_view(fb, &app, &lt, &mut link)? }
        st.tables.push(link);
    }
    if push {
        for t in base.tables.clone() {
            if st.link(t.id).is_some() { continue }
            let names = NameCx { links: &st.tables, cur: String::new() };
            let primary: Vec<BField> = t.primary().and_then(|f| field_out(f, base, &t, "", &names).ok()).map(|mut b| { if b.ty != bitable::ty::TEXT && b.ty != bitable::ty::NUMBER && b.ty != bitable::ty::DATE { b = BField { field_name: b.field_name, ty: bitable::ty::TEXT, ..Default::default() } } b }).into_iter().collect();
            let id = fb.create_table(&app, &t.name, &primary)?;
            out.pushed += 1;
            let mut link = TableLink { local: t.id, remote: id.clone(), name: t.name.clone(), revision: -1, ..Default::default() };
            // its primary field is the one just made
            if let (Some(f), Some(b)) = (t.primary(), fb.fields(&app, &id)?.into_iter().find(|b| b.is_primary)) {
                link.fields.push(FieldLink { local: f.id, remote: b.field_id.clone(), name: f.name.clone(), here: local_shape(f), there: shape(&b), options: BTreeMap::new() });
            }
            link_default_view(fb, &app, &t, &mut link)?;
            st.tables.push(link);
        }
    }

    // read Feishu's side of each table that may have changed
    let revisions: HashMap<String, BTable> = fb.tables(&app)?.into_iter().map(|t| (t.table_id.clone(), t)).collect();
    let mut works = vec![];
    for (i, l) in st.tables.iter().enumerate() {
        let Some(t) = revisions.get(&l.remote).cloned() else { continue };
        let untouched = base.table(l.local).is_some_and(|x| fingerprint(x) == l.print);
        if t.revision == l.revision && untouched { works.push(Work { link: i, there: There { table: t, fields: vec![], records: vec![], views: vec![] }, skip: true, here_wins: HashSet::new(), there_wins: HashSet::new() }); out.skipped += 1; continue }
        let fields = fb.fields(&app, &l.remote)?;
        let records = fb.records(&app, &l.remote, None)?;
        let views = fb.views(&app, &l.remote)?;
        works.push(Work { link: i, there: There { table: t, fields, records, views }, skip: false, here_wins: HashSet::new(), there_wins: HashSet::new() });
    }

    // 2. table names and fields
    for w in works.iter_mut().filter(|w| !w.skip) {
        names_round(fb, &app, base, st, w, push, &mut out)?;
        fields_round(fb, &app, base, st, w, push, &mut out)?;
    }
    // fields made or renamed on Feishu: read them again where we wrote
    for w in works.iter_mut().filter(|w| !w.skip) {
        let l = &st.tables[w.link];
        if l.fields.iter().any(|f| !w.there.fields.iter().any(|b| b.field_id == f.remote && b.field_name == f.name)) { w.there.fields = fb.fields(&app, &l.remote)? }
        // Feishu converted the cells of a field whose type went up: read them as they are now
        if !w.here_wins.is_empty() { w.there.records = fb.records(&app, &l.remote, None)? }
    }

    // 3. records paired (made on the other side where new), then cells
    for w in works.iter_mut().filter(|w| !w.skip) { pair_round(fb, &app, base, st, w, push, assets.is_some(), o, &mut out)?; }
    let mut ins: HashMap<String, HashMap<String, RecId>> = HashMap::new();
    let mut outs: HashMap<TableId, HashMap<RecId, String>> = HashMap::new();
    for l in &st.tables {
        ins.insert(l.remote.clone(), l.records.iter().map(|(r, x)| (r.clone(), x.local)).collect());
        outs.insert(l.local, l.records.iter().map(|(r, x)| (x.local, r.clone())).collect());
    }
    let mut people = std::mem::take(&mut st.people);
    let mut files = std::mem::take(&mut st.files);
    {
        let mut cx = CellCx { fb, app: &app, assets, ins, outs, people: &mut people, files: &mut files, offset: o.offset_ms, errors: vec![] };
        for w in works.iter().filter(|w| !w.skip) { cells_round(fb, &app, base, st, w, push, &mut cx, &mut out)?; }
        for e in cx.errors.drain(..) { out.lose(Loss::new("附件", e)) }
    }
    st.people = people;
    st.files = files;

    // 4. views
    for w in works.iter().filter(|w| !w.skip) { views_round(fb, &app, base, st, w, push, o, &mut out)?; }

    // what both sides are now
    let after: HashMap<String, i64> = if out.pushed > 0 { fb.tables(&app)?.into_iter().map(|t| (t.table_id, t.revision)).collect() } else { revisions.iter().map(|(k, t)| (k.clone(), t.revision)).collect() };
    for l in st.tables.iter_mut() {
        if let Some(r) = after.get(&l.remote) { l.revision = *r }
        let Some(t) = base.table(l.local) else { continue };
        // a table with a conflict is read again next round, so the conflict shows until picked
        l.print = if out.conflicts.iter().any(|c| c.table == l.local) { 0 } else { fingerprint(t) };
        l.name = t.name.clone();
        // options the cells added on either side are part of the agreed shape now
        let Some(w) = works.iter().find(|w| st_remote(&w.there) == l.remote && !w.skip) else { continue };
        let fresh = if out.pushed > 0 { fb.fields(&app, &l.remote)? } else { w.there.fields.clone() };
        for fl in l.fields.iter_mut() {
            if let Some(f) = t.field(fl.local) { fl.here = local_shape(f) }
            if let Some(b) = fresh.iter().find(|b| b.field_id == fl.remote) {
                fl.there = shape(b);
                if let Some(f) = t.field(fl.local) { for x in b.property["options"].as_array().into_iter().flatten() { if let Some(o) = f.option_named(&bitable::s_of(x, "name")) { fl.options.insert(bitable::s_of(x, "id"), o.id); } } }
            }
        }
    }
    st.synced_at = o.now;
    out.losses.sort();
    Ok(out)
}

fn st_remote(t: &There) -> &str { &t.table.table_id }

/// Whether a Feishu table holds nothing: every record blank.
fn blank(records: &[BRecord]) -> bool { records.iter().all(|r| r.fields.values().all(|v| bitable::canon_empty(v.clone()).is_null() || v.as_array().is_some_and(|a| a.iter().all(|x| bitable::text_of(x).is_empty())))) }

/// A blank Feishu table made the local table `local`'s: its records and all fields but the primary
/// go, the primary and the table take the local names. None: it isn't blank.
fn adopt(fb: &dyn FeishuBase, app: &str, base: &Base, local: TableId, t: &BTable, out: &mut Outcome) -> Result<Option<TableLink>> {
    let records = fb.records(app, &t.table_id, None)?;
    if !blank(&records) { return Ok(None) }
    let Some(lt) = base.table(local) else { return Ok(None) };
    if !records.is_empty() { fb.delete_records(app, &t.table_id, &records.iter().map(|r| r.record_id.clone()).collect::<Vec<_>>())? }
    let fields = fb.fields(app, &t.table_id)?;
    for f in fields.iter().filter(|f| !f.is_primary) { fb.delete_field(app, &t.table_id, &f.field_id)? }
    if t.name != lt.name { fb.rename_table(app, &t.table_id, &lt.name)? }
    out.pushed += 1;
    let mut link = TableLink { local, remote: t.table_id.clone(), name: lt.name.clone(), revision: -1, ..Default::default() };
    if let (Some(p), Some(lp)) = (fields.iter().find(|f| f.is_primary), lt.primary()) {
        let b = fb.update_field(app, &t.table_id, &p.field_id, &BField { field_name: lp.name.clone(), ty: bitable::ty::TEXT, ..Default::default() })?;
        // linked as it was, so the next step pushes the primary's own type if it isn't text
        link.fields.push(FieldLink { local: lp.id, remote: p.field_id.clone(), name: lp.name.clone(), here: json!(null), there: shape(&b), options: BTreeMap::new() });
    }
    link_default_view(fb, app, lt, &mut link)?;
    Ok(Some(link))
}

/// A table new on one side: its first view and Feishu's are the same view (the names and filters
/// then cross as edits).
fn link_default_view(fb: &dyn FeishuBase, app: &str, t: &Table, link: &mut TableLink) -> Result<()> {
    if let (Some(v), Some(rv)) = (t.views.first(), fb.views(app, &link.remote)?.into_iter().next()) {
        link.views.push(ViewLink { local: v.id, remote: rv.view_id, name: rv.view_name, hidden: BTreeSet::new(), filter: Json::Null });
    }
    Ok(())
}

/// A table's name, three-way.
fn names_round(fb: &dyn FeishuBase, app: &str, base: &mut Base, st: &mut BaseState, w: &Work, push: bool, out: &mut Outcome) -> Result<()> {
    let l = &mut st.tables[w.link];
    let Some(here) = base.table(l.local).map(|t| t.name.clone()) else { return Ok(()) };
    let there = w.there.table.name.clone();
    if here == there { l.name = here; return Ok(()) }
    if here != l.name && push {
        fb.rename_table(app, &l.remote, &here)?;
        out.pushed += 1;
        l.name = here;
    } else if there != l.name || !push {
        let name = base.free_table_name(&there, Some(l.local));
        op(base, out, l.local, Op::Rename(name.clone()));
        out.pulled += 1;
        l.name = name;
    }
    Ok(())
}

/// Local options set from Feishu's property, keeping local ids through `map` (Feishu id → local).
fn options_from(there: &BField, local: &Field, map: &mut BTreeMap<String, u64>, ids: &mut crate::table::IdGen) -> Vec<crate::table::SelectOption> {
    let mut out: Vec<crate::table::SelectOption> = vec![];
    for x in there.property["options"].as_array().into_iter().flatten() {
        let (rid, name) = (bitable::s_of(x, "id"), bitable::s_of(x, "name"));
        let id = map.get(&rid).copied().filter(|i| local.option(*i).is_some()).or_else(|| local.option_named(&name).map(|o| o.id))
            .filter(|i| !out.iter().any(|o| o.id == *i)).unwrap_or_else(|| ids.fresh_unless(|i| local.option(i).is_some() || out.iter().any(|o| o.id == i)));
        if !rid.is_empty() { map.insert(rid, id); }
        out.push(crate::table::SelectOption { id, name, color: x["color"].as_u64().unwrap_or(0).min(54) as u8 });
    }
    out
}

/// Feishu's field as a local one (id `id`), its options' ids kept.
fn local_field(b: &BField, down: &bitable::Down, id: FieldId, old: Option<&Field>, map: &mut BTreeMap<String, u64>, base: &mut Base) -> Field {
    let mut f = Field { id, name: b.field_name.clone(), ty: down.ty, opts: down.opts.clone(), desc: old.map(|o| o.desc.clone()).unwrap_or_default() };
    if down.ty.select() && down.ty != FieldType::Person {
        let mut ids = base.take_ids();
        f.opts.options = options_from(b, old.unwrap_or(&f.clone()), map, &mut ids);
        base.ids = ids;
    } else if down.ty == FieldType::Person {
        // people are options named by who they are: the ones already here stay
        f.opts.options = old.filter(|o| o.ty == FieldType::Person).map(|o| o.opts.options.clone()).unwrap_or_default();
    }
    if let Some(o) = old { f.opts.default = o.opts.default.clone(); f.opts.unique = o.opts.unique && f.ty.keyable() }
    f
}

/// Feishu's property for a local field, its options carrying Feishu's ids where they have them.
fn remote_field(f: &Field, base: &Base, t: &Table, l: &TableLink, links: &[TableLink], map: &BTreeMap<String, u64>) -> std::result::Result<BField, Loss> {
    let names = NameCx { links, cur: l.remote.clone() };
    let mut b = field_out(f, base, t, &l.remote, &names)?;
    if let Some(opts) = b.property.get_mut("options").and_then(Json::as_array_mut) {
        for (x, o) in opts.iter_mut().zip(&f.opts.options) { if let Some((rid, _)) = map.iter().find(|(_, l)| **l == o.id) { x["id"] = rid.clone().into() } }
    }
    Ok(b)
}

/// Fields three-way.
fn fields_round(fb: &dyn FeishuBase, app: &str, base: &mut Base, st: &mut BaseState, w: &mut Work, push: bool, out: &mut Outcome) -> Result<()> {
    let li = w.link;
    let (tid, rtable) = (st.tables[li].local, st.tables[li].remote.clone());
    let mut flinks = std::mem::take(&mut st.tables[li].fields);
    let mut kept = vec![];
    // linked fields
    for mut fl in flinks.drain(..) {
        let here = base.table(tid).and_then(|t| t.field(fl.local)).cloned();
        let there = w.there.fields.iter().find(|b| b.field_id == fl.remote).cloned();
        match (here, there) {
            (Some(lf), Some(rf)) => {
                let names = NameCx { links: &st.tables, cur: rtable.clone() };
                let down = field_in(&rf, &rtable, &names);
                if let Some(x) = &down.loss { out.lose(x.clone()) }
                let (lchanged, rchanged) = (local_shape(&lf) != fl.here || lf.name != fl.name, shape(&rf) != fl.there || rf.field_name != fl.name);
                if lchanged && push && !(rchanged && down.pull_only) {
                    let t = base.table(tid).cloned().unwrap_or_default();
                    match remote_field(&lf, base, &t, &st.tables[li], &st.tables, &fl.options) {
                        Ok(b) if shape(&b) != shape(&rf) || b.field_name != rf.field_name => {
                            if b.ty != rf.ty || b.ui_type != rf.ui_type { w.here_wins.insert(lf.id); }
                            let got = fb.update_field(app, &rtable, &fl.remote, &b)?;
                            out.pushed += 1;
                            fl.there = shape(&got);
                            if let Some(i) = w.there.fields.iter().position(|x| x.field_id == got.field_id) { w.there.fields[i] = got.clone() }
                            // Feishu's option ids for the options sent
                            for x in got.property["options"].as_array().into_iter().flatten() { if let Some(o) = lf.option_named(&bitable::s_of(x, "name")) { fl.options.insert(bitable::s_of(x, "id"), o.id); } }
                        }
                        Ok(_) => fl.there = shape(&rf),
                        Err(x) => out.lose(x),
                    }
                    fl.here = local_shape(&lf);
                    fl.name = lf.name.clone();
                } else if rchanged {
                    let mut f = local_field(&rf, &down, lf.id, Some(&lf), &mut fl.options, base);
                    if f.name != lf.name { f.name = base.table(tid).map(|t| t.free_field_name(&f.name, Some(lf.id))).unwrap_or(f.name) }
                    let cells = (f.ty != lf.ty).then(|| {
                        let mut ids = base.take_ids();
                        let t = base.table(tid).cloned().unwrap_or_default();
                        let c = t.records.iter().map(|r| (r.id, crate::table::field::convert(&lf, &mut f, r.get(lf.id), &mut ids))).collect::<Vec<_>>();
                        base.ids = ids;
                        c
                    });
                    if f.ty != lf.ty { w.there_wins.insert(lf.id); }
                    if f != lf { op(base, out, tid, Op::SetField { field: f.clone(), cells }); out.pulled += 1 }
                    fl.here = local_shape(&f);
                    fl.there = shape(&rf);
                    fl.name = f.name.clone();
                    if f.name != rf.field_name && push { let mut b = rf.clone(); b.field_name = f.name.clone(); fb.update_field(app, &rtable, &fl.remote, &b)?; out.pushed += 1 }
                }
                kept.push(fl);
            }
            (None, Some(rf)) => {
                // deleted here: there too if untouched there; else it comes back below as new
                if shape(&rf) == fl.there && rf.field_name == fl.name && !rf.is_primary && push { fb.delete_field(app, &rtable, &fl.remote)?; out.pushed += 1; w.there.fields.retain(|b| b.field_id != fl.remote) }
            }
            (Some(lf), None) => {
                if local_shape(&lf) == fl.here && lf.name == fl.name && op(base, out, tid, Op::RemoveField(lf.id)) { out.pulled += 1 }
            }
            (None, None) => {}
        }
    }
    st.tables[li].fields = kept;
    // new on Feishu: here too (the first round links fields of the same name)
    let remote_new: Vec<BField> = w.there.fields.iter().filter(|b| !st.tables[li].fields.iter().any(|f| f.remote == b.field_id)).cloned().collect();
    // primary fields go first, so a table made here gets its title column first
    let mut remote_new = remote_new;
    remote_new.sort_by_key(|b| !b.is_primary);
    for rf in remote_new {
        let names = NameCx { links: &st.tables, cur: rtable.clone() };
        let down = field_in(&rf, &rtable, &names);
        if let Some(x) = &down.loss { out.lose(x.clone()) }
        let t = base.table(tid).cloned().unwrap_or_default();
        let same = t.fields.iter().find(|f| (f.name == rf.field_name || (rf.is_primary && t.primary().is_some_and(|p| p.id == f.id))) && !st.tables[li].fields.iter().any(|l| l.local == f.id)).cloned();
        let mut options = BTreeMap::new();
        let f = match same {
            Some(f) => {
                // the same field both sides already had: local settings win; Feishu's options get their ids
                for x in rf.property["options"].as_array().into_iter().flatten() { if let Some(o) = f.option_named(&bitable::s_of(x, "name")) { options.insert(bitable::s_of(x, "id"), o.id); } }
                f
            }
            None => {
                let mut f = local_field(&rf, &down, base.new_id(), None, &mut options, base);
                f.name = t.free_field_name(&f.name, None);
                let at = if rf.is_primary { 0 } else { t.fields.len() };
                op(base, out, tid, Op::InsertField { at, field: f.clone(), cells: vec![] });
                out.pulled += 1;
                f
            }
        };
        st.tables[li].fields.push(FieldLink { local: f.id, remote: rf.field_id.clone(), name: f.name.clone(), here: local_shape(&f), there: shape(&rf), options });
    }
    // new here: on Feishu too
    if push {
        let t = base.table(tid).cloned().unwrap_or_default();
        for f in &t.fields {
            if st.tables[li].fields.iter().any(|l| l.local == f.id) { continue }
            match remote_field(f, base, &t, &st.tables[li], &st.tables, &BTreeMap::new()) {
                Ok(b) => {
                    let got = fb.create_field(app, &rtable, &b)?;
                    out.pushed += 1;
                    let mut options = BTreeMap::new();
                    for x in got.property["options"].as_array().into_iter().flatten() { if let Some(o) = f.option_named(&bitable::s_of(x, "name")) { options.insert(bitable::s_of(x, "id"), o.id); } }
                    st.tables[li].fields.push(FieldLink { local: f.id, remote: got.field_id.clone(), name: f.name.clone(), here: local_shape(f), there: shape(&got), options });
                    // the mirror of a 双向关联 Feishu made with it
                    w.there.fields.push(got);
                }
                Err(x) => out.lose(x),
            }
        }
        // Feishu made fields we didn't ask for (a 双向关联's other side): read them next round
    }
    Ok(())
}

/// Canonical cells of a Feishu record for the linked fields that cross.
fn theirs_of(rec: &BRecord, l: &TableLink, there: &[BField], local: &Table, cx: &mut dyn Cells, assets: bool) -> BTreeMap<FieldId, (Canon, bool)> {
    let mut out = BTreeMap::new();
    for fl in &l.fields {
        let (Some(b), Some(f)) = (there.iter().find(|b| b.field_id == fl.remote), local.field(fl.local)) else { continue };
        if f.ty == FieldType::Attachment && !assets { continue }
        let pull_only = matches!(b.ty, bitable::ty::FORMULA | bitable::ty::LOOKUP | bitable::ty::LOCATION | bitable::ty::GROUP | bitable::ty::CREATED_USER | bitable::ty::MODIFIED_USER)
            || (b.ty == bitable::ty::LINK || b.ty == bitable::ty::DUPLEX) && f.ty != FieldType::Link;
        // what Quiet computes itself doesn't cross
        if f.ty.computed() { continue }
        let v = rec.fields.get(&b.field_name).cloned().unwrap_or(Json::Null);
        out.insert(f.id, (cell_in(b, f.ty, &v, cx), pull_only));
    }
    out
}

fn ours_of(r: &Record, l: &TableLink, local: &Table, assets: bool) -> BTreeMap<FieldId, Canon> {
    l.fields.iter().filter_map(|fl| local.field(fl.local)).filter(|f| !f.ty.computed() && (assets || f.ty != FieldType::Attachment)).map(|f| (f.id, canon(f, r.get(f.id)))).collect()
}

/// Records paired: deletions decided, new ones made on the other side (empty: cells follow).
fn pair_round(fb: &dyn FeishuBase, app: &str, base: &mut Base, st: &mut BaseState, w: &Work, push: bool, assets: bool, o: &Options, out: &mut Outcome) -> Result<()> {
    let li = w.link;
    let (tid, rtable) = (st.tables[li].local, st.tables[li].remote.clone());
    let there: HashMap<&str, &BRecord> = w.there.records.iter().map(|r| (r.record_id.as_str(), r)).collect();
    let t = base.table(tid).cloned().unwrap_or_default();
    let here: HashSet<RecId> = t.records.iter().map(|r| r.id).collect();
    let mut recs = std::mem::take(&mut st.tables[li].records);
    let mut drop_there = vec![];
    let mut drop_here = vec![];
    // a stand-in for cells while pairing: changed-ness only, no files fetched
    let mut quiet = Quiet { offset: o.offset_ms };
    recs.retain(|rid, rl| {
        match (here.contains(&rl.local), there.get(rid.as_str())) {
            (true, Some(_)) => true,
            (false, Some(r)) => {
                let theirs = theirs_of(r, &st.tables[li], &w.there.fields, &t, &mut quiet, false);
                // links and files can't be read without fetching: they don't count
                let changed = theirs.iter().any(|(f, (c, _))| !matches!(t.field(*f).map(|x| x.ty), Some(FieldType::Attachment | FieldType::Link)) && rl.cells.get(&f.to_string()).unwrap_or(&Json::Null) != c);
                if !changed && push { drop_there.push(rid.clone()) }
                false
            }
            (true, None) => {
                let r = t.record(rl.local).cloned().unwrap_or_default();
                let ours = ours_of(&r, &st.tables[li], &t, assets);
                let changed = ours.iter().any(|(f, c)| rl.cells.get(&f.to_string()).unwrap_or(&Json::Null) != c);
                if !changed { drop_here.push(rl.local) }
                false
            }
            (false, None) => false,
        }
    });
    if !drop_there.is_empty() { fb.delete_records(app, &rtable, &drop_there)?; out.pushed += drop_there.len(); }
    if !drop_here.is_empty() && op(base, out, tid, Op::RemoveRecords(drop_here.clone())) { out.pulled += drop_here.len() }
    let gone: HashSet<&String> = drop_there.iter().collect();
    // new on Feishu (or deleted here and edited there): made here
    let paired: HashSet<String> = recs.keys().cloned().collect();
    let mut made = vec![];
    for r in &w.there.records {
        if paired.contains(&r.record_id) || gone.contains(&r.record_id) { continue }
        made.push(r);
    }
    if !made.is_empty() {
        let ids = base.new_rec_ids(tid, made.len());
        let at = base.table(tid).map_or(0, |t| t.records.len());
        let rows: Vec<(usize, Record)> = made.iter().zip(&ids).enumerate().map(|(i, (r, id))| {
            let when = |t: Option<i64>| t.map_or(o.now, |ms| ms + o.offset_ms);
            let auto = w.there.fields.iter().filter(|b| b.ty == bitable::ty::AUTO_NUMBER).find_map(|b| r.fields.get(&b.field_name).and_then(|v| bitable::text_of(v).trim().parse::<u64>().ok())).unwrap_or(0);
            (at + i, Record { id: *id, created: when(r.created_time), modified: when(r.last_modified_time), created_by: Some("feishu".into()), updated_by: Some("feishu".into()), auto, ..Default::default() })
        }).collect();
        op(base, out, tid, Op::InsertRecords(rows));
        out.pulled += made.len();
        for (r, id) in made.iter().zip(ids) { recs.insert(r.record_id.clone(), RecLink { local: id, cells: BTreeMap::new() }); }
    }
    // new here (or deleted there and edited here): made on Feishu
    if push {
        let linked: HashSet<RecId> = recs.values().map(|r| r.local).collect();
        let new: Vec<RecId> = base.table(tid).map(|t| t.records.iter().map(|r| r.id).filter(|id| !linked.contains(id)).collect()).unwrap_or_default();
        if !new.is_empty() {
            let ids = fb.create_records(app, &rtable, &vec![Map::new(); new.len()])?;
            out.pushed += new.len();
            for (local, rid) in new.into_iter().zip(ids) { recs.insert(rid, RecLink { local, cells: BTreeMap::new() }); }
        }
    }
    st.tables[li].records = recs;
    Ok(())
}

/// [`Cells`] that fetches nothing: for telling whether a record changed while pairing.
struct Quiet { offset: i64 }
impl Cells for Quiet {
    fn record_in(&self, _: &str, _: &str) -> Option<u64> { None }
    fn record_out(&self, _: u64, _: u64) -> Option<String> { None }
    fn person_id(&self, _: &str) -> Option<String> { None }
    fn saw_person(&mut self, _: &str, _: &str) {}
    fn file_in(&mut self, _: &str, _: &str) -> Option<String> { None }
    fn file_out(&mut self, _: &str, _: &str) -> Option<String> { None }
    fn offset_ms(&self) -> i64 { self.offset }
}

/// Cells three-way.
fn cells_round(fb: &dyn FeishuBase, app: &str, base: &mut Base, st: &mut BaseState, w: &Work, push: bool, cx: &mut CellCx, out: &mut Outcome) -> Result<()> {
    let li = w.link;
    let (tid, rtable) = (st.tables[li].local, st.tables[li].remote.clone());
    let t = base.table(tid).cloned().unwrap_or_default();
    let assets = cx.assets.is_some();
    if !assets && t.fields.iter().any(|f| f.ty == FieldType::Attachment && st.tables[li].fields.iter().any(|l| l.local == f.id)) { out.lose(Loss::new("附件", "没有接上文档库的素材文件夹，附件不同步")) }
    let there: HashMap<&str, &BRecord> = w.there.records.iter().map(|r| (r.record_id.as_str(), r)).collect();
    let mut sets: Vec<(RecId, FieldId, Canon)> = vec![];
    let mut ups: Vec<(String, Map<String, Json>)> = vec![];
    let mut recs = std::mem::take(&mut st.tables[li].records);
    for (rid, rl) in recs.iter_mut() {
        let Some(local) = t.record(rl.local) else { continue };
        let ours = ours_of(local, &st.tables[li], &t, assets);
        // a record made on Feishu this round isn't in what was read: empty there
        let blank = BRecord::default();
        let theirs = theirs_of(there.get(rid.as_str()).copied().unwrap_or(&blank), &st.tables[li], &w.there.fields, &t, cx, assets);
        let mut up = Map::new();
        for (fid, (th, pull_only)) in &theirs {
            let key = fid.to_string();
            let ou = ours.get(fid).cloned().unwrap_or(Json::Null);
            let b = if w.here_wins.contains(fid) { th.clone() } else if w.there_wins.contains(fid) { ou.clone() } else { rl.cells.get(&key).cloned().unwrap_or(Json::Null) };
            let take = |sets: &mut Vec<_>, rl: &mut RecLink| { if ou != *th { sets.push((rl.local, *fid, th.clone())) } rl.cells.insert(key.clone(), th.clone()); };
            if *pull_only || !push || ou == *th || ou == b { take(&mut sets, rl); continue }
            if *th == b {
                // ours changed: up it goes
                let (Some(fl), Some(f)) = (st.tables[li].fields.iter().find(|l| l.local == *fid), t.field(*fid)) else { continue };
                let Some(bf) = w.there.fields.iter().find(|x| x.field_id == fl.remote) else { continue };
                match cell_out(bf, f.ty, &ou, cx, f.opts.link_table) {
                    Ok(v) => { up.insert(bf.field_name.clone(), v); rl.cells.insert(key, ou.clone()); }
                    Err(Some(why)) => out.lose(Loss::new(&f.name, why)),
                    Err(None) => {}
                }
                continue
            }
            // both changed, differently
            let f = t.field(*fid);
            out.conflicts.push(CellConflict { table: tid, record: rl.local, field: *fid, title: t.title(local), field_name: f.map(|f| f.name.clone()).unwrap_or_default(), ours: text(&ou), theirs: text(th) });
        }
        if !up.is_empty() { ups.push((rid.clone(), up)) }
    }
    st.tables[li].records = recs;
    // here: new options first (a cell may name one), then the cells
    if !sets.is_empty() {
        let mut fields: HashMap<FieldId, Field> = HashMap::new();
        let mut ids = base.take_ids();
        let mut cells = vec![];
        for (r, f, c) in sets {
            let Some(old) = t.field(f) else { continue };
            let field = fields.entry(f).or_insert_with(|| old.clone());
            cells.push((r, f, uncanon(field, &c, &mut ids)));
        }
        base.ids = ids;
        for f in fields.into_values() { if t.field(f.id) != Some(&f) { op(base, out, tid, Op::SetField { field: f, cells: None }); } }
        out.pulled += cells.len();
        op(base, out, tid, Op::SetCells(cells));
    }
    if !ups.is_empty() {
        out.pushed += ups.iter().map(|(_, m)| m.len()).sum::<usize>();
        fb.update_records(app, &rtable, &ups)?;
    }
    Ok(())
}

fn text(c: &Canon) -> String {
    match c {
        Json::Null => String::new(),
        Json::String(s) => s.clone(),
        Json::Number(n) => crate::table::field::plain_number(n.as_f64().unwrap_or(0.)),
        Json::Array(a) => a.iter().map(|x| match x { Json::Object(m) => m.get("name").map(text).unwrap_or_default(), o => text(o) }).collect::<Vec<_>>().join(", "),
        o => o.to_string(),
    }
}

/// A view's 筛选 in Feishu's terms, as both compare it: conjunction and (field, operator, value).
fn filter_there(p: &Json) -> Json {
    let f = &p["filter_info"];
    if f.is_null() || f["conditions"].as_array().is_none_or(|c| c.is_empty()) { return Json::Null }
    let conds: Vec<Json> = f["conditions"].as_array().into_iter().flatten().map(|c| json!([bitable::s_of(c, "field_id"), bitable::s_of(c, "operator"), norm_value(&c["value"])])).collect();
    json!({ "and": f["conjunction"] != "or", "c": conds })
}

/// A condition's value as one string: Feishu writes the array as a string, or as an array.
fn norm_value(v: &Json) -> String {
    match v { Json::String(s) => serde_json::from_str::<Json>(s).map(|j| j.to_string()).unwrap_or_else(|_| s.clone()), Json::Null => "[]".into(), o => o.to_string() }
}

fn filter_here(f: &Filter, t: &Table, l: &TableLink, there: &[BField], offset: i64, out: &mut Outcome, view: &str) -> Json {
    if f.conds.is_empty() { return Json::Null }
    let mut conds = vec![];
    for c in &f.conds {
        let got = t.field(c.field).and_then(|lf| { let fl = l.fields.iter().find(|x| x.local == c.field)?; let bf = there.iter().find(|b| b.field_id == fl.remote)?; Some((fl.remote.clone(), bitable::cond_out(c, lf, bf, offset)?)) });
        match got { Some((fld, (op, v))) => conds.push(json!([fld, op, norm_value(&Json::String(v))])), None => out.lose(Loss::new(view, "有筛选条件飞书表示不了，没同步")) }
    }
    if conds.is_empty() { return Json::Null }
    json!({ "and": f.all, "c": conds })
}

fn filter_to_local(j: &Json, t: &Table, l: &TableLink, offset: i64) -> Filter {
    let mut f = Filter::default();
    if j.is_null() { return f }
    f.all = j["and"] != false;
    for c in j["c"].as_array().into_iter().flatten() {
        let (fld, opn, v) = (c[0].as_str().unwrap_or_default(), c[1].as_str().unwrap_or_default(), c[2].clone());
        let Some(lf) = l.fields.iter().find(|x| x.remote == fld).and_then(|x| t.field(x.local)) else { continue };
        if let Some((op, value, date)) = bitable::cond_in(opn, &v, lf, offset) { f.conds.push(Cond { field: lf.id, op, value, date }) }
    }
    f
}

fn property_of(filter: &Json, hidden: &BTreeSet<String>) -> Json {
    let fi = if filter.is_null() { json!({ "conjunction": "and", "conditions": [] }) } else {
        json!({ "conjunction": if filter["and"] == false { "or" } else { "and" }, "conditions": filter["c"].as_array().into_iter().flatten().map(|c| json!({ "field_id": c[0], "operator": c[1], "value": c[2] })).collect::<Vec<_>>() })
    };
    json!({ "filter_info": fi, "hidden_fields": hidden.iter().collect::<Vec<_>>() })
}

/// Views best effort, three-way on name, hidden fields and 筛选.
fn views_round(fb: &dyn FeishuBase, app: &str, base: &mut Base, st: &mut BaseState, w: &Work, push: bool, o: &Options, out: &mut Outcome) -> Result<()> {
    let li = w.link;
    let (tid, rtable) = (st.tables[li].local, st.tables[li].remote.clone());
    let t = base.table(tid).cloned().unwrap_or_default();
    let l = st.tables[li].clone();
    let hidden_here = |v: &View| -> BTreeSet<String> { v.opts.hidden.iter().filter_map(|f| l.fields.iter().find(|x| x.local == *f).map(|x| x.remote.clone())).collect() };
    let hidden_there = |b: &BView| -> BTreeSet<String> { b.property["hidden_fields"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect() };
    for v in &t.views {
        if !v.opts.sorts.is_empty() || !v.opts.groups.is_empty() || !v.opts.colors.is_empty() || !v.opts.stats.is_empty() { out.lose(Loss::new(&v.name, "排序、分组、填色、统计只在 Quiet（飞书接口不支持）")) }
    }
    let mut vlinks = std::mem::take(&mut st.tables[li].views);
    let mut kept = vec![];
    for mut vl in vlinks.drain(..) {
        let here = t.view(vl.local).cloned();
        let there = w.there.views.iter().find(|b| b.view_id == vl.remote);
        match (here, there) {
            (Some(lv), Some(rv)) => {
                let (hh, ht) = (hidden_here(&lv), hidden_there(rv));
                let (fh, ft) = (filter_here(&lv.opts.filter, &t, &l, &w.there.fields, o.offset_ms, out, &lv.name), filter_there(&rv.property));
                let pick = |h: &BTreeSet<String>, th: &BTreeSet<String>, b: &BTreeSet<String>| if h != b && push { h.clone() } else if th != b || !push { th.clone() } else { h.clone() };
                let pickf = |h: &Json, th: &Json, b: &Json| if h != b && push { h.clone() } else if th != b || !push { th.clone() } else { h.clone() };
                let name = if lv.name != vl.name && push { lv.name.clone() } else if rv.view_name != vl.name || !push { rv.view_name.clone() } else { lv.name.clone() };
                let (hidden, filter) = (pick(&hh, &ht, &vl.hidden), pickf(&fh, &ft, &vl.filter));
                if push && (name != rv.view_name || hidden != ht || filter != ft) {
                    fb.update_view(app, &rtable, &vl.remote, (name != rv.view_name).then_some(name.as_str()), &property_of(&filter, &hidden))?;
                    out.pushed += 1;
                }
                if name != lv.name || hidden != hh || filter != fh {
                    let mut nv = lv.clone();
                    nv.name = name.clone();
                    if hidden != hh { nv.opts.hidden = hidden.iter().filter_map(|r| l.fields.iter().find(|x| x.remote == *r).map(|x| x.local)).collect() }
                    if filter != fh { nv.opts.filter = filter_to_local(&filter, &t, &l, o.offset_ms) }
                    if op(base, out, tid, Op::SetView(nv)) { out.pulled += 1 }
                }
                vl.name = name;
                vl.hidden = hidden;
                vl.filter = filter;
                kept.push(vl);
            }
            (None, Some(rv)) => {
                if push && rv.view_name == vl.name && hidden_there(rv) == vl.hidden && filter_there(&rv.property) == vl.filter && w.there.views.len() > 1 { fb.delete_view(app, &rtable, &vl.remote)?; out.pushed += 1 }
            }
            (Some(lv), None) => {
                if lv.name == vl.name && t.views.len() > 1 && op(base, out, tid, Op::RemoveView(lv.id)) { out.pulled += 1 }
            }
            (None, None) => {}
        }
    }
    // new on Feishu
    for rv in &w.there.views {
        if kept.iter().any(|v| v.remote == rv.view_id) { continue }
        let (kind, loss) = bitable::view_kind_in(&rv.view_type);
        if let Some(x) = loss { out.lose(Loss::new(&rv.view_name, x)) }
        let t = base.table(tid).cloned().unwrap_or_default();
        let same = t.views.iter().find(|v| v.name == rv.view_name && !kept.iter().any(|k| k.local == v.id)).map(|v| v.id);
        let (hidden, filter) = (hidden_there(rv), filter_there(&rv.property));
        let id = match same {
            Some(id) => id,
            None => {
                let mut opts = ViewOpts::default();
                opts.hidden = hidden.iter().filter_map(|r| l.fields.iter().find(|x| x.remote == *r).map(|x| x.local)).collect();
                opts.filter = filter_to_local(&filter, &t, &l, o.offset_ms);
                let v = View { id: base.new_id(), name: t.free_view_name(&rv.view_name), kind, opts };
                let id = v.id;
                op(base, out, tid, Op::InsertView { at: t.views.len(), view: v });
                out.pulled += 1;
                id
            }
        };
        kept.push(ViewLink { local: id, remote: rv.view_id.clone(), name: rv.view_name.clone(), hidden, filter });
    }
    // new here
    if push {
        let t = base.table(tid).cloned().unwrap_or_default();
        for v in &t.views {
            if kept.iter().any(|k| k.local == v.id) { continue }
            let id = fb.create_view(app, &rtable, &v.name, bitable::view_kind_out(v.kind))?;
            out.pushed += 1;
            let (hidden, filter) = (hidden_here(v), filter_here(&v.opts.filter, &t, &l, &w.there.fields, o.offset_ms, out, &v.name));
            if !hidden.is_empty() || !filter.is_null() { fb.update_view(app, &rtable, &id, None, &property_of(&filter, &hidden))?; }
            kept.push(ViewLink { local: v.id, remote: id, name: v.name.clone(), hidden, filter });
        }
    }
    // a table made from Feishu with no view yet: one grid
    if base.table(tid).is_some_and(|t| t.views.is_empty()) {
        let v = View { id: base.new_id(), name: "表格视图".into(), kind: ViewKind::Grid, opts: ViewOpts::default() };
        op(base, out, tid, Op::InsertView { at: 0, view: v });
    }
    st.tables[li].views = kept;
    Ok(())
}

// ------------------------------------------------------------ files and blocks

/// Everything a whole-file rewrite needs: every table's columns and rows, the meta, the tables gone.
pub fn full_dirty(before: &Base, after: &Base) -> Dirty {
    let mut d = Dirty { meta: true, ..Default::default() };
    d.schema = after.tables.iter().map(|t| t.id).collect();
    d.dropped = before.tables.iter().filter(|t| after.table(t.id).is_none_or(|a| a.name != t.name)).map(|t| t.name.clone()).collect();
    d
}

/// One round on a table file (`path`, relative to nothing: as given), its state kept in `dir`.
#[cfg(not(target_family = "wasm"))]
pub fn sync_file(fb: &dyn FeishuBase, assets: Option<&dyn LocalAssets>, path: &Path, dir: &Path, app: &str, o: &Options) -> Result<Outcome> {
    let local = |e: &dyn std::fmt::Display| Error::Local(format!("{}: {e}", path.display()));
    let mut st = load_state(dir, app)?;
    let fresh = !path.exists();
    let mut base = if fresh { Base::default() } else { crate::table::sqlite::load(path).map_err(|e| local(&e))? };
    let out = sync_base(fb, assets, &mut base, &mut st, o)?;
    if fresh {
        crate::table::sqlite::create(path, &base).map_err(|e| local(&e))?;
    } else if out.changed() {
        crate::table::sqlite::save(path, &base, &out.dirty).map_err(|e| local(&e))?;
    }
    save_state(dir, &st)?;
    Ok(out)
}

/// A table file made from a Feishu app new to this library (a wiki node, an embedded block).
#[cfg(not(target_family = "wasm"))]
pub fn pull_new(fb: &dyn FeishuBase, assets: Option<&dyn LocalAssets>, path: &Path, dir: &Path, app: &str, o: &Options) -> Result<Outcome> {
    if path.exists() { return Err(Error::Local(format!("{} already exists", path.display()))) }
    sync_file(fb, assets, path, dir, app, o)
}

/// The block a page's 数据表 (`r`) is on Feishu once its file syncs with `app`: the embedded base
/// showing the table `r` shows ([`Env::data_table`](super::lens::Env::data_table) gives it).
pub fn block_for(st: &BaseState, base: &Base, r: &crate::table::TableRef) -> Option<crate::model::Block> {
    let (t, _) = crate::table::shown(base, r)?;
    let link = st.link(t.id)?;
    let xml = bitable::embedded_xml(&st.app, &link.remote);
    Some(crate::model::Block::new(crate::model::BlockKind::Raw { tag: "bitable".into(), xml }, crate::model::RichText::default()))
}

/// The 数据表 block for a Feishu document's embedded base: the file it syncs with (`src`,
/// relative to the library), showing the table linked to Feishu's `table`.
pub fn table_ref_for(st: &BaseState, base: &Base, src: &str, table: &str) -> crate::table::TableRef {
    let mut r = crate::table::TableRef::new(src);
    r.table = st.tables.iter().find(|l| l.remote == table).and_then(|l| base.table(l.local)).map(|t| t.name.clone());
    r
}

#[cfg(test)]
#[path = "table_sync_tests.rs"]
pub(crate) mod tests;
