//! docx v1 block JSON ⇄ Document (feishu-sync.md §5.1).
//!
//! Reading goes through Feishu XML: the blocks are written out as `docs_ai` would have them
//! (block ids on their tags, colours by name, an image's natural size and scale) and read with
//! [`super::lens::from_feishu`], so both of Feishu's forms come out through one reader, with
//! the same path→id map. Writing gives the `descendants` the create-blocks call takes.
//!
//! What block JSON doesn't carry, measured 2026-12-06 against the same documents read as XML:
//! a table cell's fill and vertical alignment, more than one header row, a code block's caption
//! and folding, a numbered heading, a column's width past whole percent,
//! `language` for some languages (`enums::LANGUAGES`, †), and what `docs_ai` reads as more than
//! `undefined` (a bookmark). Boards, sheets, bitables and blocks it has no number for are read as
//! raw blocks Quiet keeps as they are (`<whiteboard token>`, `<sheet token>`, `<bitable token>`,
//! `<undefined block-type>`); a file as `<file token name>`, which L3 turns into an attachment.

use super::enums::{self, Palette};
use crate::docxml::BlockIds;
use crate::model::*;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// The block types (the published enum's numbers).
pub mod kind {
    pub const PAGE: u64 = 1;
    pub const TEXT: u64 = 2;
    pub const HEADING1: u64 = 3;
    pub const HEADING9: u64 = 11;
    pub const BULLET: u64 = 12;
    pub const ORDERED: u64 = 13;
    pub const CODE: u64 = 14;
    pub const TODO: u64 = 17;
    pub const BITABLE: u64 = 18;
    pub const CALLOUT: u64 = 19;
    pub const DIVIDER: u64 = 22;
    pub const FILE: u64 = 23;
    pub const GRID: u64 = 24;
    pub const GRID_COLUMN: u64 = 25;
    pub const IMAGE: u64 = 27;
    pub const SHEET: u64 = 30;
    pub const TABLE: u64 = 31;
    pub const TABLE_CELL: u64 = 32;
    pub const VIEW: u64 = 33;
    pub const QUOTE: u64 = 34;
    pub const BOARD: u64 = 43;
}

/// The field a block type's content sits in.
fn field(t: u64) -> &'static str {
    match t {
        kind::PAGE => "page", kind::TEXT => "text", kind::BULLET => "bullet", kind::ORDERED => "ordered", kind::CODE => "code", kind::TODO => "todo",
        kind::BITABLE => "bitable", kind::CALLOUT => "callout", kind::DIVIDER => "divider", kind::FILE => "file", kind::GRID => "grid",
        kind::GRID_COLUMN => "grid_column", kind::IMAGE => "image", kind::SHEET => "sheet", kind::TABLE => "table", kind::TABLE_CELL => "table_cell",
        kind::VIEW => "view", kind::QUOTE => "quote_container", kind::BOARD => "board",
        3 => "heading1", 4 => "heading2", 5 => "heading3", 6 => "heading4", 7 => "heading5", 8 => "heading6", 9 => "heading7", 10 => "heading8", 11 => "heading9",
        _ => "undefined",
    }
}

// ------------------------------------------------------------------ reading

/// A document's blocks as `GET /docx/v1/documents/:id/blocks` lists them (every page followed;
/// the page block among them) read as Quiet's, with Feishu's block ids by path.
pub fn from_blocks(items: &[Value]) -> anyhow::Result<(Document, BlockIds)> { super::lens::from_feishu(&to_xml(items)?) }

/// The same blocks as Feishu XML with ids, as `docs_ai` would give them.
pub fn to_xml(items: &[Value]) -> anyhow::Result<String> {
    let by_id: HashMap<&str, &Value> = items.iter().filter_map(|b| Some((b["block_id"].as_str()?, b))).collect();
    let page = items.iter().find(|b| b["block_type"].as_u64() == Some(kind::PAGE)).ok_or_else(|| anyhow::anyhow!("no page block"))?;
    let mut x = Xml { by_id, out: String::new() };
    x.out.push_str(&format!("<title id=\"{}\">{}</title>", esc(str_of(page, "block_id")), runs(&page["page"]["elements"], false)));
    x.children(page);
    Ok(x.out)
}

struct Xml<'a> { by_id: HashMap<&'a str, &'a Value>, out: String }

fn str_of<'v>(v: &'v Value, k: &str) -> &'v str { v[k].as_str().unwrap_or("") }

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

impl<'a> Xml<'a> {
    fn kids(&self, b: &Value) -> Vec<&'a Value> {
        b["children"].as_array().into_iter().flatten().filter_map(|c| self.by_id.get(c.as_str()?).copied()).collect()
    }

    /// `b`'s children, a run of list items of one kind in one `<ul>` / `<ol>`.
    fn children(&mut self, b: &Value) {
        let kids = self.kids(b);
        self.list(&kids);
    }

    fn list(&mut self, kids: &[&Value]) {
        let mut open: Option<u64> = None;
        for k in kids {
            let t = k["block_type"].as_u64().unwrap_or(0);
            let item = (t == kind::BULLET || t == kind::ORDERED).then_some(t);
            if open != item {
                if let Some(o) = open { self.out.push_str(if o == kind::BULLET { "</ul>" } else { "</ol>" }) }
                if let Some(i) = item { self.out.push_str(if i == kind::BULLET { "<ul>" } else { "<ol>" }) }
                open = item;
            }
            self.block(k, t);
        }
        if let Some(o) = open { self.out.push_str(if o == kind::BULLET { "</ul>" } else { "</ol>" }) }
    }

    fn block(&mut self, b: &Value, t: u64) {
        let id = esc(str_of(b, "block_id"));
        let c = &b[field(t)];
        let style = &c["style"];
        let mut attrs = format!(" id=\"{id}\"");
        let mut attr = |k: &str, v: &str| attrs.push_str(&format!(" {k}=\"{}\"", esc(v)));
        match t {
            kind::TEXT | kind::HEADING1..=kind::HEADING9 | kind::BULLET | kind::ORDERED | kind::TODO => {
                let tag = match t { kind::TEXT => "p".to_string(), kind::BULLET | kind::ORDERED => "li".into(), kind::TODO => "checkbox".into(), h => format!("h{}", h - 2) };
                match style["align"].as_u64() { Some(2) => attr("align", "center"), Some(3) => attr("align", "right"), _ => {} }
                if style["folded"].as_bool() == Some(true) { attr("folded", "true") }
                if t == kind::TODO { attr("done", if style["done"].as_bool() == Some(true) { "true" } else { "false" }) }
                if t == kind::ORDERED && let Some(s) = style["sequence"].as_str() && s != "auto" { attr("seq", s) }
                self.out.push_str(&format!("<{tag}{attrs}>{}", runs(&c["elements"], false)));
                self.children(b);
                self.out.push_str(&format!("</{tag}>"));
            }
            kind::CODE => {
                attr("lang", enums::language_of_number(style["language"].as_u64()));
                if style["wrap"].as_bool() == Some(true) { attr("wrap", "true") }
                self.out.push_str(&format!("<pre{attrs}><code>{}</code></pre>", runs(&c["elements"], true)));
            }
            kind::CALLOUT => {
                attr("emoji", c["emoji_id"].as_str().and_then(enums::emoji_of_id).unwrap_or(enums::DEFAULT_EMOJI));
                for (k, p) in [("background_color", Palette::Fill), ("border_color", Palette::Border), ("text_color", Palette::Text)] {
                    if let Some(n) = c[k].as_u64().and_then(|n| enums::name_of_number(p, n)) { attr(&k.replace('_', "-"), n) }
                }
                self.wrap("callout", &attrs, b);
            }
            kind::QUOTE => self.wrap("blockquote", &attrs, b),
            kind::GRID => self.wrap("grid", &attrs, b),
            kind::GRID_COLUMN => {
                attr("width-ratio", &format!("{}", c["width_ratio"].as_f64().unwrap_or(50.) / 100.));
                self.wrap("column", &attrs, b);
            }
            kind::DIVIDER => self.out.push_str(&format!("<hr{attrs}/>")),
            kind::IMAGE => {
                attr("src", str_of(c, "token"));
                for k in ["width", "height", "scale"] { if let Some(v) = c[k].as_f64() { attr(k, &format!("{v}")) } }
                match c["align"].as_u64() { Some(2) => attr("align", "center"), Some(3) => attr("align", "right"), _ => {} }
                if let Some(cap) = c["caption"]["content"].as_str().filter(|s| !s.is_empty()) { attr("caption", cap) }
                self.out.push_str(&format!("<img{attrs}/>"));
            }
            kind::TABLE => self.table(&attrs, b, c),
            kind::VIEW => self.list(&self.kids(b)),
            kind::FILE => {
                attr("token", str_of(c, "token"));
                attr("name", str_of(c, "name"));
                self.out.push_str(&format!("<file{attrs}/>"));
            }
            kind::BOARD | kind::SHEET | kind::BITABLE => {
                attr("token", str_of(c, "token"));
                let tag = match t { kind::BOARD => "whiteboard", kind::SHEET => "sheet", _ => "bitable" };
                self.out.push_str(&format!("<{tag}{attrs}/>"));
            }
            _ => {
                attr("block-type", &t.to_string());
                self.out.push_str(&format!("<undefined{attrs}/>"));
            }
        }
    }

    fn wrap(&mut self, tag: &str, attrs: &str, b: &Value) {
        self.out.push_str(&format!("<{tag}{attrs}>"));
        self.children(b);
        self.out.push_str(&format!("</{tag}>"));
    }

    /// `cells` and `merge_info` cover every slot, row by row; DocxXML leaves out the covered ones.
    fn table(&mut self, attrs: &str, b: &Value, c: &Value) {
        let p = &c["property"];
        let (rows, cols) = (p["row_size"].as_u64().unwrap_or(0) as usize, p["column_size"].as_u64().unwrap_or(0) as usize);
        let cells: Vec<&str> = c["cells"].as_array().or(b["children"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
        let merge = p["merge_info"].as_array().cloned().unwrap_or_default();
        let (head_row, head_col) = (p["header_row"].as_bool() == Some(true), p["header_column"].as_bool() == Some(true));
        self.out.push_str(&format!("<table{attrs}><colgroup>"));
        for k in 0..cols { self.out.push_str(&format!("<col width=\"{}\"/>", p["column_width"][k].as_f64().unwrap_or(100.))) }
        self.out.push_str("</colgroup>");
        let mut covered = vec![vec![false; cols]; rows];
        for r in 0..rows {
            if r == 0 { self.out.push_str(if head_row { "<thead>" } else { "<tbody>" }) }
            if r == 1 && head_row { self.out.push_str("</thead><tbody>") }
            self.out.push_str("<tr>");
            for k in 0..cols {
                if covered[r][k] { continue }
                let slot = r * cols + k;
                let m = merge.get(slot);
                let span = |key: &str| m.and_then(|m| m[key].as_u64()).unwrap_or(1).max(1) as usize;
                let (rs, cs) = (span("row_span"), span("col_span"));
                for (rr, row) in covered.iter_mut().enumerate().skip(r).take(rs) { for (kk, s) in row.iter_mut().enumerate().skip(k).take(cs) { *s = (rr, kk) != (r, k) } }
                let tag = if head_row && r == 0 || head_col && k == 0 { "th" } else { "td" };
                let mut a = String::new();
                if cs > 1 { a.push_str(&format!(" colspan=\"{cs}\"")) }
                if rs > 1 { a.push_str(&format!(" rowspan=\"{rs}\"")) }
                self.out.push_str(&format!("<{tag}{a}>"));
                if let Some(cell) = cells.get(slot).and_then(|id| self.by_id.get(id).copied()) { self.children(cell) }
                self.out.push_str(&format!("</{tag}>"));
            }
            self.out.push_str("</tr>");
        }
        self.out.push_str(if head_row && rows == 1 { "</thead></table>" } else { "</tbody></table>" });
    }
}

/// A text block's `elements` as inline XML; in code, the text alone.
fn runs(elements: &Value, code: bool) -> String {
    let mut s = String::new();
    for e in elements.as_array().into_iter().flatten() {
        let Some((k, v)) = e.as_object().and_then(|o| o.iter().next()) else { continue };
        if code { s.push_str(&esc(str_of(v, "content"))); continue }
        match k.as_str() {
            "text_run" => s.push_str(&styled(&esc(str_of(v, "content")).replace('\n', "<br/>"), &v["text_element_style"])),
            "equation" => s.push_str(&styled(&format!("<latex>{}</latex>", esc(str_of(v, "content").trim_end_matches('\n'))), &v["text_element_style"])),
            "reminder" => s.push_str(&styled(&format!("<time creator-id=\"{}\" expire-time=\"{}\" is-whole-day=\"{}\" notify-time=\"{}\" should-notify=\"{}\"></time>",
                esc(str_of(v, "create_user_id")), esc(str_of(v, "expire_time")), v["is_whole_day"].as_bool() == Some(true), esc(str_of(v, "notify_time")), v["is_notify"].as_bool() == Some(true)), &v["text_element_style"])),
            "mention_doc" => s.push_str(&styled(&format!("<cite type=\"doc\" doc-id=\"{}\" file-type=\"{}\">{}</cite>", esc(str_of(v, "token")), obj_type(v["obj_type"].as_u64()), esc(str_of(v, "title"))), &v["text_element_style"])),
            "mention_user" => s.push_str(&format!("<cite type=\"user\" user-id=\"{}\"/>", esc(str_of(v, "user_id")))),
            _ => {}
        }
    }
    s
}

/// Inline XML wrapped in the marks of a `text_element_style`.
fn styled(inner: &str, st: &Value) -> String {
    let mut s = inner.to_string();
    for (k, tag) in [("inline_code", "code"), ("bold", "b"), ("italic", "em"), ("underline", "u"), ("strikethrough", "del")] {
        if st[k].as_bool() == Some(true) { s = format!("<{tag}>{s}</{tag}>") }
    }
    let colour = |k: &str, p| st[k].as_u64().and_then(|n| enums::name_of_number(p, n));
    let mut a = String::new();
    if let Some(c) = colour("text_color", Palette::Text) { a.push_str(&format!(" text-color=\"{c}\"")) }
    if let Some(c) = colour("background_color", Palette::Highlight) { a.push_str(&format!(" background-color=\"{c}\"")) }
    if !a.is_empty() { s = format!("<span{a}>{s}</span>") }
    if let Some(url) = st["link"]["url"].as_str() { s = format!("<a href=\"{}\">{s}</a>", esc(&decode(url))) }
    s
}

/// `mention_doc.obj_type` as DocxXML's `file-type`.
fn obj_type(n: Option<u64>) -> &'static str {
    match n { Some(1) => "doc", Some(3) => "sheet", Some(8) => "bitable", Some(11) => "mindnote", Some(12) => "file", Some(15) => "slides", Some(16) => "wiki", _ => "docx" }
}

/// A link's url, which block JSON may give percent-encoded (`https%3A%2F%2F…`).
fn decode(url: &str) -> String {
    if url.contains("://") || !url.contains('%') { return url.to_string() }
    let b = url.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && let Some(h) = url.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { out.push(h); i += 3 } else { out.push(b[i]); i += 1 }
    }
    String::from_utf8(out).unwrap_or_else(|_| url.to_string())
}

/// What `encodeURIComponent` leaves: block JSON wants a link's url so.
fn encode(url: &str) -> String {
    url.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}

// ------------------------------------------------------------------ writing

/// Blocks for the create-descendants call: the top ids in order and every block, each with a
/// temporary id (`tmp…`) Feishu replaces. Feed it what [`super::lens::down`] gave: blocks that
/// block JSON has no number for (sub-page lists, files, raw blocks but boards, sheets and
/// bitables) are left out, and inline objects but equations, reminders and mentions go as
/// their text.
pub fn to_blocks(blocks: &[Block]) -> (Vec<String>, Vec<Value>) {
    let mut w = Writer { next: 0, out: vec![] };
    let top = w.blocks(blocks);
    (top, w.out)
}

/// The whole document as block JSON with the page block first, as [`from_blocks`] reads it.
pub fn to_page(doc: &Document, doc_id: &str) -> Vec<Value> {
    let (top, mut out) = to_blocks(&doc.blocks);
    let page = json!({ "block_id": doc_id, "block_type": kind::PAGE, "children": top, "page": { "elements": elements(&doc.title), "style": { "align": 1 } } });
    out.insert(0, page);
    out
}

struct Writer { next: usize, out: Vec<Value> }

impl Writer {
    fn id(&mut self) -> String { self.next += 1; format!("tmp{}", self.next) }

    fn blocks(&mut self, bs: &[Block]) -> Vec<String> { bs.iter().filter_map(|b| self.block(b)).collect() }

    /// A container's blocks, an empty paragraph when none is left (Feishu keeps none empty).
    fn inside(&mut self, bs: &[Block]) -> Vec<String> {
        let kids = self.blocks(bs);
        if !kids.is_empty() { return kids }
        let id = self.id();
        self.push(id, kind::TEXT, json!({ "elements": elements(&RichText::default()), "style": { "align": 1, "folded": false } }), vec![]).into_iter().collect()
    }

    fn push(&mut self, id: String, t: u64, content: Value, children: Vec<String>) -> Option<String> {
        let mut m = Map::new();
        m.insert("block_id".into(), json!(id));
        m.insert("block_type".into(), json!(t));
        if !children.is_empty() { m.insert("children".into(), json!(children)); }
        m.insert(field(t).into(), content);
        self.out.push(Value::Object(m));
        Some(id)
    }

    fn block(&mut self, b: &Block) -> Option<String> {
        let id = self.id();
        let align = match b.align { Align::Center => 2, Align::Right => 3, _ => 1 };
        let text = |extra: Value| { let mut st = json!({ "align": align, "folded": b.folded }); if let (Some(s), Value::Object(e)) = (st.as_object_mut(), extra) { s.extend(e) } json!({ "elements": elements(&b.text), "style": st }) };
        match &b.kind {
            BlockKind::Text | BlockKind::Heading { .. } | BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => {
                let (t, extra) = match &b.kind {
                    BlockKind::Heading { level, .. } => (kind::HEADING1 + (*level).clamp(1, 9) as u64 - 1, json!({})),
                    BlockKind::Bullet => (kind::BULLET, json!({})),
                    BlockKind::Ordered { seq } => (kind::ORDERED, json!({ "sequence": seq.map_or("auto".to_string(), |n| n.to_string()) })),
                    BlockKind::Todo { done } => (kind::TODO, json!({ "done": done })),
                    _ => (kind::TEXT, json!({})),
                };
                let kids = self.blocks(&b.children);
                self.push(id, t, text(extra), kids)
            }
            BlockKind::Code { lang, wrap, .. } => {
                let mut st = json!({ "wrap": wrap });
                if let Some(n) = enums::language_number(&crate::lang::to_token(lang)) { st["language"] = json!(n) }
                self.push(id, kind::CODE, json!({ "elements": [run(&b.text.text, &Marks::default())], "style": st }), vec![])
            }
            BlockKind::Quote => { let kids = self.inside(&b.children); self.push(id, kind::QUOTE, json!({}), kids) }
            BlockKind::Callout { emoji, bg, border, text_color, .. } => {
                let mut c = json!({ "emoji_id": enums::emoji_id(emoji).unwrap_or("bulb") });
                for (k, p, v) in [("background_color", Palette::Fill, bg), ("border_color", Palette::Border, border), ("text_color", Palette::Text, text_color)] {
                    if let Some(n) = v.as_ref().and_then(|v| enums::number(p, &v.0)) { c[k] = json!(n) }
                }
                let kids = self.inside(&b.children);
                self.push(id, kind::CALLOUT, c, kids)
            }
            BlockKind::Divider => self.push(id, kind::DIVIDER, json!({}), vec![]),
            BlockKind::Grid => {
                let kids = self.blocks(&b.children);
                self.push(id, kind::GRID, json!({ "column_size": kids.len() }), kids)
            }
            BlockKind::Column { ratio } => {
                let kids = self.inside(&b.children);
                self.push(id, kind::GRID_COLUMN, json!({ "width_ratio": (ratio * 100.).round() as i64 }), kids)
            }
            BlockKind::Image { src_kind, src, width, height, caption, .. } => {
                if src_kind != "src" { return None }
                let mut c = json!({ "token": src, "align": align });
                if let Some(w) = width { c["width"] = json!(w.round() as i64) }
                if let Some(h) = height { c["height"] = json!(h.round() as i64) }
                if let Some(cap) = caption { c["caption"] = json!({ "content": cap }) }
                self.push(id, kind::IMAGE, c, vec![])
            }
            BlockKind::Table(t) => {
                let (rows, cols) = (t.rows.len(), t.ncols());
                let mut cells = vec![];
                let mut merge = vec![];
                for row in &t.rows {
                    for cell in row {
                        let cid = self.id();
                        let kids = if cell.is_covered() { vec![] } else { self.inside(&cell.blocks) };
                        self.push(cid.clone(), kind::TABLE_CELL, json!({}), kids);
                        cells.push(cid);
                        merge.push(json!({ "row_span": cell.rowspan.max(1), "col_span": cell.colspan.max(1) }));
                    }
                }
                let prop = json!({ "row_size": rows, "column_size": cols, "column_width": t.col_widths.iter().map(|w| w.round() as i64).collect::<Vec<_>>(),
                    "header_row": t.header_rows > 0, "header_column": t.header_col, "merge_info": merge });
                self.push(id, kind::TABLE, json!({ "cells": cells, "property": prop }), cells.clone())
            }
            BlockKind::Raw { tag, xml } => {
                let t = match tag.as_str() { "whiteboard" => kind::BOARD, "sheet" => kind::SHEET, "bitable" => kind::BITABLE, _ => return None };
                let token = attr(xml, "token")?;
                self.push(id, t, json!({ "token": token }), vec![])
            }
            BlockKind::Html(_) | BlockKind::SubPageList | BlockKind::Countdown(_) | BlockKind::File(_) | BlockKind::Embed { .. } | BlockKind::Board(_) | BlockKind::MindMap(_) | BlockKind::DataTable(_) => None,
        }
    }
}

/// A rich text's runs as block JSON `elements` (at least one, as Feishu writes an empty block).
fn elements(t: &RichText) -> Vec<Value> {
    let mut out = vec![];
    for (r, m) in t.spans() {
        let Some(i) = &m.inline else { out.push(run(&t.text[r], m)); continue };
        // (one object per U+FFFC: two alike side by side are one span)
        let each = match &i.kind {
            InlineKind::Equation(src) => json!({ "equation": { "content": src, "text_element_style": style(m) } }),
            InlineKind::Reminder(rm) => json!({ "reminder": { "expire_time": rm.expire.to_string(), "notify_time": rm.notify.to_string(), "is_notify": rm.should_notify, "is_whole_day": rm.whole_day, "text_element_style": style(m) } }),
            InlineKind::Other { tag } if tag == "cite" && attr(&i.xml, "type").as_deref() == Some("user") => json!({ "mention_user": { "user_id": attr(&i.xml, "user-id").unwrap_or_default(), "text_element_style": style(m) } }),
            InlineKind::Other { tag } if tag == "cite" && let Some(token) = attr(&i.xml, "doc-id") => {
                let n = match attr(&i.xml, "file-type").as_deref() { Some("doc") => 1, Some("sheet") => 3, Some("bitable") => 8, Some("mindnote") => 11, Some("file") => 12, Some("slides") => 15, Some("wiki") => 16, _ => 22 };
                json!({ "mention_doc": { "token": token, "obj_type": n, "title": crate::docxml::raw_summary(&i.xml).0, "text_element_style": style(m) } })
            }
            InlineKind::Button(b) => run(&b.text, &Marks { inline: None, ..m.clone() }),
            _ => run(&crate::docxml::raw_summary(&i.xml).0, &Marks { inline: None, ..m.clone() }),
        };
        for _ in t.text[r].chars() { out.push(each.clone()) }
    }
    if out.is_empty() { out.push(run("", &Marks::default())) }
    out
}

fn run(text: &str, m: &Marks) -> Value { json!({ "text_run": { "content": text, "text_element_style": style(m) } }) }

fn style(m: &Marks) -> Value {
    let mut s = json!({ "bold": m.bold, "italic": m.italic, "underline": m.underline, "strikethrough": m.strike, "inline_code": m.code });
    if let Some(n) = m.text_color.as_ref().and_then(|c| enums::number(Palette::Text, &c.0)) { s["text_color"] = json!(n) }
    if let Some(n) = m.bg_color.as_ref().and_then(|c| enums::number(Palette::Highlight, &c.0)) { s["background_color"] = json!(n) }
    if let Some(l) = &m.link { s["link"] = json!({ "url": encode(l) }) }
    s
}

/// An attribute of an element's XML (its first tag), unescaped.
fn attr(xml: &str, name: &str) -> Option<String> {
    let head = &xml[..xml.find('>').unwrap_or(xml.len())];
    let at = head.find(&format!(" {name}=\""))? + name.len() + 3;
    let v = &head[at..at + head[at..].find('"')?];
    Some(v.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

#[cfg(test)]
#[path = "blockjson_tests.rs"]
mod tests;
