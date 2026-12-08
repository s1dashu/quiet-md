//! The Feishu client against recorded answers (tests/fixtures/feishu/, taken from the real API
//! on 2026-12-06), no network; and, `#[ignore]`d, once round the real thing (`online_*`).

use super::api::{Api, Call, Class, Clock, Fixed, Limiter, Tokens, error_of};
use super::auth::{self, App, Grant, MemorySecrets, Poll, Refresher, Registration, Secrets, Session};
use super::doc::{DocsAi, pieces, PIECE, DocxV1, Upload, block_ids, mark_uploads, body_of, inline_elements, style_request, title_of};
use super::events::{Frame, Kind, Poller, enable_url, parse_event};
use super::media::{Media, adler32};
use super::tree::Tree;
use super::*;
use crate::remote::{Http, Request, Response};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn fixture(name: &str) -> Value {
    let p = format!("{}/tests/fixtures/feishu/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))).unwrap()
}

fn ok(v: Value) -> Response { Response { status: 200, headers: vec![], body: v.to_string().into_bytes() } }
fn status(s: u16, v: Value) -> Response { Response { status: s, headers: vec![], body: v.to_string().into_bytes() } }

/// Answers in order, each for a request whose "METHOD url" contains its pattern; keeps what was asked.
#[derive(Default)]
struct FakeHttp { answers: Mutex<VecDeque<(String, crate::remote::Result<Response>)>>, sent: Mutex<Vec<Request>> }

impl FakeHttp {
    fn on(&self, pattern: &str, r: Response) -> &Self { self.answers.lock().unwrap().push_back((pattern.into(), Ok(r))); self }
    fn fail(&self, pattern: &str, e: Error) -> &Self { self.answers.lock().unwrap().push_back((pattern.into(), Err(e))); self }
    fn sent(&self) -> Vec<Request> { self.sent.lock().unwrap().clone() }
    fn body(&self, i: usize) -> Value { serde_json::from_slice(self.sent()[i].body.as_deref().unwrap_or(b"null")).unwrap_or(Value::Null) }
    fn done(&self) { assert!(self.answers.lock().unwrap().is_empty(), "answers left: {:?}", self.answers.lock().unwrap().iter().map(|a| &a.0).collect::<Vec<_>>()) }
}

impl Http for FakeHttp {
    fn send(&self, req: Request) -> crate::remote::Result<Response> {
        let line = format!("{} {}", req.method, req.url);
        self.sent.lock().unwrap().push(req);
        let (pat, r) = self.answers.lock().unwrap().pop_front().unwrap_or_else(|| panic!("nothing to answer {line}"));
        assert!(line.contains(&pat), "expected {pat}, got {line}");
        r
    }
}

/// A clock that moves only when slept on.
struct FakeClock { now: Mutex<Duration>, slept: Mutex<Vec<Duration>> }
impl FakeClock { fn new() -> Arc<FakeClock> { Arc::new(FakeClock { now: Mutex::new(Duration::ZERO), slept: Mutex::new(vec![]) }) } }
impl Clock for FakeClock {
    fn now(&self) -> Duration { *self.now.lock().unwrap() }
    fn unix(&self) -> u64 { 1_800_000_000 + self.now().as_secs() }
    fn sleep(&self, d: Duration) { *self.now.lock().unwrap() += d; self.slept.lock().unwrap().push(d) }
}

fn api(http: &Arc<FakeHttp>, clock: &Arc<FakeClock>) -> Arc<Api> {
    let c: Arc<dyn Clock> = clock.clone();
    Arc::new(Api::new(Brand::Feishu, http.clone(), Arc::new(Fixed("u-test".into())), Limiter::new(c.clone()), c))
}

fn setup() -> (Arc<FakeHttp>, Arc<FakeClock>, Arc<Api>) { let (h, c) = (Arc::new(FakeHttp::default()), FakeClock::new()); let a = api(&h, &c); (h, c, a) }

const DOC: &str = "EmR8dcwyMo8FHcxI144ct4TRnmg";

fn fetched(rev: i64, content: &str) -> Response { ok(json!({ "code": 0, "msg": "", "data": { "document": { "content": content, "document_id": DOC, "revision_id": rev } } })) }
fn put_ok(rev: i64) -> Response { ok(json!({ "code": 0, "msg": "", "data": { "document": { "revision_id": rev }, "result": "success", "warnings": [] } })) }
fn v1_rev(rev: i64) -> Response { ok(json!({ "code": 0, "msg": "success", "data": { "document": { "document_id": DOC, "revision_id": rev } } })) }

// ------------------------------------------------------------ api

#[test]
fn feishu_codes_become_errors_the_interface_can_word() {
    let r = |s: u16, v: Value| error_of(&status(s, v), 1000);
    assert_eq!(r(200, fixture("docx_get")), None);
    assert!(matches!(r(400, json!({ "code": 99991677, "msg": "token expired" })), Some(Error::Auth(_))));
    assert!(matches!(r(400, json!({ "code": 99991663 })), Some(Error::Auth(_))));
    assert!(matches!(r(403, json!({ "code": 99991679, "msg": "scope" })), Some(Error::Auth(m)) if m.contains("99991679")));
    assert!(matches!(r(404, fixture("docx_not_found")), Some(Error::NotFound(_))));
    assert!(matches!(r(200, fixture("docs_ai_not_found")), Some(Error::NotFound(_))));
    assert!(matches!(r(200, fixture("drive_deleted_already")), Some(Error::NotFound(_))));
    assert!(matches!(r(502, json!(null)), Some(Error::Offline(_))));
    assert!(matches!(r(400, json!({ "code": 1061002, "msg": "params error." })), Some(Error::Other(m)) if m.contains("params error")));
    let mut limited = status(429, json!({ "code": 99991400 }));
    limited.headers.push(("X-Ogw-Ratelimit-Reset".into(), "7".into()));
    assert_eq!(error_of(&limited, 1000), Some(Error::RateLimited { reset: Some(1007) }));
    assert_eq!(error_of(&status(200, json!({ "code": 99991400 })), 1000), Some(Error::RateLimited { reset: None }));
}

#[test]
fn a_429_waits_for_the_reset_and_goes_again_even_for_a_write() {
    let (h, c, a) = setup();
    let mut limited = status(429, json!({ "code": 99991400, "msg": "too many" }));
    limited.headers.push(("x-ogw-ratelimit-reset".into(), "3".into()));
    h.on("PUT", limited).on("PUT", put_ok(5));
    let r = a.call(&Call::new("PUT", format!("/docs_ai/v1/documents/{DOC}"), Class::Write).doc(DOC).json(json!({})));
    assert_eq!(r.unwrap()["document"]["revision_id"], 5);
    assert!(c.now() >= Duration::from_secs(3), "waited {:?}", c.now());
    h.done();
}

#[test]
fn only_repeatable_calls_go_again_after_a_failure_that_may_have_landed() {
    let (h, c, a) = setup();
    h.on("PUT", status(500, json!(null)));
    assert!(matches!(a.call(&Call::new("PUT", "/docs_ai/v1/documents/x", Class::Write)), Err(Error::Offline(_))));
    assert_eq!(h.sent().len(), 1);
    h.fail("GET", Error::Offline("reset".into())).on("GET", status(200, json!({ "code": 131009, "msg": "lock" }))).on("GET", ok(fixture("docx_get")));
    assert_eq!(a.call(&Call::get("/docx/v1/documents/x", Class::Read)).unwrap()["document"]["revision_id"], 3);
    assert_eq!(c.slept.lock().unwrap().iter().filter(|d| **d >= Duration::from_millis(500)).count(), 2, "backed off twice");
    // A v1 write carries one client_token through its retries: Feishu drops the repeat.
    h.on("PATCH", status(503, json!(null))).on("PATCH", ok(fixture("docx_batch_update")));
    a.call(&Call::new("PATCH", "/docx/v1/documents/x/blocks/batch_update", Class::Write).client_token()).unwrap();
    let s = h.sent();
    let tok = |r: &Request| r.url.split("client_token=").nth(1).map(str::to_string);
    assert!(tok(&s[s.len() - 1]).is_some());
    assert_eq!(tok(&s[s.len() - 1]), tok(&s[s.len() - 2]));
    h.done();
}

struct Renewing { renewed: AtomicUsize }
impl Tokens for Renewing {
    fn access(&self) -> Result<String> { Ok(format!("u-{}", self.renewed.load(Ordering::SeqCst))) }
    fn renew(&self, _stale: &str) -> Result<String> { self.renewed.fetch_add(1, Ordering::SeqCst); self.access() }
}

#[test]
fn a_stale_token_is_renewed_once_and_the_call_goes_again() {
    let (h, c) = (Arc::new(FakeHttp::default()), FakeClock::new());
    let t = Arc::new(Renewing { renewed: AtomicUsize::new(0) });
    let cl: Arc<dyn Clock> = c.clone();
    let a = Api::new(Brand::Lark, h.clone(), t.clone(), Limiter::new(cl.clone()), cl);
    h.on("GET https://open.larksuite.com/open-apis/docx", status(400, json!({ "code": 99991677 }))).on("GET", ok(fixture("docx_get")));
    a.call(&Call::get("/docx/v1/documents/x", Class::Read)).unwrap();
    let s = h.sent();
    assert_eq!(s[1].headers[0], ("Authorization".into(), "Bearer u-1".into()));
    // Stale again right after: given up, not looped.
    h.on("GET", status(400, json!({ "code": 99991677 }))).on("GET", status(400, json!({ "code": 99991677 })));
    assert!(matches!(a.call(&Call::get("/docx/v1/documents/x", Class::Read)), Err(Error::Auth(_))));
}

#[test]
fn the_buckets_keep_to_feishus_limits() {
    let c = FakeClock::new();
    let cl: Arc<dyn Clock> = c.clone();
    let l = Limiter::new(cl);
    for _ in 0..10 { l.take(Class::Read, None) }
    // 5 at once, then one every 0.2 s.
    assert!((c.now().as_secs_f64() - 1.0).abs() < 0.01, "{:?}", c.now());
    let t0 = c.now();
    for _ in 0..6 { l.take(Class::Write, Some("d1")) }
    assert!((c.now() - t0).as_secs_f64() >= 0.99);
    // Another document's writes still count against the tenant's 3 a second.
    let t1 = c.now();
    for _ in 0..3 { l.take(Class::Write, Some("d2")) }
    assert!(c.now() > t1);
    l.pause(Class::Wiki, None, 30);
    let t2 = c.now();
    l.take(Class::Wiki, None);
    assert!(c.now() - t2 >= Duration::from_secs(30));
}

// ------------------------------------------------------------ doc

#[test]
fn block_ids_titles_and_bodies() {
    let f = fixture("docs_ai_fetch_after");
    let xml = f["data"]["document"]["content"].as_str().unwrap();
    let ids = block_ids(xml);
    assert_eq!(ids.len(), 8);
    assert_eq!(ids[0], DOC);
    assert_eq!(ids[5], "doxcnGWvcVc57wnVGQKz5jqpIkh");
    assert_eq!(block_ids("<p>x id=\"no\"</p><p id=\"a&amp;b\"/>"), vec!["a&b"]);
    assert_eq!(title_of(xml).as_deref(), Some("L1 探测（可删）"));
    assert_eq!(body_of("<title>T</title><p>x</p>"), "<p>x</p>");
    assert_eq!(body_of("<p>x</p>"), "<p>x</p>");
}

#[test]
fn inline_xml_becomes_the_text_elements_feishu_took() {
    let (els, warn) = inline_elements("<b>粗</b><span text-color=\"red\" background-color=\"light-yellow\">红</span><a href=\"https://a.com/?x=1\">链</a><latex>x^2</latex><em><del><u><code>码</code></u></del></em>a &amp; b<br/>c");
    assert!(warn.is_empty(), "{warn:?}");
    assert_eq!(els[0], json!({ "text_run": { "content": "粗", "text_element_style": { "bold": true } } }));
    assert_eq!(els[1]["text_run"]["text_element_style"], json!({ "text_color": 1, "background_color": 3 }));
    assert_eq!(els[2]["text_run"]["text_element_style"]["link"]["url"], "https%3A%2F%2Fa.com%2F%3Fx%3D1");
    assert_eq!(els[3], json!({ "equation": { "content": "x^2" } }));
    assert_eq!(els[4]["text_run"]["text_element_style"], json!({ "italic": true, "strikethrough": true, "underline": true, "inline_code": true }));
    assert_eq!(els[5]["text_run"]["content"], "a & b\nc", "plain runs merge, <br/> is a newline");
    let (els, warn) = inline_elements("x<cite type=\"user\" user-id=\"ou_1\"/><span text-color=\"rgb(1,2,3)\">y</span><foo>z</foo>");
    assert_eq!(els[1], json!({ "mention_user": { "user_id": "ou_1" } }));
    assert_eq!(els.last().unwrap()["text_run"]["content"], "yz");
    assert_eq!(warn.len(), 2, "{warn:?}");
}

#[test]
fn attributes_set_in_place_or_named_as_impossible() {
    let r = style_request("b1", &[("align".into(), "center".into()), ("lang".into(), "rust".into()), ("folded".into(), "true".into())]).unwrap();
    assert_eq!(r, json!({ "block_id": "b1", "update_text_style": { "style": { "align": 2, "language": 53, "folded": true }, "fields": [1, 4, 3] } }));
    assert_eq!(style_request("b", &[("lang".into(), "Python".into())]).unwrap()["update_text_style"]["style"]["language"], 49);
    assert_eq!(style_request("b", &[("background-color".into(), "light-blue".into())]).unwrap()["update_text_style"]["style"]["background_color"], "LightBlueBackground");
    assert!(style_request("b", &[("width-ratio".into(), "0.5".into())]).is_err());
    assert!(style_request("b", &[("lang".into(), "mermaid".into())]).is_err());
    assert!(doc::settable("align") && !doc::settable("emoji"));
}

#[test]
fn apply_refuses_ops_made_against_an_older_revision() {
    let (h, _c, a) = setup();
    h.on("GET https://open.feishu.cn/open-apis/docx/v1/documents/EmR8", v1_rev(9));
    assert_eq!(DocsAi::new(a).apply(DOC, 3, &[Op::Delete { first: "b".into(), last: "b".into() }], "t1"), Err(Error::Rejected));
    h.done();
}

#[test]
fn apply_runs_each_op_as_its_docs_ai_command_and_tells_the_new_ids() {
    let (h, _c, a) = setup();
    let x0 = format!("<title id=\"{DOC}\">T</title><p id=\"p1\">一</p><callout id=\"c1\"><p id=\"p2\">里</p></callout><p id=\"p3\">末</p>");
    let x1 = format!("<title id=\"{DOC}\">T</title><p id=\"p1\">一</p><callout id=\"c1\"><p id=\"p2\">里</p></callout><p id=\"p3\">末</p><ul><li id=\"n1\">a<ul><li id=\"n2\">b</li></ul></li></ul>");
    let x2 = format!("<title id=\"{DOC}\">T</title><p id=\"p1\">一</p><callout id=\"c1\"><p id=\"n3\">新</p><p id=\"p2\">里</p></callout><p id=\"p3\">末</p><ul><li id=\"n1\">a<ul><li id=\"n2\">b</li></ul></li></ul>");
    let x3 = x2.replace("<p id=\"p3\">末</p>", "<p id=\"n4\">换</p>");
    h.on("POST https://open.feishu.cn/open-apis/docs_ai/v1/documents/EmR8dcwyMo8FHcxI144ct4TRnmg/fetch", fetched(3, &x0))
        .on("PUT", put_ok(4)).on("/fetch", fetched(4, &x1))
        .on("PATCH https://open.feishu.cn/open-apis/docx/v1/documents/EmR8dcwyMo8FHcxI144ct4TRnmg/blocks/batch_update", ok(json!({ "code": 0, "data": { "document_revision_id": 6 } })))
        .on("POST https://open.feishu.cn/open-apis/docx/v1/documents/EmR8dcwyMo8FHcxI144ct4TRnmg/blocks/c1/children", ok(json!({ "code": 0, "data": { "children": [{ "block_id": "ph" }], "document_revision_id": 7 } })))
        .on("PUT", put_ok(8)).on("PUT", put_ok(9)).on("/fetch", fetched(9, &x2))
        .on("PUT", put_ok(10)).on("/fetch", fetched(10, &x3))
        .on("PUT", put_ok(11)).on("PUT", put_ok(12)).on("PUT", ok(fixture("docs_ai_put_warnings")));
    let ops = [
        Op::Insert { at: Anchor::End(DOC.into()), xml: "<ul><li>a<ul><li>b</li></ul></li></ul>".into() },
        Op::EditText { block: "p1".into(), xml: "<b>一</b>".into() },
        Op::SetAttrs { block: "p2".into(), attrs: vec![("align".into(), "right".into())] },
        Op::Insert { at: Anchor::Start("c1".into()), xml: "<p>新</p>".into() },
        Op::Replace { first: "p3".into(), last: "p3".into(), xml: "<p>换</p>".into() },
        Op::Move { to: Anchor::Start(DOC.into()), blocks: vec!["n4".into(), "p1".into()] },
        Op::Delete { first: "n1".into(), last: "n4".into() },
        Op::Insert { at: Anchor::After("p2".into()), xml: "<p>x<footnote-ref/></p>".into() },
    ];
    // The last insert's answer has warnings; its fetch comes after.
    h.on("/fetch", fetched(13, &x3));
    let d = DocsAi::new(a);
    let got = d.apply(DOC, 3, &ops, "t2").unwrap();
    let sent = h.sent().len();
    assert_eq!(d.apply(DOC, 3, &ops, "t2").unwrap(), got, "the same edit again: remembered, not sent");
    assert_eq!(h.sent().len(), sent);
    assert_eq!(got.revision, 13);
    assert_eq!(got.new_blocks, vec![vec!["n1".to_string(), "n2".into()], vec!["n3".into()], vec!["n4".into()], vec![]]);
    assert_eq!(got.warnings.len(), 2);
    assert!(got.warnings[0].contains("footnote-ref"));
    assert_eq!(h.body(1), json!({ "command": "block_insert_after", "block_id": "-1", "content": "<ul><li>a<ul><li>b</li></ul></li></ul>", "format": "xml" }));
    let ct = |i: usize| h.sent()[i].url.split("client_token=").nth(1).unwrap().to_string();
    assert_eq!(ct(3), super::doc::Seq::new("t2").next(), "v1 tokens come from the apply's");
    assert_ne!(ct(3), ct(4));
    let batch = h.body(3);
    assert_eq!(batch["requests"].as_array().unwrap().len(), 2, "text and attributes in one batch: {batch}");
    assert_eq!(batch["requests"][0]["update_text_elements"]["elements"][0]["text_run"]["text_element_style"]["bold"], true);
    assert_eq!(h.body(4)["index"], 0);
    assert_eq!(h.body(5)["block_id"], "ph");
    assert_eq!(h.body(6), json!({ "command": "block_delete", "block_id": "ph", "format": "xml" }));
    assert_eq!(h.body(8)["block_id"], "p3");
    assert_eq!(h.body(10), json!({ "command": "block_move_after", "block_id": "0", "src_block_ids": "n4,p1", "format": "xml" }));
    assert_eq!(h.body(11), json!({ "command": "block_delete", "start_block_id": "n1", "end_block_id": "n4", "format": "xml" }));
    h.done();
}

#[test]
fn an_edit_feishu_found_nothing_to_do_for_is_rejected() {
    let (h, _c, a) = setup();
    h.on("GET", v1_rev(10)).on("PUT", ok(fixture("docs_ai_put_failed")));
    assert_eq!(DocsAi::new(a).apply(DOC, 10, &[Op::Delete { first: "gone".into(), last: "gone".into() }], "t3"), Err(Error::Rejected));
}

#[test]
fn create_and_fetch() {
    let (h, _c, a) = setup();
    h.on("POST https://open.feishu.cn/open-apis/docs_ai/v1/documents", ok(fixture("docs_ai_create"))).on("/fetch", ok(fixture("docs_ai_fetch")));
    let d = DocsAi::new(a.clone());
    assert_eq!(d.create(&Parent::Folder("F".into()), "<title>T</title>").unwrap(), DOC);
    assert_eq!(h.body(0)["parent_token"], "F");
    let f = d.fetch(DOC).unwrap();
    assert_eq!(f.revision, 3);
    assert!(f.xml.starts_with(&format!("<title id=\"{DOC}\">")));
    assert_eq!(h.body(1)["export_option"], json!({ "export_block_id": true, "export_style_attrs": true }));
    // The top of a wiki space: a node first, then its document filled.
    h.on("POST https://open.feishu.cn/open-apis/wiki/v2/spaces/S/nodes", ok(fixture("wiki_create"))).on("PUT https://open.feishu.cn/open-apis/docs_ai/v1/documents/XO9A", put_ok(4));
    assert_eq!(d.create(&Parent::Wiki { space: "S".into(), node: String::new() }, "<title>T</title><p>x</p>").unwrap(), "XO9AdlvAso8G3MxWMPVc21EPnje");
    assert_eq!(h.body(2)["title"], "T");
    assert_eq!(h.body(3)["command"], "overwrite");
    h.done();
}

// ------------------------------------------------------------ tree

#[test]
fn a_wiki_tree_lists_every_page_makes_moves_renames_deletes() {
    let (h, _c, a) = setup();
    let t = Tree::new(a);
    let root = Parent::Wiki { space: "S".into(), node: "TOP".into() };
    let mut p1 = fixture("wiki_nodes");
    p1["data"]["has_more"] = true.into();
    p1["data"]["page_token"] = "next".into();
    h.on("GET https://open.feishu.cn/open-apis/wiki/v2/spaces/S/nodes?page_size=50&parent_node_token=TOP", ok(p1)).on("page_token=next", ok(fixture("wiki_nodes")));
    let kids = t.children(&root, "").unwrap();
    assert_eq!(kids.len(), 2);
    assert_eq!((kids[0].token.as_str(), kids[0].obj.as_str(), kids[0].kind.clone(), kids[0].parent.as_str(), kids[0].edited), ("TYcMwrErTinAwAkh0V0cI2yynEf", "UP9Ddkv5ooR8skx0938cFveYnCc", NodeKind::Docx, "", 1796493921));
    h.on("/nodes", ok(fixture("wiki_create")));
    let n = t.create(&root, "", "L1 节点（可删）").unwrap();
    assert_eq!(h.body(2)["parent_node_token"], "TOP");
    assert_eq!(n.obj, "XO9AdlvAso8G3MxWMPVc21EPnje");
    h.on("/update_title", ok(json!({ "code": 0, "data": {} }))).on("/move", ok(json!({ "code": 0, "data": {} })));
    t.rename(&root, &n, "新").unwrap();
    t.move_to(&root, &n, "").unwrap();
    assert_eq!(h.body(4), json!({ "target_parent_token": "TOP", "target_space_id": "S" }));
    h.on("DELETE https://open.feishu.cn/open-apis/drive/v1/files/XO9AdlvAso8G3MxWMPVc21EPnje?type=docx", ok(fixture("drive_delete")))
        .on("DELETE", ok(fixture("drive_deleted_already")));
    t.delete(&n).unwrap();
    t.delete(&n).unwrap();
    h.done();
}

#[test]
fn a_drive_tree_finds_my_space_and_renames_by_title() {
    let (h, _c, a) = setup();
    let t = Tree::new(a);
    let root = Parent::Folder(String::new());
    let mut files = fixture("drive_files");
    files["data"]["has_more"] = false.into();
    h.on("/drive/explorer/v2/root_folder/meta", ok(json!({ "code": 0, "data": { "token": "ROOT" } }))).on("/drive/v1/files?folder_token=ROOT", ok(files.clone()));
    let kids = t.children(&root, "").unwrap();
    assert_eq!(kids[0].title, "L1 探测 改（可删）");
    assert_eq!((kids[0].kind.clone(), kids[0].edited), (NodeKind::Docx, 1796493919));
    h.on("/drive/v1/files?folder_token=ROOT", ok(files));
    t.children(&root, "").unwrap();
    h.on("PATCH", ok(fixture("docx_batch_update")));
    t.rename(&root, &kids[0], "新名").unwrap();
    assert_eq!(h.body(3)["requests"][0]["block_id"], kids[0].obj.as_str());
    h.on("/move", ok(json!({ "code": 0, "data": {} })));
    t.move_to(&root, &kids[0], "SUB").unwrap();
    assert_eq!(h.body(4), json!({ "type": "docx", "folder_token": "SUB" }));
    h.done();
}

// ------------------------------------------------------------ media

#[test]
fn an_image_goes_up_whole_or_in_parts_and_is_set_on_its_block() {
    let (h, _c, a) = setup();
    let mut m = Media::new(a);
    h.on("/blocks/DOC/children", ok(fixture("docx_image_block"))).on("POST https://open.feishu.cn/open-apis/drive/v1/medias/upload_all", ok(fixture("medias_upload_all"))).on("PATCH", ok(fixture("docx_replace_image")));
    let (block, token) = m.insert_image("DOC", "DOC", -1, "a.png", b"png!").unwrap();
    assert_eq!((block.as_str(), token.as_str()), ("doxcnoHY71k0f5GavjgbhyLtllb", "HsJLbmiEIo231xxS4ABcqwGsnxd"));
    let up = String::from_utf8_lossy(h.sent()[1].body.as_deref().unwrap()).to_string();
    for f in ["name=\"parent_type\"\r\n\r\ndocx_image", "name=\"parent_node\"\r\n\r\ndoxcnoHY71k0f5GavjgbhyLtllb", "name=\"size\"\r\n\r\n4", "drive_route_token", "filename=\"a.png\"", "png!"] { assert!(up.contains(f), "{f} in {up}") }
    assert_eq!(h.body(2)["requests"][0]["replace_image"]["token"], "HsJLbmiEIo231xxS4ABcqwGsnxd");
    m.whole = 4;
    let mut prep = fixture("medias_upload_prepare");
    prep["data"]["block_size"] = 4.into();
    h.on("/upload_prepare", ok(prep));
    for _ in 0..3 { h.on("/upload_part", ok(json!({ "code": 0, "data": {} }))); }
    h.on("/upload_finish", ok(json!({ "code": 0, "data": { "file_token": "BIG" } }))).on("PATCH", ok(fixture("docx_replace_image")));
    assert_eq!(m.put_image("DOC", "B", "big.bin", b"0123456789").unwrap(), "BIG");
    assert_eq!(h.body(3)["size"], 10);
    let part = String::from_utf8_lossy(h.sent()[6].body.as_deref().unwrap()).to_string();
    assert!(part.contains("name=\"seq\"\r\n\r\n2") && part.contains("name=\"size\"\r\n\r\n2") && part.contains("\r\n\r\n89\r\n"), "{part}");
    assert_eq!(h.body(7), json!({ "upload_id": "7715882748967161099", "block_num": 3 }));
    assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    h.done();
}

// ------------------------------------------------------------ auth

#[test]
fn route_b_registers_an_app_then_signs_in_to_it() {
    let h = FakeHttp::default();
    h.on("POST https://accounts.feishu.cn/oauth/v1/app/registration", ok(json!({ "device_code": "dc", "user_code": "AB-CD", "interval": 5, "expire_in": 600 })))
        .on("registration", status(400, json!({ "error": "authorization_pending" })))
        .on("registration", status(400, json!({ "error": "slow_down" })))
        .on("registration", ok(json!({ "client_id": "cli_x", "client_secret": "sec", "user_info": { "open_id": "ou_me", "tenant_brand": "feishu" } })));
    let mut reg = Registration::begin(&h, Brand::Feishu).unwrap();
    assert_eq!(reg.shown.url, "https://open.feishu.cn/page/cli?user_code=AB-CD");
    assert_eq!(String::from_utf8(h.sent()[0].body.clone().unwrap()).unwrap(), "action=begin&archetype=PersonalAgent&auth_method=client_secret&request_user_info=open%20tenant_brand".replace("open%20", "open_id%20"));
    assert_eq!(reg.poll(&h).unwrap(), Poll::Pending);
    assert_eq!(reg.poll(&h).unwrap(), Poll::Pending);
    assert_eq!(reg.interval, 10);
    let Poll::Done(r) = reg.poll(&h).unwrap() else { panic!() };
    assert_eq!((r.app.id.as_str(), r.app.secret.as_str(), r.open_id.as_str()), ("cli_x", "sec", "ou_me"));
    assert!(!format!("{:?}", r.app).contains("sec"), "the secret stays out of logs");
    h.on("/oauth/v1/device_authorization", ok(json!({ "device_code": "d2", "user_code": "U", "verification_uri_complete": "https://accounts.feishu.cn/x?u=U", "interval": 5, "expires_in": 240 })))
        .on("/oauth/v3/token", status(400, json!({ "error": "authorization_pending" })))
        .on("/oauth/v3/token", ok(json!({ "access_token": "u-a", "expires_in": 7200, "refresh_token": "ur-r", "refresh_token_expires_in": 604800, "scope": "docx:document offline_access" })));
    let mut dev = auth::DeviceFlow::begin(&h, &r.app, auth::SCOPES).unwrap();
    assert_eq!(h.sent()[4].headers[1], ("Authorization".into(), "Basic Y2xpX3g6c2Vj".into()));
    assert_eq!(dev.shown.url, "https://accounts.feishu.cn/x?u=U");
    let c = FakeClock::new();
    let g = auth::wait(&*c, 240, &|| false, || { let p = dev.poll(&h, 1000)?; Ok((p, dev.interval)) }).unwrap();
    assert_eq!(g, Grant { access: "u-a".into(), expires: 8200, refresh: "ur-r".into(), refresh_expires: 605800, scope: "docx:document offline_access".into() });
    assert_eq!(c.now(), Duration::from_secs(5));
    h.done();
}

#[test]
fn a_lark_tenant_moves_registration_to_larks_host() {
    let h = FakeHttp::default();
    h.on("accounts.feishu.cn/oauth/v1/app/registration", ok(json!({ "device_code": "dc", "user_code": "U", "interval": 5, "expire_in": 600 })))
        .on("accounts.feishu.cn", status(400, json!({ "error": "authorization_pending", "user_info": { "tenant_brand": "lark" } })))
        .on("accounts.larksuite.com/oauth/v1/app/registration", ok(json!({ "client_id": "cli_l", "client_secret": "s", "user_info": { "tenant_brand": "lark" } })));
    let mut reg = Registration::begin(&h, Brand::Feishu).unwrap();
    assert_eq!(reg.poll(&h).unwrap(), Poll::Pending);
    let Poll::Done(r) = reg.poll(&h).unwrap() else { panic!() };
    assert_eq!(r.app.brand, Brand::Lark);
    h.on("registration", status(400, json!({ "error": "access_denied" })));
    assert!(matches!(reg.poll(&h), Err(Error::Auth(m)) if m.contains("cancelled")));
}

fn link() -> Link { Link { brand: Brand::Feishu, tenant: "t".into(), user_open_id: "ou_me".into(), user_name: "我".into(), app: AppSource::Registered { app_id: "cli_x".into() } } }

#[test]
fn a_session_refreshes_ahead_keeps_the_new_grant_and_survives_a_restart() {
    let (h, c) = (Arc::new(FakeHttp::default()), FakeClock::new());
    let secrets: Arc<dyn Secrets> = Arc::new(MemorySecrets::default());
    let app = App { brand: Brand::Feishu, id: "cli_x".into(), secret: "sec".into() };
    auth::keep_app(&*secrets, &app).unwrap();
    let now = c.unix();
    let g = Grant { access: "u-1".into(), expires: now + 7200, refresh: "r-1".into(), refresh_expires: now + 604800, scope: String::new() };
    let s = Session::start(h.clone(), c.clone(), secrets.clone(), link(), Refresher::App(app.clone()), g).unwrap();
    assert_eq!(s.access().unwrap(), "u-1");
    c.sleep(Duration::from_secs(7000));
    h.on("POST https://accounts.feishu.cn/oauth/v3/token", ok(json!({ "access_token": "u-2", "expires_in": 7200, "refresh_token": "r-2", "refresh_token_expires_in": 604800 })));
    assert_eq!(s.access().unwrap(), "u-2", "refreshed 10 minutes ahead");
    assert!(String::from_utf8(h.sent()[0].body.clone().unwrap()).unwrap().contains("refresh_token=r-1"));
    assert_eq!(s.renew("u-1").unwrap(), "u-2", "someone else's stale token: no second refresh");
    let back = Session::resume(h.clone(), c.clone(), secrets.clone(), link()).unwrap().unwrap();
    assert_eq!(back.grant().refresh, "r-2");
    h.on("/oauth/v3/token", status(400, json!({ "code": 20064, "error": "invalid_grant", "error_description": "revoked" })));
    assert!(matches!(back.renew("u-2"), Err(Error::Auth(_))));
    back.forget();
    assert!(Session::resume(h.clone(), c.clone(), secrets.clone(), link()).unwrap().is_none());
    secrets.delete(&auth::app_key(Brand::Feishu, "cli_x"));
    Session::start(h.clone(), c.clone(), secrets.clone(), link(), Refresher::App(app), back.grant()).unwrap();
    assert!(matches!(Session::resume(h.clone(), c, secrets, link()), Err(Error::Auth(_))));
    h.done();
}

#[test]
fn a_sync_longer_than_the_token_never_stops_for_it() {
    // Two and a half hours of calls on one sign-in: renewed ahead once, and once more when
    // Feishu turns the token down early; no call fails.
    let (h, c) = (Arc::new(FakeHttp::default()), FakeClock::new());
    let secrets: Arc<dyn Secrets> = Arc::new(MemorySecrets::default());
    let app = App { brand: Brand::Feishu, id: "cli_x".into(), secret: "sec".into() };
    let now = c.unix();
    let g = Grant { access: "u-1".into(), expires: now + 7200, refresh: "r-1".into(), refresh_expires: now + 604800, scope: String::new() };
    let s = Arc::new(Session::start(h.clone(), c.clone(), secrets, link(), Refresher::App(app), g).unwrap());
    let cl: Arc<dyn Clock> = c.clone();
    let a = Api::new(Brand::Feishu, h.clone(), s.clone(), Limiter::new(cl.clone()), cl);
    let token = |n: u32| ok(json!({ "access_token": format!("u-{n}"), "expires_in": 7200, "refresh_token": format!("r-{n}"), "refresh_token_expires_in": 604800 }));
    for i in 0..30 {
        c.sleep(Duration::from_secs(300));
        // 110 minutes in: 10 minutes left, renewed before the call.
        if i == 21 { h.on("POST https://accounts.feishu.cn/oauth/v3/token", token(2)); }
        if i == 25 { h.on("GET https://open.feishu.cn/open-apis/docx", status(400, json!({ "code": 99991663 }))).on("POST https://accounts.feishu.cn/oauth/v3/token", token(3)); }
        h.on("GET https://open.feishu.cn/open-apis/docx", ok(fixture("docx_get")));
        a.call(&Call::get("/docx/v1/documents/x", Class::Read)).unwrap_or_else(|e| panic!("call {i}: {e:?}"));
    }
    let sent = h.sent();
    let bearer = |r: &Request| r.headers.iter().find(|(k, _)| k == "Authorization").map(|(_, v)| v.clone()).unwrap_or_default();
    let used: Vec<String> = sent.iter().filter(|r| r.url.contains("/docx/")).map(bearer).collect();
    assert_eq!(sent.iter().filter(|r| r.url.contains("/oauth/v3/token")).count(), 2);
    assert_eq!(used.first().unwrap(), "Bearer u-1");
    assert!(used.contains(&"Bearer u-2".to_string()));
    assert_eq!(used.last().unwrap(), "Bearer u-3");
    assert_eq!(s.grant().refresh, "r-3");
    h.done();
}

#[test]
fn a_session_takes_the_grant_another_process_just_refreshed() {
    let (h, c) = (Arc::new(FakeHttp::default()), FakeClock::new());
    let secrets: Arc<dyn Secrets> = Arc::new(MemorySecrets::default());
    let app = App { brand: Brand::Feishu, id: "cli_x".into(), secret: "sec".into() };
    let now = c.unix();
    let g = Grant { access: "u-1".into(), expires: now + 100, refresh: "r-1".into(), refresh_expires: now + 604800, scope: String::new() };
    let s = Session::start(h.clone(), c.clone(), secrets.clone(), link(), Refresher::App(app), g.clone()).unwrap();
    let theirs = Grant { access: "u-9".into(), expires: now + 7200, refresh: "r-9".into(), ..g };
    secrets.set(&auth::grant_key(&link()), &serde_json::to_string(&theirs).unwrap()).unwrap();
    assert_eq!(s.access().unwrap(), "u-9");
    assert!(h.sent().is_empty(), "no refresh token spent");
}

#[test]
fn route_c_signs_in_in_the_browser_with_pkce() {
    let h = Arc::new(FakeHttp::default());
    let app = App { brand: Brand::Feishu, id: "cli_c".into(), secret: "sec".into() };
    let b = auth::Browser::begin(&app, "docx:document offline_access", 0).unwrap();
    assert!(b.url.starts_with("https://accounts.feishu.cn/open-apis/authen/v1/authorize?client_id=cli_c&response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A"), "{}", b.url);
    assert!(b.url.contains("code_challenge_method=S256"));
    let state = b.url.split("state=").nth(1).unwrap().split('&').next().unwrap().to_string();
    let port: u16 = b.url.split("127.0.0.1%3A").nth(1).unwrap().split('%').next().unwrap().parse().unwrap();
    h.on("/oauth/v3/token", ok(json!({ "access_token": "u-c", "expires_in": 7200, "refresh_token": "r-c", "refresh_token_expires_in": 604800 })));
    let browser = std::thread::spawn(move || {
        use std::io::{Read, Write};
        std::thread::sleep(Duration::from_millis(100));
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET /callback?code=CODE&state={state} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut page = String::new();
        let _ = s.read_to_string(&mut page);
        page
    });
    let c = super::api::SystemClock::default();
    let g = b.wait(&*h, &c, &|| false).unwrap();
    assert_eq!(g.access, "u-c");
    assert!(browser.join().unwrap().contains("Feishu is connected"));
    let form = String::from_utf8(h.sent()[0].body.clone().unwrap()).unwrap();
    assert!(form.contains("grant_type=authorization_code&code=CODE&redirect_uri=http%3A%2F%2F127.0.0.1%3A") && form.contains("code_verifier="), "{form}");
}

// ------------------------------------------------------------ events

#[test]
fn frames_go_out_and_come_back_as_feishus_sdk_writes_them() {
    let f = Frame { seq: 0, log: 0, service: 1234, method: 1, headers: vec![("type".into(), "event".into()), ("message_id".into(), "m1".into())], payload: b"{}".to_vec() };
    let b = f.encode();
    assert_eq!(&b[..8], &[0x08, 0x00, 0x10, 0x00, 0x18, 0xd2, 0x09, 0x20]);
    assert_eq!(Frame::decode(&b).unwrap(), f);
    assert_eq!(Frame::decode(&[0x08]), None);
    let ev = br#"{"schema":"2.0","header":{"event_id":"e1","event_type":"drive.file.edit_v1","create_time":"1796494000123","app_id":"cli_x"},"event":{"file_token":"DOC","file_type":"docx","operator_id_list":[{"open_id":"ou_a"}]}}"#;
    let e = parse_event(ev).unwrap();
    assert_eq!((e.kind, e.token.as_str(), e.by, e.at), (Kind::Edited, "DOC", vec!["ou_a".to_string()], 1796494000));
}

#[test]
fn the_enable_page_carries_the_events_gzipped() {
    let u = enable_url(Brand::Feishu, "cli_x", &["drive.file.edit_v1"]);
    let a = u.strip_prefix("https://open.feishu.cn/page/launcher?clientID=cli_x&addons=").unwrap();
    let gz = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, a).unwrap();
    assert_eq!(&gz[..3], &[0x1f, 0x8b, 8]);
    let raw = miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap(), json!({ "events": { "items": { "tenant": ["drive.file.edit_v1"], "user": [] } } }));
    assert_eq!(u32::from_le_bytes(gz[gz.len() - 4..].try_into().unwrap()) as usize, raw.len());
}

struct Listed(Mutex<Vec<Node>>);
impl FeishuTree for Listed {
    fn children(&self, _: &Parent, _: &str) -> Result<Vec<Node>> { Ok(self.0.lock().unwrap().clone()) }
    fn create(&self, _: &Parent, _: &str, _: &str) -> Result<Node> { unimplemented!() }
    fn rename(&self, _: &Parent, _: &Node, _: &str) -> Result<()> { unimplemented!() }
    fn move_to(&self, _: &Parent, _: &Node, _: &str) -> Result<()> { unimplemented!() }
    fn delete(&self, _: &Node) -> Result<()> { unimplemented!() }
}

#[test]
fn the_poller_tells_edits_renames_and_what_went() {
    let n = |t: &str, title: &str, edited: u64| Node { token: t.into(), obj: format!("o{t}"), kind: NodeKind::Docx, title: title.into(), parent: String::new(), has_child: false, edited, url: String::new() };
    let tree = Listed(Mutex::new(vec![n("a", "A", 1), n("b", "B", 1), n("c", "C", 1)]));
    let root = Parent::Wiki { space: "S".into(), node: String::new() };
    let mut p = Poller::default();
    assert!(p.look(&tree, &root, "", 10).unwrap().is_empty(), "the first look only remembers");
    *tree.0.lock().unwrap() = vec![n("a", "A", 2), n("b", "B2", 1), n("d", "D", 1)];
    let got: Vec<(Kind, String)> = p.look(&tree, &root, "", 20).unwrap().into_iter().map(|e| (e.kind, e.token)).collect();
    assert_eq!(got, vec![(Kind::Edited, "oa".into()), (Kind::Renamed, "ob".into()), (Kind::Deleted, "oc".into()), (Kind::Edited, "od".into())]);
    assert!(p.look(&tree, &root, "", 30).unwrap().is_empty());
}

// ------------------------------------------------------------ online

/// The test folder and wiki space set aside on the maintainer's Feishu (see the shared notes):
/// everything made here is titled 「（可删）」 and deleted at the end.
const TEST_FOLDER: &str = "NNnkfr4pJlDqmtdOUABcVazfnch";
const TEST_SPACE: &str = "7715878539450387700";

fn online() -> Option<Arc<Api>> {
    let token = std::env::var("FEISHU_TEST_TOKEN").ok().filter(|t| !t.trim().is_empty())?;
    Some(Arc::new(Api::simple(Brand::Feishu, Arc::new(crate::remote::UreqHttp::new(None)), Arc::new(Fixed(token.trim().into())))))
}

/// `FEISHU_TEST_TOKEN="$(~/.local/bin/feishu-test-token)" cargo test -p fdl_core --release online_round -- --ignored --nocapture`
#[test]
#[ignore]
fn online_round_trip() {
    let Some(api) = online() else { panic!("set FEISHU_TEST_TOKEN") };
    let d = DocsAi::new(api.clone());
    let doc = d.create(&Parent::Folder(TEST_FOLDER.into()), "<title>Quiet L1 在线测试（可删）</title><h1>节</h1><p>一</p><callout emoji=\"💡\"><p>里</p></callout><p>末</p>").unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| online_ops(&api, &d, &doc)));
    Tree::new(api.clone()).delete(&Node { token: doc.clone(), obj: doc.clone(), kind: NodeKind::Docx, title: String::new(), parent: String::new(), has_child: false, edited: 0, url: String::new() }).unwrap();
    if let Err(e) = r { std::panic::resume_unwind(e) }
}

fn id_of(xml: &str, text: &str) -> String {
    let i = xml.find(&format!(">{text}<")).unwrap_or_else(|| panic!("{text} in {xml}"));
    let open = &xml[..i];
    let a = open.rfind("id=\"").unwrap() + 4;
    open[a..].split('"').next().unwrap().to_string()
}

fn online_ops(api: &Arc<Api>, d: &DocsAi, doc: &str) {
    let f = d.fetch(doc).unwrap();
    eprintln!("fetched r{}: {}", f.revision, f.xml);
    let (h1, p1, last) = (id_of(&f.xml, "节"), id_of(&f.xml, "一"), id_of(&f.xml, "末"));
    let callout = f.xml.split("<callout id=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    let ops = vec![
        Op::Insert { at: Anchor::End(doc.into()), xml: "<ul><li>甲<ul><li>乙</li></ul></li></ul>".into() },
        Op::Insert { at: Anchor::After(h1.clone()), xml: "<p>插入</p>".into() },
        Op::EditText { block: p1.clone(), xml: "<b>一</b>改<span text-color=\"red\">红</span>".into() },
        Op::SetAttrs { block: p1.clone(), attrs: vec![("align".into(), "center".into())] },
        Op::Insert { at: Anchor::Start(callout.clone()), xml: "<p>头里</p>".into() },
        Op::Replace { first: last.clone(), last: last.clone(), xml: "<p>换末</p>".into() },
        Op::Move { to: Anchor::Start(doc.into()), blocks: vec![p1.clone()] },
    ];
    let got = d.apply(doc, f.revision, &ops, &uuid::Uuid::new_v4().to_string()).unwrap();
    eprintln!("applied: r{} new {:?} warnings {:?}", got.revision, got.new_blocks, got.warnings);
    assert_eq!(got.new_blocks.len(), 4);
    assert_eq!(got.new_blocks[0].len(), 2, "both list items");
    let g = d.fetch(doc).unwrap();
    eprintln!("after r{}: {}", g.revision, g.xml);
    assert_eq!(g.revision, got.revision);
    assert!(g.xml.contains(&format!("<p id=\"{p1}\" align=\"center\"><b>一</b>改<span")), "text edited in place, id kept");
    let body = g.xml.split("</title>").nth(1).unwrap();
    assert!(body.starts_with(&format!("<p id=\"{p1}\"")), "moved to the top: {body}");
    assert!(g.xml.contains(&format!("<callout id=\"{callout}\"")) && g.xml.find(">头里<").unwrap() < g.xml.find(">里<").unwrap());
    assert!(g.xml.contains(">换末<") && !g.xml.contains(&last));
    assert!(g.xml.find(">插入<").unwrap() > g.xml.find(">节<").unwrap());
    assert_eq!(d.apply(doc, f.revision, &[Op::Delete { first: h1.clone(), last: h1.clone() }], &uuid::Uuid::new_v4().to_string()), Err(Error::Rejected), "an old base is refused");
    let new = &got.new_blocks[0];
    let after = d.apply(doc, g.revision, &[Op::Delete { first: new[0].clone(), last: new[0].clone() }, Op::Move { to: Anchor::End(doc.into()), blocks: vec![h1.clone()] }], &uuid::Uuid::new_v4().to_string()).unwrap();
    let k = d.fetch(doc).unwrap();
    assert!(!k.xml.contains(">甲") && k.xml.trim_end().ends_with(&format!("<h1 id=\"{h1}\">节</h1>")), "{}", k.xml);
    assert_eq!(k.revision, after.revision);
    // An image, all three steps, and back.
    let m = Media::new(api.clone());
    let png = [0x89u8, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 2, 1, 0xa5, 0xd1, 0xa0, 0x6e, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82];
    let (_block, token) = m.insert_image(doc, doc, -1, "dot.png", &png).unwrap();
    assert_eq!(m.download(&token).unwrap(), png);
    assert!(d.fetch(doc).unwrap().xml.contains(&format!("src=\"{token}\"")));
    // Uploads in pushed XML (engine::UPLOAD): empty blocks made, their ids by position, filled after.
    let f = d.fetch(doc).unwrap();
    let xml = "<p>图前</p><img src=\"upload:0\" width=\"100\"/><figure view-type=\"Card\"><source token=\"upload:1\" name=\"a.txt\"/></figure><p>图后</p>";
    let got = d.apply(doc, f.revision, &[Op::Insert { at: Anchor::End(doc.into()), xml: xml.into() }], &uuid::Uuid::new_v4().to_string()).unwrap();
    eprintln!("uploads: {:?} {:?}", got.new_blocks, got.warnings);
    let new = &got.new_blocks[0];
    assert_eq!(new.len(), 4, "one id a block: {new:?}");
    let g = d.fetch(doc).unwrap();
    eprintln!("with empty blocks: {}", g.xml);
    assert!(!g.xml.contains("quiet-upload") && g.xml.find(">图前<").unwrap() < g.xml.find(">图后<").unwrap());
    let img = m.put_image(doc, &new[1], "dot.png", &png).unwrap();
    let file = m.put_file(doc, &new[2], "a.txt", b"hello").unwrap();
    let h = d.fetch(doc).unwrap();
    eprintln!("filled: {}", h.xml);
    assert!(h.xml.contains(&format!("src=\"{img}\"")) && h.xml.contains(&file), "{}", h.xml);
    assert_eq!(block_ids(&h.xml).iter().filter(|i| new.contains(i)).count(), 4, "the same ids after filling");
    // docx v1 with L2's converter: read, and an insert with an upload.
    let v = DocxV1::with_blocks(api.clone());
    let f = v.fetch(doc).unwrap();
    assert!(f.xml.contains(">图后<") && f.xml.contains(&img), "{}", f.xml);
    let got = v.apply(doc, f.revision, &[Op::Insert { at: Anchor::End(doc.into()), xml: "<p>v1 插入</p><img src=\"upload:0\"/>".into() }], &uuid::Uuid::new_v4().to_string()).unwrap();
    assert_eq!(got.new_blocks[0].len(), 2, "{got:?}");
    let img2 = m.put_image(doc, &got.new_blocks[0][1], "dot.png", &png).unwrap();
    let h = d.fetch(doc).unwrap();
    assert!(h.xml.contains(">v1 插入<") && h.xml.contains(&img2), "{}", h.xml);
    // The wiki: a node, a child, renamed, moved, listed, deleted.
    let t = Tree::new(api.clone());
    let root = Parent::Wiki { space: TEST_SPACE.into(), node: String::new() };
    let top = t.create(&root, "", "Quiet L1 节点（可删）").unwrap();
    let kid = t.create(&root, &top.token, "Quiet L1 子节点（可删）").unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_eq!(t.children(&root, &top.token).unwrap().iter().map(|n| n.token.clone()).collect::<Vec<_>>(), vec![kid.token.clone()]);
        t.rename(&root, &kid, "Quiet L1 子节点 改（可删）").unwrap();
        t.move_to(&root, &kid, "").unwrap();
        let tops = t.children(&root, "").unwrap();
        let k = tops.iter().find(|n| n.token == kid.token).expect("moved to the top");
        assert_eq!(k.title, "Quiet L1 子节点 改（可删）");
        assert!(t.children(&root, &top.token).unwrap().is_empty());
        let wdoc = d.create(&Parent::Wiki { space: TEST_SPACE.into(), node: top.token.clone() }, "<title>Quiet L1 节点下（可删）</title><p>x</p>").unwrap();
        assert!(t.children(&root, &top.token).unwrap().iter().any(|n| n.obj == wdoc));
        t.delete(&Node { obj: wdoc.clone(), token: wdoc, kind: NodeKind::Docx, ..top.clone() }).unwrap();
    }));
    t.delete(&kid).unwrap();
    t.delete(&top).unwrap();
    if let Err(e) = r { std::panic::resume_unwind(e) }
}

/// The long connection with the test app: `FEISHU_TEST_APP_SECRET` (the keychain's
/// `quiet-feishu-test-app`) and `FEISHU_TEST_TOKEN`. Makes a document, subscribes to it, edits
/// it and waits for Feishu's `drive.file.edit_v1` on the feed.
#[test]
#[ignore]
fn online_events() {
    let Some(api) = online() else { panic!("set FEISHU_TEST_TOKEN") };
    let secret = std::env::var("FEISHU_TEST_APP_SECRET").expect("set FEISHU_TEST_APP_SECRET");
    let app = App { brand: Brand::Feishu, id: "cli_ab9ef251ea789d03".into(), secret: secret.trim().into() };
    let http = crate::remote::UreqHttp::new(None);
    let mut feed = super::events::connect(&http, &app).unwrap();
    let d = DocsAi::new(api.clone());
    let doc = d.create(&Parent::Folder(TEST_FOLDER.into()), "<title>Quiet L1 事件测试（可删）</title><p>一</p>").unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        super::events::subscribe(&api, &doc, "docx").unwrap();
        assert!(super::events::subscribed(&api, &doc, "docx").unwrap());
        let f = d.fetch(&doc).unwrap();
        d.apply(&doc, f.revision, &[Op::Insert { at: Anchor::End(doc.clone()), xml: "<p>二</p>".into() }], &uuid::Uuid::new_v4().to_string()).unwrap();
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(90) {
            if let Some(e) = feed.read().unwrap() {
                eprintln!("event {:?} {} {} by {:?}", e.kind, e.token, e.file_type, e.by);
                if e.token == doc && e.kind == Kind::Edited {
                    // FEISHU_RECORD=DIR: the frame kept as tests/fixtures/feishu/event_edit.frame (ids made up after).
                    if let (Ok(dir), Some(raw)) = (std::env::var("FEISHU_RECORD"), super::events::RAW.lock().unwrap().clone()) { std::fs::write(format!("{dir}/event_edit.frame"), raw).unwrap() }
                    return
                }
            }
        }
        panic!("no edit event within 90 s");
    }));
    let _ = super::events::unsubscribe(&api, &doc, "docx");
    Tree::new(api).delete(&Node { token: doc.clone(), obj: doc, kind: NodeKind::Docx, title: String::new(), parent: String::new(), has_child: false, edited: 0, url: String::new() }).unwrap();
    feed.close();
    if let Err(e) = r { std::panic::resume_unwind(e) }
}

#[test]
fn uploads_marked() {
    let x = "<p>a</p><img src=\"upload:0\" width=\"3\"/><img src=\"tok\"/><figure view-type=\"Card\"><source token=\"upload:1\" name=\"a b.txt\"/></figure><figure view-type=\"Card\"><source token=\"boxcn\" name=\"c\"/></figure><p>x <source token=\"upload:9\"/></p><source token=\"upload:2\"/>";
    let (m, ups) = mark_uploads(x);
    assert_eq!(ups, vec![Upload { n: 0, image: true }, Upload { n: 1, image: false }, Upload { n: 2, image: false }]);
    assert_eq!(m.matches("quiet-upload:").count(), 3);
    assert!(m.contains("<img src=\"tok\"/>") && m.contains("<source token=\"boxcn\"") && m.contains("<p>x <source token=\"upload:9\"/></p>"), "{m}");
    assert!(m.starts_with("<p>a</p><p>\u{2063}quiet-upload:0</p><img"));
    // An attachment is its figure: the file block inside isn't one of the document's blocks.
    assert_eq!(block_ids("<title id=\"d\">t</title><figure id=\"v\" view-type=\"Card\"><source id=\"f\" size=\"1\"/></figure><p id=\"p\">x</p>"), vec!["d", "v", "p"]);
}

// ------------------------------------------------------------ L9: whiteboards and events, recorded

#[test]
fn a_whiteboard_as_feishu_answers_comes_down_and_edits_go_back() {
    use super::board::{self, Boards, FeishuBoard};
    let (h, _, api) = setup();
    let wb = Boards { api };
    h.on("GET https://open.feishu.cn/open-apis/board/v1/whiteboards/WB/nodes", ok(fixture("board_nodes")));
    let local = crate::whiteboard::Board::default();
    let s = board::sync(&wb, &local, &board::State::new("WB"), &board::Options { user: "ou_test", assets: None, now: 1, token: "t" }).unwrap();
    assert!(s.changed && s.pushed == 0, "{:?}", s.losses);
    let (texts, scene) = (s.board.plain_text(), s.board.scene_json());
    for t in ["方框", "文字", "便签"] { assert!(texts.contains(t), "{t} in {texts}") }
    assert!(scene.contains("\"type\":\"arrow\""), "the connector is an arrow");
    // Writes: Feishu's ids in order, a merged PUT, and a delete the test app may not do.
    h.on("POST https://open.feishu.cn/open-apis/board/v1/whiteboards/WB/nodes?client_token=quiet-x", ok(fixture("board_create")));
    assert_eq!(wb.create("WB", &[json!({}), json!({}), json!({}), json!({})], false, "x").unwrap(), ["o1:1", "a1:1", "c1:1", "w1:1"]);
    h.on("POST", ok(fixture("board_create")));
    assert!(wb.create("WB", &[json!({})], false, "y").is_err(), "fewer ids than nodes is an error");
    h.on("PUT https://open.feishu.cn/open-apis/board/v1/whiteboards/WB/nodes/o1%3A1", ok(fixture("board_update")));
    wb.update("WB", "o1:1", &json!({ "node": { "type": "composite_shape", "x": 50 } })).unwrap();
    h.on("DELETE", status(400, fixture("board_delete_denied")));
    assert!(matches!(wb.delete("WB", &["o1:1".into()]), Err(Error::Auth(_))));
    h.done();
    // In the document the board is a token Quiet keeps as it is.
    let xml = fixture("board_docs_ai_fetch")["data"]["document"]["content"].as_str().unwrap().to_string();
    assert!(xml.contains("<whiteboard") && super::lens::from_feishu(&xml).is_ok(), "{xml}");
}

#[test]
fn an_edit_event_as_feishu_sends_it() {
    let raw = std::fs::read(format!("{}/tests/fixtures/feishu/event_edit.frame", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let f = Frame::decode(&raw).unwrap();
    assert_eq!((f.method, f.header("type"), f.header("sum")), (1, Some("event"), Some("1")));
    let e = parse_event(&f.payload).unwrap();
    assert_eq!((e.kind, e.token.as_str(), e.file_type.as_str()), (Kind::Edited, "XO9AdlvAso8G3MxWMPVc21EPnje", "docx"));
    assert_eq!(e.by, ["ou_test"]);
    assert!(e.at > 1_700_000_000);
    // Written again it reads the same (what the feed answers is this frame with its code).
    assert_eq!(Frame::decode(&f.encode()).unwrap().payload, f.payload);
    // The address of the feed, and how often to ping it.
    let h = Arc::new(FakeHttp::default());
    h.on("POST https://open.feishu.cn/callback/ws/endpoint", ok(fixture("event_endpoint")));
    let (url, every) = super::events::endpoint(&*h, &App { brand: Brand::Feishu, id: "cli_x".into(), secret: "s".into() }).unwrap();
    assert!(url.starts_with("wss://") && url.contains("service_id=33554678"), "{url}");
    assert_eq!(every, Duration::from_secs(90));
    assert_eq!(h.body(0)["AppID"], "cli_x");
}

#[test]
fn a_wiki_node_with_2000_children_says_so() {
    let (h, _c, a) = setup();
    h.on("POST", status(400, json!({ "code": 131003, "msg": "out of limit: The number of single-layer nodes in space has reached the upper limit" })));
    let e = a.call(&Call::new("POST", "/wiki/v2/spaces/1/nodes", Class::Wiki)).unwrap_err();
    assert!(matches!(&e, Error::Other(m) if m.starts_with("Feishu 131003:") && m.contains("2,000")), "{e:?}");
}

#[test]
fn a_sign_in_from_before_a_scope_was_asked_for_says_what_it_lacks() {
    // a grant from a version that didn't ask for 多维表格: tables wait, the sign-in still stands
    let old = auth::SCOPES.replace(" bitable:app", "");
    assert_eq!(auth::lacking(&old), vec!["bitable:app"]);
    assert!(auth::lacking(auth::SCOPES).is_empty());
    assert!(auth::lacking("").is_empty(), "Feishu said nothing: nothing known to be missing");
    assert!(auth::is_scope(&Error::Auth("Feishu 99991679: Unauthorized … [bitable:app:readonly, bitable:app]".into())));
    assert!(!auth::is_scope(&Error::Auth("Feishu 99991677: token expired".into())));
}

#[test]
fn signing_out_keeps_which_app_quiet_made_so_connecting_again_reuses_it() {
    let dir = std::env::temp_dir().join(format!("quiet-feishu-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let home = super::local::Home::at(&dir);
    assert_eq!(home.registered(Brand::Feishu), None);
    home.set_account(Some(&link())).unwrap();
    home.forget(&link()).unwrap();
    assert!(home.account().is_none());
    assert_eq!(home.registered(Brand::Feishu).as_deref(), Some("cli_x"));
    assert_eq!(home.registered(Brand::Lark), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_document_over_feishus_blocks_per_command_goes_in_pieces_in_order() {
    let one = "<p>甲<b>乙</b></p>";
    assert_eq!(pieces(one), vec![one]);
    let big: String = (0..PIECE * 2).map(|i| format!("<ul><li>{i}</li></ul>\n")).collect();
    let ps = pieces(&big);
    assert!(ps.len() >= 4 && ps.iter().all(|p| p.matches('<').count() / 2 <= PIECE), "{}", ps.len());
    assert_eq!(ps.concat().replace('\n', ""), big.replace('\n', ""));
    assert!(ps[0].starts_with("<ul><li>0</li>") && ps.last().unwrap().ends_with("</ul>"));
    let img = format!("<p>a</p>{}<img src=\"x\"/>", "<p>b</p>".repeat(PIECE));
    assert!(pieces(&img).last().unwrap().ends_with("<img src=\"x\"/>"));
}

#[test]
fn a_cleared_text_goes_as_one_empty_run() {
    let (_, req, _) = super::doc::v1_request(&Op::EditText { block: "b1".into(), xml: String::new() }).unwrap().unwrap();
    assert_eq!(req["update_text_elements"]["elements"], json!([{ "text_run": { "content": "" } }]));
}
