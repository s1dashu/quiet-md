//! Feishu's 多维表格 (bitable) and how its fields and cells read as Quiet's 数据表
//! (docs/design/feishu-sync.md §5.3, §9 L7).
//!
//! - [`FeishuBase`]: an app's tables, fields, records and views; [`Bitable`] over the open API
//!   (`/bitable/v1/apps/…`, measured 2026-12-06: tests/fixtures/feishu/bitable_*.json), the
//!   in-memory one in `table_sync_tests`. Reads count as [`Class::Read`], writes as
//!   [`Class::Write`] against the app (Feishu takes one write to a table at a time); batch writes
//!   carry a `client_token` and so may be retried.
//! - The map between Feishu's field types and Quiet's ([`field_in`], [`field_out`]) and between
//!   their cells ([`cell_in`], [`cell_out`]): what has no counterpart is said in a [`Loss`]; what
//!   Feishu computes (公式, 查找引用, 创建人…) comes down and never goes up.
//! - Events: `drive.file.bitable_record_changed_v1` / `bitable_field_changed_v1` ([`parse_change`]),
//!   once the app is subscribed (`events::subscribe(api, app, "bitable")`).
//!
//! Records as `records/search` gives them are keyed by field *name* and spelled their own way
//! (text as runs, links as `link_record_ids`); `records` (list) spells numbers as strings and links
//! as `record_ids`: [`cell_in`] reads either.

use super::api::{Api, Call, Class, multipart, s};
pub use super::api::s as s_of;
use super::{Error, Result};
use crate::table::{DateFmt, DateRef, Field, FieldOpts, FieldType, FilterOp, NumberStyle, Rollup, SelectOption, ViewKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};
use std::sync::Arc;

/// Feishu's field type numbers (`type`); `ui_type` tells the number kinds and barcodes apart.
pub mod ty {
    pub const TEXT: u32 = 1;
    pub const NUMBER: u32 = 2;
    pub const SINGLE: u32 = 3;
    pub const MULTI: u32 = 4;
    pub const DATE: u32 = 5;
    pub const CHECKBOX: u32 = 7;
    pub const USER: u32 = 11;
    pub const PHONE: u32 = 13;
    pub const URL: u32 = 15;
    pub const ATTACHMENT: u32 = 17;
    pub const LINK: u32 = 18;
    pub const LOOKUP: u32 = 19;
    pub const FORMULA: u32 = 20;
    pub const DUPLEX: u32 = 21;
    pub const LOCATION: u32 = 22;
    pub const GROUP: u32 = 23;
    pub const CREATED_TIME: u32 = 1001;
    pub const MODIFIED_TIME: u32 = 1002;
    pub const CREATED_USER: u32 = 1003;
    pub const MODIFIED_USER: u32 = 1004;
    pub const AUTO_NUMBER: u32 = 1005;
}

/// One table of an app, as `tables` lists it: `revision` moves with every change to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BTable {
    pub table_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub revision: i64,
}

/// A field as Feishu has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BField {
    #[serde(default)]
    pub field_id: String,
    pub field_name: String,
    #[serde(rename = "type")]
    pub ty: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ui_type: String,
    #[serde(default, skip_serializing_if = "Json::is_null")]
    pub property: Json,
    #[serde(default, skip_serializing)]
    pub is_primary: bool,
}

/// A record: cells by field name, and what Feishu stamps on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BRecord {
    #[serde(default)]
    pub record_id: String,
    #[serde(default)]
    pub fields: Map<String, Json>,
    /// Unix milliseconds (asked for with `automatic_fields`).
    #[serde(default)]
    pub created_time: Option<i64>,
    #[serde(default)]
    pub last_modified_time: Option<i64>,
    #[serde(default)]
    pub created_by: Option<Json>,
    #[serde(default)]
    pub last_modified_by: Option<Json>,
}

/// A view: `property` is what the API reads and writes of it (筛选 and hidden fields).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BView {
    pub view_id: String,
    #[serde(default)]
    pub view_name: String,
    #[serde(default)]
    pub view_type: String,
    #[serde(default)]
    pub property: Json,
}

/// An app (a base) and its tables, as Feishu keeps them.
pub trait FeishuBase {
    fn tables(&self, app: &str) -> Result<Vec<BTable>>;
    /// A new table named `name` with `fields` (the first is its primary field); its id.
    fn create_table(&self, app: &str, name: &str, fields: &[BField]) -> Result<String>;
    fn rename_table(&self, app: &str, table: &str, name: &str) -> Result<()>;
    fn delete_table(&self, app: &str, table: &str) -> Result<()>;
    fn fields(&self, app: &str, table: &str) -> Result<Vec<BField>>;
    fn create_field(&self, app: &str, table: &str, f: &BField) -> Result<BField>;
    /// Name, type and property set (a type change converts the cells Feishu's way).
    fn update_field(&self, app: &str, table: &str, id: &str, f: &BField) -> Result<BField>;
    fn delete_field(&self, app: &str, table: &str, id: &str) -> Result<()>;
    /// Every record (all pages), its stamps too; `filter` as `records/search` takes one.
    fn records(&self, app: &str, table: &str, filter: Option<&Json>) -> Result<Vec<BRecord>>;
    /// Records by id (an event names a few); missing ones are left out.
    fn records_by_id(&self, app: &str, table: &str, ids: &[String]) -> Result<Vec<BRecord>>;
    /// New records from cells by field name; their ids, in order.
    fn create_records(&self, app: &str, table: &str, cells: &[Map<String, Json>]) -> Result<Vec<String>>;
    fn update_records(&self, app: &str, table: &str, cells: &[(String, Map<String, Json>)]) -> Result<()>;
    fn delete_records(&self, app: &str, table: &str, ids: &[String]) -> Result<()>;
    /// The views, each with its `property`.
    fn views(&self, app: &str, table: &str) -> Result<Vec<BView>>;
    fn create_view(&self, app: &str, table: &str, name: &str, kind: &str) -> Result<String>;
    /// `name` (when given) and `property` set.
    fn update_view(&self, app: &str, table: &str, id: &str, name: Option<&str>, property: &Json) -> Result<()>;
    fn delete_view(&self, app: &str, table: &str, id: &str) -> Result<()>;
    /// An attachment's bytes.
    fn download(&self, token: &str) -> Result<Vec<u8>>;
    /// Bytes uploaded for an attachment cell of `app`; the file token.
    fn upload(&self, app: &str, name: &str, bytes: &[u8]) -> Result<String>;
}

/// The most records one batch call takes (Feishu's limit is 1000; half keeps a request small).
pub const BATCH: usize = 500;
/// The largest attachment uploaded in one go (larger ones are a loss).
pub const UPLOAD_MAX: usize = 20 * 1024 * 1024;

/// [`FeishuBase`] over the open API.
pub struct Bitable { pub api: Arc<Api> }

impl Bitable {
    pub fn new(api: Arc<Api>) -> Bitable { Bitable { api } }

    fn base(app: &str) -> String { format!("/bitable/v1/apps/{app}") }

    /// `data.items` of every page of a GET.
    fn all(&self, path: String, page: usize) -> Result<Vec<Json>> {
        let mut out = vec![];
        let mut token = String::new();
        loop {
            let mut c = Call::get(path.clone(), Class::Read).q("page_size", page);
            if !token.is_empty() { c = c.q("page_token", &token) }
            let mut d = self.api.call(&c)?;
            if let Some(items) = d["items"].as_array_mut() { out.append(items) }
            token = s(&d, "page_token");
            if d["has_more"] != true || token.is_empty() { return Ok(out) }
        }
    }

    fn write(&self, method: &'static str, path: String, app: &str, body: Json) -> Call {
        Call::new(method, path, Class::Write).doc(app).client_token().json(body)
    }
}

fn read<T: serde::de::DeserializeOwned>(v: Json, what: &str) -> Result<T> {
    serde_json::from_value(v).map_err(|e| Error::Other(format!("Feishu's {what} wasn't as expected: {e}")))
}

impl FeishuBase for Bitable {
    fn tables(&self, app: &str) -> Result<Vec<BTable>> { read(Json::Array(self.all(format!("{}/tables", Self::base(app)), 100)?), "tables") }

    fn create_table(&self, app: &str, name: &str, fields: &[BField]) -> Result<String> {
        let d = self.api.call(&self.write("POST", format!("{}/tables", Self::base(app)), app, json!({ "table": { "name": name, "fields": fields } })))?;
        Some(s(&d, "table_id")).filter(|t| !t.is_empty()).ok_or_else(|| Error::Other("Feishu made no table".into()))
    }

    fn rename_table(&self, app: &str, table: &str, name: &str) -> Result<()> {
        self.api.call(&Call::new("PATCH", format!("{}/tables/{table}", Self::base(app)), Class::Write).doc(app).repeatable().json(json!({ "name": name }))).map(|_| ())
    }

    fn delete_table(&self, app: &str, table: &str) -> Result<()> {
        self.api.call(&Call::new("DELETE", format!("{}/tables/{table}", Self::base(app)), Class::Write).doc(app).repeatable()).map(|_| ())
    }

    fn fields(&self, app: &str, table: &str) -> Result<Vec<BField>> { read(Json::Array(self.all(format!("{}/tables/{table}/fields", Self::base(app)), 100)?), "fields") }

    fn create_field(&self, app: &str, table: &str, f: &BField) -> Result<BField> {
        let mut d = self.api.call(&self.write("POST", format!("{}/tables/{table}/fields", Self::base(app)), app, field_body(f)))?;
        read(d["field"].take(), "field")
    }

    fn update_field(&self, app: &str, table: &str, id: &str, f: &BField) -> Result<BField> {
        let mut d = self.api.call(&Call::new("PUT", format!("{}/tables/{table}/fields/{id}", Self::base(app)), Class::Write).doc(app).repeatable().json(field_body(f)))?;
        read(d["field"].take(), "field")
    }

    fn delete_field(&self, app: &str, table: &str, id: &str) -> Result<()> {
        self.api.call(&Call::new("DELETE", format!("{}/tables/{table}/fields/{id}", Self::base(app)), Class::Write).doc(app).repeatable()).map(|_| ())
    }

    fn records(&self, app: &str, table: &str, filter: Option<&Json>) -> Result<Vec<BRecord>> {
        let mut out = vec![];
        let mut token = String::new();
        let mut body = json!({ "automatic_fields": true });
        if let Some(f) = filter { body["filter"] = f.clone() }
        loop {
            let mut c = Call::post(format!("{}/tables/{table}/records/search", Self::base(app)), Class::Read).q("page_size", BATCH).q("user_id_type", "open_id").repeatable().json(body.clone());
            if !token.is_empty() { c = c.q("page_token", &token) }
            let mut d = self.api.call(&c)?;
            out.extend(read::<Vec<BRecord>>(d["items"].take(), "records")?);
            token = s(&d, "page_token");
            if d["has_more"] != true || token.is_empty() { return Ok(out) }
        }
    }

    fn records_by_id(&self, app: &str, table: &str, ids: &[String]) -> Result<Vec<BRecord>> {
        let mut out = vec![];
        for chunk in ids.chunks(100) {
            let mut d = self.api.call(&Call::post(format!("{}/tables/{table}/records/batch_get", Self::base(app)), Class::Read).repeatable()
                .json(json!({ "record_ids": chunk, "user_id_type": "open_id", "automatic_fields": true })))?;
            out.extend(read::<Vec<BRecord>>(d["records"].take(), "records")?);
        }
        Ok(out)
    }

    fn create_records(&self, app: &str, table: &str, cells: &[Map<String, Json>]) -> Result<Vec<String>> {
        let mut ids = vec![];
        for chunk in cells.chunks(BATCH) {
            let recs: Vec<Json> = chunk.iter().map(|c| json!({ "fields": c })).collect();
            let d = self.api.call(&self.write("POST", format!("{}/tables/{table}/records/batch_create", Self::base(app)), app, json!({ "records": recs })).q("user_id_type", "open_id"))?;
            let got: Vec<String> = d["records"].as_array().into_iter().flatten().map(|r| s(r, "record_id")).collect();
            if got.len() != chunk.len() { return Err(Error::Other(format!("Feishu made {} of {} records", got.len(), chunk.len()))) }
            ids.extend(got);
        }
        Ok(ids)
    }

    fn update_records(&self, app: &str, table: &str, cells: &[(String, Map<String, Json>)]) -> Result<()> {
        for chunk in cells.chunks(BATCH) {
            let recs: Vec<Json> = chunk.iter().map(|(id, c)| json!({ "record_id": id, "fields": c })).collect();
            self.api.call(&self.write("POST", format!("{}/tables/{table}/records/batch_update", Self::base(app)), app, json!({ "records": recs })).q("user_id_type", "open_id"))?;
        }
        Ok(())
    }

    fn delete_records(&self, app: &str, table: &str, ids: &[String]) -> Result<()> {
        for chunk in ids.chunks(BATCH) {
            self.api.call(&Call::post(format!("{}/tables/{table}/records/batch_delete", Self::base(app)), Class::Write).doc(app).repeatable().json(json!({ "records": chunk })))?;
        }
        Ok(())
    }

    fn views(&self, app: &str, table: &str) -> Result<Vec<BView>> {
        let list: Vec<BView> = read(Json::Array(self.all(format!("{}/tables/{table}/views", Self::base(app)), 100)?), "views")?;
        // the list leaves out each view's property
        list.into_iter().map(|v| {
            let mut d = self.api.call(&Call::get(format!("{}/tables/{table}/views/{}", Self::base(app), v.view_id), Class::Read))?;
            read(d["view"].take(), "view")
        }).collect()
    }

    fn create_view(&self, app: &str, table: &str, name: &str, kind: &str) -> Result<String> {
        let d = self.api.call(&Call::post(format!("{}/tables/{table}/views", Self::base(app)), Class::Write).doc(app).json(json!({ "view_name": name, "view_type": kind })))?;
        Some(s(&d["view"], "view_id")).filter(|t| !t.is_empty()).ok_or_else(|| Error::Other("Feishu made no view".into()))
    }

    fn update_view(&self, app: &str, table: &str, id: &str, name: Option<&str>, property: &Json) -> Result<()> {
        let mut body = json!({ "property": property });
        if let Some(n) = name { body["view_name"] = n.into() }
        self.api.call(&Call::new("PATCH", format!("{}/tables/{table}/views/{id}", Self::base(app)), Class::Write).doc(app).repeatable().json(body)).map(|_| ())
    }

    fn delete_view(&self, app: &str, table: &str, id: &str) -> Result<()> {
        self.api.call(&Call::new("DELETE", format!("{}/tables/{table}/views/{id}", Self::base(app)), Class::Write).doc(app).repeatable()).map(|_| ())
    }

    fn download(&self, token: &str) -> Result<Vec<u8>> { self.api.bytes(&Call::get(format!("/drive/v1/medias/{token}/download"), Class::Read)) }

    fn upload(&self, app: &str, name: &str, bytes: &[u8]) -> Result<String> {
        if bytes.len() > UPLOAD_MAX { return Err(Error::Other(format!("{name}: larger than Feishu takes in one go"))) }
        let kind = if image_name(name) { "bitable_image" } else { "bitable_file" };
        let size = bytes.len().to_string();
        let (ct, body) = multipart(&[("file_name", name), ("parent_type", kind), ("parent_node", app), ("size", &size)], (name, bytes));
        let d = self.api.call(&Call::post("/drive/v1/medias/upload_all", Class::Write).doc(app).raw(ct, body))?;
        Some(s(&d, "file_token")).filter(|t| !t.is_empty()).ok_or_else(|| Error::Other("Feishu kept no file".into()))
    }
}

/// What a create or update sends of a field: its name, type, `ui_type` and property.
fn field_body(f: &BField) -> Json {
    let mut b = json!({ "field_name": f.field_name, "type": f.ty });
    if !f.ui_type.is_empty() { b["ui_type"] = f.ui_type.clone().into() }
    if !f.property.is_null() { b["property"] = f.property.clone() }
    b
}

fn image_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".heic", ".svg"].iter().any(|e| l.ends_with(e))
}

// ------------------------------------------------------------ apps

/// A new 多维表格 node in a wiki space (under `parent`, "" = the top): (node token, app token).
pub fn create_in_wiki(api: &Api, space: &str, parent: &str, title: &str) -> Result<(String, String)> {
    let mut body = json!({ "obj_type": "bitable", "node_type": "origin", "title": title });
    if !parent.is_empty() { body["parent_node_token"] = parent.into() }
    let d = api.call(&Call::post(format!("/wiki/v2/spaces/{space}/nodes"), Class::Wiki).json(body))?;
    let n = &d["node"];
    Ok((s(n, "node_token"), s(n, "obj_token")))
}

/// A new app in a drive folder ("" = My Space); its app token.
pub fn create_app(api: &Api, folder: &str, name: &str) -> Result<String> {
    let mut body = json!({ "name": name });
    if !folder.is_empty() { body["folder_token"] = folder.into() }
    let d = api.call(&Call::post("/bitable/v1/apps", Class::Write).client_token().json(body))?;
    Some(s(&d["app"], "app_token")).filter(|t| !t.is_empty()).ok_or_else(|| Error::Other("Feishu made no base".into()))
}

/// A new bitable block in a docx, under `parent` at `index` (-1: last): (block id, app, table).
/// Feishu makes a fresh app for it with one table of three blank fields and three empty records.
pub fn embed(api: &Api, doc: &str, parent: &str, index: i64) -> Result<(String, String, String)> {
    let d = api.call(&Call::post(format!("/docx/v1/documents/{doc}/blocks/{parent}/children"), Class::Write).doc(doc).q("document_revision_id", -1).client_token()
        .json(json!({ "children": [{ "block_type": 18, "bitable": { "view_type": 1 } }], "index": index })))?;
    let b = &d["children"][0];
    let (app, table) = split_token(&s(&b["bitable"], "token")).ok_or_else(|| Error::Other("Feishu made no base in the document".into()))?;
    Ok((s(b, "block_id"), app, table))
}

/// A bitable block's `token`, `<app>_<table>` (docx v1), as (app, table).
pub fn split_token(t: &str) -> Option<(String, String)> {
    let (a, b) = t.rsplit_once('_')?;
    (!a.is_empty() && b.starts_with("tbl")).then(|| (a.to_string(), b.to_string()))
}

/// The base a document's `<bitable …>` block shows: `token` and `table-id` as `docs_ai` writes
/// them, or the `token="<app>_<table>"` of docx v1. (app, table).
pub fn embedded(xml: &str) -> Option<(String, String)> {
    let head = &xml[..xml.find('>').unwrap_or(xml.len())];
    let attr = |n: &str| -> Option<String> {
        let at = head.find(&format!(" {n}=\""))? + n.len() + 3;
        Some(head[at..at + head[at..].find('"')?].replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    };
    if !xml.trim_start().starts_with("<bitable") { return None }
    let token = attr("token")?;
    match attr("table-id") { Some(t) if !t.is_empty() => Some((token, t)), _ => split_token(&token) }
}

/// The block that shows `table` of `app` in a Feishu document (`docs_ai`'s form).
pub fn embedded_xml(app: &str, table: &str) -> String {
    format!("<bitable token=\"{}\" table-id=\"{}\"></bitable>", crate::docxml::esc_attr(app), crate::docxml::esc_attr(table))
}

// ------------------------------------------------------------ events

/// What a record or field event says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub id: String,
    pub app: String,
    pub table: String,
    pub revision: i64,
    /// Records (or fields) named, each with Feishu's action (`record_added`, `record_edited`,
    /// `record_deleted`; `field_added`…).
    pub records: Vec<(String, String)>,
    pub fields: Vec<(String, String)>,
    pub by: Vec<String>,
}

pub const EVENTS: &[&str] = &["drive.file.bitable_record_changed_v1", "drive.file.bitable_field_changed_v1"];

/// A bitable event's JSON (v2) as a [`Change`]; None for any other event.
pub fn parse_change(payload: &[u8]) -> Option<Change> {
    let v: Json = serde_json::from_slice(payload).ok()?;
    let (h, e) = (&v["header"], &v["event"]);
    let t = s(h, "event_type");
    if !EVENTS.contains(&t.as_str()) { return None }
    let mut c = Change { id: s(h, "event_id"), app: s(e, "file_token"), table: s(e, "table_id"), revision: e["revision"].as_i64().unwrap_or(0), ..Default::default() };
    for a in e["action_list"].as_array().into_iter().flatten() {
        let act = s(a, "action");
        if a.get("record_id").is_some() { c.records.push((s(a, "record_id"), act)) } else { c.fields.push((s(a, "field_id"), act)) }
    }
    c.by = [&e["operator_id"]].into_iter().chain(e["operator_id_list"].as_array().into_iter().flatten()).filter_map(|o| o["open_id"].as_str().map(str::to_string)).collect();
    Some(c)
}

// ------------------------------------------------------------ fields

/// Something that doesn't cross as it is: shown in the loss list.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Loss { pub what: String, pub why: String }

impl Loss { pub fn new(what: impl Into<String>, why: impl Into<String>) -> Loss { Loss { what: what.into(), why: why.into() } } }

/// How a Feishu field comes down.
#[derive(Clone, Debug, PartialEq)]
pub struct Down {
    pub ty: FieldType,
    pub opts: FieldOpts,
    /// Feishu computes it (or Quiet can't write it back): cells come down, never go up.
    pub pull_only: bool,
    /// Quiet computes it itself from the other cells: its cells don't cross at all.
    pub computed_here: bool,
    pub loss: Option<Loss>,
}

/// What [`field_in`] needs to know of the rest of the base.
pub trait Names {
    /// The local table a Feishu table id is synced with.
    fn table(&self, feishu: &str) -> Option<u64>;
    /// The local field of a Feishu field id (of `table`, a Feishu table id; "" = this one).
    fn field(&self, table: &str, feishu: &str) -> Option<(u64, String)>;
    /// The Feishu table of a local one.
    fn table_out(&self, local: u64) -> Option<String>;
    /// The Feishu field of a local one (in local table `table`).
    fn field_out(&self, table: u64, local: u64) -> Option<String>;
}

fn prec(fmt: &str) -> Option<u8> { fmt.split_once('.').map(|(_, d)| d.chars().filter(|c| *c == '0').count() as u8).or(Some(0)).filter(|_| !fmt.is_empty()) }

fn number_opts(p: &Json, o: &mut FieldOpts) {
    let f = s(p, "formatter");
    o.precision = prec(&f);
    o.style = if f.contains('%') { NumberStyle::Percent } else if f.contains(',') { NumberStyle::Thousands } else { NumberStyle::Plain };
}

fn number_fmt(o: &FieldOpts) -> Option<String> {
    let digits = |p: u8| if p == 0 { String::new() } else { format!(".{}", "0".repeat(p as usize)) };
    match (o.style, o.precision) {
        (NumberStyle::Plain, None) => None,
        (NumberStyle::Plain, Some(p)) => Some(format!("0{}", digits(p))),
        (NumberStyle::Thousands, p) => Some(format!("1,000{}", digits(p.unwrap_or(0)))),
        // a number field takes only these two (0%, 0.0% … are refused: 1254001, tried 2026-12-08)
        (NumberStyle::Percent, None | Some(0)) => Some("%".into()),
        (NumberStyle::Percent, Some(_)) => Some("0.00%".into()),
    }
}

const CURRENCIES: &[(&str, &str)] = &[("CNY", "¥"), ("USD", "$"), ("EUR", "€"), ("GBP", "£"), ("JPY", "JP¥"), ("HKD", "HK$"), ("KRW", "₩"), ("TWD", "NT$"), ("INR", "₹"), ("RUB", "₽"), ("AUD", "A$"), ("CAD", "C$"), ("SGD", "S$")];

const DATES: &[(&str, DateFmt)] = &[("yyyy/MM/dd", DateFmt::Slash), ("yyyy-MM-dd", DateFmt::Dash), ("MM-dd", DateFmt::MonthDay), ("MM/dd/yyyy", DateFmt::Us), ("dd/MM/yyyy", DateFmt::Eu), ("yyyy年MM月dd日", DateFmt::Cn), ("MM月dd日", DateFmt::CnMonthDay)];

fn date_opts(p: &Json, o: &mut FieldOpts) {
    let f = s(p, "date_formatter");
    let (day, time) = match f.split_once(' ') { Some((d, t)) => (d.to_string(), t.contains("HH")), None => (f.clone(), false) };
    o.date = DATES.iter().find(|(k, _)| *k == day).map_or(DateFmt::Slash, |(_, d)| *d);
    o.time = time;
}

fn date_fmt(o: &FieldOpts) -> String {
    let d = DATES.iter().find(|(_, d)| *d == o.date).map_or("yyyy/MM/dd", |(k, _)| k);
    if o.time { format!("{d} HH:mm") } else { d.to_string() }
}

fn options_in(p: &Json) -> Vec<SelectOption> {
    // ids are made by the caller (`table_sync` keeps them stable); here the order and the names
    p["options"].as_array().into_iter().flatten().map(|o| SelectOption { id: 0, name: s(o, "name"), color: o["color"].as_u64().unwrap_or(0).min(54) as u8 }).collect()
}

/// A Feishu formula's references (`bitable::$table[T].$field[F]`) as Quiet's (`{名}`); None: one
/// it can't name (another table's, or a field not synced).
pub fn formula_in(src: &str, table: &str, names: &dyn Names) -> Option<String> {
    let mut out = String::new();
    let mut rest = src;
    while let Some(at) = rest.find("bitable::$table[") {
        out.push_str(&rest[..at]);
        let r = &rest[at + 16..];
        let close = r.find(']')?;
        let t = &r[..close];
        let r = r[close + 1..].strip_prefix(".$field[")?;
        let close = r.find(']')?;
        if t != table { return None }
        let (_, name) = names.field("", &r[..close])?;
        out.push_str(&if name.contains('}') { format!("[{name}]") } else { format!("{{{name}}}") });
        rest = &r[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// A Quiet formula with its field references as Feishu's; None: it names a field not on Feishu.
pub fn formula_out(src: &str, table: &crate::table::Table, feishu_table: &str, names: &dyn Names) -> Option<String> {
    // every reference made `{\u{1}<id>\u{1}}` by the formula's own renamer, then spelled Feishu's way
    let mut s = src.to_string();
    for f in &table.fields { s = crate::table::formula::rename_field(&s, &f.name, &format!("\u{1}{}\u{1}", f.id)) }
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(at) = rest.find("\u{1}") {
        let open = if rest[..at].ends_with('{') || rest[..at].ends_with('[') { at - 1 } else { at };
        out.push_str(&rest[..open]);
        let r = &rest[at + 1..];
        let close = r.find('\u{1}')?;
        let id: u64 = r[..close].parse().ok()?;
        let fld = names.field_out(table.id, id)?;
        out.push_str(&format!("bitable::$table[{feishu_table}].$field[{fld}]"));
        let r = &r[close + 1..];
        rest = r.strip_prefix(['}', ']']).unwrap_or(r);
    }
    out.push_str(rest);
    Some(out)
}

/// How Feishu's field `f` (of Feishu table `table`) comes down.
pub fn field_in(f: &BField, table: &str, names: &dyn Names) -> Down {
    let mut o = FieldOpts::default();
    let p = &f.property;
    let down = |ty, o, pull_only, loss: Option<Loss>| Down { ty, opts: o, pull_only, computed_here: false, loss };
    let lossy = |why: &str| Some(Loss::new(&f.field_name, why));
    match (f.ty, f.ui_type.as_str()) {
        (ty::TEXT, "Barcode") => down(FieldType::Barcode, o, false, None),
        (ty::TEXT, "Email") => down(FieldType::Email, o, false, None),
        (ty::TEXT, _) => down(FieldType::Text, o, false, None),
        (ty::NUMBER, "Currency") => {
            number_opts(p, &mut o);
            o.style = NumberStyle::Plain;
            let code = s(p, "currency_code");
            o.currency = CURRENCIES.iter().find(|(c, _)| *c == code).map_or(code.clone(), |(_, sym)| sym.to_string());
            down(FieldType::Currency, o, false, None)
        }
        (ty::NUMBER, "Progress") => {
            number_opts(p, &mut o);
            o.style = NumberStyle::Plain;
            let custom = p["range_customize"] == true;
            down(FieldType::Progress, o, false, custom.then(|| Loss::new(&f.field_name, "自定义进度范围按 0–100% 显示")))
        }
        (ty::NUMBER, "Rating") => {
            o.max = p["max"].as_u64().unwrap_or(5).clamp(1, 10) as u8;
            let sym = s(&p["rating"], "symbol");
            down(FieldType::Rating, o, false, (!sym.is_empty() && sym != "star").then(|| Loss::new(&f.field_name, "评分图标显示为星星")))
        }
        (ty::NUMBER, _) => { number_opts(p, &mut o); down(FieldType::Number, o, false, None) }
        (ty::SINGLE, _) => { o.options = options_in(p); down(FieldType::SingleSelect, o, false, None) }
        (ty::MULTI, _) => { o.options = options_in(p); down(FieldType::MultiSelect, o, false, None) }
        (ty::DATE, _) => { date_opts(p, &mut o); down(FieldType::Date, o, false, (p["auto_fill"] == true).then(|| Loss::new(&f.field_name, "「新记录自动填写创建时间」不同步"))) }
        (ty::CHECKBOX, _) => down(FieldType::Checkbox, o, false, None),
        (ty::USER, _) => down(FieldType::Person, o, false, None),
        (ty::PHONE, _) => down(FieldType::Phone, o, false, None),
        (ty::URL, _) => down(FieldType::Url, o, false, None),
        (ty::ATTACHMENT, _) => down(FieldType::Attachment, o, false, None),
        (ty::LINK | ty::DUPLEX, _) => {
            let other = s(p, "table_id");
            match names.table(&other) {
                Some(t) => {
                    o.link_table = Some(t);
                    o.single = p["multiple"] == false;
                    if f.ty == ty::DUPLEX { o.back = names.field(&other, &s(p, "back_field_id")).map(|(id, _)| id) }
                    down(FieldType::Link, o, false, None)
                }
                None => down(FieldType::Text, o, true, lossy("关联的数据表不在同步范围内，按文字同步")),
            }
        }
        (ty::LOOKUP, _) => {
            let via = names.field("", &s(p, "target_field"));
            let target = names.field(&s(p, "table_id"), &s(p, "field_id"));
            match (via, target, p["filter_info"].is_null()) {
                (Some((v, _)), Some((t, _)), true) => { o.via = Some(v); o.target = Some(t); o.rollup = Rollup::Values; Down { ty: FieldType::Lookup, opts: o, pull_only: true, computed_here: true, loss: None } }
                _ => down(FieldType::Text, o, true, lossy("查找引用按值同步（只从飞书拉取）")),
            }
        }
        (ty::FORMULA, _) => match formula_in(&s(p, "formula_expression"), table, names) {
            Some(src) if !src.trim().is_empty() => { o.formula = src; number_opts(p, &mut o); Down { ty: FieldType::Formula, opts: o, pull_only: true, computed_here: true, loss: None } }
            _ => down(FieldType::Text, o, true, lossy("公式按值同步（只从飞书拉取）")),
        },
        (ty::LOCATION, _) => down(FieldType::Location, o, true, lossy("地理位置只从飞书拉取（按地址文字）")),
        (ty::GROUP, _) => down(FieldType::Text, o, true, lossy("群组按群名同步（只从飞书拉取）")),
        (ty::CREATED_TIME, _) => { date_opts(p, &mut o); Down { ty: FieldType::CreatedTime, opts: o, pull_only: true, computed_here: true, loss: None } }
        (ty::MODIFIED_TIME, _) => { date_opts(p, &mut o); Down { ty: FieldType::ModifiedTime, opts: o, pull_only: true, computed_here: true, loss: None } }
        (ty::CREATED_USER, _) => down(FieldType::Text, o, true, lossy("创建人按名字同步（只从飞书拉取）")),
        (ty::MODIFIED_USER, _) => down(FieldType::Text, o, true, lossy("修改人按名字同步（只从飞书拉取）")),
        (ty::AUTO_NUMBER, _) => Down { ty: FieldType::AutoNumber, opts: o, pull_only: true, computed_here: false, loss: (p["auto_serial"]["type"] == "custom").then(|| Loss::new(&f.field_name, "自定义编号规则按数字显示")) },
        (t, u) => down(FieldType::Text, o, true, lossy(&format!("飞书字段类型 {t}{}{u} 按文字同步（只从飞书拉取）", if u.is_empty() { "" } else { "/" }))),
    }
}

/// How Quiet's field `f` (of `table`) goes up; Err: it doesn't (why).
pub fn field_out(f: &Field, base: &crate::table::Base, table: &crate::table::Table, feishu_table: &str, names: &dyn Names) -> std::result::Result<BField, Loss> {
    let o = &f.opts;
    let mut b = BField { field_name: f.name.clone(), ..Default::default() };
    let loss = |why: &str| Loss::new(&f.name, why);
    let options = || json!({ "options": o.options.iter().map(|x| json!({ "name": x.name, "color": x.color.min(54) })).collect::<Vec<_>>() });
    let num = |extra: Json| { let mut p = extra; if let Some(fm) = number_fmt(o) { p["formatter"] = fm.into() } p };
    match f.ty {
        FieldType::Text | FieldType::Note => b.ty = ty::TEXT,
        // the API refuses ui_type Email: a text field that holds the addresses
        FieldType::Email => b.ty = ty::TEXT,
        FieldType::Barcode => { b.ty = ty::TEXT; b.ui_type = "Barcode".into() }
        FieldType::Number => { b.ty = ty::NUMBER; b.property = num(json!({})) }
        FieldType::Currency => {
            b.ty = ty::NUMBER; b.ui_type = "Currency".into();
            let code = CURRENCIES.iter().find(|(_, sym)| *sym == o.currency).map_or("CNY", |(c, _)| c);
            b.property = json!({ "currency_code": code, "formatter": number_fmt(&FieldOpts { style: NumberStyle::Plain, ..o.clone() }).unwrap_or_else(|| "0.00".into()) });
        }
        FieldType::Progress => { b.ty = ty::NUMBER; b.ui_type = "Progress".into(); b.property = json!({ "formatter": format!("0{}%", if o.precision.unwrap_or(0) > 0 { format!(".{}", "0".repeat(o.precision.unwrap_or(0) as usize)) } else { String::new() }), "min": 0, "max": 1, "range_customize": false }) }
        FieldType::Rating => { b.ty = ty::NUMBER; b.ui_type = "Rating".into(); b.property = json!({ "formatter": "0", "min": 1, "max": f.stars(), "rating": { "symbol": "star" } }) }
        FieldType::SingleSelect => { b.ty = ty::SINGLE; b.property = options() }
        FieldType::MultiSelect => { b.ty = ty::MULTI; b.property = options() }
        FieldType::Person => { b.ty = ty::USER; b.property = json!({ "multiple": true }) }
        FieldType::Date => { b.ty = ty::DATE; b.property = json!({ "date_formatter": date_fmt(o), "auto_fill": false }) }
        FieldType::Checkbox => b.ty = ty::CHECKBOX,
        FieldType::Url => b.ty = ty::URL,
        FieldType::Phone => b.ty = ty::PHONE,
        FieldType::Attachment => b.ty = ty::ATTACHMENT,
        FieldType::Location => return Err(loss("地理位置不推到飞书（飞书要经纬度）")),
        FieldType::Link => {
            let other = o.link_table.and_then(|t| names.table_out(t)).ok_or_else(|| loss("关联的数据表还没到飞书"))?;
            match o.back.and_then(|bk| names.field_out(o.link_table.unwrap_or(0), bk).map(|x| (bk, x))) {
                // the other side of a 双向关联 already there: Feishu made it with this one, nothing to add
                Some(_) => return Err(loss("双向关联的另一侧由飞书自动建立")),
                None if o.back.is_some() => {
                    let back = o.link_table.and_then(|t| base.table(t)).and_then(|t| o.back.and_then(|bk| t.field(bk))).map(|x| x.name.clone()).unwrap_or_default();
                    b.ty = ty::DUPLEX;
                    b.property = json!({ "table_id": other, "multiple": !o.single, "back_field_name": back });
                }
                None => { b.ty = ty::LINK; b.property = json!({ "table_id": other, "multiple": !o.single }) }
            }
        }
        FieldType::Formula => {
            let src = formula_out(&o.formula, table, feishu_table, names).ok_or_else(|| loss("公式引用的字段不在飞书上，不推送"))?;
            b.ty = ty::FORMULA;
            b.property = json!({ "formula_expression": src });
        }
        FieldType::Lookup => return Err(loss("查找引用不推到飞书（飞书接口不能建）")),
        FieldType::AutoNumber => b.ty = ty::AUTO_NUMBER,
        FieldType::CreatedTime => { b.ty = ty::CREATED_TIME; b.property = json!({ "date_formatter": date_fmt(o) }) }
        FieldType::ModifiedTime => { b.ty = ty::MODIFIED_TIME; b.property = json!({ "date_formatter": date_fmt(o) }) }
    }
    Ok(b)
}

/// What a field's shape is, to tell whether it changed: its type and the settings that cross.
pub fn shape(b: &BField) -> Json {
    let mut p = b.property.clone();
    if let Some(m) = p.as_object_mut() {
        // ids and names Feishu adds, and what Quiet doesn't keep
        m.remove("table_name");
        m.remove("back_field_id");
        m.remove("allowed_edit_modes");
        if let Some(opts) = m.get_mut("options").and_then(Json::as_array_mut) { for x in opts { if let Some(xm) = x.as_object_mut() { xm.remove("id"); } } }
        m.retain(|_, v| !v.is_null());
    }
    let ui = match b.ui_type.as_str() { "Barcode" | "Currency" | "Progress" | "Rating" => b.ui_type.clone(), _ => String::new() };
    json!({ "type": b.ty, "ui": ui, "p": if p.as_object().is_some_and(|m| m.is_empty()) { Json::Null } else { p } })
}

// ------------------------------------------------------------ cells

/// What turning cells around needs from the sync: ids on the other side, people, files, time.
pub trait Cells {
    /// Feishu's record id in the table a link points at → the local record (None: not synced yet).
    fn record_in(&self, feishu_table: &str, rec: &str) -> Option<u64>;
    fn record_out(&self, local_table: u64, rec: u64) -> Option<String>;
    /// A person's open id seen with this name.
    fn person_id(&self, name: &str) -> Option<String>;
    fn saw_person(&mut self, name: &str, open_id: &str);
    /// An attachment Feishu holds as `token` (named `name`) → the library's file; None: not fetched.
    fn file_in(&mut self, token: &str, name: &str) -> Option<String>;
    /// A library file → its Feishu token (uploaded now if new); None: it couldn't go.
    fn file_out(&mut self, path: &str, name: &str) -> Option<String>;
    /// Minutes east of UTC that Feishu's times are shown in (Quiet's dates are wall-clock).
    fn offset_ms(&self) -> i64;
}

/// A cell in the form both sides are compared in (the base snapshot keeps it): text, numbers,
/// booleans, dates (wall-clock ms), option and people names, local record ids, file paths.
pub type Canon = Json;

/// A cell's words, however Feishu spelled it (runs, a link, a person, a formula's value).
pub fn text_of(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Number(n) => n.to_string(),
        Json::Bool(b) => b.to_string(),
        Json::Array(a) => a.iter().map(|x| match x { Json::Object(_) => x.get("text").or(x.get("name")).or(x.get("full_address")).map(text_of).unwrap_or_default(), o => text_of(o) }).collect::<Vec<_>>().join(""),
        Json::Object(m) => m.get("text").or(m.get("full_address")).or(m.get("name")).or(m.get("value")).or(m.get("link")).map(text_of).unwrap_or_default(),
        Json::Null => String::new(),
    }
}

fn number_of(v: &Json) -> Option<f64> {
    match v {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => s.trim().parse().ok(),
        Json::Array(a) if a.len() == 1 => number_of(&a[0]),
        Json::Object(m) => m.get("value").and_then(number_of),
        _ => None,
    }
}

fn names_of(v: &Json) -> Vec<String> {
    match v {
        Json::String(s) if !s.is_empty() => vec![s.clone()],
        Json::Array(a) => a.iter().flat_map(names_of).collect(),
        Json::Object(m) => m.get("name").or(m.get("text")).map(names_of).unwrap_or_default(),
        _ => vec![],
    }
}

fn round(n: f64) -> Json { if n.is_finite() { json!(n) } else { Json::Null } }

/// Feishu's cell `v` of field `f` in the canonical form of the local field it comes down as.
/// A URL cell's address: the `link`, but the `text` as written when `link` is only Feishu's tidied
/// copy of it (spaces trimmed, `http://` put in front), which would otherwise come back as an edit.
fn url_in(text: &str, link: &str) -> String {
    let t = text.trim();
    let tidied = if t.contains("://") { t.to_string() } else { format!("http://{t}") };
    if link.is_empty() || !text.is_empty() && tidied == link { text.to_string() } else { link.to_string() }
}

pub fn cell_in(f: &BField, local: FieldType, v: &Json, cx: &mut dyn Cells) -> Canon {
    if v.is_null() { return Json::Null }
    let c = match (f.ty, local) {
        (ty::USER, FieldType::Person) => {
            let people = v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]);
            let mut names = vec![];
            for p in people {
                let (id, name) = (s(&p, "id"), s(&p, "name"));
                let name = if name.is_empty() { id.clone() } else { name };
                if !id.is_empty() { cx.saw_person(&name, &id) }
                if !name.is_empty() { names.push(Json::String(name)) }
            }
            Json::Array(names)
        }
        (ty::SINGLE | ty::MULTI, FieldType::SingleSelect | FieldType::MultiSelect) => Json::Array(names_of(v).into_iter().map(Json::String).collect()),
        (_, FieldType::Checkbox) => Json::Bool(v.as_bool().unwrap_or_else(|| text_of(v) == "true")),
        (ty::DATE | ty::CREATED_TIME | ty::MODIFIED_TIME, FieldType::Date | FieldType::CreatedTime | FieldType::ModifiedTime) => match number_of(v) { Some(ms) => json!(ms as i64 + cx.offset_ms()), None => Json::Null },
        (ty::URL, FieldType::Url) => Json::String(match v { Json::Object(m) => url_in(&m.get("text").map(text_of).unwrap_or_default(), &m.get("link").map(text_of).unwrap_or_default()), _ => text_of(v) }),
        (ty::ATTACHMENT, FieldType::Attachment) => Json::Array(v.as_array().into_iter().flatten().filter_map(|a| {
            let (token, name) = (s(a, "file_token"), s(a, "name"));
            cx.file_in(&token, &name).map(|path| json!({ "path": path, "name": name }))
        }).collect()),
        (ty::LINK | ty::DUPLEX, FieldType::Link) => {
            let other = s(&f.property, "table_id");
            let ids: Vec<String> = match v {
                Json::Object(m) => m.get("link_record_ids").and_then(Json::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                Json::Array(a) => a.iter().flat_map(|x| match x { Json::String(s) => vec![s.clone()], o => o["record_ids"].as_array().into_iter().flatten().filter_map(|y| y.as_str().map(str::to_string)).collect() }).collect(),
                _ => vec![],
            };
            Json::Array(ids.iter().filter_map(|r| cx.record_in(&other, r)).map(|x| json!(x)).collect())
        }
        (ty::AUTO_NUMBER, _) => number_of(v).map_or(Json::Null, round),
        (_, t) if t.numeric() => number_of(v).map_or(Json::Null, round),
        (ty::FORMULA | ty::LOOKUP, _) => {
            // {type, value: [...]}: the value as text, numbers as they read
            let inner = v.get("value").unwrap_or(v);
            let t = match inner { Json::Array(a) => a.iter().map(|x| match x { Json::Number(n) => crate::table::field::plain_number(n.as_f64().unwrap_or(0.)), o => text_of(o) }).collect::<Vec<_>>().join(", "), o => text_of(o) };
            Json::String(t)
        }
        (ty::CREATED_USER | ty::MODIFIED_USER | ty::GROUP, _) => Json::String(names_of(v).join(", ")),
        _ => Json::String(text_of(v)),
    };
    canon_empty(c)
}

/// Empties spelled one way: null.
pub fn canon_empty(c: Canon) -> Canon {
    match &c {
        Json::String(s) if s.is_empty() => Json::Null,
        Json::Array(a) if a.is_empty() => Json::Null,
        Json::Bool(false) => Json::Null,
        _ => c,
    }
}

/// A canonical cell as Feishu's field `f` takes it; None: it doesn't go (with why, when it's a loss).
pub fn cell_out(f: &BField, local: FieldType, c: &Canon, cx: &mut dyn Cells, local_link_table: Option<u64>) -> std::result::Result<Json, Option<String>> {
    if c.is_null() { return Ok(Json::Null) }
    let strs = || c.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>();
    Ok(match (f.ty, local) {
        (ty::TEXT | ty::PHONE, _) => Json::String(c.as_str().map(str::to_string).unwrap_or_else(|| text_of(c))),
        (ty::NUMBER, _) => c.as_f64().map(Json::from).ok_or(None)?,
        (ty::SINGLE, _) => strs().into_iter().next().map(Json::String).unwrap_or(Json::Null),
        (ty::MULTI, _) => Json::Array(strs().into_iter().map(Json::String).collect()),
        (ty::DATE, _) => c.as_i64().map(|ms| json!(ms - cx.offset_ms())).ok_or(None)?,
        (ty::CHECKBOX, _) => Json::Bool(c.as_bool().unwrap_or(false)),
        (ty::URL, _) => { let l = c.as_str().unwrap_or_default(); json!({ "text": l, "link": l }) }
        (ty::USER, _) => {
            let mut out = vec![];
            for n in strs() { match cx.person_id(&n) { Some(id) => out.push(json!({ "id": id })), None => return Err(Some(format!("人员「{n}」在飞书上找不到"))) } }
            Json::Array(out)
        }
        (ty::ATTACHMENT, _) => {
            let mut out = vec![];
            for a in c.as_array().into_iter().flatten() {
                let (path, name) = (s(a, "path"), s(a, "name"));
                match cx.file_out(&path, &name) { Some(t) => out.push(json!({ "file_token": t })), None => return Err(Some(format!("附件「{name}」没能传到飞书"))) }
            }
            Json::Array(out)
        }
        (ty::LINK | ty::DUPLEX, _) => {
            let t = local_link_table.ok_or(None)?;
            Json::Array(c.as_array().into_iter().flatten().filter_map(|x| x.as_u64()).filter_map(|r| cx.record_out(t, r)).map(Json::String).collect())
        }
        _ => return Err(None),
    })
}

/// A local cell in canonical form (`f` is the field it is in, of table `t`).
pub fn canon(f: &Field, v: &crate::table::Value) -> Canon {
    use crate::table::Value as V;
    let c = match (f.ty, v) {
        (_, V::Empty) => Json::Null,
        (t, V::Select(ids)) if t.select() => Json::Array(ids.iter().filter_map(|i| f.option(*i)).map(|o| Json::String(o.name.clone())).collect()),
        (_, V::Links(ids)) => Json::Array(ids.iter().map(|x| json!(x)).collect()),
        (_, V::Files(fs)) => Json::Array(fs.iter().map(|a| json!({ "path": a.path, "name": a.name })).collect()),
        (_, V::Bool(b)) => Json::Bool(*b),
        (_, V::Date(ms)) => json!(ms),
        (_, V::Number(n)) => round(*n),
        (FieldType::Note, V::Text(href)) => Json::String(crate::table::field::note_title(href).to_string()),
        (_, V::Text(s)) => Json::String(s.clone()),
        (_, V::Select(_)) | (_, V::List(_)) | (_, V::Error(_)) => Json::String(crate::table::field::display(&Default::default(), f, v)),
    };
    canon_empty(c)
}

/// A canonical cell as the local field `f` holds it; new option names are added to `f`.
pub fn uncanon(f: &mut Field, c: &Canon, ids: &mut crate::table::IdGen) -> crate::table::Value {
    use crate::table::Value as V;
    if c.is_null() { return V::Empty }
    match f.ty {
        t if t.select() => {
            let mut out = vec![];
            for n in c.as_array().into_iter().flatten().filter_map(Json::as_str) {
                let id = match f.option_named(n) { Some(o) => o.id, None => { let id = ids.fresh_unless(|x| f.option(x).is_some()); f.opts.options.push(SelectOption { id, name: n.into(), color: (f.opts.options.len() % 20) as u8 }); id } };
                if !out.contains(&id) { out.push(id) }
            }
            if f.ty == FieldType::SingleSelect { out.truncate(1) }
            V::Select(out)
        }
        FieldType::Link => V::Links(c.as_array().into_iter().flatten().filter_map(Json::as_u64).collect()),
        FieldType::Attachment => V::Files(c.as_array().into_iter().flatten().map(|a| crate::table::Attachment { path: s(a, "path"), name: s(a, "name") }).collect()),
        FieldType::Checkbox => V::Bool(c.as_bool().unwrap_or(false)),
        t if t.is_date() => c.as_i64().map_or(V::Empty, V::Date),
        t if t.numeric() => c.as_f64().map_or(V::Empty, V::Number),
        _ => V::Text(c.as_str().map(str::to_string).unwrap_or_else(|| text_of(c))),
    }.normal()
}

// ------------------------------------------------------------ views

/// Feishu's view type for a Quiet one, and back (`gallery` has no counterpart here: a grid).
pub fn view_kind_out(k: ViewKind) -> &'static str {
    match k { ViewKind::Grid => "grid", ViewKind::Kanban => "kanban", ViewKind::Calendar => "calendar", ViewKind::Gantt => "gantt", ViewKind::Form => "form" }
}

pub fn view_kind_in(t: &str) -> (ViewKind, Option<&'static str>) {
    match t {
        "kanban" => (ViewKind::Kanban, None), "gantt" => (ViewKind::Gantt, None), "form" => (ViewKind::Form, None), "calendar" => (ViewKind::Calendar, None),
        "gallery" => (ViewKind::Grid, Some("画册视图显示为表格")),
        _ => (ViewKind::Grid, None),
    }
}

const OPS: &[(FilterOp, &str)] = &[(FilterOp::Is, "is"), (FilterOp::IsNot, "isNot"), (FilterOp::Contains, "contains"), (FilterOp::NotContains, "doesNotContain"), (FilterOp::Empty, "isEmpty"),
    (FilterOp::NotEmpty, "isNotEmpty"), (FilterOp::Gt, "isGreater"), (FilterOp::Ge, "isGreaterEqual"), (FilterOp::Lt, "isLess"), (FilterOp::Le, "isLessEqual")];

const DATE_REFS: &[(DateRef, &str)] = &[(DateRef::Today, "Today"), (DateRef::Tomorrow, "Tomorrow"), (DateRef::Yesterday, "Yesterday"), (DateRef::ThisWeek, "CurrentWeek"), (DateRef::LastWeek, "LastWeek"),
    (DateRef::ThisMonth, "CurrentMonth"), (DateRef::LastMonth, "LastMonth"), (DateRef::Past7, "TheLastWeek"), (DateRef::Next7, "TheNextWeek"), (DateRef::Past30, "TheLastMonth"), (DateRef::Next30, "TheNextMonth")];

/// A Feishu filter condition, its field already local: Quiet's (op, value, date); None: no counterpart.
pub fn cond_in(op: &str, value: &Json, local: &Field, offset_ms: i64) -> Option<(FilterOp, String, DateRef)> {
    // `value` is a JSON array written as a string
    let vals: Vec<Json> = match value { Json::String(s) => serde_json::from_str(s).unwrap_or_else(|_| vec![Json::String(s.clone())]), Json::Array(a) => a.clone(), Json::Null => vec![], o => vec![o.clone()] };
    let op = OPS.iter().find(|(_, n)| *n == op).map(|(o, _)| *o)?;
    if local.ty.is_date() {
        let first = vals.first().map(text_of).unwrap_or_default();
        let op = match op { FilterOp::Gt => FilterOp::After, FilterOp::Lt => FilterOp::Before, o => o };
        if !op.needs_value() { return Some((op, String::new(), DateRef::Exact)) }
        if first == "ExactDate" {
            let ms: i64 = vals.get(1).and_then(number_of).map(|n| n as i64 + offset_ms)?;
            return Some((op, crate::table::field::iso(ms, false), DateRef::Exact));
        }
        return DATE_REFS.iter().find(|(_, n)| *n == first).map(|(d, _)| (op, String::new(), *d));
    }
    let names: Vec<String> = vals.iter().map(|v| {
        let t = text_of(v);
        // a select's value is option ids
        local.opts.options.iter().find(|o| o.name == t).map(|o| o.name.clone()).unwrap_or(t)
    }).collect();
    Some((op, names.join(","), DateRef::Exact))
}

/// A Quiet condition as Feishu's (operator, value as its JSON-array string); None: no counterpart.
pub fn cond_out(c: &crate::table::Cond, local: &Field, feishu: &BField, offset_ms: i64) -> Option<(String, String)> {
    let op = match c.op { FilterOp::Before => FilterOp::Lt, FilterOp::After => FilterOp::Gt, o => o };
    let name = OPS.iter().find(|(o, _)| *o == op)?.1.to_string();
    if !op.needs_value() { return Some((name, "[]".into())) }
    let vals: Vec<Json> = if local.ty.is_date() {
        if c.date == DateRef::Exact {
            let ms = crate::table::field::parse_date(&c.value)? - offset_ms;
            vec!["ExactDate".into(), Json::String(ms.to_string())]
        } else { vec![Json::String(DATE_REFS.iter().find(|(d, _)| *d == c.date)?.1.to_string())] }
    } else if matches!(feishu.ty, ty::SINGLE | ty::MULTI) {
        // option ids, Feishu's
        let opts = feishu.property["options"].as_array()?;
        crate::table::field::split_list(&c.value).iter().map(|n| opts.iter().find(|o| s(o, "name") == *n).map(|o| Json::String(s(o, "id")))).collect::<Option<Vec<_>>>()?
    } else { vec![Json::String(c.value.clone())] };
    Some((name, Json::Array(vals).to_string()))
}
