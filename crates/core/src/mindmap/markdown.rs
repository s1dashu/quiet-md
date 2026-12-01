//! Bidirectional Markdown outline conversion (`MindMap` <-> Markdown headings/lists)
//! and indented plain-text parsing (used for pasting outlines as subtrees).

use super::model::{ClozeExport, FORMAT_VERSION, LayoutKind, MindMap, MindNode, render_clozes_for_markdown};

/// Export `map` as a rich Markdown document preserving headings, nested bullets,
/// task checkboxes, hyperlinks, callouts, notes, and floating topics.
pub fn to_markdown_doc(map: &MindMap) -> String {
    to_markdown_doc_with_cloze(map, None)
}

/// Export `map` as a rich Markdown document respecting optional Cloze study state:
/// unrevealed `{{...}}` blanks export as `______` across titles, notes/card bodies, tables, and callouts.
pub fn to_markdown_doc_with_cloze(map: &MindMap, cloze: Option<&ClozeExport<'_>>) -> String {
    let mut out = String::new();
    let root_text = one_line(&render_clozes_for_markdown(&map.root.text, &map.root.id, 0, cloze));
    out.push_str("# ");
    out.push_str(if root_text.is_empty() { "中心主题" } else { &root_text });
    out.push('\n');
    let note_base = map.root.text_cloze_count();
    let table_base = note_base + map.root.note_cloze_count();
    if let Some(note) = map.root.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let rendered_note = render_clozes_for_markdown(note, &map.root.id, note_base, cloze);
        out.push('\n');
        for line in rendered_note.lines() {
            out.push_str("> ");
            out.push_str(&clean_note_markdown(line));
            out.push('\n');
        }
    }
    if let Some(tbl) = &map.root.table {
        out.push('\n');
        out.push_str(&tbl.to_gfm_markdown_with_cloze(&map.root.id, table_base, cloze));
        out.push('\n');
    }
    write_node_attachments(map, &map.root, "", &mut out);
    for child in &map.root.children {
        out.push('\n');
        write_rich_node(map, child, 1, cloze, &mut out);
    }
    if !map.floating.is_empty() {
        out.push_str("\n## 自由主题\n");
        for ft in &map.floating {
            write_rich_node(map, &ft.root, 2, cloze, &mut out);
        }
    }
    out
}

fn write_node_attachments(map: &MindMap, node: &MindNode, pad: &str, out: &mut String) {
    if node.attachments.is_empty() { return; }
    let links: Vec<String> = node.attachments.iter().filter_map(|r| {
        let att = map.attachment(&r.attachment_id)?;
        let title = match (&r.label, r.page) {
            (Some(l), Some(p)) => format!("{l} (P.{p})"),
            (Some(l), None) => l.clone(),
            (None, Some(p)) => format!("{} (P.{p})", att.name),
            (None, None) => att.name.clone(),
        };
        let href = att.path.replace(' ', "%20");
        Some(format!("[{title}]({href})"))
    }).collect();
    if !links.is_empty() {
        out.push_str(pad);
        out.push_str("> 📎 ");
        out.push_str(&links.join(" · "));
        out.push('\n');
    }
}

fn write_rich_node(map: &MindMap, node: &MindNode, depth: usize, cloze: Option<&ClozeExport<'_>>, out: &mut String) {
    let note_base = node.text_cloze_count();
    let table_base = note_base + node.note_cloze_count();
    let callout_base = table_base + node.table_cloze_count();
    let raw = one_line(&render_clozes_for_markdown(&node.text, &node.id, 0, cloze));
    let linked = match node.link.as_deref().filter(|u| !u.starts_with("#node:")) {
        Some(url) => format!("[{raw}]({url})"),
        None => raw,
    };
    let todo_prefix = match node.todo {
        Some(true) => "[x] ",
        Some(false) => "[ ] ",
        None => "",
    };
    let callout_suffix = node.callout.as_deref().map(str::trim).filter(|s| !s.is_empty())
        .map(|co| format!(" *({})*", one_line(&render_clozes_for_markdown(co, &node.id, callout_base, cloze))))
        .unwrap_or_default();
    let indent_str = "  ".repeat(depth.saturating_sub(2));
    if depth == 1 && node.todo.is_none() {
        out.push_str("## ");
        out.push_str(&linked);
        out.push_str(&callout_suffix);
        out.push('\n');
    } else {
        out.push_str(&indent_str);
        out.push_str("- ");
        out.push_str(todo_prefix);
        out.push_str(&linked);
        out.push_str(&callout_suffix);
        out.push('\n');
    }
    if let Some(note) = node.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let pad = if depth <= 1 { String::new() } else { format!("{indent_str}  ") };
        let rendered_note = render_clozes_for_markdown(note, &node.id, note_base, cloze);
        for line in rendered_note.lines() {
            out.push_str(&pad);
            out.push_str("> ");
            out.push_str(&clean_note_markdown(line));
            out.push('\n');
        }
    }
    if let Some(tbl) = &node.table {
        let pad = if depth <= 1 { String::new() } else { format!("{indent_str}  ") };
        if depth <= 1 { out.push('\n'); }
        for line in tbl.to_gfm_markdown_with_cloze(&node.id, table_base, cloze).lines() {
            out.push_str(&pad);
            out.push_str(line);
            out.push('\n');
        }
    }
    {
        let pad = if depth <= 1 { String::new() } else { format!("{indent_str}  ") };
        write_node_attachments(map, node, &pad, out);
    }
    for c in &node.children {
        write_rich_node(map, c, depth + 1, cloze, out);
    }
    for sm in &node.summaries {
        write_rich_node(map, &sm.topic, depth + 1, cloze, out);
    }
}

/// Export `map` as a clean Markdown outline: root as `# H1`, depth 1 as `## H2`,
/// depth 2+ as nested `- ` bullet items.
pub fn to_markdown(map: &MindMap) -> String {
    let mut out = String::new();
    let root_text = one_line(&map.root.text);
    out.push_str("# ");
    out.push_str(if root_text.is_empty() { "中心主题" } else { &root_text });
    out.push('\n');
    for child in &map.root.children {
        out.push('\n');
        write_node(child, 1, &mut out);
    }
    out
}

fn write_node(node: &MindNode, depth: usize, out: &mut String) {
    let text = one_line(&node.text);
    let todo_prefix = match node.todo {
        Some(true) => "[x] ",
        Some(false) => "[ ] ",
        None => "",
    };
    if depth == 1 && node.todo.is_none() {
        out.push_str("## ");
        out.push_str(&text);
        out.push('\n');
    } else {
        for _ in 0..depth.saturating_sub(2) { out.push_str("  "); }
        out.push_str("- ");
        out.push_str(todo_prefix);
        out.push_str(&text);
        out.push('\n');
    }
    for c in &node.children {
        write_node(c, depth + 1, out);
    }
}

/// Convert mindmap-specific inline highlight/color/cloze syntax (`==g:...==`, `[r:...]`, `{{...}}`)
/// into clean standard Markdown while keeping `**bold**`, `*italic*`, `~~strike~~`, and `==highlight==`.
fn clean_note_markdown(line: &str) -> String {
    let mut s = super::model::strip_inline_clozes(line);
    for pref in ["==g:", "==green:", "==b:", "==blue:", "==r:", "==pink:", "==y:"] {
        if s.contains(pref) {
            s = s.replace(pref, "==");
        }
    }
    // Strip `[r:...]` / `[b:...]` / `[g:...]` / `[o:...]` / `[p:...]` color wrappers cleanly
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with('[')
            && let Some((_, plen)) = super::model::InlineColor::parse_prefix(&rest[1..])
        {
            let after = &rest[1 + plen..];
            let mut depth = 0usize;
            let mut close = None;
            for (j, ch) in after.char_indices() {
                match ch {
                    '[' => depth += 1,
                    ']' => {
                        if depth == 0 { close = Some(j); break; }
                        depth -= 1;
                    }
                    _ => {}
                }
            }
            if let Some(end) = close {
                out.push_str(&clean_note_markdown(&after[..end]));
                i += 1 + plen + end + 1;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn one_line(s: &str) -> String {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Export a single subtree as an indented `- ` list (for clipboard copy).
pub fn subtree_to_outline(node: &MindNode) -> String {
    fn walk(n: &MindNode, indent: usize, out: &mut String) {
        for _ in 0..indent { out.push_str("  "); }
        out.push_str("- ");
        out.push_str(&one_line(&n.text));
        out.push('\n');
        for c in &n.children { walk(c, indent + 1, out); }
    }
    let mut out = String::new();
    walk(node, 0, &mut out);
    out
}

/// Parse an indented outline (Markdown headings/bullets or plain indented lines)
/// into a forest of `MindNode`s. Used for pasting text into a mind map as child nodes.
pub fn parse_outline_nodes(text: &str, mut next_id: impl FnMut() -> String) -> Vec<MindNode> {
    let mut items: Vec<(usize, Option<bool>, String)> = vec![];
    let mut base_heading: usize = 0;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() { continue; }

        // Markdown heading (`#`, `##`, ...)
        if let Some((hashes, rest)) = parse_heading(trimmed) {
            base_heading = hashes;
            items.push((hashes.saturating_sub(1), None, rest.to_string()));
            continue;
        }

        // Indentation in spaces (tab = 2 spaces)
        let indent_spaces = raw.chars().take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 2 } else { 1 }).sum::<usize>();
        let indent_level = indent_spaces / 2;
        let (todo, content) = strip_list_marker(trimmed);
        if content.is_empty() { continue; }
        let level = base_heading + indent_level;
        items.push((level, todo, content.to_string()));
    }

    if items.is_empty() { return vec![]; }

    // Normalize minimum level to 0 so pasted fragments attach cleanly.
    let min_level = items.iter().map(|(l, ..)| *l).min().unwrap_or(0);
    let mut roots: Vec<MindNode> = vec![];
    // Stack of `(normalized_level, node)` while building the tree.
    let mut stack: Vec<(usize, MindNode)> = vec![];

    for (raw_level, todo, label) in items {
        let level = raw_level.saturating_sub(min_level);
        let mut node = MindNode::new(next_id(), label);
        node.todo = todo;
        while let Some((top_lvl, _)) = stack.last() {
            if *top_lvl >= level {
                let (_, finished) = stack.pop().unwrap();
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    roots.push(finished);
                }
            } else {
                break;
            }
        }
        stack.push((level, node));
    }

    while let Some((_, finished)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(finished);
        } else {
            roots.push(finished);
        }
    }

    roots
}

/// Parse a full Markdown outline into a `MindMap`.
/// If there is a single top-level item, it becomes the root; otherwise they attach under `fallback_title`.
pub fn from_markdown(md: &str, fallback_title: &str) -> MindMap {
    let mut counter = 0u64;
    let mut gen_id = || {
        counter += 1;
        format!("n{counter}")
    };
    let mut roots = parse_outline_nodes(md, &mut gen_id);
    let root = if roots.len() == 1 {
        let mut r = roots.remove(0);
        r.id = "root".to_string();
        r
    } else {
        let title = if fallback_title.trim().is_empty() { "中心主题" } else { fallback_title.trim() };
        let mut r = MindNode::new("root", title);
        r.children = roots;
        r
    };
    MindMap {
        version: FORMAT_VERSION,
        layout: LayoutKind::LogicRight,
        theme: super::model::ThemeKind::Rainbow,
        edge_style: super::model::EdgeStyle::Bezier,
        numbering: super::model::NumberingKind::None,
        canvas_bg: Default::default(),
        grid_style: Default::default(),
        show_notes: false,
        hide_completed: false,
        image_display: Default::default(),
        default_node_width: None,
        root,
        floating: vec![],
        relationships: vec![],
        attachments: vec![],
        weak_clozes: vec![],
    }
}

fn parse_heading(s: &str) -> Option<(usize, &str)> {
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 { return None; }
    let rest = s[hashes..].strip_prefix(' ')?;
    Some((hashes, rest.trim()))
}

fn strip_list_marker(s: &str) -> (Option<bool>, &str) {
    if let Some(rest) = s.strip_prefix("- [ ] ") { return (Some(false), rest.trim()); }
    if let Some(rest) = s.strip_prefix("- [x] ").or_else(|| s.strip_prefix("- [X] ")) { return (Some(true), rest.trim()); }
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(prefix) { return (None, rest.trim()); }
    }
    // Numbered list (`1. Foo` or `1) Foo`)
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        let after = &s[digits..];
        if let Some(rest) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            return (None, rest.trim());
        }
    }
    (None, s)
}
