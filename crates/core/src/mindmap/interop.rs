//! Import/export adapters for `.opml` (OPML 2.0 XML) and `.xmind` (XMind ZIP + `content.json`).
//! Pure Rust with zero extra dependencies beyond `quick-xml`, `serde_json`, and `miniz_oxide`.

use super::model::{FloatingTopic, MindMap, MindNode, NodeSummary, Relationship};
use anyhow::{Context, anyhow};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt::Write;

// ============================================================================
// OPML 2.0
// ============================================================================

/// Export a `MindMap` to an OPML 2.0 XML string compatible with XMind, MindNode, OmniOutliner, etc.
pub fn to_opml(map: &MindMap) -> String {
    let mut s = String::with_capacity(map.node_count() * 96 + 256);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str("<opml version=\"2.0\">\n");
    s.push_str("  <head>\n");
    let _ = writeln!(s, "    <title>{}</title>", esc_xml(&map.root.text));
    s.push_str("  </head>\n");
    s.push_str("  <body>\n");
    write_opml_node(&map.root, 2, None, &mut s);
    for ft in &map.floating {
        write_opml_node(&ft.root, 2, Some((ft.x, ft.y)), &mut s);
    }
    s.push_str("  </body>\n");
    s.push_str("</opml>\n");
    s
}

fn write_opml_node(node: &MindNode, indent: usize, floating: Option<(f32, f32)>, out: &mut String) {
    for _ in 0..indent { out.push_str("  "); }
    let _ = write!(out, "<outline text=\"{}\"", esc_xml(&node.text));
    if let Some(note) = node.note.as_deref().filter(|t| !t.is_empty()) {
        let _ = write!(out, " _note=\"{}\"", esc_xml(note));
    }
    if let Some(link) = node.link.as_deref().filter(|t| !t.is_empty()) {
        let _ = write!(out, " url=\"{}\"", esc_xml(link));
    }
    if let Some(p) = node.priority {
        let _ = write!(out, " _priority=\"{p}\"");
    }
    if let Some(done) = node.todo {
        let _ = write!(out, " _todo=\"{}\"", if done { "done" } else { "open" });
    }
    if !node.tags.is_empty() {
        let _ = write!(out, " _tags=\"{}\"", esc_xml(&node.tags.join(",")));
    }
    if let Some((fx, fy)) = floating {
        let _ = write!(out, " _floating=\"true\" _x=\"{fx:.1}\" _y=\"{fy:.1}\"");
    }
    if node.children.is_empty() {
        out.push_str("/>\n");
    } else {
        out.push_str(">\n");
        for child in &node.children {
            write_opml_node(child, indent + 1, None, out);
        }
        for _ in 0..indent { out.push_str("  "); }
        out.push_str("</outline>\n");
    }
}

/// Parse an OPML XML document into a `MindMap`.
pub fn from_opml(xml: &str, fallback_title: &str) -> anyhow::Result<MindMap> {
    let mut reader = Reader::from_str(xml);
    let mut head_title = String::new();
    let mut in_title = false;
    let mut seq = 1u32;
    let mut stack: Vec<(MindNode, Option<(f32, f32)>)> = vec![];
    let mut top_nodes: Vec<(MindNode, Option<(f32, f32)>)> = vec![];
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();
                if name.as_ref().eq_ignore_ascii_case(b"title") {
                    in_title = true;
                } else if name.as_ref().eq_ignore_ascii_case(b"outline") {
                    let parsed = parse_opml_outline(e, &mut seq)?;
                    stack.push(parsed);
                }
            }
            Ok(Event::Empty(ref e)) => {
                if e.name().as_ref().eq_ignore_ascii_case(b"outline") {
                    let parsed = parse_opml_outline(e, &mut seq)?;
                    if let Some((parent, _)) = stack.last_mut() {
                        parent.children.push(parsed.0);
                    } else {
                        top_nodes.push(parsed);
                    }
                }
            }
            Ok(Event::Text(ref e)) if in_title => {
                if let Ok(t) = e.unescape() {
                    head_title.push_str(&t);
                }
            }
            Ok(Event::End(ref e)) => {
                let name = e.name();
                if name.as_ref().eq_ignore_ascii_case(b"title") {
                    in_title = false;
                } else if name.as_ref().eq_ignore_ascii_case(b"outline")
                    && let Some(finished) = stack.pop()
                {
                    if let Some((parent, _)) = stack.last_mut() {
                        parent.children.push(finished.0);
                    } else {
                        top_nodes.push(finished);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(anyhow!("invalid OPML XML: {err}")),
            _ => {}
        }
        buf.clear();
    }

    let mut main_tops = vec![];
    let mut floating = vec![];
    for (node, flt) in top_nodes {
        if let Some((x, y)) = flt {
            floating.push(FloatingTopic { root: node, x, y });
        } else {
            main_tops.push(node);
        }
    }

    let title = {
        let t = head_title.trim();
        if t.is_empty() { fallback_title } else { t }
    };

    let mut root = if main_tops.len() == 1 {
        let mut r = main_tops.remove(0);
        r.id = "root".to_string();
        r
    } else {
        let mut r = MindNode::new("root", title);
        r.children = main_tops;
        r
    };
    if root.text.trim().is_empty() {
        root.text = title.to_string();
    }

    Ok(MindMap { root, floating, ..Default::default() })
}

fn parse_opml_outline(e: &BytesStart<'_>, seq: &mut u32) -> anyhow::Result<(MindNode, Option<(f32, f32)>)> {
    let mut text = String::new();
    let mut note = None;
    let mut link = None;
    let mut priority = None;
    let mut todo = None;
    let mut tags = vec![];
    let mut is_floating = false;
    let mut fx = 0.0f32;
    let mut fy = 0.0f32;

    for attr in e.attributes().flatten() {
        let key = std::str::from_utf8(attr.key.as_ref()).unwrap_or("");
        let val = attr.unescape_value().unwrap_or_default().into_owned();
        match key {
            "text" | "title" if text.is_empty() => text = val,
            "_note" | "note" if !val.trim().is_empty() => note = Some(val),
            "url" | "htmlUrl" | "_link" if !val.trim().is_empty() => link = Some(val),
            "_priority" => priority = val.parse::<u8>().ok().filter(|p| (1..=3).contains(p)),
            "_todo" => {
                todo = match val.as_str() {
                    "done" | "true" | "1" => Some(true),
                    "open" | "false" | "0" => Some(false),
                    _ => None,
                };
            }
            "_tags" => {
                tags = val.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
            }
            "_floating" => is_floating = val == "true" || val == "1",
            "_x" => fx = val.parse().unwrap_or(0.),
            "_y" => fy = val.parse().unwrap_or(0.),
            _ => {}
        }
    }

    let id = format!("n{}", *seq);
    *seq += 1;
    let mut node = MindNode::new(id, text);
    node.note = note;
    node.link = link;
    node.priority = priority;
    node.todo = todo;
    node.tags = tags;
    Ok((node, is_floating.then_some((fx, fy))))
}

fn esc_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
        .replace('\n', "&#10;")
}

// ============================================================================
// XMind (.xmind ZIP archive containing `content.json`)
// ============================================================================

/// Export a `MindMap` to an XMind (`.xmind`) ZIP archive with `content.json`, `manifest.json`, and `metadata.json`.
pub fn to_xmind_bytes(map: &MindMap) -> anyhow::Result<Vec<u8>> {
    let mut root_val = node_to_xmind(&map.root);
    if !map.floating.is_empty() {
        let detached: Vec<Value> = map.floating.iter().map(|ft| {
            let mut v = node_to_xmind(&ft.root);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("position".into(), json!({ "x": ft.x.round(), "y": ft.y.round() }));
            }
            v
        }).collect();
        if let Some(obj) = root_val.as_object_mut() {
            let children = obj.entry("children").or_insert_with(|| json!({}));
            if let Some(cobj) = children.as_object_mut() {
                cobj.insert("detached".into(), Value::Array(detached));
            }
        }
    }

    let rels: Vec<Value> = map.relationships.iter().map(|r| {
        let mut o = json!({
            "id": r.id,
            "end1Id": r.from,
            "end2Id": r.to,
        });
        if let Some(lbl) = r.label.as_deref().filter(|s| !s.is_empty())
            && let Some(m) = o.as_object_mut()
        {
            m.insert("title".into(), Value::String(lbl.to_string()));
        }
        o
    }).collect();

    let mut sheet = json!({
        "id": "sheet-1",
        "class": "sheet",
        "title": map.root.text,
        "rootTopic": root_val,
    });
    if !rels.is_empty()
        && let Some(m) = sheet.as_object_mut()
    {
        m.insert("relationships".into(), Value::Array(rels));
    }

    let content_json = serde_json::to_vec_pretty(&Value::Array(vec![sheet]))?;
    let manifest_json = serde_json::to_vec_pretty(&json!({
        "file-entries": {
            "content.json": {},
            "metadata.json": {}
        }
    }))?;
    let metadata_json = serde_json::to_vec_pretty(&json!({
        "creator": { "name": "Quiet.md", "version": "0.2.0" }
    }))?;

    Ok(write_zip(&[
        ("content.json", &content_json),
        ("manifest.json", &manifest_json),
        ("metadata.json", &metadata_json),
    ]))
}

fn node_to_xmind(node: &MindNode) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("id".into(), Value::String(node.id.clone()));
    obj.insert("class".into(), Value::String("topic".into()));
    obj.insert("title".into(), Value::String(node.text.clone()));

    if let Some(note) = node.note.as_deref().filter(|s| !s.is_empty()) {
        obj.insert("notes".into(), json!({ "plain": { "content": note } }));
    }
    if let Some(link) = node.link.as_deref().filter(|s| !s.is_empty()) {
        obj.insert("href".into(), Value::String(link.to_string()));
    }
    if !node.tags.is_empty() {
        obj.insert("labels".into(), json!(node.tags));
    }
    let mut markers = vec![];
    if let Some(p) = node.priority {
        markers.push(json!({ "markerId": format!("priority-{p}") }));
    }
    if let Some(done) = node.todo {
        markers.push(json!({ "markerId": if done { "task-done" } else { "task-start" } }));
    }
    if !markers.is_empty() {
        obj.insert("markers".into(), Value::Array(markers));
    }
    if !node.children.is_empty() || !node.summaries.is_empty() {
        let mut children_obj = serde_json::Map::new();
        if !node.children.is_empty() {
            let attached: Vec<Value> = node.children.iter().map(node_to_xmind).collect();
            children_obj.insert("attached".into(), Value::Array(attached));
        }
        if !node.summaries.is_empty() {
            let sum_topics: Vec<Value> = node.summaries.iter().map(|sm| node_to_xmind(&sm.topic)).collect();
            children_obj.insert("summary".into(), Value::Array(sum_topics));
            let sum_meta: Vec<Value> = node.summaries.iter().enumerate().map(|(i, sm)| {
                json!({
                    "id": format!("sum-{}-{}", node.id, i + 1),
                    "range": format!("({},{})", sm.start, sm.end),
                    "topicId": sm.topic.id,
                })
            }).collect();
            obj.insert("summaries".into(), Value::Array(sum_meta));
        }
        obj.insert("children".into(), Value::Object(children_obj));
    }
    Value::Object(obj)
}

/// Import an XMind (`.xmind`) ZIP archive into a `MindMap`.
/// Supports modern XMind ZEN / 2020+ (`content.json`) and falls back to XMind 8 (`content.xml`).
pub fn from_xmind_bytes(bytes: &[u8]) -> anyhow::Result<MindMap> {
    let entries = read_zip(bytes).context("invalid .xmind ZIP archive")?;
    if let Some(content) = entries.get("content.json") {
        let text = std::str::from_utf8(content).context("content.json is not valid UTF-8")?;
        return parse_xmind_json(text);
    }
    if let Some(xml) = entries.get("content.xml") {
        let text = std::str::from_utf8(xml).context("content.xml is not valid UTF-8")?;
        return parse_xmind_xml(text);
    }
    Err(anyhow!("archive does not contain content.json or content.xml"))
}

fn parse_xmind_json(text: &str) -> anyhow::Result<MindMap> {
    let root_val: Value = serde_json::from_str(text).context("invalid XMind content.json")?;
    let sheet = root_val
        .as_array()
        .and_then(|arr| arr.first())
        .or_else(|| root_val.is_object().then_some(&root_val))
        .ok_or_else(|| anyhow!("XMind content.json has no sheets"))?;

    let root_topic = sheet.get("rootTopic").ok_or_else(|| anyhow!("XMind sheet missing rootTopic"))?;
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut seq = 1u32;
    let mut floating = vec![];

    let root = parse_xmind_topic(root_topic, true, &mut seq, &mut id_map, Some(&mut floating));

    let mut relationships = vec![];
    if let Some(rels) = sheet.get("relationships").and_then(|v| v.as_array()) {
        for (i, r) in rels.iter().enumerate() {
            let e1 = r.get("end1Id").and_then(|v| v.as_str()).unwrap_or("");
            let e2 = r.get("end2Id").and_then(|v| v.as_str()).unwrap_or("");
            if let (Some(from), Some(to)) = (id_map.get(e1), id_map.get(e2))
                && from != to
            {
                let label = r.get("title").and_then(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                relationships.push(Relationship::new(format!("r{}", i + 1), from.clone(), to.clone(), label));
            }
        }
    }

    Ok(MindMap { root, floating, relationships, ..Default::default() })
}

fn parse_xmind_topic(
    val: &Value,
    is_root: bool,
    seq: &mut u32,
    id_map: &mut HashMap<String, String>,
    mut floating_out: Option<&mut Vec<FloatingTopic>>,
) -> MindNode {
    let orig_id = val.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let new_id = if is_root {
        "root".to_string()
    } else {
        let id = format!("n{}", *seq);
        *seq += 1;
        id
    };
    if !orig_id.is_empty() {
        id_map.insert(orig_id, new_id.clone());
    }
    let title = val.get("title").and_then(|v| v.as_str()).unwrap_or("主题").to_string();
    let mut node = MindNode::new(new_id, title);

    if let Some(note) = val.pointer("/notes/plain/content").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        node.note = Some(note.to_string());
    }
    if let Some(href) = val.get("href").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        node.link = Some(href.to_string());
    }
    if let Some(labels) = val.get("labels").and_then(|v| v.as_array()) {
        for l in labels {
            if let Some(s) = l.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                node.tags.push(s.to_string());
            }
        }
    }
    if let Some(markers) = val.get("markers").and_then(|v| v.as_array()) {
        for m in markers {
            let mid = m.get("markerId").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(rest) = mid.strip_prefix("priority-") {
                if let Ok(p) = rest.parse::<u8>()
                    && (1..=3).contains(&p)
                {
                    node.priority = Some(p);
                }
            } else if mid == "task-done" {
                node.todo = Some(true);
            } else if mid.starts_with("task-") {
                node.todo = Some(false);
            }
        }
    }
    if let Some(attached) = val.pointer("/children/attached").and_then(|v| v.as_array()) {
        for c in attached {
            node.children.push(parse_xmind_topic(c, false, seq, id_map, None));
        }
    }
    if let Some(summary_topics) = val.pointer("/children/summary").and_then(|v| v.as_array())
        && let Some(summaries_meta) = val.get("summaries").and_then(|v| v.as_array())
        && !node.children.is_empty()
    {
        let mut by_orig: HashMap<String, MindNode> = HashMap::new();
        for st in summary_topics {
            let orig = st.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let parsed = parse_xmind_topic(st, false, seq, id_map, None);
            if !orig.is_empty() {
                by_orig.insert(orig, parsed);
            }
        }
        for sm in summaries_meta {
            let tid = sm.get("topicId").and_then(|v| v.as_str()).unwrap_or("");
            let range = sm.get("range").and_then(|v| v.as_str()).unwrap_or("");
            let trimmed = range.trim().trim_start_matches('(').trim_end_matches(')');
            let mut parts = trimmed.split(',');
            if let (Some(s_str), Some(e_str)) = (parts.next(), parts.next())
                && let (Ok(start), Ok(end)) = (s_str.trim().parse::<usize>(), e_str.trim().parse::<usize>())
                && start <= end
                && start < node.children.len()
                && let Some(topic) = by_orig.remove(tid)
            {
                node.summaries.push(NodeSummary {
                    start,
                    end: end.min(node.children.len() - 1),
                    topic,
                });
            }
        }
    }
    if let Some(detached) = val.pointer("/children/detached").and_then(|v| v.as_array())
        && let Some(out) = floating_out.as_mut()
    {
        for (idx, d) in detached.iter().enumerate() {
            let x = d.pointer("/position/x").and_then(|v| v.as_f64()).map(|n| n as f32).unwrap_or(280. + idx as f32 * 40.);
            let y = d.pointer("/position/y").and_then(|v| v.as_f64()).map(|n| n as f32).unwrap_or(-180. + idx as f32 * 60.);
            let fnode = parse_xmind_topic(d, false, seq, id_map, None);
            out.push(FloatingTopic { root: fnode, x, y });
        }
    }
    node
}

/// Fallback parser for legacy XMind 8 `content.xml` files.
fn parse_xmind_xml(xml: &str) -> anyhow::Result<MindMap> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut seq = 1u32;
    let mut stack: Vec<MindNode> = vec![];
    let mut root: Option<MindNode> = None;
    let mut in_title = false;
    let mut in_plain_note = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = e.name();
                if tag.as_ref() == b"topic" {
                    let id = if stack.is_empty() && root.is_none() {
                        "root".to_string()
                    } else {
                        let s = format!("n{}", seq);
                        seq += 1;
                        s
                    };
                    let mut n = MindNode::new(id, "");
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"xlink:href"
                            && let Ok(v) = attr.unescape_value()
                            && !v.trim().is_empty()
                        {
                            n.link = Some(v.into_owned());
                        }
                    }
                    stack.push(n);
                } else if tag.as_ref() == b"title" {
                    in_title = true;
                } else if tag.as_ref() == b"plain" {
                    in_plain_note = true;
                }
            }
            Ok(Event::Text(ref e)) => {
                if in_title
                    && let Some(cur) = stack.last_mut()
                    && let Ok(t) = e.unescape()
                {
                    cur.text.push_str(&t);
                } else if in_plain_note
                    && let Some(cur) = stack.last_mut()
                    && let Ok(t) = e.unescape()
                {
                    cur.note.get_or_insert_with(String::new).push_str(&t);
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = e.name();
                if tag.as_ref() == b"title" {
                    in_title = false;
                } else if tag.as_ref() == b"plain" {
                    in_plain_note = false;
                } else if tag.as_ref() == b"topic"
                    && let Some(finished) = stack.pop()
                {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(finished);
                    } else if root.is_none() {
                        root = Some(finished);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(anyhow!("invalid XMind content.xml: {err}")),
            _ => {}
        }
        buf.clear();
    }

    let root = root.ok_or_else(|| anyhow!("XMind content.xml contained no root topic"))?;
    Ok(MindMap { root, ..Default::default() })
}

// ============================================================================
// FreeMind (.mm XML)
// ============================================================================

/// Import a FreeMind / Freeplane `.mm` XML file into a `MindMap`.
pub fn from_freemind(xml: &str, fallback_title: &str) -> anyhow::Result<MindMap> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut seq = 1u32;
    let mut stack: Vec<MindNode> = vec![];
    let mut root: Option<MindNode> = None;
    let mut in_note = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = e.name();
                if tag.as_ref().eq_ignore_ascii_case(b"node") {
                    let is_root = stack.is_empty() && root.is_none();
                    let n = parse_mm_node(e, is_root, &mut seq);
                    stack.push(n);
                } else if tag.as_ref().eq_ignore_ascii_case(b"richcontent") {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref().eq_ignore_ascii_case(b"TYPE")
                            && attr.unescape_value().is_ok_and(|v| v.eq_ignore_ascii_case("NOTE"))
                        {
                            in_note = true;
                        }
                    }
                } else if tag.as_ref().eq_ignore_ascii_case(b"icon")
                    && let Some(cur) = stack.last_mut()
                {
                    apply_mm_icon(e, cur);
                }
            }
            Ok(Event::Empty(ref e)) => {
                let tag = e.name();
                if tag.as_ref().eq_ignore_ascii_case(b"node") {
                    let is_root = stack.is_empty() && root.is_none();
                    let n = parse_mm_node(e, is_root, &mut seq);
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(n);
                    } else if root.is_none() {
                        root = Some(n);
                    }
                } else if tag.as_ref().eq_ignore_ascii_case(b"icon")
                    && let Some(cur) = stack.last_mut()
                {
                    apply_mm_icon(e, cur);
                }
            }
            Ok(Event::Text(ref e)) if in_note => {
                if let Some(cur) = stack.last_mut()
                    && let Ok(t) = e.unescape()
                {
                    let trimmed = t.trim();
                    if !trimmed.is_empty() {
                        let entry = cur.note.get_or_insert_with(String::new);
                        if !entry.is_empty() { entry.push('\n'); }
                        entry.push_str(trimmed);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = e.name();
                if tag.as_ref().eq_ignore_ascii_case(b"richcontent") {
                    in_note = false;
                } else if tag.as_ref().eq_ignore_ascii_case(b"node")
                    && let Some(finished) = stack.pop()
                {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(finished);
                    } else if root.is_none() {
                        root = Some(finished);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(anyhow!("invalid FreeMind .mm XML: {err}")),
            _ => {}
        }
        buf.clear();
    }

    let mut root = root.ok_or_else(|| anyhow!("FreeMind .mm file contained no root <node>"))?;
    if root.text.trim().is_empty() {
        root.text = fallback_title.to_string();
    }
    Ok(MindMap { root, ..Default::default() })
}

fn parse_mm_node(e: &BytesStart<'_>, is_root: bool, seq: &mut u32) -> MindNode {
    let id = if is_root {
        "root".to_string()
    } else {
        let s = format!("n{}", *seq);
        *seq += 1;
        s
    };
    let mut node = MindNode::new(id, "");
    for attr in e.attributes().flatten() {
        let key = std::str::from_utf8(attr.key.as_ref()).unwrap_or("");
        let val = attr.unescape_value().unwrap_or_default().into_owned();
        if key.eq_ignore_ascii_case("TEXT") {
            node.text = val;
        } else if key.eq_ignore_ascii_case("LINK") && !val.trim().is_empty() {
            node.link = Some(val);
        } else if key.eq_ignore_ascii_case("FOLDED") && val.eq_ignore_ascii_case("true") {
            node.collapsed = true;
        } else if key.eq_ignore_ascii_case("POSITION") {
            if val.eq_ignore_ascii_case("left") { node.side = Some(super::model::Side::Left); }
            else if val.eq_ignore_ascii_case("right") { node.side = Some(super::model::Side::Right); }
        } else if key.eq_ignore_ascii_case("COLOR") && val.starts_with('#') && val.len() == 7 {
            node.text_color = Some(val);
        } else if key.eq_ignore_ascii_case("BACKGROUND_COLOR") && val.starts_with('#') && val.len() == 7 {
            node.fill_color = Some(val);
        }
    }
    node
}

fn apply_mm_icon(e: &BytesStart<'_>, node: &mut MindNode) {
    for attr in e.attributes().flatten() {
        if attr.key.as_ref().eq_ignore_ascii_case(b"BUILTIN")
            && let Ok(v) = attr.unescape_value()
        {
            match v.as_ref() {
                "full-1" => node.priority = Some(1),
                "full-2" => node.priority = Some(2),
                "full-3" => node.priority = Some(3),
                "button_ok" => node.todo = Some(true),
                "unchecked" => node.todo = Some(false),
                _ => {}
            }
        }
    }
}

// ============================================================================
// Minimal pure-Rust ZIP reader/writer (Stored + Deflate via `miniz_oxide`)
// ============================================================================

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let compressed = miniz_oxide::deflate::compress_to_vec(data, 6);
        let (method, payload): (u16, &[u8]) = if compressed.len() < data.len() {
            (8, &compressed)
        } else {
            (0, data)
        };
        let local_off = out.len() as u32;

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(payload);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attr
        central.extend_from_slice(&0u32.to_le_bytes()); // external attr
        central.extend_from_slice(&local_off.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

fn read_u16(b: &[u8], off: usize) -> anyhow::Result<u16> {
    let s: [u8; 2] = b.get(off..off + 2).ok_or_else(|| anyhow!("unexpected EOF"))?.try_into()?;
    Ok(u16::from_le_bytes(s))
}

fn read_u32(b: &[u8], off: usize) -> anyhow::Result<u32> {
    let s: [u8; 4] = b.get(off..off + 4).ok_or_else(|| anyhow!("unexpected EOF"))?.try_into()?;
    Ok(u32::from_le_bytes(s))
}

fn read_zip(data: &[u8]) -> anyhow::Result<HashMap<String, Vec<u8>>> {
    if data.len() < 22 {
        return Err(anyhow!("ZIP too short"));
    }
    // Locate End of Central Directory (search backwards up to 64 KiB + 22)
    let min_pos = data.len().saturating_sub(65557);
    let mut eocd_pos = None;
    let mut i = data.len() - 22;
    loop {
        if read_u32(data, i)? == 0x0605_4b50 {
            eocd_pos = Some(i);
            break;
        }
        if i == min_pos { break; }
        i -= 1;
    }
    let eocd = eocd_pos.ok_or_else(|| anyhow!("ZIP EOCD signature not found"))?;
    let total_entries = read_u16(data, eocd + 10)? as usize;
    let cd_offset = read_u32(data, eocd + 16)? as usize;

    let mut out = HashMap::new();
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if read_u32(data, pos)? != 0x0201_4b50 {
            return Err(anyhow!("invalid ZIP central directory entry"));
        }
        let method = read_u16(data, pos + 10)?;
        let comp_size = read_u32(data, pos + 20)? as usize;
        let name_len = read_u16(data, pos + 28)? as usize;
        let extra_len = read_u16(data, pos + 30)? as usize;
        let comment_len = read_u16(data, pos + 32)? as usize;
        let local_off = read_u32(data, pos + 42)? as usize;
        let name_bytes = data.get(pos + 46..pos + 46 + name_len).ok_or_else(|| anyhow!("truncated ZIP name"))?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        pos += 46 + name_len + extra_len + comment_len;

        if read_u32(data, local_off)? != 0x0403_4b50 {
            continue;
        }
        let l_name_len = read_u16(data, local_off + 26)? as usize;
        let l_extra_len = read_u16(data, local_off + 28)? as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let Some(slice) = data.get(data_start..data_start + comp_size) else { continue };
        let decoded = match method {
            0 => slice.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(slice)
                .map_err(|e| anyhow!("ZIP deflate error for {name}: {e:?}"))?,
            _ => continue,
        };
        out.insert(name, decoded);
    }
    Ok(out)
}
