//! The bitable client against recorded answers (tests/fixtures/feishu/bitable_*.json, taken from
//! the real API on 2026-12-06), the field and cell map, and table sync against an in-memory
//! Feishu ([`FakeBase`]); `online_bitable_round` (ignored) goes round the real thing once.

use super::*;
use crate::remote::feishu::bitable::*;
use crate::table::{Attachment, Cond, DateRef, Doc, FieldOpts, FilterOp, SelectOption};
use super::super::api::Api;
use std::sync::{Arc, Mutex};

fn fixture(name: &str) -> Json {
    let p = format!("{}/tests/fixtures/feishu/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))).unwrap()
}

// ------------------------------------------------------------ an in-memory Feishu

#[derive(Clone, Default)]
pub(crate) struct FTable { pub t: BTable, pub fields: Vec<BField>, pub records: Vec<BRecord>, pub views: Vec<BView> }

#[derive(Default)]
pub(crate) struct Inner { tables: Vec<FTable>, next: u64, files: BTreeMap<String, Vec<u8>>, people: BTreeMap<String, String>, writes: usize, reads: usize }

/// One app in memory, answering as `records/search` does (cells by field name).
#[derive(Default)]
pub(crate) struct FakeBase(Mutex<Inner>);

impl Inner {
    fn id(&mut self, p: &str) -> String { self.next += 1; format!("{p}{:06}", self.next) }
    fn table(&mut self, id: &str) -> Result<&mut FTable> { self.tables.iter_mut().find(|t| t.t.table_id == id).ok_or_else(|| Error::NotFound(format!("table {id}"))) }
    /// Options named in a write but not there yet are added, as Feishu does.
    fn opts(&mut self, table: &str, name: &str, v: &Json) {
        let names: Vec<String> = match v { Json::String(s) => vec![s.clone()], Json::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(), _ => vec![] };
        let mut fresh = vec![];
        for _ in &names { fresh.push(self.id("opt")) }
        let Ok(t) = self.table(table) else { return };
        let Some(f) = t.fields.iter_mut().find(|f| f.field_name == name && matches!(f.ty, ty::SINGLE | ty::MULTI)) else { return };
        if !f.property["options"].is_array() { f.property = json!({ "options": [] }) }
        let opts = f.property["options"].as_array_mut().unwrap();
        for (n, id) in names.iter().zip(fresh) { if !opts.iter().any(|o| o["name"] == *n) { let c = opts.len(); opts.push(json!({ "id": id, "name": n, "color": c })) } }
    }
    /// A written cell as a read gives it back.
    fn read_form(&self, f: &BField, v: &Json) -> Json {
        match f.ty {
            ty::USER => Json::Array(v.as_array().into_iter().flatten().map(|p| { let id = s_of(p, "id"); json!({ "id": id, "name": self.people.get(&id).cloned().unwrap_or_default() }) }).collect()),
            ty::LINK | ty::DUPLEX => json!({ "link_record_ids": v }),
            ty::TEXT => json!([{ "text": v, "type": "text" }]),
            ty::ATTACHMENT => Json::Array(v.as_array().into_iter().flatten().map(|a| json!({ "file_token": a["file_token"], "name": format!("{}.bin", s_of(a, "file_token")) })).collect()),
            _ => v.clone(),
        }
    }
    fn fill(&mut self, table: &str, rec: &mut BRecord, cells: &Map<String, Json>) {
        for (k, v) in cells { self.opts(table, k, v) }
        let fields = self.tables.iter().find(|t| t.t.table_id == table).map(|t| t.fields.clone()).unwrap_or_default();
        for (k, v) in cells {
            let Some(f) = fields.iter().find(|f| f.field_name == *k) else { continue };
            let empty = v.is_null() || v.as_array().is_some_and(|a| a.is_empty()) || *v == Json::Bool(false) && f.ty == ty::CHECKBOX || v.as_str() == Some("");
            if empty { rec.fields.remove(k); } else { rec.fields.insert(k.clone(), self.read_form(f, v)); }
        }
    }
    fn bump(&mut self, table: &str) { self.writes += 1; if let Ok(t) = self.table(table) { t.t.revision += 1 } }
}

impl FakeBase {
    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T { f(&mut self.0.lock().unwrap()) }
    pub(crate) fn writes(&self) -> usize { self.with(|i| i.writes) }
    pub(crate) fn table_named(&self, n: &str) -> FTable { self.with(|i| i.tables.iter().find(|t| t.t.name == n).cloned().unwrap()) }
    /// Someone on Feishu sets cells of the record whose primary text is `title`.
    pub(crate) fn edit(&self, table: &str, title: &str, cells: Json) {
        self.with(|i| {
            let tid = i.tables.iter().find(|t| t.t.name == table).unwrap().t.table_id.clone();
            let t = i.tables.iter().find(|t| t.t.table_id == tid).unwrap();
            let primary = t.fields.iter().find(|f| f.is_primary).unwrap().field_name.clone();
            let at = t.records.iter().position(|r| text_of(&r.fields[&primary]) == title).unwrap_or_else(|| panic!("no record {title}"));
            let mut rec = t.records[at].clone();
            i.fill(&tid, &mut rec, cells.as_object().unwrap());
            i.table(&tid).unwrap().records[at] = rec;
            i.bump(&tid);
        })
    }
    pub(crate) fn add(&self, table: &str, cells: Json) -> String {
        let tid = self.table_named(table).t.table_id;
        self.create_records("app", &tid, &[cells.as_object().unwrap().clone()]).unwrap().remove(0)
    }
    pub(crate) fn cell(&self, table: &str, title: &str, field: &str) -> Json {
        let t = self.table_named(table);
        let primary = t.fields.iter().find(|f| f.is_primary).unwrap().field_name.clone();
        t.records.iter().find(|r| text_of(&r.fields[&primary]) == title).and_then(|r| r.fields.get(field).cloned()).unwrap_or(Json::Null)
    }
}

impl FeishuBase for FakeBase {
    fn tables(&self, _: &str) -> Result<Vec<BTable>> { self.with(|i| { i.reads += 1; Ok(i.tables.iter().map(|t| t.t.clone()).collect()) }) }
    fn create_table(&self, _: &str, name: &str, fields: &[BField]) -> Result<String> {
        self.with(|i| {
            let id = i.id("tbl");
            let mut fs: Vec<BField> = fields.to_vec();
            if fs.is_empty() { fs.push(BField { field_name: "Text".into(), ty: ty::TEXT, ..Default::default() }) }
            for (n, f) in fs.iter_mut().enumerate() { f.field_id = i.id("fld"); f.is_primary = n == 0 }
            let view = BView { view_id: i.id("vew"), view_name: "表格".into(), view_type: "grid".into(), property: Json::Null };
            i.tables.push(FTable { t: BTable { table_id: id.clone(), name: name.into(), revision: 1 }, fields: fs, records: vec![], views: vec![view] });
            i.writes += 1;
            Ok(id)
        })
    }
    fn rename_table(&self, _: &str, table: &str, name: &str) -> Result<()> { self.with(|i| { i.table(table)?.t.name = name.into(); i.bump(table); Ok(()) }) }
    fn delete_table(&self, _: &str, table: &str) -> Result<()> { self.with(|i| { i.tables.retain(|t| t.t.table_id != table); i.writes += 1; Ok(()) }) }
    fn fields(&self, _: &str, table: &str) -> Result<Vec<BField>> { self.with(|i| { i.reads += 1; Ok(i.table(table)?.fields.clone()) }) }
    fn create_field(&self, _: &str, table: &str, f: &BField) -> Result<BField> {
        self.with(|i| {
            let mut f = f.clone();
            f.field_id = i.id("fld");
            if let Some(opts) = f.property.get_mut("options").and_then(Json::as_array_mut) { for o in opts.iter_mut() { if o.get("id").is_none() { o["id"] = format!("opt{}", { i.next += 1; i.next }).into() } } }
            if i.table(table)?.fields.iter().any(|x| x.field_name == f.field_name) { return Err(Error::Other("Feishu 1254014: field name duplicated".into())) }
            i.table(table)?.fields.push(f.clone());
            i.bump(table);
            Ok(f)
        })
    }
    fn update_field(&self, _: &str, table: &str, id: &str, f: &BField) -> Result<BField> {
        self.with(|i| {
            let mut nf = f.clone();
            nf.field_id = id.into();
            if let Some(opts) = nf.property.get_mut("options").and_then(Json::as_array_mut) { for o in opts.iter_mut() { if o.get("id").is_none() { o["id"] = format!("opt{}", { i.next += 1; i.next }).into() } } }
            let t = i.table(table)?;
            let at = t.fields.iter().position(|x| x.field_id == id).ok_or_else(|| Error::NotFound(id.into()))?;
            nf.is_primary = t.fields[at].is_primary;
            let old = std::mem::replace(&mut t.fields[at], nf.clone());
            if old.field_name != nf.field_name { for r in &mut t.records { if let Some(v) = r.fields.remove(&old.field_name) { r.fields.insert(nf.field_name.clone(), v); } } }
            i.bump(table);
            Ok(nf)
        })
    }
    fn delete_field(&self, _: &str, table: &str, id: &str) -> Result<()> {
        self.with(|i| {
            let t = i.table(table)?;
            let Some(f) = t.fields.iter().find(|x| x.field_id == id).cloned() else { return Ok(()) };
            t.fields.retain(|x| x.field_id != id);
            for r in &mut t.records { r.fields.remove(&f.field_name); }
            i.bump(table);
            Ok(())
        })
    }
    fn records(&self, _: &str, table: &str, _: Option<&Json>) -> Result<Vec<BRecord>> { self.with(|i| { i.reads += 1; Ok(i.table(table)?.records.clone()) }) }
    fn records_by_id(&self, _: &str, table: &str, ids: &[String]) -> Result<Vec<BRecord>> { self.with(|i| Ok(i.table(table)?.records.iter().filter(|r| ids.contains(&r.record_id)).cloned().collect())) }
    fn create_records(&self, _: &str, table: &str, cells: &[Map<String, Json>]) -> Result<Vec<String>> {
        self.with(|i| {
            let mut ids = vec![];
            for c in cells {
                let mut r = BRecord { record_id: i.id("rec"), created_time: Some(1_800_000_000_000), last_modified_time: Some(1_800_000_000_000), ..Default::default() };
                i.fill(table, &mut r, c);
                ids.push(r.record_id.clone());
                i.table(table)?.records.push(r);
            }
            i.bump(table);
            Ok(ids)
        })
    }
    fn update_records(&self, _: &str, table: &str, cells: &[(String, Map<String, Json>)]) -> Result<()> {
        self.with(|i| {
            for (id, c) in cells {
                let at = i.table(table)?.records.iter().position(|r| r.record_id == *id).ok_or_else(|| Error::NotFound(id.clone()))?;
                let mut r = i.table(table)?.records[at].clone();
                i.fill(table, &mut r, c);
                i.table(table)?.records[at] = r;
            }
            i.bump(table);
            Ok(())
        })
    }
    fn delete_records(&self, _: &str, table: &str, ids: &[String]) -> Result<()> { self.with(|i| { i.table(table)?.records.retain(|r| !ids.contains(&r.record_id)); i.bump(table); Ok(()) }) }
    fn views(&self, _: &str, table: &str) -> Result<Vec<BView>> { self.with(|i| Ok(i.table(table)?.views.clone())) }
    fn create_view(&self, _: &str, table: &str, name: &str, kind: &str) -> Result<String> {
        self.with(|i| { let id = i.id("vew"); i.table(table)?.views.push(BView { view_id: id.clone(), view_name: name.into(), view_type: kind.into(), property: Json::Null }); i.bump(table); Ok(id) })
    }
    fn update_view(&self, _: &str, table: &str, id: &str, name: Option<&str>, property: &Json) -> Result<()> {
        self.with(|i| {
            let v = i.table(table)?.views.iter_mut().find(|v| v.view_id == id).ok_or_else(|| Error::NotFound(id.into()))?;
            if let Some(n) = name { v.view_name = n.into() }
            // Feishu gives the value back as the string it was sent as, with ids of its own
            let mut p = property.clone();
            if let Some(c) = p["filter_info"]["conditions"].as_array_mut() { for (n, x) in c.iter_mut().enumerate() { x["condition_id"] = format!("con{n}").into() } }
            v.property = p;
            i.bump(table);
            Ok(())
        })
    }
    fn delete_view(&self, _: &str, table: &str, id: &str) -> Result<()> { self.with(|i| { i.table(table)?.views.retain(|v| v.view_id != id); i.bump(table); Ok(()) }) }
    fn download(&self, token: &str) -> Result<Vec<u8>> { self.with(|i| i.files.get(token).cloned().ok_or_else(|| Error::NotFound(token.into()))) }
    fn upload(&self, _: &str, _: &str, bytes: &[u8]) -> Result<String> { self.with(|i| { let t = i.id("box"); i.files.insert(t.clone(), bytes.to_vec()); Ok(t) }) }
}

/// Assets in memory.
#[derive(Default)]
struct MemAssets(Mutex<BTreeMap<String, Vec<u8>>>);
impl LocalAssets for MemAssets {
    fn read(&self, src: &str) -> Result<Vec<u8>> { self.0.lock().unwrap().get(src).cloned().ok_or_else(|| Error::Local(src.into())) }
    fn save(&self, name: &str, bytes: &[u8]) -> Result<String> { let p = format!(".assets/{}", super::super::engine::asset_name(name, bytes)); self.0.lock().unwrap().insert(p.clone(), bytes.to_vec()); Ok(p) }
}

pub(crate) const OPT: Options = Options { now: 1_800_000_000_000, offset_ms: 8 * 3600 * 1000, pull_only: false };

/// A base with one table 任务: 标题 (text), 数 (number), 状态 (single select), 完成 (checkbox), 日期, three records.
pub(crate) fn sample() -> Base {
    let mut d = Doc::new(Base::blank_seeded(0, 7));
    let t = d.base.tables[0].id;
    d.run_in(t, vec![Op::Rename("任务".into())]);
    // keep the title column, drop the rest of the blank ones
    for f in d.base.tables[0].fields.clone().into_iter().skip(1) { d.remove_field(t, f.id); }
    let title = d.base.tables[0].fields[0].id;
    let mut f0 = d.base.tables[0].fields[0].clone();
    f0.name = "标题".into();
    d.change_field(t, f0);
    let num = d.add_field(t, None, "数", FieldType::Number, FieldOpts::default()).unwrap();
    let pick = d.add_field(t, None, "状态", FieldType::SingleSelect, FieldOpts::default()).unwrap();
    let done = d.add_field(t, None, "完成", FieldType::Checkbox, FieldOpts::default()).unwrap();
    let day = d.add_field(t, None, "日期", FieldType::Date, FieldOpts::default()).unwrap();
    let ids: Vec<RecId> = d.base.tables[0].records.iter().map(|r| r.id).collect();
    d.run_in(t, vec![Op::RemoveRecords(ids[3..].to_vec())]);
    d.paste(t, &ids[..3], &[title, num, pick, done, day], &[
        vec!["甲".into(), "1".into(), "进行中".into(), "".into(), "2026-12-01".into()],
        vec!["乙".into(), "2.5".into(), "完成".into(), "1".into(), "".into()],
        vec!["丙".into(), "".into(), "".into(), "".into(), "".into()],
    ]);
    d.base
}

fn field(b: &Base, n: &str) -> FieldId { b.tables[0].field_named(n).unwrap_or_else(|| panic!("no field {n}")).id }
pub(crate) fn rec(b: &Base, title: &str) -> RecId { let t = &b.tables[0]; t.records.iter().find(|r| t.title(r) == title).unwrap_or_else(|| panic!("no record {title}")).id }
pub(crate) fn get<'a>(b: &'a Base, title: &str, f: &str) -> &'a Value { b.tables[0].record(rec(b, title)).unwrap().get(field(b, f)) }
pub(crate) fn set(b: &mut Base, title: &str, f: &str, v: Value) {
    let (r, f, t) = (rec(b, title), field(b, f), b.tables[0].id);
    b.apply(BaseOp::Table(t, Op::SetCells(vec![(r, f, v)])), &mut Dirty::default());
}

fn sync(fb: &FakeBase, b: &mut Base, st: &mut BaseState) -> Outcome { sync_base(fb, None, b, st, &OPT).unwrap() }

/// Local and Feishu hold the same cells, read through the map.
pub(crate) fn agree(fb: &FakeBase, b: &Base, st: &BaseState) {
    for l in &st.tables {
        let t = b.table(l.local).unwrap();
        let ft = fb.with(|i| i.tables.iter().find(|x| x.t.table_id == l.remote).cloned()).unwrap();
        assert_eq!(t.records.len(), ft.records.len(), "records of {}", t.name);
        for (rid, rl) in &l.records {
            let r = ft.records.iter().find(|x| x.record_id == *rid).unwrap();
            let lr = t.record(rl.local).unwrap();
            for fl in &l.fields {
                let (Some(f), Some(bf)) = (t.field(fl.local), ft.fields.iter().find(|x| x.field_id == fl.remote)) else { continue };
                if f.ty.computed() || f.ty == FieldType::Link || f.ty == FieldType::Attachment { continue }
                let mut q = Quiet { offset: OPT.offset_ms };
                assert_eq!(canon(f, lr.get(f.id)), cell_in(bf, f.ty, r.fields.get(&bf.field_name).unwrap_or(&Json::Null), &mut q), "{} / {}", t.title(lr), f.name);
            }
        }
    }
}

// ------------------------------------------------------------ the map, on recorded answers

struct Linked;
impl Names for Linked {
    fn table(&self, t: &str) -> Option<u64> { (t == "tbljJY900MCU9p8w").then_some(2) }
    fn field(&self, _: &str, f: &str) -> Option<(u64, String)> { (f == "fldWrW66H3").then(|| (10, "数".into())) }
    fn table_out(&self, l: u64) -> Option<String> { (l == 2).then(|| "tbljJY900MCU9p8w".into()) }
    fn field_out(&self, _: u64, l: u64) -> Option<String> { (l == 10).then(|| "fldWrW66H3".into()) }
}

#[test]
fn recorded_fields_map_to_quiet_types() {
    let fields: Vec<BField> = serde_json::from_value(fixture("bitable_fields_all")["data"]["items"].clone()).unwrap();
    let by = |n: &str| field_in(fields.iter().find(|f| f.field_name == n).unwrap(), "tblw3wXwjhsgqlM0", &Linked);
    let want = [("标题", FieldType::Text), ("数", FieldType::Number), ("状态", FieldType::SingleSelect), ("标签", FieldType::MultiSelect), ("日期", FieldType::Date),
        ("勾", FieldType::Checkbox), ("人", FieldType::Person), ("电话", FieldType::Phone), ("链接", FieldType::Url), ("附件", FieldType::Attachment), ("地点", FieldType::Location),
        ("建时", FieldType::CreatedTime), ("改时", FieldType::ModifiedTime), ("建者", FieldType::Text), ("改者", FieldType::Text), ("编号", FieldType::AutoNumber),
        ("钱", FieldType::Currency), ("进度", FieldType::Progress), ("星", FieldType::Rating), ("码", FieldType::Barcode), ("关联", FieldType::Link), ("双向", FieldType::Link), ("公式", FieldType::Formula)];
    for (n, t) in want { assert_eq!(by(n).ty, t, "{n}") }
    assert_eq!(by("数").opts.precision, Some(2));
    assert_eq!(by("钱").opts.currency, "¥");
    assert_eq!(by("星").opts.max, 5);
    let d = by("日期");
    assert_eq!((d.opts.date, d.opts.time), (crate::table::DateFmt::Dash, true));
    assert_eq!(by("状态").opts.options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["进行中", "完成", "新选项"]);
    assert_eq!(by("关联").opts.link_table, Some(2));
    assert!(!by("关联").opts.single);
    // a formula over a field that syncs reads as Quiet's; Feishu computes, nothing goes up
    let f = by("公式");
    assert_eq!(f.opts.formula, "{数}*2");
    assert!(f.pull_only && f.computed_here);
    // what has no counterpart comes down as text, with a loss
    assert!(by("建者").pull_only && by("建者").loss.is_some());
    assert!(by("地点").pull_only);
    // a 关联 to a table not synced
    let lonely = field_in(fields.iter().find(|f| f.field_name == "关联").unwrap(), "tblw3wXwjhsgqlM0", &NoNames);
    assert_eq!((lonely.ty, lonely.pull_only), (FieldType::Text, true));
}

struct NoNames;
impl Names for NoNames {
    fn table(&self, _: &str) -> Option<u64> { None }
    fn field(&self, _: &str, _: &str) -> Option<(u64, String)> { None }
    fn table_out(&self, _: u64) -> Option<String> { None }
    fn field_out(&self, _: u64, _: u64) -> Option<String> { None }
}

struct Ids;
impl Cells for Ids {
    fn record_in(&self, _: &str, r: &str) -> Option<u64> { Some(r.len() as u64) }
    fn record_out(&self, _: u64, r: u64) -> Option<String> { Some(format!("rec{r}")) }
    fn person_id(&self, n: &str) -> Option<String> { (n == "测试用户").then(|| "ou_x".into()) }
    fn saw_person(&mut self, _: &str, _: &str) {}
    fn file_in(&mut self, t: &str, _: &str) -> Option<String> { Some(format!(".assets/{t}")) }
    fn file_out(&mut self, p: &str, _: &str) -> Option<String> { Some(p.trim_start_matches(".assets/").into()) }
    fn offset_ms(&self) -> i64 { 8 * 3600 * 1000 }
}

#[test]
fn recorded_cells_read_alike_from_search_and_list() {
    let fields: Vec<BField> = serde_json::from_value(fixture("bitable_fields_all")["data"]["items"].clone()).unwrap();
    let search: Vec<BRecord> = serde_json::from_value(fixture("bitable_records_search_all")["data"]["items"].clone()).unwrap();
    let list: Vec<BRecord> = serde_json::from_value(fixture("bitable_records_list")["data"]["items"].clone()).unwrap();
    let (a, b) = (&search[0], list.iter().find(|r| r.record_id == search[0].record_id).unwrap());
    for f in &fields {
        let d = field_in(f, "tblw3wXwjhsgqlM0", &Linked);
        if d.computed_here { continue }
        let cell = |r: &BRecord| cell_in(f, d.ty, r.fields.get(&f.field_name).unwrap_or(&Json::Null), &mut Ids);
        assert_eq!(cell(a), cell(b), "{}", f.field_name);
    }
    let c = |n: &str| { let f = fields.iter().find(|f| f.field_name == n).unwrap(); cell_in(f, field_in(f, "", &Linked).ty, &a.fields[n], &mut Ids) };
    assert_eq!(c("标题"), json!("第一行"));
    assert_eq!(c("数"), json!(3.5));
    assert_eq!(c("标签"), json!(["甲", "乙"]));
    assert_eq!(c("人"), json!(["测试用户"]));
    assert_eq!(c("勾"), json!(true));
    assert_eq!(c("链接"), json!("https://quiet.md"));
    assert_eq!(c("码"), json!("ABC123"));
    // dates are wall-clock here: UTC + the offset
    assert_eq!(c("日期"), json!(1764979200000i64 + 8 * 3600 * 1000));
    assert_eq!(c("关联"), json!(["reczz28i0SOx8Szr".len()]));
    // and back up as Feishu takes them
    let up = |n: &str, v: Json| { let f = fields.iter().find(|f| f.field_name == n).unwrap(); cell_out(f, field_in(f, "", &Linked).ty, &v, &mut Ids, Some(2)) };
    assert_eq!(up("日期", json!(1764979200000i64 + 8 * 3600 * 1000)), Ok(json!(1764979200000i64)));
    assert_eq!(up("人", json!(["测试用户"])), Ok(json!([{ "id": "ou_x" }])));
    assert!(matches!(up("人", json!(["谁"])), Err(Some(_))));
    assert_eq!(up("状态", json!(["完成"])), Ok(json!("完成")));
    assert_eq!(up("链接", json!("https://a.b")), Ok(json!({ "text": "https://a.b", "link": "https://a.b" })));
    // what was written comes back, not Feishu's tidied address
    let lf = fields.iter().find(|f| f.field_name == "链接").unwrap();
    for (sent, tidied) in [("//a.b/)", "http:////a.b/)"), ("http://a.b/ ", "http://a.b/")] {
        assert_eq!(cell_in(lf, FieldType::Url, &json!({ "text": sent, "link": tidied, "type": "url" }), &mut Ids), json!(sent));
    }
    assert_eq!(up("关联", json!([3])), Ok(json!(["rec3"])));
    assert_eq!(up("附件", json!([{ "path": ".assets/boxA", "name": "a.png" }])), Ok(json!([{ "file_token": "boxA" }])));
    assert_eq!(up("建者", json!("x")), Err(None));
}

#[test]
fn local_fields_go_up_and_come_back_the_same() {
    let base = sample();
    let t = &base.tables[0];
    let mut fb = vec![];
    for f in &t.fields {
        let b = field_out(f, &base, t, "tbl1", &NoNames).unwrap();
        let back = field_in(&BField { field_id: "x".into(), ..b.clone() }, "tbl1", &NoNames);
        assert_eq!(back.ty, f.ty, "{}", f.name);
        assert_eq!(local_shape(&Field { opts: FieldOpts { options: back.opts.options.iter().zip(&f.opts.options).map(|(a, b)| SelectOption { id: b.id, ..a.clone() }).collect(), ..back.opts.clone() }, ty: back.ty, ..f.clone() }), local_shape(f), "{}", f.name);
        fb.push(b);
    }
    // number formats both ways
    for (p, style, fmt) in [(Some(2), crate::table::NumberStyle::Plain, "0.00"), (Some(0), crate::table::NumberStyle::Thousands, "1,000"), (Some(2), crate::table::NumberStyle::Percent, "0.00%"), (Some(0), crate::table::NumberStyle::Percent, "%")] {
        let f = Field { id: 1, name: "n".into(), ty: FieldType::Number, opts: FieldOpts { precision: p, style, ..Default::default() }, desc: String::new() };
        let b = field_out(&f, &base, t, "", &NoNames).unwrap();
        assert_eq!(b.property["formatter"], fmt);
        let d = field_in(&b, "", &NoNames);
        assert_eq!((d.opts.precision, d.opts.style), (p, style));
    }
    // a lookup can't be made through the API; a formula naming fields not there can't either
    let lk = Field { id: 9, name: "引".into(), ty: FieldType::Lookup, opts: FieldOpts::default(), desc: String::new() };
    assert!(field_out(&lk, &base, t, "", &NoNames).is_err());
}

#[test]
fn formulas_translate_both_ways() {
    let mut base = sample();
    let t = base.tables[0].clone();
    let num = field(&base, "数");
    struct N(u64);
    impl Names for N {
        fn table(&self, _: &str) -> Option<u64> { None }
        fn field(&self, _: &str, f: &str) -> Option<(u64, String)> { (f == "fldN").then(|| (self.0, "数".into())) }
        fn table_out(&self, _: u64) -> Option<String> { None }
        fn field_out(&self, _: u64, l: u64) -> Option<String> { (l == self.0).then(|| "fldN".into()) }
    }
    assert_eq!(formula_out("[数] * 2 + {数}", &t, "tblT", &N(num)).as_deref(), Some("bitable::$table[tblT].$field[fldN] * 2 + bitable::$table[tblT].$field[fldN]"));
    assert_eq!(formula_out("数 + 1", &t, "tblT", &N(num)).as_deref(), Some("bitable::$table[tblT].$field[fldN] + 1"));
    assert_eq!(formula_in("bitable::$table[tblT].$field[fldN]*2", "tblT", &N(num)).as_deref(), Some("{数}*2"));
    assert_eq!(formula_in("bitable::$table[tblO].$field[fldN]*2", "tblT", &N(num)), None);
    // text in quotes stays
    assert_eq!(formula_out("\"数\" & {数}", &t, "tblT", &N(num)).as_deref(), Some("\"数\" & bitable::$table[tblT].$field[fldN]"));
    base.tables.clear();
}

#[test]
fn filters_map_both_ways() {
    let base = sample();
    let t = &base.tables[0];
    let (num, pick, day) = (t.field_named("数").unwrap(), t.field_named("状态").unwrap(), t.field_named("日期").unwrap());
    let bpick = BField { field_id: "fldP".into(), field_name: "状态".into(), ty: ty::SINGLE, property: json!({ "options": [{ "id": "optA", "name": "进行中" }, { "id": "optB", "name": "完成" }] }), ..Default::default() };
    let bnum = BField { field_id: "fldN".into(), field_name: "数".into(), ty: ty::NUMBER, ..Default::default() };
    let bday = BField { field_id: "fldD".into(), field_name: "日期".into(), ty: ty::DATE, ..Default::default() };
    let c = |field, op, value: &str, date| Cond { field, op, value: value.into(), date };
    // the recorded condition reads as Quiet's
    let rec = fixture("bitable_view_get")["data"]["view"]["property"]["filter_info"]["conditions"][0].clone();
    assert_eq!(cond_in(rec["operator"].as_str().unwrap(), &rec["value"], num, 0), Some((FilterOp::Gt, "1".into(), DateRef::Exact)));
    assert_eq!(cond_out(&c(num.id, FilterOp::Ge, "3", DateRef::Exact), num, &bnum, 0), Some(("isGreaterEqual".into(), "[\"3\"]".into())));
    // selects by Feishu's option ids
    assert_eq!(cond_out(&c(pick.id, FilterOp::Is, "完成", DateRef::Exact), pick, &bpick, 0), Some(("is".into(), "[\"optB\"]".into())));
    // dates: relative ones by name, exact ones as UTC milliseconds
    assert_eq!(cond_out(&c(day.id, FilterOp::Before, "", DateRef::Today), day, &bday, 0), Some(("isLess".into(), "[\"Today\"]".into())));
    let (op, v) = cond_out(&c(day.id, FilterOp::Is, "2026-12-01", DateRef::Exact), day, &bday, 8 * 3600 * 1000).unwrap();
    assert_eq!(cond_in(&op, &Json::String(v), day, 8 * 3600 * 1000), Some((FilterOp::Is, "2026-12-01".into(), DateRef::Exact)));
    assert_eq!(cond_out(&c(day.id, FilterOp::Is, "", DateRef::NextMonth), day, &bday, 0), None);
}

#[test]
fn embedded_blocks_and_events_read() {
    let ai = fixture("bitable_docs_ai_bitable_fetch")["data"]["document"]["content"].as_str().unwrap().to_string();
    let block = &ai[ai.find("<bitable").unwrap()..];
    assert_eq!(embedded(block), Some(("QtflbBaFxaMgKssfpJ3cnXAPn1e".into(), "tbljCiIN700j0qtQ".into())));
    let v1 = s_of(&fixture("bitable_docx_bitable_blocks")["data"]["items"][1]["bitable"], "token");
    assert_eq!(split_token(&v1), Some(("QtflbBaFxaMgKssfpJ3cnXAPn1e".into(), "tbljCiIN700j0qtQ".into())));
    assert_eq!(embedded("<bitable token=\"QtflbBaFxaMgKssfpJ3cnXAPn1e_tbljCiIN700j0qtQ\"/>"), Some(("QtflbBaFxaMgKssfpJ3cnXAPn1e".into(), "tbljCiIN700j0qtQ".into())));
    assert_eq!(embedded(&embedded_xml("A&B", "tblX")), Some(("A&B".into(), "tblX".into())));
    assert_eq!(embedded("<sheet token=\"x_tbl\"/>"), None);
    let ev = json!({ "schema": "2.0", "header": { "event_id": "e1", "event_type": "drive.file.bitable_record_changed_v1", "create_time": "1800000000000" },
        "event": { "file_token": "app1", "file_type": "bitable", "table_id": "tbl1", "revision": 12, "operator_id": { "open_id": "ou_a" },
            "action_list": [{ "record_id": "rec1", "action": "record_edited", "before_value": [], "after_value": [] }, { "record_id": "rec2", "action": "record_added" }] } });
    let c = parse_change(ev.to_string().as_bytes()).unwrap();
    assert_eq!((c.app.as_str(), c.table.as_str(), c.revision), ("app1", "tbl1", 12));
    assert_eq!(c.records, [("rec1".to_string(), "record_edited".to_string()), ("rec2".into(), "record_added".into())]);
    assert_eq!(c.by, ["ou_a"]);
    assert!(parse_change(br#"{"header":{"event_type":"drive.file.edit_v1"},"event":{}}"#).is_none());
}

// ------------------------------------------------------------ the client, on recorded answers

#[derive(Default)]
struct Http { answers: Mutex<std::collections::VecDeque<(String, Json)>>, sent: Mutex<Vec<crate::remote::Request>> }
impl crate::remote::Http for Http {
    fn send(&self, req: crate::remote::Request) -> crate::remote::Result<crate::remote::Response> {
        let line = format!("{} {}", req.method, req.url);
        self.sent.lock().unwrap().push(req);
        let (pat, v) = self.answers.lock().unwrap().pop_front().unwrap_or_else(|| panic!("nothing to answer {line}"));
        assert!(line.contains(&pat), "expected {pat}, got {line}");
        Ok(crate::remote::Response { status: 200, headers: vec![], body: v.to_string().into_bytes() })
    }
}

#[test]
fn client_reads_and_writes_as_recorded() {
    let http = Arc::new(Http::default());
    let on = |p: &str, v: Json| http.answers.lock().unwrap().push_back((p.into(), v));
    on("GET https://open.feishu.cn/open-apis/bitable/v1/apps/app/tables?page_size=100", fixture("bitable_tables_after"));
    on("/tables/tblw3wXwjhsgqlM0/fields", fixture("bitable_fields_all"));
    on("POST https://open.feishu.cn/open-apis/bitable/v1/apps/app/tables/tblw3wXwjhsgqlM0/records/search?page_size=500&user_id_type=open_id", fixture("bitable_records_search_all"));
    on("/views?page_size=100", fixture("bitable_views"));
    on("/views/vewbEJX1a1", fixture("bitable_view_get"));
    on("/views/vewozjqrJw", fixture("bitable_view_get"));
    on("records/batch_create?client_token=", fixture("bitable_records_batch_create"));
    on("records/batch_update?client_token=", fixture("bitable_records_batch_update"));
    on("records/batch_delete", fixture("bitable_records_batch_delete"));
    on("POST https://open.feishu.cn/open-apis/bitable/v1/apps/app/tables/t/fields?client_token=", fixture("bitable_field_link"));
    on("POST https://open.feishu.cn/open-apis/wiki/v2/spaces/sp/nodes", fixture("bitable_wiki_create_bitable"));
    on("POST https://open.feishu.cn/open-apis/docx/v1/documents/doc/blocks/doc/children", fixture("bitable_docx_bitable_create"));
    let clock: Arc<dyn super::super::api::Clock> = Arc::new(super::super::api::SystemClock::default());
    let api = Arc::new(Api::new(super::super::Brand::Feishu, http.clone(), Arc::new(super::super::api::Fixed("u".into())), super::super::api::Limiter::new(clock.clone()), clock));
    let b = Bitable::new(api.clone());
    let tables = b.tables("app").unwrap();
    assert_eq!(tables.iter().map(|t| (t.name.as_str(), t.revision)).collect::<Vec<_>>(), [("Table", 0), ("全类型", 8), ("另一张", 3)]);
    let fields = b.fields("app", "tblw3wXwjhsgqlM0").unwrap();
    assert!(fields[0].is_primary && fields.len() > 20);
    let recs = b.records("app", "tblw3wXwjhsgqlM0", None).unwrap();
    assert_eq!((recs[0].record_id.as_str(), recs[0].created_time), ("reczz28i0SSNgtQG", Some(1796504005000)));
    let views = b.views("app", "tblw3wXwjhsgqlM0").unwrap();
    assert_eq!(views[0].property["hidden_fields"], json!(["fldjd2LTWr"]));
    let made = b.create_records("app", "tblw3wXwjhsgqlM0", &[Map::new(), Map::new()]).unwrap();
    assert_eq!(made.len(), 2);
    b.update_records("app", "tblw3wXwjhsgqlM0", &[(made[1].clone(), Map::new())]).unwrap();
    b.delete_records("app", "tblw3wXwjhsgqlM0", &made[1..]).unwrap();
    let f = b.create_field("app", "t", &BField { field_name: "关联".into(), ty: ty::LINK, property: json!({ "table_id": "tbljJY900MCU9p8w", "multiple": true }), ..Default::default() }).unwrap();
    assert_eq!(f.field_id, "fldUJ9LQ7o");
    assert_eq!(create_in_wiki(&api, "sp", "", "表（可删）").unwrap(), ("Qu30wr4oBixLcskjnyfc3LaCnHe".into(), "GNA2bbEx6aVSv4sMHY8cQmGHnzc".into()));
    let (block, app, table) = embed(&api, "doc", "doc", 0).unwrap();
    assert_eq!((block.as_str(), app.as_str(), table.as_str()), ("doxcnTfOVwTpLy4sDUbSUraRDGg", "QtflbBaFxaMgKssfpJ3cnXAPn1e", "tbljCiIN700j0qtQ"));
    // what went: search asked for the stamps; batch writes by field name, with a client token
    let sent = http.sent.lock().unwrap();
    let body = |i: usize| serde_json::from_slice::<Json>(sent[i].body.as_deref().unwrap()).unwrap();
    assert_eq!(body(2)["automatic_fields"], true);
    assert_eq!(body(6), json!({ "records": [{ "fields": {} }, { "fields": {} }] }));
    assert_eq!(body(8), json!({ "records": [made[1]] }));
}

// ------------------------------------------------------------ sync

#[test]
fn a_new_file_goes_up_whole_and_the_next_round_does_nothing() {
    let fb = FakeBase::default();
    let mut b = sample();
    let mut st = BaseState::new("app");
    let out = sync(&fb, &mut b, &mut st);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let t = fb.table_named("任务");
    assert_eq!(t.fields.iter().map(|f| f.field_name.as_str()).collect::<Vec<_>>(), ["标题", "数", "状态", "完成", "日期"]);
    assert_eq!(t.records.len(), 3);
    agree(&fb, &b, &st);
    assert_eq!(fb.cell("任务", "乙", "状态"), json!("完成"));
    // 2026-12-01 wall-clock at UTC+8 is 16:00 the day before, UTC
    assert_eq!(fb.cell("任务", "甲", "日期"), json!(crate::table::field::parse_date("2026-12-01").unwrap() - OPT.offset_ms));
    let w = fb.writes();
    let out = sync(&fb, &mut b, &mut st);
    assert_eq!((fb.writes(), out.pushed, out.pulled, out.changed(), out.skipped), (w, 0, 0, false, 1));
}

#[test]
fn edits_on_either_side_cross_and_a_cell_both_changed_conflicts() {
    let fb = FakeBase::default();
    let mut b = sample();
    let mut st = BaseState::new("app");
    sync(&fb, &mut b, &mut st);
    // different cells of one record: both kept
    set(&mut b, "甲", "数", Value::Number(10.));
    fb.edit("任务", "甲", json!({ "完成": true }));
    // the same cell, differently
    set(&mut b, "乙", "数", Value::Number(3.));
    fb.edit("任务", "乙", json!({ "数": 4 }));
    // the same cell, alike
    set(&mut b, "丙", "数", Value::Number(7.));
    fb.edit("任务", "丙", json!({ "数": 7 }));
    let out = sync(&fb, &mut b, &mut st);
    assert_eq!(get(&b, "甲", "完成"), &Value::Bool(true));
    assert_eq!(fb.cell("任务", "甲", "数"), json!(10.0));
    assert_eq!(out.conflicts.len(), 1);
    let c = out.conflicts[0].clone();
    assert_eq!((c.title.as_str(), c.field_name.as_str(), c.ours.as_str(), c.theirs.as_str()), ("乙", "数", "3", "4"));
    assert_eq!((get(&b, "乙", "数"), fb.cell("任务", "乙", "数")), (&Value::Number(3.), json!(4)));
    // it stays a conflict until picked
    assert_eq!(sync(&fb, &mut b, &mut st).conflicts.len(), 1);
    resolve(&mut st, &b, &c, &json!(4.0), Keep::Ours);
    let out = sync(&fb, &mut b, &mut st);
    assert!(out.conflicts.is_empty());
    assert_eq!(fb.cell("任务", "乙", "数"), json!(3.0));
    agree(&fb, &b, &st);
    // or Feishu's
    set(&mut b, "乙", "数", Value::Number(5.));
    fb.edit("任务", "乙", json!({ "数": 6 }));
    let c = sync(&fb, &mut b, &mut st).conflicts[0].clone();
    resolve(&mut st, &b, &c, &json!(6.0), Keep::Theirs);
    sync(&fb, &mut b, &mut st);
    assert_eq!(get(&b, "乙", "数"), &Value::Number(6.));
    agree(&fb, &b, &st);
}

#[test]
fn records_come_and_go_and_an_edit_beats_a_delete() {
    let fb = FakeBase::default();
    let mut b = sample();
    let mut st = BaseState::new("app");
    sync(&fb, &mut b, &mut st);
    let t = b.tables[0].id;
    // added on Feishu, with an option Quiet hasn't seen
    fb.add("任务", json!({ "标题": "丁", "状态": "搁置", "数": 4 }));
    // deleted here, untouched there: deleted there
    b.apply(BaseOp::Table(t, Op::RemoveRecords(vec![rec(&b, "丙")])), &mut Dirty::default());
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.table_named("任务").records.len(), 3);
    assert!(b.tables[0].field_named("状态").unwrap().option_named("搁置").is_some());
    assert_eq!(crate::table::field::display(&b.tables[0], b.tables[0].field_named("状态").unwrap(), get(&b, "丁", "状态")), "搁置");
    agree(&fb, &b, &st);
    // deleted on Feishu while edited here: it comes back
    let rid = st.tables[0].records.iter().find(|(_, r)| r.local == rec(&b, "乙")).unwrap().0.clone();
    fb.delete_records("app", &st.tables[0].remote, &[rid]).unwrap();
    set(&mut b, "乙", "数", Value::Number(99.));
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.cell("任务", "乙", "数"), json!(99.0));
    // deleted on Feishu, untouched here: deleted here
    let rid = st.tables[0].records.iter().find(|(_, r)| r.local == rec(&b, "甲")).unwrap().0.clone();
    fb.delete_records("app", &st.tables[0].remote, &[rid]).unwrap();
    sync(&fb, &mut b, &mut st);
    assert!(b.tables[0].records.iter().all(|r| b.tables[0].title(r) != "甲"));
    agree(&fb, &b, &st);
    // a new record here goes up
    let id = b.new_rec_ids(t, 1)[0];
    b.apply(BaseOp::Table(t, Op::InsertRecords(vec![(0, Record { id, ..Default::default() })])), &mut Dirty::default());
    set(&mut b, "", "标题", Value::Text("戊".into()));
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.cell("任务", "戊", "标题"), json!([{ "text": "戊", "type": "text" }]));
    agree(&fb, &b, &st);
}

#[test]
fn fields_cross_both_ways_and_options_keep_their_ids() {
    let fb = FakeBase::default();
    let mut b = sample();
    let mut st = BaseState::new("app");
    sync(&fb, &mut b, &mut st);
    let tid = st.tables[0].remote.clone();
    // a field added on Feishu, one here
    fb.create_field("app", &tid, &BField { field_name: "备注".into(), ty: ty::TEXT, ..Default::default() }).unwrap();
    let t = b.tables[0].id;
    let mut d = Doc::new(b.clone());
    d.add_field(t, None, "评分", FieldType::Rating, FieldOpts { max: 5, ..Default::default() }).unwrap();
    b = d.base;
    sync(&fb, &mut b, &mut st);
    assert!(b.tables[0].field_named("备注").is_some());
    assert!(fb.table_named("任务").fields.iter().any(|f| f.field_name == "评分" && f.ui_type == "Rating"));
    // an option renamed on Feishu: the cells holding it follow, by id
    let before = get(&b, "甲", "状态").clone();
    let f = fb.table_named("任务").fields.into_iter().find(|f| f.field_name == "状态").unwrap();
    let mut nf = f.clone();
    for o in nf.property["options"].as_array_mut().unwrap() { if o["name"] == "进行中" { o["name"] = "处理中".into() } }
    fb.update_field("app", &tid, &f.field_id, &nf).unwrap();
    fb.with(|i| { let t = i.tables.iter_mut().find(|t| t.t.table_id == tid).unwrap(); for r in &mut t.records { if r.fields.get("状态") == Some(&json!("进行中")) { r.fields.insert("状态".into(), json!("处理中")); } } });
    sync(&fb, &mut b, &mut st);
    assert_eq!(get(&b, "甲", "状态"), &before);
    assert_eq!(crate::table::field::display(&b.tables[0], b.tables[0].field_named("状态").unwrap(), &before), "处理中");
    // renamed here: renamed there, the records' cells with it
    let mut f = b.tables[0].field_named("数").unwrap().clone();
    f.name = "数量".into();
    b.apply(BaseOp::Table(t, Op::SetField { field: f, cells: None }), &mut Dirty::default());
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.cell("任务", "乙", "数量"), json!(2.5));
    // deleted on Feishu, untouched here: gone here
    let f = fb.table_named("任务").fields.into_iter().find(|f| f.field_name == "备注").unwrap();
    fb.delete_field("app", &tid, &f.field_id).unwrap();
    sync(&fb, &mut b, &mut st);
    assert!(b.tables[0].field_named("备注").is_none());
    // a type changed on Feishu: converted here
    let f = fb.table_named("任务").fields.into_iter().find(|f| f.field_name == "完成").unwrap();
    fb.update_field("app", &tid, &f.field_id, &BField { field_name: "完成".into(), ty: ty::TEXT, ..Default::default() }).unwrap();
    sync(&fb, &mut b, &mut st);
    assert_eq!(b.tables[0].field_named("完成").unwrap().ty, FieldType::Text);
    agree(&fb, &b, &st);
    let w = fb.writes();
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.writes(), w);
}

#[test]
fn a_base_new_on_feishu_comes_down_with_links_people_and_files() {
    let fb = FakeBase::default();
    fb.with(|i| { i.people.insert("ou_1".into(), "张三".into()); i.files.insert("boxZ".into(), b"PNG".to_vec()); });
    let p = fb.create_table("app", "人", &[BField { field_name: "名".into(), ty: ty::TEXT, ..Default::default() }]).unwrap();
    let a = fb.add("人", json!({ "名": "阿甲" }));
    let t = fb.create_table("app", "活", &[BField { field_name: "事".into(), ty: ty::TEXT, ..Default::default() }]).unwrap();
    for f in [BField { field_name: "谁".into(), ty: ty::LINK, property: json!({ "table_id": p, "multiple": true }), ..Default::default() },
        BField { field_name: "负责".into(), ty: ty::USER, ..Default::default() }, BField { field_name: "图".into(), ty: ty::ATTACHMENT, ..Default::default() },
        BField { field_name: "倍".into(), ty: ty::NUMBER, ..Default::default() }] { fb.create_field("app", &t, &f).unwrap(); }
    let bei = fb.table_named("活").fields.iter().find(|f| f.field_name == "倍").unwrap().field_id.clone();
    fb.create_field("app", &t, &BField { field_name: "两倍".into(), ty: ty::FORMULA, property: json!({ "formula_expression": format!("bitable::$table[{t}].$field[{bei}]*2") }), ..Default::default() }).unwrap();
    fb.add("活", json!({ "事": "写", "谁": [a], "负责": [{ "id": "ou_1" }], "图": [{ "file_token": "boxZ" }], "倍": 3 }));
    let assets = MemAssets::default();
    let mut b = Base::default();
    let mut st = BaseState::new("app");
    let out = sync_base(&fb, Some(&assets), &mut b, &mut st, &OPT).unwrap();
    assert!(out.conflicts.is_empty());
    let (people, work) = (b.table_named("人").unwrap(), b.table_named("活").unwrap());
    let r = &work.records[0];
    let link = work.field_named("谁").unwrap();
    assert_eq!(link.opts.link_table, Some(people.id));
    assert_eq!(r.get(link.id), &Value::Links(vec![people.records[0].id]));
    let who = work.field_named("负责").unwrap();
    assert_eq!(crate::table::field::display(work, who, r.get(who.id)), "张三");
    let pic = work.field_named("图").unwrap();
    let Value::Files(fs) = r.get(pic.id) else { panic!("no files") };
    assert_eq!(assets.read(&fs[0].path).unwrap(), b"PNG");
    assert_eq!(work.field_named("两倍").unwrap().opts.formula, "{倍}*2");
    assert_eq!(st.people.get("张三").map(String::as_str), Some("ou_1"));
    // a link and a person set here go up by Feishu's ids; a new file goes up once
    let b2 = fb.add("人", json!({ "名": "阿乙" }));
    sync_base(&fb, Some(&assets), &mut b, &mut st, &OPT).unwrap();
    let wt = b.table_named("活").unwrap().id;
    let ppl = b.table_named("人").unwrap();
    let yi = ppl.records.iter().find(|r| ppl.title(r) == "阿乙").unwrap().id;
    let rid = b.table(wt).unwrap().records[0].id;
    let png = assets.save("image.png", b"NEW").unwrap();
    let (link, pic) = (b.table(wt).unwrap().field_named("谁").unwrap().id, b.table(wt).unwrap().field_named("图").unwrap().id);
    b.apply(BaseOp::Table(wt, Op::SetCells(vec![(rid, link, Value::Links(vec![yi])), (rid, pic, Value::Files(vec![Attachment { path: png.clone(), name: "n.png".into() }]))])), &mut Dirty::default());
    sync_base(&fb, Some(&assets), &mut b, &mut st, &OPT).unwrap();
    assert_eq!(fb.cell("活", "写", "谁"), json!({ "link_record_ids": [b2] }));
    let tok = fb.cell("活", "写", "图")[0]["file_token"].as_str().unwrap().to_string();
    assert_eq!(fb.download(&tok).unwrap(), b"NEW");
    assert_eq!(st.files.get(&tok), Some(&png));
    let w = fb.writes();
    sync_base(&fb, Some(&assets), &mut b, &mut st, &OPT).unwrap();
    assert_eq!(fb.writes(), w);
}

#[test]
fn views_cross_best_effort() {
    let fb = FakeBase::default();
    let b = sample();
    let t = b.tables[0].id;
    let (num, pick) = (field(&b, "数"), field(&b, "状态"));
    let mut d = Doc::new(b);
    let v = d.base.tables[0].views[0].id;
    d.edit_view(t, v, |v| { v.opts.hidden.insert(pick); v.opts.filter.conds.push(Cond { field: num, op: FilterOp::Gt, value: "1".into(), date: DateRef::Exact }); v.opts.sorts.push(crate::table::SortBy { field: num, desc: true }); });
    d.add_view(t, ViewKind::Kanban, "看板").unwrap();
    let mut b = d.base;
    let mut st = BaseState::new("app");
    let out = sync(&fb, &mut b, &mut st);
    assert!(out.losses.iter().any(|l| l.why.contains("排序")));
    let ft = fb.table_named("任务");
    let pick_r = ft.fields.iter().find(|f| f.field_name == "状态").unwrap().field_id.clone();
    let num_r = ft.fields.iter().find(|f| f.field_name == "数").unwrap().field_id.clone();
    let grid = ft.views.iter().find(|v| v.view_name == "表格视图").unwrap();
    assert_eq!(grid.property["hidden_fields"], json!([pick_r]));
    assert_eq!(grid.property["filter_info"]["conditions"][0]["field_id"], json!(num_r));
    assert!(ft.views.iter().any(|v| v.view_type == "kanban"));
    // Feishu's own default view came down; nothing more goes the next time
    let w = fb.writes();
    sync(&fb, &mut b, &mut st);
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.writes(), w);
    // a filter changed on Feishu comes down
    let gid = grid.view_id.clone();
    fb.update_view("app", &st.tables[0].remote, &gid, Some("全部"), &json!({ "filter_info": { "conjunction": "or", "conditions": [{ "field_id": num_r, "operator": "isLess", "value": "[\"5\"]" }] }, "hidden_fields": [] })).unwrap();
    sync(&fb, &mut b, &mut st);
    let v = b.tables[0].views.iter().find(|v| v.name == "全部").unwrap();
    assert!(v.opts.hidden.is_empty() && !v.opts.filter.all);
    assert_eq!((v.opts.filter.conds[0].op, v.opts.filter.conds[0].value.as_str()), (FilterOp::Lt, "5"));
    // the sort stays Quiet's
    assert_eq!(v.opts.sorts.len(), 1);
}

#[test]
fn tables_cross_and_a_pull_only_round_writes_nothing() {
    let fb = FakeBase::default();
    let mut b = sample();
    let mut st = BaseState::new("app");
    sync(&fb, &mut b, &mut st);
    // a second table here, one on Feishu; renamed there
    let mut d = Doc::new(b);
    let nt = d.base.blank_table("二号", 0);
    d.run(vec![BaseOp::InsertTable { at: 1, table: Box::new(nt) }]);
    b = d.base;
    fb.create_table("app", "三号", &[]).unwrap();
    fb.rename_table("app", &st.tables[0].remote, "任务表").unwrap();
    sync(&fb, &mut b, &mut st);
    assert!(b.table_named("三号").is_some() && b.table_named("任务表").is_some());
    assert_eq!(fb.table_named("二号").records.len(), 5);
    agree(&fb, &b, &st);
    // deleted here, untouched there
    let two = b.table_named("二号").unwrap().id;
    b.apply(BaseOp::RemoveTable(two), &mut Dirty::default());
    sync(&fb, &mut b, &mut st);
    assert!(fb.with(|i| i.tables.iter().all(|t| t.t.name != "二号")));
    // only taking Feishu's: local edits stay here
    set(&mut b, "甲", "数", Value::Number(42.));
    fb.edit("任务表", "乙", json!({ "数": 8 }));
    let w = fb.writes();
    sync_base(&fb, None, &mut b, &mut st, &Options { pull_only: true, ..OPT }).unwrap();
    assert_eq!(fb.writes(), w);
    assert_eq!(get(&b, "乙", "数"), &Value::Number(8.));
}

/// Random edits on both sides, then rounds until quiet: both sides hold the same cells.
#[test]
fn random_edits_converge() {
    let seeds: u64 = std::env::var("FDL_FUZZ_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
    for seed in 0..seeds {
        let mut rng = crate::table::IdGen::seeded(seed + 1);
        let mut roll = |n: u64| -> u64 { rng.fresh() % n };
        let fb = FakeBase::default();
        let mut b = sample();
        let mut st = BaseState::new("app");
        sync(&fb, &mut b, &mut st);
        for _ in 0..6 {
            for _ in 0..roll(5) {
                let t = &b.tables[0];
                if t.records.is_empty() { break }
                let r = t.records[roll(t.records.len() as u64) as usize].id;
                let tid = t.id;
                match roll(4) {
                    0 => { let f = field(&b, "数"); b.apply(BaseOp::Table(tid, Op::SetCells(vec![(r, f, Value::Number(roll(9) as f64))])), &mut Dirty::default()); }
                    1 => { let f = field(&b, "完成"); b.apply(BaseOp::Table(tid, Op::SetCells(vec![(r, f, Value::Bool(roll(2) == 1))])), &mut Dirty::default()); }
                    2 => { b.apply(BaseOp::Table(tid, Op::RemoveRecords(vec![r])), &mut Dirty::default()); }
                    _ => { let id = b.new_rec_ids(tid, 1)[0]; let f = field(&b, "标题"); b.apply(BaseOp::Table(tid, Op::InsertRecords(vec![(0, Record { id, ..Default::default() })])), &mut Dirty::default()); b.apply(BaseOp::Table(tid, Op::SetCells(vec![(id, f, Value::Text(format!("本{}", roll(1000))))])), &mut Dirty::default()); }
                }
            }
            for _ in 0..roll(4) {
                let ft = fb.table_named("任务");
                if ft.records.is_empty() { break }
                let r = ft.records[roll(ft.records.len() as u64) as usize].record_id.clone();
                match roll(4) {
                    0 => fb.update_records("app", &ft.t.table_id, &[(r, json!({ "数": roll(9) }).as_object().unwrap().clone())]).unwrap(),
                    1 => fb.update_records("app", &ft.t.table_id, &[(r, json!({ "状态": (["进行中", "完成", "新"][roll(3) as usize]) }).as_object().unwrap().clone())]).unwrap(),
                    2 => fb.delete_records("app", &ft.t.table_id, &[r]).unwrap(),
                    _ => { fb.add("任务", json!({ "标题": format!("飞{}", roll(1000)) })); }
                }
            }
            let out = sync(&fb, &mut b, &mut st);
            // conflicts settle Feishu's way, as a person picking would
            let theirs: Vec<(CellConflict, Json)> = out.conflicts.iter().map(|c| {
                let rid = st.tables[0].records.iter().find(|(_, r)| r.local == c.record).unwrap().0.clone();
                let ft = fb.table_named("任务");
                let fl = st.tables[0].fields.iter().find(|f| f.local == c.field).unwrap();
                let bf = ft.fields.iter().find(|f| f.field_id == fl.remote).unwrap();
                let v = ft.records.iter().find(|r| r.record_id == rid).and_then(|r| r.fields.get(&bf.field_name).cloned()).unwrap_or(Json::Null);
                (c.clone(), cell_in(bf, b.tables[0].field(c.field).unwrap().ty, &v, &mut Quiet { offset: OPT.offset_ms }))
            }).collect();
            for (c, v) in theirs { resolve(&mut st, &b, &c, &v, Keep::Theirs) }
            let out = sync(&fb, &mut b, &mut st);
            assert!(out.conflicts.is_empty(), "seed {seed}: {:?}", out.conflicts);
            agree(&fb, &b, &st);
        }
    }
}

// ------------------------------------------------------------ online

/// Once round the real thing: a 「（可删）」 base in the test wiki space, a Quiet file pushed into
/// it, edited on both sides, pulled back; deleted after. Run with
/// `FEISHU_TEST_TOKEN="$(~/.local/bin/feishu-test-token)" cargo test -p fdl_core --lib online_bitable -- --ignored --nocapture`.
#[test]
#[ignore]
fn online_bitable_round() {
    let token = std::env::var("FEISHU_TEST_TOKEN").expect("FEISHU_TEST_TOKEN");
    let api = Arc::new(Api::simple(super::super::Brand::Feishu, Arc::new(crate::remote::UreqHttp::new(None)), Arc::new(super::super::api::Fixed(token.trim().into()))));
    let (node, app) = create_in_wiki(&api, "7715878539450387700", "", "Quiet 数据表同步测试（可删）").unwrap();
    let fb = Bitable::new(api.clone());
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut b = sample();
        let mut st = BaseState::new(&app);
        let o = Options { now: crate::table::field::now(), ..OPT };
        let out = sync_base(&fb, None, &mut b, &mut st, &o).unwrap();
        println!("pushed {} pulled {} losses {:?}", out.pushed, out.pulled, out.losses);
        let tid = st.tables.iter().find(|l| b.table(l.local).is_some_and(|t| t.name == "任务")).unwrap().remote.clone();
        let recs = fb.records(&app, &tid, None).unwrap();
        assert_eq!(recs.len(), 3);
        // the blank table Feishu made with the app became ours, not a second one
        assert_eq!(b.tables.len(), 1);
        assert_eq!(fb.tables(&app).unwrap().len(), 1);
        // an edit there, one here
        let yi = recs.iter().find(|r| text_of(&r.fields["标题"]) == "乙").unwrap().record_id.clone();
        fb.update_records(&app, &tid, &[(yi, json!({ "数": 8, "状态": "搁置" }).as_object().unwrap().clone())]).unwrap();
        let (r, f, t) = (rec(&b, "甲"), field(&b, "数"), b.table_named("任务").unwrap().id);
        b.apply(BaseOp::Table(t, Op::SetCells(vec![(r, f, Value::Number(41.))])), &mut Dirty::default());
        let out = sync_base(&fb, None, &mut b, &mut st, &o).unwrap();
        assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
        let tb = b.table_named("任务").unwrap();
        let yi = tb.records.iter().find(|r| tb.title(r) == "乙").unwrap();
        assert_eq!(yi.get(tb.field_named("数").unwrap().id), &Value::Number(8.));
        let recs = fb.records(&app, &tid, None).unwrap();
        assert_eq!(recs.iter().find(|r| text_of(&r.fields["标题"]) == "甲").unwrap().fields["数"], json!(41));
        // quiet afterwards
        let out = sync_base(&fb, None, &mut b, &mut st, &o).unwrap();
        println!("third round: pushed {} pulled {} skipped {}", out.pushed, out.pulled, out.skipped);
        assert_eq!(out.pushed, 0);
    }));
    let gone = api.call(&super::super::api::Call::new("DELETE", format!("/drive/v1/files/{app}"), super::super::api::Class::Write).q("type", "bitable").repeatable());
    println!("node {node} deleted: {:?}", gone.map(|_| ()));
    if let Err(e) = done { std::panic::resume_unwind(e) }
}

/// A base new on Feishu (a wiki node, an embedded block) comes with a blank table: the first
/// push takes it over instead of leaving it beside ours.
#[test]
fn the_blank_table_feishu_made_is_taken_over() {
    let fb = FakeBase::default();
    let blank = fb.create_table("app", "数据表", &[BField { field_name: "Multiline".into(), ty: ty::TEXT, ..Default::default() }, BField { field_name: "Single option".into(), ty: ty::SINGLE, ..Default::default() }]).unwrap();
    fb.create_records("app", &blank, &[Map::new(), Map::new(), Map::new()]).unwrap();
    let mut b = sample();
    let mut st = BaseState::new("app");
    sync(&fb, &mut b, &mut st);
    let ts = fb.tables("app").unwrap();
    assert_eq!(ts.len(), 1);
    assert_eq!((ts[0].table_id.as_str(), ts[0].name.as_str()), (blank.as_str(), "任务"));
    let t = fb.table_named("任务");
    assert_eq!(t.fields.iter().map(|f| f.field_name.as_str()).collect::<Vec<_>>(), ["标题", "数", "状态", "完成", "日期"]);
    assert_eq!(t.views.len(), 1);
    assert_eq!(t.views[0].view_name, "表格视图");
    assert_eq!(b.tables.len(), 1);
    agree(&fb, &b, &st);
    let w = fb.writes();
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.writes(), w);
}

#[test]
fn a_table_of_the_same_name_already_on_feishu_shares_its_first_view() {
    // a round made it (or took it over) and broke off before keeping that: met again by its name
    let fb = FakeBase::default();
    fb.create_table("app", "任务", &[BField { field_name: "标题".into(), ty: ty::TEXT, ..Default::default() }]).unwrap();
    let mut b = sample();
    let views = b.tables[0].views.len();
    let mut st = BaseState::new("app");
    sync(&fb, &mut b, &mut st);
    assert_eq!(b.tables[0].views.len(), views, "no view of Feishu's comes down as another");
    assert_eq!(fb.table_named("任务").views.len(), views, "nor one of these goes up as another");
    let w = fb.writes();
    sync(&fb, &mut b, &mut st);
    assert_eq!(fb.writes(), w);
}
