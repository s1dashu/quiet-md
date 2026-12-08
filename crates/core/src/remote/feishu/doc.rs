//! [`FeishuDoc`] over Feishu's two document APIs (docs/design/feishu-sync.md §2.1, §4.3, §8.2).
//!
//! - [`DocsAi`]: `docs_ai` reads and writes Feishu's document XML, block ids and all (`fetch`,
//!   `PUT` with `block_insert_after` / `block_replace` / `block_delete` / `block_move_after`,
//!   `POST` to make one). Text-only edits and a block's own attributes go through docx v1's
//!   `batch_update` instead, which keeps the block's id and its comments (§8.2 #3, #5).
//! - [`DocxV1`]: the public block API only, for where `docs_ai` is closed. Its block JSON ⇄
//!   XML conversion is L2's (`feishu::blockjson`) and plugs in as a [`BlockJson`].
//!
//! Neither API refuses an edit made against an older revision (§8.2 #4): `apply` reads the
//! revision first and gives [`Error::Rejected`] when it isn't `base`.
//!
//! Neither tells which ids the blocks it made got (`docs_ai` answers with the revision only),
//! so [`DocsAi::apply`] reads the document after each insert and gives the ids that weren't
//! there before, in document order — every block's, nested ones too, as a pre-order walk of
//! the inserted XML meets them.

use super::api::{Api, Call, Class, s};
use super::{Anchor, Applied, BlockId, Error, FeishuDoc, Fetched, Op, Parent, Result, Revision};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

/// Every block's `id="…"` in `xml`, in document order (the title's, the document id, first).
/// An attachment is its `<figure>` (Feishu's view block): the `<source>` in it, the file block
/// proper, is part of it, as the reader has it.
pub fn block_ids(xml: &str) -> Vec<BlockId> {
    let mut r = Reader::from_str(xml);
    let (mut out, mut figure) = (vec![], 0usize);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"figure" => { figure += 1; if let Some(id) = attr(&e, "id") { out.push(id) } }
            Ok(Event::End(e)) if e.name().as_ref() == b"figure" => figure = figure.saturating_sub(1),
            Ok(Event::Start(e) | Event::Empty(e)) if figure > 0 && e.name().as_ref() == b"source" => {}
            Ok(Event::Start(e) | Event::Empty(e)) => if let Some(id) = attr(&e, "id") { out.push(id) },
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.as_ref() == name.as_bytes()).and_then(|a| a.unescape_value().ok()).map(|v| v.into_owned())
}

/// The text of `xml`'s `<title>`, if it has one.
/// One `docs_ai` command takes at most 5,000 blocks (12320002 DOC_OPERATION_BLOCK_LIMIT): `xml`'s
/// top-level elements in runs of at most [`PIECE`] tags (every tag counted, inline ones too, so a
/// run is never over); a single element bigger than that stays whole.
pub fn pieces(xml: &str) -> Vec<&str> {
    let b = xml.as_bytes();
    let (mut out, mut start, mut depth, mut tags, mut i) = (vec![], 0usize, 0i32, 0usize, 0usize);
    while i < b.len() {
        if b[i] != b'<' { i += 1; continue }
        let end = match xml[i..].find('>') { Some(e) => i + e, None => break };
        let tag = &xml[i + 1..end];
        if tag.starts_with('/') { depth -= 1 }
        else if !tag.starts_with('!') && !tag.starts_with('?') {
            if depth == 0 && tags >= PIECE && i > start { out.push(xml[start..i].trim()); start = i; tags = 0 }
            tags += 1;
            if !tag.ends_with('/') { depth += 1 }
        }
        i = end + 1;
    }
    let last = xml[start..].trim();
    if !last.is_empty() || out.is_empty() { out.push(last) }
    out
}
pub const PIECE: usize = 3000;

pub fn title_of(xml: &str) -> Option<String> {
    let mut r = Reader::from_str(xml);
    let (mut inside, mut t) = (false, String::new());
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"title" => inside = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"title" => return Some(t),
            Ok(Event::Text(x)) if inside => t.push_str(&x.unescape().unwrap_or_default()),
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// `xml` without its `<title>…</title>` (a document's body, to insert under a new one).
pub fn body_of(xml: &str) -> &str {
    match (xml.find("<title"), xml.find("</title>")) { (Some(a), Some(b)) if a < b && xml[..a].trim().is_empty() => &xml[b + 8..], _ => xml }
}

// ------------------------------------------------------------ inline XML → docx v1 text elements

/// docx v1 font colours (`text_color`).
const TEXT_COLORS: &[&str] = &["red", "orange", "yellow", "green", "blue", "purple", "gray"];
/// docx v1 highlight colours (`background_color`): the light ones 1–7, the strong ones 8–14 (§8.2: 3 reads back as light yellow).
const BG_COLORS: &[&str] = &["light-red", "light-orange", "light-yellow", "light-green", "light-blue", "light-purple", "light-gray", "red", "orange", "yellow", "green", "blue", "purple", "gray"];

fn color(list: &[&str], name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_lowercase().replace("grey", "gray");
    let n = n.strip_prefix("medium-").unwrap_or(&n);
    list.iter().position(|c| *c == n).map(|i| i as u32 + 1)
}

#[derive(Clone, Default)]
struct Style { bold: bool, italic: bool, underline: bool, strike: bool, code: bool, link: Option<String>, text: Option<u32>, bg: Option<u32> }

impl Style {
    fn json(&self) -> Value {
        let mut m = serde_json::Map::new();
        for (k, on) in [("bold", self.bold), ("italic", self.italic), ("underline", self.underline), ("strikethrough", self.strike), ("inline_code", self.code)] { if on { m.insert(k.into(), true.into()); } }
        if let Some(u) = &self.link { m.insert("link".into(), json!({ "url": super::api::enc(u) })); }
        if let Some(c) = self.text { m.insert("text_color".into(), c.into()); }
        if let Some(c) = self.bg { m.insert("background_color".into(), c.into()); }
        Value::Object(m)
    }
}

/// A block's inline Feishu XML (what goes between its tags: `<b>`, `<em>`, `<u>`, `<del>`,
/// `<code>`, `<a href>`, `<span text-color background-color>`, `<latex>`, `<br/>`, `<cite
/// type="user|doc">`) as docx v1 text elements; what it can't say goes as its text, named in the warnings.
pub fn inline_elements(xml: &str) -> (Vec<Value>, Vec<String>) {
    let mut r = Reader::from_str(xml);
    r.config_mut().trim_text(false);
    let (mut out, mut warn) = (Vec::<Value>::new(), Vec::<String>::new());
    let mut stack: Vec<(Vec<u8>, Style)> = vec![];
    let mut latex: Option<String> = None;
    let cur = |stack: &Vec<(Vec<u8>, Style)>| stack.last().map(|s| s.1.clone()).unwrap_or_default();
    let push = |out: &mut Vec<Value>, text: &str, st: &Style| {
        if text.is_empty() { return }
        let style = st.json();
        if let Some(last) = out.last_mut() && last["text_run"]["text_element_style"] == style && let Some(c) = last["text_run"]["content"].as_str() {
            let c = format!("{c}{text}"); last["text_run"]["content"] = c.into(); return
        }
        out.push(json!({ "text_run": { "content": text, "text_element_style": style } }));
    };
    loop {
        let ev = match r.read_event() { Ok(e) => e, Err(e) => { warn.push(format!("unreadable inline XML: {e}")); break } };
        match ev {
            Event::Start(e) => {
                let name = e.name().as_ref().to_vec();
                let mut st = cur(&stack);
                match name.as_slice() {
                    b"b" | b"strong" => st.bold = true,
                    b"em" | b"i" => st.italic = true,
                    b"u" => st.underline = true,
                    b"del" | b"s" => st.strike = true,
                    b"code" => st.code = true,
                    b"a" => st.link = attr(&e, "href"),
                    b"span" => {
                        if let Some(c) = attr(&e, "text-color") { st.text = color(TEXT_COLORS, &c).or_else(|| { warn.push(format!("text colour {c} kept out")); None }) }
                        if let Some(c) = attr(&e, "background-color") { st.bg = color(BG_COLORS, &c).or_else(|| { warn.push(format!("highlight {c} kept out")); None }) }
                    }
                    b"latex" => latex = Some(String::new()),
                    b"cite" => if let Some(v) = cite(&e) { out.push(v) },
                    other => warn.push(format!("<{}> kept as its text", String::from_utf8_lossy(other))),
                }
                stack.push((name, st));
            }
            Event::Empty(e) => match e.name().as_ref() {
                b"br" => push(&mut out, "\n", &cur(&stack)),
                b"cite" => if let Some(v) = cite(&e) { out.push(v) } else { warn.push("an unknown <cite/> kept out".into()) },
                b"latex" => {}
                other => warn.push(format!("<{}/> kept out", String::from_utf8_lossy(other))),
            },
            Event::End(e) => {
                if e.name().as_ref() == b"latex" && let Some(t) = latex.take() { out.push(json!({ "equation": { "content": t } })) }
                stack.pop();
            }
            Event::Text(t) => {
                let t = t.unescape().map(|c| c.into_owned()).unwrap_or_default();
                if stack.last().is_some_and(|s| s.0 == b"cite") { continue }
                match &mut latex { Some(l) => l.push_str(&t), None => push(&mut out, &t, &cur(&stack)) }
            }
            Event::CData(t) => push(&mut out, &String::from_utf8_lossy(&t), &cur(&stack)),
            Event::Eof => break,
            _ => {}
        }
    }
    (out, warn)
}

/// `<cite type="user" user-id>` / `<cite type="doc" token>` as a mention.
fn cite(e: &BytesStart) -> Option<Value> {
    match attr(e, "type").as_deref() {
        Some("user") => Some(json!({ "mention_user": { "user_id": attr(e, "user-id").or_else(|| attr(e, "id"))? } })),
        Some("doc") => {
            let token = attr(e, "token").or_else(|| attr(e, "doc-id"))?;
            let mut v = json!({ "mention_doc": { "token": token, "obj_type": 22 } });
            if let Some(u) = attr(e, "href").or_else(|| attr(e, "url")) { v["mention_doc"]["url"] = super::api::enc(&u).into() }
            Some(v)
        }
        _ => None,
    }
}

// ------------------------------------------------------------ a block's attributes → docx v1

/// Feishu's code languages as docx v1 numbers them (`style.language`).
const LANGS: &[&str] = &["plaintext", "abap", "ada", "apache", "apex", "assembly", "bash", "csharp", "c++", "c", "cobol", "css", "coffeescript", "d", "dart", "delphi", "django", "dockerfile", "erlang", "fortran", "foxpro", "go", "groovy", "html", "htmlbars", "http", "haskell", "json", "java", "javascript", "julia", "kotlin", "latex", "lisp", "logo", "lua", "matlab", "makefile", "markdown", "nginx", "objective-c", "openedgeabl", "php", "perl", "postscript", "powershell", "prolog", "protobuf", "python", "r", "rpg", "ruby", "rust", "sas", "scss", "sql", "scala", "scheme", "scratch", "shell", "swift", "thrift", "typescript", "vbscript", "visualbasic", "xml", "yaml", "cmake", "diff", "gherkin", "graphql", "glsl", "properties", "solidity", "toml"];

fn lang(name: &str) -> Option<u32> {
    let n = name.trim().to_ascii_lowercase().replace([' ', '_'], "");
    let n = match n.as_str() { "text" | "plain" | "" => "plaintext", "cpp" => "c++", "cs" | "c#" => "csharp", "js" => "javascript", "ts" => "typescript", "py" => "python", "rb" => "ruby", "sh" | "zsh" => "shell", "yml" => "yaml", "objc" => "objective-c", "md" => "markdown", "golang" => "go", "kt" => "kotlin", x => x };
    LANGS.iter().position(|l| *l == n).map(|i| i as u32 + 1)
}

/// docx v1's block backgrounds (`style.background_color`).
fn block_bg(name: &str) -> Option<&'static str> {
    Some(match name.trim() {
        "light-gray" | "light-grey" => "LightGrayBackground", "light-red" => "LightRedBackground", "light-orange" => "LightOrangeBackground",
        "light-yellow" => "LightYellowBackground", "light-green" => "LightGreenBackground", "light-blue" => "LightBlueBackground", "light-purple" => "LightPurpleBackground",
        "pale-gray" | "pale-grey" => "PaleGrayBackground", "gray" | "grey" => "DarkGrayBackground", "red" => "DarkRedBackground", "orange" => "DarkOrangeBackground",
        "yellow" => "DarkYellowBackground", "green" => "DarkGreenBackground", "blue" => "DarkBlueBackground", "purple" => "DarkPurpleBackground",
        _ => return None,
    })
}

/// Whether [`Op::SetAttrs`] can set `name` in place (else the engine replaces the block).
pub fn settable(name: &str) -> bool { matches!(name, "align" | "done" | "folded" | "lang" | "wrap" | "background-color") }

/// A block's attributes as one docx v1 `update_text_style` request; an attribute (or value) it
/// can't set gives an error naming it, for the engine to replace the block instead.
pub fn style_request(block: &str, attrs: &[(String, String)]) -> Result<Value> {
    let (mut style, mut fields) = (serde_json::Map::new(), vec![]);
    let bad = |k: &str, v: &str| Error::Other(format!("Feishu can't set {k}=\"{v}\" in place"));
    let yes = |v: &str| matches!(v, "true" | "1" | "yes");
    for (k, v) in attrs {
        let (field, value): (u32, Value) = match k.as_str() {
            "align" => (1, match v.as_str() { "left" | "" => 1, "center" => 2, "right" => 3, _ => return Err(bad(k, v)) }.into()),
            "done" => (2, yes(v).into()),
            "folded" => (3, yes(v).into()),
            "lang" => (4, lang(v).ok_or_else(|| bad(k, v))?.into()),
            "wrap" => (5, yes(v).into()),
            "background-color" => (6, if v.is_empty() { Value::Null } else { block_bg(v).ok_or_else(|| bad(k, v))?.into() }),
            _ => return Err(bad(k, v)),
        };
        let key = ["align", "done", "folded", "language", "wrap", "background_color"][field as usize - 1];
        style.insert(key.into(), value);
        fields.push(field);
    }
    Ok(json!({ "block_id": block, "update_text_style": { "style": style, "fields": fields } }))
}

/// docx v1 `batch_update` requests for the text and attribute ops, with their warnings; None for other ops.
pub(super) fn v1_request(op: &Op) -> Option<Result<(String, Value, Vec<String>)>> {
    match op {
        Op::EditText { block, xml } => {
            let (mut els, warn) = inline_elements(xml);
            // a text cleared: Feishu wants at least one element (99992402), an empty run clears it
            if els.is_empty() { els.push(json!({ "text_run": { "content": "" } })) }
            Some(Ok((block.clone(), json!({ "block_id": block, "update_text_elements": { "elements": els } }), warn)))
        }
        Op::SetAttrs { block, attrs } => Some(style_request(block, attrs).map(|r| (block.clone(), r, vec![]))),
        _ => None,
    }
}

/// The docx v1 `client_token`s of one [`FeishuDoc::apply`]: the n-th write's made from the
/// apply's token and n, shaped as a UUID, so the same apply sent again repeats them all.
pub struct Seq { token: String, n: std::cell::Cell<u32> }

impl Seq {
    pub fn new(token: &str) -> Seq { Seq { token: token.into(), n: std::cell::Cell::new(0) } }
    pub fn next(&self) -> String {
        use sha2::Digest;
        let n = self.n.get();
        self.n.set(n + 1);
        let h = sha2::Sha256::digest(format!("{}\u{0}{n}", self.token).as_bytes());
        let x: String = h[..16].iter().map(|b| format!("{b:02x}")).collect();
        format!("{}-{}-{}-{}-{}", &x[..8], &x[8..12], &x[12..16], &x[16..20], &x[20..32])
    }
}

/// Successful applies remembered by document and token (the newest few hundred), for a retry to get them again.
#[derive(Default)]
pub struct Done(std::sync::Mutex<std::collections::VecDeque<(String, Applied)>>);

impl Done {
    fn get(&self, key: &str) -> Option<Applied> { self.0.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| k == key).map(|(_, a)| a.clone()) }
    fn put(&self, key: String, a: &Applied) {
        let mut d = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if d.len() >= 256 { d.pop_front(); }
        d.push_back((key, a.clone()));
    }
}

/// docx v1's revision of a document (`GET /docx/v1/documents/:id`).
fn v1_revision(api: &Api, doc: &str) -> Result<Revision> {
    let d = api.call(&Call::get(format!("/docx/v1/documents/{doc}"), Class::Read))?;
    d["document"]["revision_id"].as_i64().ok_or_else(|| Error::Other("Feishu sent no revision".into()))
}

/// One docx v1 `batch_update` (at most 200 blocks, each once); the revision after.
fn v1_batch(api: &Api, doc: &str, requests: Vec<Value>, seq: &Seq) -> Result<Revision> {
    let d = api.call(&Call::new("PATCH", format!("/docx/v1/documents/{doc}/blocks/batch_update"), Class::Write).doc(doc).q("document_revision_id", -1).client_token_is(&seq.next()).json(json!({ "requests": requests })))?;
    Ok(d["document_revision_id"].as_i64().unwrap_or(0))
}

/// An empty text block made first or last under `parent` (docx v1), to anchor `docs_ai`'s
/// "after this block" at the start or end of a container it has no anchor for.
fn v1_placeholder(api: &Api, doc: &str, parent: &str, last: bool, seq: &Seq) -> Result<BlockId> {
    let d = api.call(&Call::post(format!("/docx/v1/documents/{doc}/blocks/{parent}/children"), Class::Write).doc(doc).q("document_revision_id", -1).client_token_is(&seq.next())
        .json(json!({ "children": [{ "block_type": 2, "text": { "elements": [{ "text_run": { "content": "" } }] } }], "index": if last { -1 } else { 0 } })))?;
    Ok(s(&d["children"][0], "block_id"))
}

/// A block as docx v1 has it.
fn v1_block(api: &Api, doc: &str, id: &str) -> Result<Value> {
    let mut d = api.call(&Call::get(format!("/docx/v1/documents/{doc}/blocks/{id}"), Class::Read))?;
    Ok(d["block"].take())
}

/// (parent, index of `id` among its children).
fn v1_place(api: &Api, doc: &str, id: &str) -> Result<(String, i64)> {
    let parent = s(&v1_block(api, doc, id)?, "parent_id");
    if parent.is_empty() { return Err(Error::Other("the document's own block has no place".into())) }
    let kids = v1_block(api, doc, &parent)?["children"].as_array().cloned().unwrap_or_default();
    let i = kids.iter().position(|k| k.as_str() == Some(id)).ok_or(Error::Rejected)?;
    Ok((parent, i as i64))
}

// ------------------------------------------------------------ uploads (engine::UPLOAD)

/// What `docs_ai` gets in place of an upload's `<img>` / `<figure>`: a paragraph of this and the
/// number, swapped afterwards for the empty block (docs_ai can't make an image without its file).
const MARK: &str = "\u{2063}quiet-upload:";

/// An upload in pushed XML: its number and whether it's an image (else an attachment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Upload { pub n: usize, pub image: bool }

/// `xml` with each upload's `<img src="upload:N"…/>` and `<figure><source token="upload:N"…/></figure>`
/// (or bare block `<source>`) turned into a marked paragraph; the uploads, in order.
pub fn mark_uploads(xml: &str) -> (String, Vec<Upload>) {
    let up = |e: &BytesStart, key: &str| attr(e, key).and_then(|v| v.strip_prefix(super::engine::UPLOAD).and_then(|n| n.parse().ok()));
    let mut r = Reader::from_str(xml);
    let (mut out, mut ups, mut last) = (String::new(), vec![], 0usize);
    // An open `<figure>`: where it started; and the upload found in it.
    let mut figure: Option<(usize, Option<usize>)> = None;
    let mut depth = 0usize;
    loop {
        let start = r.buffer_position() as usize;
        let ev = r.read_event();
        let end = r.buffer_position() as usize;
        match ev {
            Ok(Event::Empty(e)) if e.name().as_ref() == b"img" && figure.is_none() => {
                if let Some(n) = up(&e, "src") {
                    out.push_str(&xml[last..start]);
                    out.push_str(&format!("<p>{MARK}{n}</p>"));
                    ups.push(Upload { n, image: true });
                    last = end;
                }
            }
            Ok(Event::Start(e)) if e.name().as_ref() == b"figure" => figure = Some((start, None)),
            Ok(Event::Empty(e)) if e.name().as_ref() == b"source" => {
                if let Some(n) = up(&e, "token") {
                    match &mut figure { Some((_, f)) => *f = Some(n), None if depth == 0 => {
                        out.push_str(&xml[last..start]);
                        out.push_str(&format!("<p>{MARK}{n}</p>"));
                        ups.push(Upload { n, image: false });
                        last = end;
                    } None => {} }
                }
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"figure" => {
                if let Some((at, Some(n))) = figure.take() {
                    out.push_str(&xml[last..at]);
                    out.push_str(&format!("<p>{MARK}{n}</p>"));
                    ups.push(Upload { n, image: false });
                    last = end;
                }
            }
            Ok(Event::Start(e)) if e.name().as_ref() == b"p" => depth += 1,
            Ok(Event::End(e)) if e.name().as_ref() == b"p" => depth = depth.saturating_sub(1),
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out.push_str(&xml[last..]);
    (out, ups)
}

/// The ids of the marked paragraphs in fetched XML, by upload number.
fn marked(xml: &str) -> std::collections::HashMap<usize, BlockId> {
    let mut r = Reader::from_str(xml);
    let (mut out, mut id) = (std::collections::HashMap::new(), None::<String>);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => id = attr(&e, "id").or(id),
            Ok(Event::Text(x)) => if let (Some(i), Ok(t)) = (&id, x.unescape()) && let Some(n) = t.trim().strip_prefix(MARK).and_then(|n| n.parse().ok()) { out.insert(n, i.clone()); },
            Ok(Event::End(_)) => id = None,
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// The empty image (27) or attachment (23) block made at `index` under `parent`; its id (an
/// attachment's view block, which Feishu wraps it in: [`super::media::Media::put_file`] takes either).
fn v1_empty(api: &Api, doc: &str, parent: &str, index: i64, image: bool, seq: &Seq) -> Result<BlockId> {
    let block = if image { json!({ "block_type": 27, "image": {} }) } else { json!({ "block_type": 23, "file": { "token": "" } }) };
    let d = api.call(&Call::post(format!("/docx/v1/documents/{doc}/blocks/{parent}/children"), Class::Write).doc(doc).q("document_revision_id", -1).client_token_is(&seq.next())
        .json(json!({ "children": [block], "index": index })))?;
    let c = &d["children"][0];
    let id = s(c, "block_id");
    if id.is_empty() { return Err(Error::Other("Feishu made no block".into())) }
    Ok(id)
}

/// Each marked paragraph in `xml` (as fetched) swapped for its empty block, in its place.
fn swap_marks(api: &Api, doc: &str, xml: &str, ups: &[Upload], seq: &Seq) -> Result<()> {
    let at = marked(xml);
    for u in ups {
        let Some(m) = at.get(&u.n) else { return Err(Error::Other(format!("Feishu lost the place for upload {}", u.n))) };
        let (parent, i) = v1_place(api, doc, m)?;
        v1_empty(api, doc, &parent, i, u.image, seq)?;
        api.call(&Call::new("DELETE", format!("/docx/v1/documents/{doc}/blocks/{parent}/children/batch_delete"), Class::Write).doc(doc).q("document_revision_id", -1).client_token_is(&seq.next())
            .json(json!({ "start_index": i + 1, "end_index": i + 2 })))?;
    }
    Ok(())
}

/// Runs a document's ops one by one, the text and attribute ones gathered into docx v1 batches.
struct Run<'a> { api: &'a Api, doc: &'a str, applied: Applied, batch: Vec<Value>, batched: HashSet<String>, seq: &'a Seq }

impl Run<'_> {
    fn flush(&mut self) -> Result<()> {
        if self.batch.is_empty() { return Ok(()) }
        let r = v1_batch(self.api, self.doc, std::mem::take(&mut self.batch), self.seq)?;
        self.batched.clear();
        self.applied.revision = self.applied.revision.max(r);
        Ok(())
    }
    /// Queues a v1 op (flushing first when the block is in the batch already or it is full).
    fn queue(&mut self, op: &Op) -> Result<bool> {
        let Some(r) = v1_request(op) else { return Ok(false) };
        let (block, req, warn) = r?;
        if self.batched.contains(&block) || self.batch.len() >= 200 { self.flush()? }
        self.batched.insert(block);
        self.batch.push(req);
        self.applied.warnings.extend(warn);
        Ok(true)
    }
}

// ------------------------------------------------------------ docs_ai

/// [`FeishuDoc`] over `docs_ai` (with docx v1 for text and attributes).
pub struct DocsAi {
    pub api: Arc<Api>,
    /// Ask for the style attributes (`export_style_attrs`): without them Feishu leaves out
    /// alignment and text colours it set through docx v1, and sync would take them for gone. On by default.
    pub styles: bool,
    done: Done,
}

impl DocsAi {
    pub fn new(api: Arc<Api>) -> DocsAi { DocsAi { api, styles: true, done: Done::default() } }

    /// The document at `revision` (None: the latest).
    pub fn fetch_at(&self, doc: &str, revision: Option<Revision>) -> Result<Fetched> {
        let mut body = json!({ "format": "xml", "export_option": { "export_block_id": true, "export_style_attrs": self.styles } });
        if let Some(r) = revision { body["revision_id"] = r.into() }
        let d = self.api.call(&Call::post(format!("/docs_ai/v1/documents/{doc}/fetch"), Class::Read).json(body).repeatable())?;
        let d = &d["document"];
        Ok(Fetched { revision: d["revision_id"].as_i64().unwrap_or(0), xml: s(d, "content") })
    }

    /// One `PUT` command; the revision after and Feishu's warnings. Sent once: `docs_ai` ignores `client_token`.
    fn put(&self, doc: &str, mut body: Value) -> Result<(Revision, Vec<String>)> {
        body["format"] = "xml".into();
        let d = self.api.call(&Call::new("PUT", format!("/docs_ai/v1/documents/{doc}"), Class::Write).doc(doc).json(body))?;
        let warnings: Vec<String> = d["warnings"].as_array().map(|w| w.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
        match d["result"].as_str().unwrap_or("success") {
            // "Instruction produced no document changes": a block it names is gone — the document isn't what the ops were made against.
            "failed" if warnings.iter().any(|w| w.contains("degrade_code=1011")) => Err(Error::Rejected),
            "failed" => Err(Error::Other(format!("Feishu didn't take the edit: {}", warnings.join("; ")))),
            _ => Ok((d["document"]["revision_id"].as_i64().unwrap_or(0), warnings)),
        }
    }

    /// `block_id` for "after `a`"; a container's start or end other than the document's needs a
    /// placeholder block, made here and given back for the caller to delete afterwards.
    fn anchor(&self, doc: &str, a: &Anchor, seq: &Seq) -> Result<(String, Option<BlockId>)> {
        Ok(match a {
            Anchor::After(b) => (b.clone(), None),
            Anchor::Start(p) if p == doc => ("0".into(), None),
            Anchor::End(p) if p == doc => ("-1".into(), None),
            Anchor::Start(p) | Anchor::End(p) => { let ph = v1_placeholder(&self.api, doc, p, matches!(a, Anchor::End(_)), seq)?; (ph.clone(), Some(ph)) }
        })
    }

    fn range(first: &str, last: &str) -> Value {
        if first == last { json!({ "block_id": first }) } else { json!({ "start_block_id": first, "end_block_id": last }) }
    }

    /// `xml` in after block `id`, in [`pieces`] when it is more than one command takes: each after
    /// `id` again, last first, so they end in order (at the end, `-1`, first first).
    fn insert_after(&self, doc: &str, id: &str, xml: &str) -> Result<(Revision, Vec<String>)> {
        let mut ps = pieces(xml);
        if id != "-1" { ps.reverse() }
        let mut r = (0, vec![]);
        for p in ps { let (rev, w) = self.put(doc, json!({ "command": "block_insert_after", "block_id": id, "content": p }))?; r.0 = rev; r.1.extend(w) }
        Ok(r)
    }

    fn command(&self, doc: &str, op: &Op, seq: &Seq) -> Result<(Revision, Vec<String>)> {
        let with = |mut v: Value, extra: Value| { if let (Some(m), Some(e)) = (v.as_object_mut(), extra.as_object()) { m.extend(e.clone()) } v };
        match op {
            Op::Insert { at, xml } => {
                let (id, ph) = self.anchor(doc, at, seq)?;
                let r = self.insert_after(doc, &id, xml)?;
                if let Some(ph) = ph { return self.put(doc, json!({ "command": "block_delete", "block_id": ph })).map(|(rev, _)| (rev, r.1)) }
                Ok(r)
            }
            // Over Feishu's blocks-per-command limit: the new blocks after the old, then the old gone.
            Op::Replace { first, last, xml } if pieces(xml).len() > 1 => {
                let r = self.insert_after(doc, last, xml)?;
                self.put(doc, with(json!({ "command": "block_delete" }), Self::range(first, last))).map(|(rev, _)| (rev, r.1))
            }
            Op::Replace { first, last, xml } => self.put(doc, with(json!({ "command": "block_replace", "content": xml }), Self::range(first, last))),
            Op::Delete { first, last } => self.put(doc, with(json!({ "command": "block_delete" }), Self::range(first, last))),
            Op::Move { to, blocks } => {
                if blocks.is_empty() { return Ok((0, vec![])) }
                let (id, ph) = self.anchor(doc, to, seq)?;
                let r = self.put(doc, json!({ "command": "block_move_after", "block_id": id, "src_block_ids": blocks.join(",") }))?;
                if let Some(ph) = ph { return self.put(doc, json!({ "command": "block_delete", "block_id": ph })).map(|(rev, _)| (rev, r.1)) }
                Ok(r)
            }
            Op::EditText { .. } | Op::SetAttrs { .. } => unreachable!("batched through docx v1"),
        }
    }
}

impl FeishuDoc for DocsAi {
    fn fetch(&self, doc: &str) -> Result<Fetched> { self.fetch_at(doc, None) }

    fn revision(&self, doc: &str) -> Result<Revision> { v1_revision(&self.api, doc) }

    fn apply(&self, doc: &str, base: Revision, ops: &[Op], token: &str) -> Result<Applied> {
        let key = format!("{doc}\u{0}{token}");
        if let Some(a) = self.done.get(&key) { return Ok(a) }
        let seq = Seq::new(token);
        let inserts = ops.iter().any(|o| matches!(o, Op::Insert { .. } | Op::Replace { .. }));
        // The ids there now, to tell the new ones by; read with the revision when they're needed.
        let (now, mut known) = if inserts {
            let f = self.fetch(doc)?;
            (f.revision, block_ids(&f.xml).into_iter().collect::<HashSet<_>>())
        } else { (self.revision(doc)?, HashSet::new()) };
        if now != base { return Err(Error::Rejected) }
        let mut run = Run { api: &self.api, doc, applied: Applied { revision: now, ..Applied::default() }, batch: vec![], batched: HashSet::new(), seq: &seq };
        for op in ops {
            if run.queue(op)? { continue }
            run.flush()?;
            // Uploads go in as marked paragraphs, swapped for empty blocks once Feishu has them.
            let (op, ups) = match op {
                Op::Insert { at, xml } => { let (x, u) = mark_uploads(xml); (Op::Insert { at: at.clone(), xml: x }, u) }
                Op::Replace { first, last, xml } => { let (x, u) = mark_uploads(xml); (Op::Replace { first: first.clone(), last: last.clone(), xml: x }, u) }
                o => (o.clone(), vec![]),
            };
            let (rev, warn) = self.command(doc, &op, &seq)?;
            run.applied.revision = run.applied.revision.max(rev);
            run.applied.warnings.extend(warn);
            if matches!(op, Op::Insert { .. } | Op::Replace { .. }) {
                let mut f = self.fetch(doc)?;
                if !ups.is_empty() {
                    swap_marks(&self.api, doc, &f.xml, &ups, &seq)?;
                    f = self.fetch(doc)?;
                }
                let ids = block_ids(&f.xml);
                run.applied.new_blocks.push(ids.iter().filter(|i| !known.contains(*i)).cloned().collect());
                known = ids.into_iter().collect();
                run.applied.revision = run.applied.revision.max(f.revision);
            }
        }
        run.flush()?;
        self.done.put(key, &run.applied);
        Ok(run.applied)
    }

    fn create(&self, parent: &Parent, xml: &str) -> Result<String> {
        let mut body = json!({ "format": "xml", "content": xml });
        match parent {
            Parent::Folder(f) if f.is_empty() => {}
            Parent::Folder(t) | Parent::Wiki { node: t, .. } if !t.is_empty() => body["parent_token"] = t.as_str().into(),
            Parent::Wiki { space, .. } => {
                // The top of a space has no node to name as the parent: make the node, then fill its document.
                let n = super::tree::wiki_create(&self.api, space, "", &title_of(xml).unwrap_or_default())?;
                self.put(&n.obj, json!({ "command": "overwrite", "content": xml }))?;
                return Ok(n.obj);
            }
            Parent::Folder(_) => unreachable!(),
        }
        let d = self.api.call(&Call::post("/docs_ai/v1/documents", Class::Write).json(body))?;
        Some(s(&d["document"], "document_id")).filter(|d| !d.is_empty()).ok_or_else(|| Error::Other("Feishu made no document".into()))
    }
}

// ------------------------------------------------------------ docx v1

/// Block JSON ⇄ Feishu XML, L2's `feishu::blockjson` (§5.1), for [`DocxV1`].
pub trait BlockJson: Send + Sync {
    /// Feishu XML with every block's `id="…"`, from all of a document's blocks as `GET …/blocks` lists them (the page block first).
    fn to_xml(&self, blocks: &[Value]) -> Result<String>;
    /// The `descendant` create body for blocks of Feishu XML: the top blocks' temporary ids and every block, with temporary ids.
    fn to_descendants(&self, xml: &str) -> Result<(Vec<String>, Vec<Value>)>;
}

/// [`FeishuDoc`] over the public docx v1 API alone. Moving and replacing become delete and
/// insert (new ids, comments on them left behind: noted in [`Applied::warnings`]).
/// [`BlockJson`] by L2's [`super::blockjson`]: read through Feishu XML, written as
/// create-descendants blocks; an upload's image goes as an empty image block.
pub struct Blocks;

impl BlockJson for Blocks {
    fn to_xml(&self, blocks: &[Value]) -> Result<String> { super::blockjson::to_xml(blocks).map_err(|e| Error::Other(e.to_string())) }

    fn to_descendants(&self, xml: &str) -> Result<(Vec<String>, Vec<Value>)> {
        let (d, _) = super::lens::from_feishu(xml).map_err(|e| Error::Other(e.to_string()))?;
        let (top, mut all) = super::blockjson::to_blocks(&d.blocks);
        for b in &mut all {
            if b["image"]["token"].as_str().is_some_and(|t| t.starts_with(super::engine::UPLOAD)) { b["image"] = json!({}) }
        }
        Ok((top, all))
    }
}

pub struct DocxV1 { pub api: Arc<Api>, pub convert: Option<Arc<dyn BlockJson>>, done: Done }

impl DocxV1 {
    pub fn new(api: Arc<Api>, convert: Option<Arc<dyn BlockJson>>) -> DocxV1 { DocxV1 { api, convert, done: Done::default() } }

    /// With L2's converter ([`Blocks`]).
    pub fn with_blocks(api: Arc<Api>) -> DocxV1 { DocxV1::new(api, Some(Arc::new(Blocks))) }

    fn convert(&self) -> Result<&dyn BlockJson> {
        self.convert.as_deref().ok_or_else(|| Error::Other("Feishu's public document API needs the block converter, which this build doesn't have yet".into()))
    }

    /// All of a document's blocks at `revision` (-1: the latest), pages followed.
    pub fn blocks(&self, doc: &str, revision: Revision) -> Result<Vec<Value>> {
        let (mut out, mut page) = (vec![], String::new());
        loop {
            let mut c = Call::get(format!("/docx/v1/documents/{doc}/blocks"), Class::Read).q("page_size", 500).q("document_revision_id", revision);
            if !page.is_empty() { c = c.q("page_token", &page) }
            let mut d = self.api.call(&c)?;
            if let Some(items) = d["items"].as_array_mut() { out.append(items) }
            page = s(&d, "page_token");
            if d["has_more"] != true || page.is_empty() { return Ok(out) }
        }
    }

    fn place(&self, doc: &str, id: &str) -> Result<(String, i64)> { v1_place(&self.api, doc, id) }

    fn at(&self, doc: &str, a: &Anchor) -> Result<(String, i64)> {
        match a {
            Anchor::After(b) => self.place(doc, b).map(|(p, i)| (p, i + 1)),
            Anchor::Start(p) => Ok((p.clone(), 0)),
            Anchor::End(p) => Ok((p.clone(), -1)),
        }
    }

    /// Blocks made under `parent` at `index` from `descendant`'s body; their real ids, top blocks and nested in pre-order.
    fn descend(&self, doc: &str, parent: &str, index: i64, top: Vec<String>, all: Vec<Value>, seq: &Seq) -> Result<(Vec<BlockId>, Revision)> {
        let d = self.api.call(&Call::post(format!("/docx/v1/documents/{doc}/blocks/{parent}/descendant"), Class::Write).doc(doc).q("document_revision_id", -1).client_token_is(&seq.next())
            .json(json!({ "children_id": top, "descendants": all, "index": index })))?;
        let real: std::collections::HashMap<String, String> = d["block_id_relations"].as_array().into_iter().flatten().map(|r| (s(r, "temporary_block_id"), s(r, "block_id"))).collect();
        let kids: std::collections::HashMap<String, Vec<String>> = all.iter().map(|b| (s(b, "block_id"), b["children"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect())).collect();
        let mut out = vec![];
        let mut todo: Vec<String> = top.into_iter().rev().collect();
        while let Some(t) = todo.pop() {
            out.push(real.get(&t).cloned().unwrap_or_else(|| t.clone()));
            if let Some(k) = kids.get(&t) { todo.extend(k.iter().rev().cloned()) }
        }
        Ok((out, d["document_revision_id"].as_i64().unwrap_or(0)))
    }

    fn delete_range(&self, doc: &str, first: &str, last: &str, seq: &Seq) -> Result<Revision> {
        let (parent, a) = self.place(doc, first)?;
        let b = if first == last { a } else { self.place(doc, last)?.1 };
        if b < a { return Err(Error::Rejected) }
        let d = self.api.call(&Call::new("DELETE", format!("/docx/v1/documents/{doc}/blocks/{parent}/children/batch_delete"), Class::Write).doc(doc).q("document_revision_id", -1).client_token_is(&seq.next())
            .json(json!({ "start_index": a, "end_index": b + 1 })))?;
        Ok(d["document_revision_id"].as_i64().unwrap_or(0))
    }
}

/// A listed block's subtree as `descendant`'s body (its own ids as the temporary ones), read-only fields dropped.
fn subtree(all: &std::collections::HashMap<String, Value>, root: &str, out: &mut Vec<Value>) {
    let Some(b) = all.get(root) else { return };
    let mut b = b.clone();
    strip(&mut b);
    let kids: Vec<String> = b["children"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect();
    out.push(b);
    for k in kids { subtree(all, &k, out) }
}

fn strip(v: &mut Value) {
    match v {
        Value::Object(m) => { m.remove("parent_id"); m.remove("comment_ids"); m.values_mut().for_each(strip) }
        Value::Array(a) => a.iter_mut().for_each(strip),
        _ => {}
    }
}

impl FeishuDoc for DocxV1 {
    fn fetch(&self, doc: &str) -> Result<Fetched> {
        let revision = self.revision(doc)?;
        let blocks = self.blocks(doc, revision)?;
        Ok(Fetched { revision, xml: self.convert()?.to_xml(&blocks)? })
    }

    fn revision(&self, doc: &str) -> Result<Revision> { v1_revision(&self.api, doc) }

    fn apply(&self, doc: &str, base: Revision, ops: &[Op], token: &str) -> Result<Applied> {
        let key = format!("{doc}\u{0}{token}");
        if let Some(a) = self.done.get(&key) { return Ok(a) }
        let seq = Seq::new(token);
        let now = self.revision(doc)?;
        if now != base { return Err(Error::Rejected) }
        let mut run = Run { api: &self.api, doc, applied: Applied { revision: now, ..Applied::default() }, batch: vec![], batched: HashSet::new(), seq: &seq };
        for op in ops {
            if run.queue(op)? { continue }
            run.flush()?;
            let rev = match op {
                Op::Insert { at, xml } => {
                    let (top, all) = self.convert()?.to_descendants(xml)?;
                    let (parent, index) = self.at(doc, at)?;
                    let (ids, rev) = self.descend(doc, &parent, index, top, all, &seq)?;
                    run.applied.new_blocks.push(ids);
                    rev
                }
                Op::Replace { first, last, xml } => {
                    let (top, all) = self.convert()?.to_descendants(xml)?;
                    let (parent, index) = self.place(doc, first)?;
                    self.delete_range(doc, first, last, &seq)?;
                    let (ids, rev) = self.descend(doc, &parent, index, top, all, &seq)?;
                    run.applied.new_blocks.push(ids);
                    rev
                }
                Op::Delete { first, last } => self.delete_range(doc, first, last, &seq)?,
                Op::Move { to, blocks } => {
                    if blocks.is_empty() { continue }
                    let listed: std::collections::HashMap<String, Value> = self.blocks(doc, -1)?.into_iter().map(|b| (s(&b, "block_id"), b)).collect();
                    let mut all = vec![];
                    for b in blocks { subtree(&listed, b, &mut all) }
                    let (parent, index) = self.at(doc, to)?;
                    self.descend(doc, &parent, index, blocks.clone(), all, &seq)?;
                    let mut rev = 0;
                    for b in blocks { rev = self.delete_range(doc, b, b, &seq)? }
                    run.applied.warnings.push(format!("{} moved blocks got new ids (Feishu's public API can't move blocks)", blocks.len()));
                    rev
                }
                Op::EditText { .. } | Op::SetAttrs { .. } => unreachable!("batched"),
            };
            run.applied.revision = run.applied.revision.max(rev);
        }
        run.flush()?;
        self.done.put(key, &run.applied);
        Ok(run.applied)
    }

    fn create(&self, parent: &Parent, xml: &str) -> Result<String> {
        let title = title_of(xml).unwrap_or_default();
        let id = match parent {
            Parent::Folder(f) => {
                let mut b = json!({ "title": title });
                if !f.is_empty() { b["folder_token"] = f.as_str().into() }
                let d = self.api.call(&Call::post("/docx/v1/documents", Class::Write).json(b))?;
                s(&d["document"], "document_id")
            }
            Parent::Wiki { space, node } => super::tree::wiki_create(&self.api, space, node, &title)?.obj,
        };
        let body = body_of(xml);
        if !body.trim().is_empty() {
            let base = self.revision(&id)?;
            self.apply(&id, base, &[Op::Insert { at: Anchor::End(id.clone()), xml: body.into() }], &uuid::Uuid::new_v4().to_string())?;
        }
        Ok(id)
    }
}
