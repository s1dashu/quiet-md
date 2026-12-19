//! 数据表: the model, its SQLite files, views, queries, formulas, CSV. Item by item.

pub use crate::table::{Base, BaseOp, Cond, DateFmt, DateRef, Field, FieldId, FieldOpts, FieldType, Filter, FilterOp, NumberStyle, RecId, Rollup, SelectOption, SortBy, Stat, Table, TableId, TableRef, Value, View, ViewKind, block_markdown, sqlite_name_ok};
pub use crate::table::ops::{Dirty, Doc, Op};
pub use crate::table::{DEFAULT_WIDTH, MIN_WIDTH, OptId, PRIMARY_WIDTH, Record, RowHeight, ViewId};

pub mod csv { pub use crate::table::csv::{export, import, parse, parse_clipboard, to_markdown, write}; }
pub mod fill { pub use crate::table::fill::Fill; }
#[cfg(any(not(target_family = "wasm"), feature = "web-sqlite"))]
pub mod serve { pub use crate::table::serve::call; }
pub mod field { pub use crate::table::field::{default_opts, display, display_in, format_date, parse, infer_type, iso, now, parse_date, parse_number, split_list, today}; }
pub mod formula { pub use crate::table::formula::{check, compile, deps, functions}; }
pub mod ops { pub use crate::table::ops::{Dirty, Doc, Op}; }
pub mod query { pub use crate::table::query::{Row, ViewResult, ops_for, passes, run, stat, stats_for}; }
pub mod sample { pub use crate::table::sample::demo; }
pub mod sqlite { pub use crate::table::sqlite::{all_text, create, is_table_file, load, load_marked, replace_text, rewrite_notes, save, stamp}; }
pub mod wire { pub use crate::table::wire::{decode, encode}; }

use crate::table::{self as tb, query::{Group, Row as QRow, ViewResult}};

/// What a view lists, kept until the base changes (a scroll asks for its rows' cells again and again).
struct Shown { rev: u64, table: TableId, view: ViewId, result: ViewResult }

/// An open 数据表: `doc` the base with its undo; `read` the base as the file last had it from us (read or
/// written), what a refused save's merge starts from; `sending` what `take_save` handed out and the base it
/// was taken from, until `saved` or `rebase`.
pub struct TableSession { pub doc: Doc, shown: Option<Shown>, read: Option<Base>, sending: Option<(Dirty, Base)> }

/// One row a view lists: a record (its id, its number in the view, the 填色 its colour rules give) or a
/// group's header.
pub enum ViewRow<'a> { Record { id: RecId, n: usize, color: Option<u8> }, Group(&'a Group) }

/// A view as shown: its rows, the record ids in order whatever is folded, each 统计 the view asks for
/// (as shown), and the 看板's columns (option, record ids) when it is one.
pub struct ViewRows<'a> { pub table: TableId, pub view: ViewId, pub rows: Vec<ViewRow<'a>>, pub records: Vec<RecId>, pub stats: Vec<(FieldId, String)>, pub kanban: Option<Vec<(Option<OptId>, Vec<RecId>)>> }

/// A record's cell: the value, as shown, the linked records' titles (关联) and a 笔记 cell's note title.
pub struct CellOut<'a> { pub field: FieldId, pub value: &'a tb::Value, pub shown: String, pub links: Option<Vec<(RecId, String)>>, pub note: Option<String> }

impl TableSession {
    /// A base as the file gives it (`table::wire`): what the file still has to be told (rows of a
    /// format 1 file, rows added elsewhere) stays dirty, for the first save.
    pub fn open(wire_bytes: &[u8]) -> anyhow::Result<TableSession> {
        let (base, dirty) = tb::wire::decode(wire_bytes)?;
        let mut doc = Doc::new(base);
        doc.dirty = dirty;
        let read = Some(doc.base.clone());
        Ok(TableSession { doc, shown: None, read, sending: None })
    }

    /// A new file's base: one table of one text column, named in the interface's language.
    pub fn blank(name: &str, column: &str) -> TableSession {
        TableSession { doc: Doc::new(Base::blank_named(tb::field::now(), name, column)), shown: None, read: None, sending: None }
    }

    pub fn table(&self, t: TableId) -> anyhow::Result<&Table> { self.doc.base.table(t).ok_or_else(|| anyhow::anyhow!("no table {t}")) }
    fn view_of(t: &Table, v: ViewId) -> anyhow::Result<&View> { t.view(v).or(t.views.first()).ok_or_else(|| anyhow::anyhow!("no view")) }

    /// What view `v` of table `t` lists (筛选, 排序, 分组 applied), from the cache while the base is the same.
    fn run(&mut self, t: TableId, v: ViewId) -> anyhow::Result<&ViewResult> {
        let fresh = self.shown.as_ref().is_some_and(|s| s.rev == self.doc.rev && s.table == t && s.view == v);
        if !fresh {
            let tb = self.table(t)?;
            let result = tb::query::run(&self.doc.base, tb, Self::view_of(tb, v)?);
            self.shown = Some(Shown { rev: self.doc.rev, table: t, view: v, result });
        }
        Ok(&self.shown.as_ref().unwrap().result)
    }

    /// A view's rows, its records in order, its 统计 and 看板 columns.
    pub fn view(&mut self, t: TableId, v: ViewId) -> anyhow::Result<ViewRows<'_>> {
        self.run(t, v)?;
        let res = &self.shown.as_ref().unwrap().result;
        let tb = self.table(t)?;
        let vw = Self::view_of(tb, v)?;
        let base = &self.doc.base;
        let today = tb::field::today();
        let place: std::collections::HashMap<usize, usize> = res.records.iter().enumerate().map(|(p, i)| (*i, p + 1)).collect();
        let rows = res.rows.iter().map(|row| match row {
            QRow::Record(i) => { let r = &tb.records[*i]; ViewRow::Record { id: r.id, n: place.get(i).copied().unwrap_or(0), color: tb::query::row_color(base, tb, r, vw, today) } }
            QRow::Group(g) => ViewRow::Group(g),
        }).collect();
        let stats = vw.opts.stats.iter().filter_map(|(fid, s)| Some((*fid, tb::query::stat(base, tb, tb.field(*fid)?, &res.records, *s)))).collect();
        let kanban = (vw.kind == ViewKind::Kanban).then(|| tb::query::kanban(base, tb, vw).into_iter().map(|(o, rs)| (o, rs.iter().map(|i| tb.records[*i].id).collect())).collect());
        Ok(ViewRows { table: tb.id, view: vw.id, rows, records: res.records.iter().map(|i| tb.records[*i].id).collect(), stats, kanban })
    }

    /// Records' cells (`fields`, empty: all), each with the value as shown.
    pub fn records(&self, t: TableId, rec_ids: &[RecId], fields: &[FieldId]) -> anyhow::Result<Vec<(&Record, Vec<CellOut<'_>>)>> {
        let tb = self.table(t)?;
        let base = &self.doc.base;
        let fs: Vec<&Field> = if fields.is_empty() { tb.fields.iter().collect() } else { fields.iter().filter_map(|f| tb.field(*f)).collect() };
        Ok(rec_ids.iter().filter_map(|rid| tb.record(*rid)).map(|r| (r, fs.iter().map(|f| {
            let v = r.get(f.id);
            let links = match (v, f.opts.link_table.and_then(|o| base.table(o))) {
                (tb::Value::Links(l), Some(other)) => Some(l.iter().map(|id| (*id, other.record(*id).map(|x| other.title(x)).unwrap_or_default())).collect()),
                _ => None,
            };
            let note = match v { tb::Value::Text(h) if f.ty == FieldType::Note => Some(tb::field::note_title(h).to_string()), _ => None };
            CellOut { field: f.id, value: v, shown: tb::field::display_in(base, f, v), links, note }
        }).collect())).collect())
    }

    /// A formula as typed in 修改字段's 公式内容: what is wrong with it (start, end in chars, the message).
    pub fn formula_check(&self, t: TableId, src: &str) -> Option<(usize, usize, String)> {
        let tb = self.doc.base.table(t)?;
        if src.trim().is_empty() { return Some((0, 0, "请输入公式".into())) }
        tb::formula::check(src, tb).map(|(s, e, m)| (s, e, m.to_string()))
    }

    /// A linked table's records to pick from (关联's picker): id and title, those whose title holds `q`.
    pub fn pick(&self, t: TableId, q: &str, limit: usize) -> anyhow::Result<Vec<(RecId, String)>> {
        let tb = self.table(t)?;
        let q = q.to_lowercase();
        Ok(tb.records.iter().map(|r| (r.id, tb.title(r))).filter(|(_, s)| q.is_empty() || s.to_lowercase().contains(&q)).take(limit).collect())
    }

    /// Every 笔记 cell of table `t` that holds a note, in no view's order or filter (where a note moved,
    /// its cells follow it, filtered out or not): record, field, the note.
    pub fn note_cells(&self, t: TableId) -> anyhow::Result<Vec<(RecId, FieldId, &str)>> {
        let tb = self.table(t)?;
        let mut out = vec![];
        for f in tb.fields.iter().filter(|f| f.ty == FieldType::Note) {
            for r in &tb.records { if let tb::Value::Text(h) = r.get(f.id) { out.push((r.id, f.id, h.as_str())) } }
        }
        Ok(out)
    }

    /// 查找: the cells whose text holds `needle`, in the view's order.
    pub fn find(&mut self, t: TableId, v: ViewId, needle: &str) -> anyhow::Result<Vec<(RecId, FieldId)>> {
        self.run(t, v)?;
        let res = &self.shown.as_ref().unwrap().result;
        let tb = self.table(t)?;
        let fields: Vec<FieldId> = tb.visible_fields(Self::view_of(tb, v)?).iter().map(|f| f.id).collect();
        Ok(tb::query::find(&self.doc.base, tb, &res.records, &fields, needle).into_iter().map(|(i, f)| (tb.records[i].id, f)).collect())
    }

    /// The view as CSV (导出 / 复制): the visible columns (or `fields`), the rows it lists (or those of
    /// `rec_ids`; tab-separated rows without the header, as 复制 puts them).
    pub fn csv(&mut self, t: TableId, v: ViewId, sep: char, rec_ids: Option<&[RecId]>, fields: Option<&[FieldId]>) -> anyhow::Result<String> {
        self.run(t, v)?;
        let res = &self.shown.as_ref().unwrap().result;
        let tb = self.table(t)?;
        let mut vw = Self::view_of(tb, v)?.clone();
        if let Some(fs) = fields { vw.opts.hidden = tb.fields.iter().map(|f| f.id).filter(|f| !fs.contains(f)).collect(); }
        let recs: Vec<usize> = match rec_ids { Some(ids) => res.records.iter().copied().filter(|i| ids.contains(&tb.records[*i].id)).collect(), None => res.records.clone() };
        let mut grid = tb::csv::export(&self.doc.base, tb, &vw, &recs);
        if rec_ids.is_some() && sep == '\t' { grid.remove(0); }
        Ok(tb::csv::write(&grid, sep))
    }

    // ---- saving: take_save, then saved or (refused) rebase; replace when the file was read again

    /// The base's file contents to write, if anything changed: `table::wire` with what changed. Taken:
    /// the next is only what changes after.
    pub fn take_save(&mut self) -> Option<Vec<u8>> {
        if self.doc.dirty.is_clean() { return None }
        let out = tb::wire::encode(&self.doc.base, &self.doc.dirty);
        self.sending = Some((std::mem::take(&mut self.doc.dirty), self.doc.base.clone()));
        Some(out)
    }

    /// The file took what `take_save` gave: that base is what it has now.
    pub fn saved(&mut self) { if let Some((_, b)) = self.sending.take() { self.read = Some(b) } }

    /// The save was refused (written elsewhere since): `theirs` is the file now. Our changes (those sent
    /// and those made since) go into it cell by cell (`table::merge`), this session shows the result, and
    /// what is left to write is dirty for the next `take_save`. Undo stays.
    pub fn rebase(&mut self, theirs: &[u8]) -> anyhow::Result<()> {
        let (theirs, _) = tb::wire::decode(theirs)?;
        let mut dirty = self.sending.take().map(|(d, _)| d).unwrap_or_default();
        tb::merge::union(&mut dirty, std::mem::take(&mut self.doc.dirty));
        let empty = Base::default();
        let (mut base, mut left) = tb::merge::three_way(self.read.as_ref().unwrap_or(&empty), &self.doc.base, &theirs, &dirty);
        tb::calc::recalc(&mut base, &mut left);
        self.doc.base = base;
        self.doc.dirty = left;
        self.doc.rev += 1;
        self.read = Some(theirs);
        Ok(())
    }

    /// The file was read again (changed elsewhere): its base, nothing to undo into.
    pub fn replace(&mut self, wire_bytes: &[u8]) -> anyhow::Result<()> {
        let (base, dirty) = tb::wire::decode(wire_bytes)?;
        self.doc.replace(base);
        self.doc.dirty = dirty;
        self.read = Some(self.doc.base.clone());
        self.sending = None;
        Ok(())
    }

    // ---- edits that are more than one `Doc` call (the rest are `doc`'s own)

    /// A cell as typed: options a select lacks are added first (one undo step with the cell, or joined
    /// to the last).
    pub fn set_text(&mut self, t: TableId, r: RecId, f: FieldId, text: &str, joined: bool) -> anyhow::Result<bool> {
        let d = &mut self.doc;
        let Some(mut fl) = d.base.table(t).and_then(|x| x.field(f)).cloned() else { anyhow::bail!("no field") };
        let mut idg = d.base.take_ids();
        let v = tb::field::parse_new(&mut fl, text, &mut idg);
        d.base.ids = idg;
        let grew = d.base.table(t).and_then(|x| x.field(f)).is_some_and(|old| old.opts.options.len() != fl.opts.options.len());
        if grew { let c = d.change_field(t, fl); let s = d.set_cells_joined(t, vec![(r, f, v)]); return Ok(c || s) }
        Ok(if joined { d.set_cells_joined(t, vec![(r, f, v)]) } else { d.set_cells(t, vec![(r, f, v)]) })
    }

    /// `n` records at `at` with the cells `with`; made in view `v` (under its group `group`, a group's
    /// key), also what its filter asks and the group's value.
    pub fn add_records(&mut self, t: TableId, at: Option<usize>, n: usize, mut with: Vec<(FieldId, tb::Value)>, view: Option<(ViewId, Option<&str>)>) -> Vec<RecId> {
        let d = &mut self.doc;
        if let Some((v, key)) = view && let Some(tb) = d.base.table(t) && let Some(vw) = tb.view(v) {
            let g = key.and_then(|k| tb::query::run(&d.base, tb, vw).rows.into_iter().find_map(|r| match r { QRow::Group(g) if g.key == k => Some(g), _ => None }));
            let mut pre = tb::query::defaults_for(tb, vw, g.as_ref());
            pre.retain(|(f, _)| !with.iter().any(|(w, _)| w == f));
            with.extend(pre);
        }
        d.add_records(t, at, n, &with)
    }

    /// A field of type `ty` (its options `opts`, or the type's defaults) at `at`.
    pub fn add_field(&mut self, t: TableId, at: Option<usize>, name: &str, ty: FieldType, opts: Option<FieldOpts>) -> Option<FieldId> {
        let mut opts = opts.unwrap_or_else(|| tb::field::default_opts(ty));
        self.fresh_options(&mut opts);
        self.doc.add_field(t, at, name, ty, opts)
    }

    /// A field as 修改字段 left it (new options with id 0).
    pub fn change_field(&mut self, t: TableId, mut f: Field) -> bool { self.fresh_options(&mut f.opts); self.doc.change_field(t, f) }

    /// Options added in 修改字段 come with id 0: they get theirs here.
    fn fresh_options(&mut self, o: &mut FieldOpts) {
        if !o.options.iter().any(|x| x.id == 0) { return }
        let mut idg = self.doc.base.take_ids();
        for x in o.options.iter_mut().filter(|x| x.id == 0) { x.id = idg.fresh(); }
        self.doc.base.ids = idg;
    }

    /// A view removed, never the last.
    pub fn remove_view(&mut self, t: TableId, v: ViewId) -> bool {
        if self.doc.base.table(t).is_none_or(|x| x.views.len() <= 1) { return false }
        self.doc.run_in(t, vec![Op::RemoveView(v)])
    }

    /// CSV text as a new table named `name` (numbered if taken), at the end: whether it was made, its id.
    pub fn import_csv(&mut self, name: &str, text: &str) -> (bool, TableId) {
        let d = &mut self.doc;
        let mut tb = tb::csv::import(&mut d.base, name, text.trim_start_matches('\u{feff}'));
        tb.name = d.base.free_table_name(&tb.name, None);
        let (made, at) = (tb.id, d.base.tables.len());
        (d.run(vec![BaseOp::InsertTable { at, table: Box::new(tb) }]), made)
    }
}

/// A new base (`table::wire`): one table of one text column, named in the interface's language.
pub fn blank_file(name: &str, column: &str) -> Vec<u8> {
    tb::wire::encode(&Base::blank_named(crate::time::now_ms() as i64, name, column), &Default::default())
}
