//! Lossless bidirectional bridge between `MindMap` and Quiet.md's native `Document` outline
//! (`BlockKind::Bullet` / `BlockKind::Todo` / `BlockKind::Quote` + `RichText` `Marks`).
//!
//! Preserves all mind-map-only metadata (colors, shapes, embedded images, priorities, tags,
//! hyperlinks, boundaries, summaries, callouts, relationships, floating topics, layout, theme,
//! numbering, display settings) via a `BlockId -> NodeId` mapping so switching MindMap <-> Outline
//! is completely lossless even across edits, reorders, and undo/redo in Outline mode.

use super::model::{
    HighlightColor, InlineColor, MindMap, MindNode, NodeId, NodeTable, NodeTableCell, TableAlign, TableVAlign,
    parse_inline_rich,
};
use crate::model::{Align, Block, BlockId, BlockKind, ColorName, Document, Marks, RichText, Table, TableCell};
use std::collections::{HashMap, HashSet};

/// Tracks which outline `BlockId`s originated from which `MindNode` IDs (and note quotes).
#[derive(Clone, Debug, Default)]
pub struct OutlineMapping {
    pub block_to_node: HashMap<BlockId, NodeId>,
    pub note_blocks: HashMap<BlockId, NodeId>,
}

impl OutlineMapping {
    /// Reverse lookup: find the outline `BlockId` corresponding to a given `MindNode` ID.
    pub fn block_for_node(&self, node_id: &str) -> Option<BlockId> {
        self.block_to_node.iter().find_map(|(&bid, nid)| (nid == node_id).then_some(bid))
    }
}

/// Marker `bg_color` names reserved for representing `{{...}}` inline clozes cleanly in Outline
/// edit mode (rendered natively by Quiet.md's `Editor` as a warm amber-orange highlight + underline,
/// matching the MindMap canvas cue with zero literal `{{` / `}}` braces!).
pub const OUTLINE_CLOZE_BG: &str = "light-orange";
pub const OUTLINE_CLOZE_HIGHLIGHT_BG: &str = "orange";

/// Whether a Quiet.md `Marks` represents an inline cloze span in Outline mode.
pub fn is_outline_cloze_mark(m: &Marks) -> bool {
    m.bg_color.as_ref().is_some_and(|c| {
        c.0 == OUTLINE_CLOZE_BG
            || c.0 == OUTLINE_CLOZE_HIGHLIGHT_BG
            || (m.underline && matches!(c.0.as_str(), "green" | "blue" | "red"))
    })
}

/// Convert a mind map's inline markup (`**bold**`, `*italic*`, `__underline__`, `~~strike~~`,
/// `==highlight==`, `[r:red]`, `{{cloze}}`, `#tag`) into Quiet.md's native `RichText`.
/// Inline `{{...}}` clozes are mapped cleanly onto native highlight + underline marks
/// so Outline mode shows clean styled cloze cues without literal `{{` / `}}` braces,
/// while preserving all 4 highlight hues (`green`, `blue`, `red`, `orange`) losslessly!
pub fn inline_to_richtext(raw: &str) -> RichText {
    if raw.is_empty() {
        return RichText::default();
    }
    let parsed = parse_inline_rich(raw);
    let mut rt = RichText::default();

    for sp in &parsed.spans {
        let seg = &parsed.plain[sp.start..sp.end];
        let is_cloze = sp.style.cloze_index.is_some();
        let bg_color = match (is_cloze, sp.style.highlight) {
            (true, Some(HighlightColor::Green)) => Some(ColorName("green".to_string())),
            (true, Some(HighlightColor::Blue)) => Some(ColorName("blue".to_string())),
            (true, Some(HighlightColor::Pink)) => Some(ColorName("red".to_string())),
            (true, Some(HighlightColor::Yellow)) => Some(ColorName(OUTLINE_CLOZE_HIGHLIGHT_BG.to_string())),
            (true, None) => Some(ColorName(OUTLINE_CLOZE_BG.to_string())),
            (false, Some(hc)) => Some(ColorName(hc.outline_bg_name().to_string())),
            (false, None) => None,
        };
        let marks = Marks {
            bold: sp.style.bold,
            italic: sp.style.italic,
            underline: sp.style.underline || is_cloze,
            strike: sp.style.strikethrough,
            code: sp.style.code,
            text_color: sp.style.color.map(|c| ColorName(inline_color_to_name(c).to_string())),
            bg_color,
            ..Default::default()
        };
        rt.push(seg, marks);
    }
    rt
}

/// Convert Quiet.md's native `RichText` back into mind map inline markup (`**`, `*`, `__`, `~~`,
/// `==`, `[r:...]`, `{{...}}`), preserving `#tags` and manually typed `{{...}}` cleanly.
pub fn richtext_to_inline(rt: &RichText) -> String {
    let mut out = String::with_capacity(rt.text.len());
    let mut in_cloze = false;

    for (range, m) in rt.spans() {
        let raw_seg = &rt.text[range];
        if raw_seg.is_empty() { continue; }
        let clean_cow;
        let seg = if raw_seg.contains('\u{fffc}') {
            clean_cow = raw_seg.replace('\u{fffc}', "");
            clean_cow.as_str()
        } else {
            raw_seg
        };
        if seg.is_empty() { continue; }

        let is_cloze = is_outline_cloze_mark(m);
        let hl_color = match m.bg_color.as_ref().map(|c| c.0.as_str()) {
            Some(OUTLINE_CLOZE_BG) => None,
            Some(OUTLINE_CLOZE_HIGHLIGHT_BG) => Some(HighlightColor::Yellow),
            Some("green") if is_cloze => Some(HighlightColor::Green),
            Some("blue") if is_cloze => Some(HighlightColor::Blue),
            Some("red") if is_cloze => Some(HighlightColor::Pink),
            Some(name) => HighlightColor::from_outline_bg(name).or(Some(HighlightColor::Yellow)),
            None => None,
        };
        // Underline on a cloze span is the visual cloze cue, not an explicit `__underline__`.
        let explicit_underline = m.underline && !is_cloze;
        let color_prefix = m.text_color.as_ref().map(|c| c.0.as_str()).and_then(name_to_inline_prefix);
        let has_cm_wrap = m.code || m.bold || m.italic || m.strike || explicit_underline;
        // When a cloze span also has CommonMark delimiters (code / bold / italic / strike),
        // keep `{{...}}` INSIDE those delimiters so Markdown parsers never split `{{` from `}}`.
        if is_cloze && has_cm_wrap && !seg.trim().is_empty() {
            if in_cloze {
                out.push_str("}}");
                in_cloze = false;
            }
            let lead_len = seg.len() - seg.trim_start().len();
            let trimmed_start = &seg[lead_len..];
            let core = trimmed_start.trim_end();
            let trail = &trimmed_start[core.len()..];
            out.push_str(&seg[..lead_len]);
            let mut wrapped = format!("{{{{{core}}}}}");
            if m.code {
                wrapped = format!("`{wrapped}`");
            } else {
                if let Some(hc) = hl_color {
                    let hp = hc.inline_prefix();
                    wrapped = format!("=={hp}{wrapped}==");
                }
                if let Some(pref) = color_prefix { wrapped = format!("[{pref}{wrapped}]"); }
                if explicit_underline { wrapped = format!("__{wrapped}__"); }
                if m.strike { wrapped = format!("~~{wrapped}~~"); }
                if m.italic { wrapped = format!("*{wrapped}*"); }
                if m.bold { wrapped = format!("**{wrapped}**"); }
            }
            out.push_str(&wrapped);
            out.push_str(trail);
            continue;
        }
        if is_cloze != in_cloze {
            if in_cloze {
                out.push_str("}}");
            } else {
                out.push_str("{{");
            }
            in_cloze = is_cloze;
        }

        let has_mark = has_cm_wrap || hl_color.is_some() || color_prefix.is_some();
        if !has_mark || seg.trim().is_empty() {
            out.push_str(seg);
            continue;
        }

        // Preserve leading/trailing whitespace outside markers so delimiters stay clean.
        let lead_len = seg.len() - seg.trim_start().len();
        let trimmed_start = &seg[lead_len..];
        let core = trimmed_start.trim_end();
        let trail = &trimmed_start[core.len()..];

        out.push_str(&seg[..lead_len]);
        let mut wrapped = core.to_string();
        if m.code {
            wrapped = format!("`{wrapped}`");
        } else {
            if let Some(hc) = hl_color {
                let hp = hc.inline_prefix();
                wrapped = format!("=={hp}{wrapped}==");
            }
            if let Some(pref) = color_prefix { wrapped = format!("[{pref}{wrapped}]"); }
            if explicit_underline { wrapped = format!("__{wrapped}__"); }
            if m.strike { wrapped = format!("~~{wrapped}~~"); }
            if m.italic { wrapped = format!("*{wrapped}*"); }
            if m.bold { wrapped = format!("**{wrapped}**"); }
        }
        out.push_str(&wrapped);
        out.push_str(trail);
    }
    if in_cloze {
        out.push_str("}}");
    }
    // Merge adjacent identical CommonMark wrappers (`**A****B**` -> `**AB**`) so `****` never becomes literal asterisks.
    if out.contains("****") { out = out.replace("****", ""); }
    if out.contains("~~~~") { out = out.replace("~~~~", ""); }
    out
}

fn inline_color_to_name(c: InlineColor) -> &'static str {
    match c {
        InlineColor::Red => "red",
        InlineColor::Blue => "blue",
        InlineColor::Green => "green",
        InlineColor::Amber => "orange",
        InlineColor::Purple => "purple",
    }
}

fn name_to_inline_prefix(name: &str) -> Option<&'static str> {
    let base = name
        .strip_prefix("light-")
        .or_else(|| name.strip_prefix("medium-"))
        .or_else(|| name.strip_prefix("deep-"))
        .unwrap_or(name);
    match base {
        "red" => Some("r:"),
        "blue" => Some("b:"),
        "green" => Some("g:"),
        "orange" | "yellow" | "amber" => Some("o:"),
        "purple" | "violet" => Some("p:"),
        _ => None,
    }
}

fn make_note_quote(note: &str) -> Block {
    let mut q = Block::new(BlockKind::Quote, RichText::default());
    for line in note.lines() {
        let trimmed = line.trim_end();
        if !trimmed.is_empty() {
            q.children.push(Block::new(BlockKind::Text, inline_to_richtext(trimmed)));
        }
    }
    if q.children.is_empty() {
        q.children.push(Block::new(BlockKind::Text, inline_to_richtext(note.trim())));
    }
    q
}

fn collect_quote_text(block: &Block) -> String {
    let mut lines = vec![];
    fn walk(b: &Block, out: &mut Vec<String>) {
        if b.kind.has_text() {
            let t = richtext_to_inline(&b.text);
            if !t.trim().is_empty() {
                out.push(t);
            }
        }
        for c in &b.children { walk(c, out); }
    }
    walk(block, &mut lines);
    lines.join("\n")
}

fn node_table_to_block(nt: &NodeTable) -> Block {
    let mut norm = nt.clone();
    norm.normalize();
    let ncols = norm.ncols().max(1);
    let mut rows = Vec::with_capacity(norm.rows.len().max(1));
    for row in &norm.rows {
        let mut cells = Vec::with_capacity(ncols);
        for (c, src) in row.iter().enumerate() {
            if src.is_covered() {
                cells.push(TableCell::covered());
                continue;
            }
            let align = match norm.align_of(c) {
                TableAlign::Left => Align::Left,
                TableAlign::Center => Align::Center,
                TableAlign::Right => Align::Right,
            };
            let mut blk = Block::new(BlockKind::Text, inline_to_richtext(&src.text));
            blk.align = align;
            let mut cell = TableCell::empty();
            cell.blocks = vec![blk];
            cell.colspan = src.colspan.max(1) as u32;
            cell.rowspan = src.rowspan.max(1) as u32;
            cell.bg = src.bg.as_ref().map(|b| ColorName(b.clone()));
            cell.valign = src.valign.map(|v| v.as_str().to_string());
            cells.push(cell);
        }
        rows.push(cells);
    }
    let col_widths = (0..ncols)
        .map(|c| norm.manual_col_width(c).unwrap_or(Table::DEFAULT_WIDTH))
        .collect();
    let mut table = Table {
        markdown_widths: None,
        col_widths,
        header_rows: usize::from(norm.header_row),
        header_col: norm.header_col,
        caption: None,
        rows,
        nowrap: vec![],
    };
    table.repair();
    Block::new(BlockKind::Table(table), RichText::default())
}

fn table_block_to_node_table(t: &Table) -> NodeTable {
    let ncols = t.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let mut rows = Vec::with_capacity(t.rows.len().max(1));
    for r in &t.rows {
        let mut out_row = Vec::with_capacity(ncols);
        for c in r {
            if c.is_covered() {
                out_row.push(NodeTableCell::covered());
            } else {
                let text = c.blocks.iter()
                    .map(|b| richtext_to_inline(&b.text))
                    .collect::<Vec<_>>()
                    .join("\n");
                out_row.push(NodeTableCell {
                    text,
                    colspan: c.colspan.clamp(1, u8::MAX as u32) as u8,
                    rowspan: c.rowspan.clamp(1, u8::MAX as u32) as u8,
                    bg: c.bg.as_ref().map(|cn| cn.0.clone()),
                    valign: TableVAlign::from_opt_str(c.valign.as_deref()).filter(|&v| v != TableVAlign::Top),
                });
            }
        }
        out_row.resize_with(ncols, NodeTableCell::empty);
        rows.push(out_row);
    }
    let mut aligns = Vec::with_capacity(ncols);
    for c in 0..ncols {
        let of = |r: &Vec<TableCell>| r.get(c).filter(|x| !x.is_covered()).and_then(|x| x.blocks.first()).map(|b| b.align);
        let n = |a| t.rows.iter().filter(|r| of(r) == Some(a)).count();
        let head = t.rows.first().and_then(of).unwrap_or_default();
        let best = [Align::Left, Align::Center, Align::Right]
            .into_iter()
            .fold(head, |best, a| if n(a) > n(best) { a } else { best });
        aligns.push(match best {
            Align::Left | Align::Justify => TableAlign::Left,
            Align::Center => TableAlign::Center,
            Align::Right => TableAlign::Right,
        });
    }
    if aligns.iter().all(|&a| a == TableAlign::Left) {
        aligns.clear();
    }
    let mut col_widths: Vec<u16> = (0..ncols)
        .map(|c| {
            let w = t.col_widths.get(c).copied().unwrap_or(Table::DEFAULT_WIDTH);
            if (w - Table::DEFAULT_WIDTH).abs() < 0.5 { 0 } else { w.clamp(50., 420.).round() as u16 }
        })
        .collect();
    if col_widths.iter().all(|&w| w == 0) {
        col_widths.clear();
    }
    let mut nt = NodeTable {
        rows,
        header_row: t.header_rows > 0,
        header_col: t.header_col,
        aligns,
        col_widths,
    };
    nt.normalize();
    nt
}

fn table_contains_block(t: &Table, target: BlockId) -> bool {
    fn block_has(b: &Block, target: BlockId) -> bool {
        b.id == target || b.children.iter().any(|c| block_has(c, target))
    }
    t.rows.iter().flatten().any(|cell| cell.blocks.iter().any(|b| block_has(b, target)))
}

/// Build an editable Quiet.md `Document` outline from `map` along with a lossless `OutlineMapping`.
pub fn mindmap_to_outline_doc(map: &MindMap) -> (Document, OutlineMapping) {
    let mut mapping = OutlineMapping::default();

    fn convert_node(node: &MindNode, mapping: &mut OutlineMapping) -> Block {
        let kind = match node.todo {
            Some(done) => BlockKind::Todo { done },
            None => BlockKind::Bullet,
        };
        let mut b = Block::new(kind, inline_to_richtext(&node.text));
        b.folded = node.collapsed;
        mapping.block_to_node.insert(b.id, node.id.clone());

        if let Some(note) = node.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let q = make_note_quote(note);
            mapping.note_blocks.insert(q.id, node.id.clone());
            b.children.push(q);
        }
        if let Some(tbl) = &node.table {
            b.children.push(node_table_to_block(tbl));
        }
        for c in &node.children {
            b.children.push(convert_node(c, mapping));
        }
        b
    }

    let mut blocks = Vec::with_capacity(map.root.children.len() + 2);
    if let Some(note) = map.root.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let q = make_note_quote(note);
        mapping.note_blocks.insert(q.id, map.root.id.clone());
        blocks.push(q);
    }
    if let Some(tbl) = &map.root.table {
        blocks.push(node_table_to_block(tbl));
    }
    for c in &map.root.children {
        blocks.push(convert_node(c, &mut mapping));
    }
    if blocks.is_empty() {
        blocks.push(Block::new(BlockKind::Bullet, RichText::default()));
    }

    let doc = Document {
        title: inline_to_richtext(&map.root.text),
        blocks,
        ..Default::default()
    };
    (doc, mapping)
}

/// Synchronize edits made in the Quiet.md outline `Document` back into a `MindMap`,
/// preserving all mind-map-only metadata from `base` via `mapping`.
pub fn sync_outline_to_mindmap(base: &MindMap, doc: &Document, mapping: &OutlineMapping) -> MindMap {
    sync_outline_to_mindmap_with_focus(base, doc, mapping, None).0
}

/// Same as `sync_outline_to_mindmap`, additionally resolving `focused_block` (e.g. the Outline
/// caret's current `BlockId`) to its corresponding `NodeId` in the rebuilt `MindMap`.
pub fn sync_outline_to_mindmap_with_focus(
    base: &MindMap,
    doc: &Document,
    mapping: &OutlineMapping,
    focused_block: Option<BlockId>,
) -> (MindMap, Option<NodeId>) {
    if base.is_unsupported_version() {
        let focus = focused_block.and_then(|bid| mapping.block_to_node.get(&bid).cloned());
        return (base.clone(), focus);
    }
    let mut orig_nodes: HashMap<&str, &MindNode> = HashMap::new();
    fn index_tree<'a>(n: &'a MindNode, out: &mut HashMap<&'a str, &'a MindNode>) {
        out.insert(n.id.as_str(), n);
        for c in &n.children { index_tree(c, out); }
    }
    index_tree(&base.root, &mut orig_nodes);

    let mut used_ids: HashSet<String> = HashSet::new();
    used_ids.insert(base.root.id.clone());
    // Reserve floating topic & summary IDs so newly allocated nodes never collide with them.
    fn reserve_ids(n: &MindNode, used: &mut HashSet<String>) {
        used.insert(n.id.clone());
        for c in &n.children { reserve_ids(c, used); }
        for sm in &n.summaries { reserve_ids(&sm.topic, used); }
    }
    fn reserve_summaries(n: &MindNode, used: &mut HashSet<String>) {
        for sm in &n.summaries { reserve_ids(&sm.topic, used); }
        for c in &n.children { reserve_summaries(c, used); }
    }
    reserve_summaries(&base.root, &mut used_ids);
    for ft in &base.floating { reserve_ids(&ft.root, &mut used_ids); }

    /// Re-anchor `orig.summaries` ranges onto `rebuilt.children` using surviving child node IDs,
    /// so inserting, deleting, or reordering siblings in Outline Mode keeps summaries intact.
    fn remap_summaries(orig: &MindNode, rebuilt: &mut MindNode) {
        if orig.summaries.is_empty() { return; }
        rebuilt.summaries.clear();
        if rebuilt.children.is_empty() { return; }
        for sm in &orig.summaries {
            if sm.start > sm.end || sm.start >= orig.children.len() { continue; }
            let orig_end = sm.end.min(orig.children.len() - 1);
            let covered: HashSet<&str> = orig.children[sm.start..=orig_end].iter().map(|c| c.id.as_str()).collect();
            let mut new_min = usize::MAX;
            let mut new_max = 0usize;
            for (ni, child) in rebuilt.children.iter().enumerate() {
                if covered.contains(child.id.as_str()) {
                    new_min = new_min.min(ni);
                    new_max = new_max.max(ni);
                }
            }
            if new_min != usize::MAX && new_min <= new_max {
                let mut cloned_sm = sm.clone();
                cloned_sm.start = new_min;
                cloned_sm.end = new_max;
                rebuilt.summaries.push(cloned_sm);
            }
        }
    }

    let mut counter: u64 = (orig_nodes.len() + used_ids.len()) as u64 + 1;
    let mut alloc_id = |used: &mut HashSet<String>| -> NodeId {
        loop {
            let cand = format!("n{counter}");
            counter += 1;
            if used.insert(cand.clone()) { return cand; }
        }
    };

    fn quote_contains(b: &Block, target: BlockId) -> bool {
        b.id == target || b.children.iter().any(|c| quote_contains(c, target))
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_block(
        b: &Block,
        orig_nodes: &HashMap<&str, &MindNode>,
        mapping: &OutlineMapping,
        used_ids: &mut HashSet<String>,
        alloc_id: &mut impl FnMut(&mut HashSet<String>) -> NodeId,
        focused_block: Option<BlockId>,
        resolved_focus: &mut Option<NodeId>,
    ) -> Option<MindNode> {
        if matches!(b.kind, BlockKind::Quote | BlockKind::Divider | BlockKind::Table(_)) {
            return None;
        }
        let text = richtext_to_inline(&b.text);
        let mapped_orig = mapping.block_to_node.get(&b.id)
            .filter(|nid| !used_ids.contains(nid.as_str()))
            .and_then(|nid| orig_nodes.get(nid.as_str()).copied());

        let mut node = if let Some(orig) = mapped_orig {
            used_ids.insert(orig.id.clone());
            let mut cloned = orig.clone();
            cloned.text = text;
            cloned.children.clear();
            cloned
        } else {
            // Skip completely empty newly-typed placeholder bullets that have no children.
            if text.trim().is_empty() && b.children.is_empty() && !matches!(b.kind, BlockKind::Todo { .. }) {
                return None;
            }
            MindNode::new(alloc_id(used_ids), text)
        };

        if focused_block == Some(b.id) {
            *resolved_focus = Some(node.id.clone());
        }

        node.collapsed = b.folded;
        node.todo = match b.kind {
            BlockKind::Todo { done } => Some(done),
            _ => None,
        };

        // Direct Quote children become this node's note; direct Table child becomes this node's
        // embedded table; other children become child MindNodes.
        let mut note_parts = vec![];
        let mut table_out = None;
        for c in &b.children {
            if matches!(c.kind, BlockKind::Quote) {
                if let Some(fb) = focused_block && quote_contains(c, fb) {
                    *resolved_focus = Some(node.id.clone());
                }
                let qt = collect_quote_text(c);
                if !qt.trim().is_empty() {
                    note_parts.push(qt);
                }
            } else if let BlockKind::Table(t) = &c.kind {
                if let Some(fb) = focused_block && (c.id == fb || table_contains_block(t, fb)) {
                    *resolved_focus = Some(node.id.clone());
                }
                if table_out.is_none() {
                    table_out = Some(table_block_to_node_table(t));
                }
            } else if let Some(child_node) = rebuild_block(c, orig_nodes, mapping, used_ids, alloc_id, focused_block, resolved_focus) {
                node.children.push(child_node);
            }
        }
        node.note = if note_parts.is_empty() { None } else { Some(note_parts.join("\n")) };
        node.table = table_out;
        if let Some(orig) = mapped_orig {
            remap_summaries(orig, &mut node);
        }
        Some(node)
    }

    let mut root = base.root.clone();
    let title_text = richtext_to_inline(&doc.title);
    root.text = if title_text.trim().is_empty() { "中心主题".to_string() } else { title_text };
    root.children.clear();

    let mut resolved_focus = None;
    let mut root_note_parts = vec![];
    let mut root_table = None;
    for b in &doc.blocks {
        if matches!(b.kind, BlockKind::Quote) {
            if let Some(fb) = focused_block && quote_contains(b, fb) {
                resolved_focus = Some(root.id.clone());
            }
            let qt = collect_quote_text(b);
            if !qt.trim().is_empty() {
                root_note_parts.push(qt);
            }
        } else if let BlockKind::Table(t) = &b.kind {
            if let Some(fb) = focused_block && (b.id == fb || table_contains_block(t, fb)) {
                resolved_focus = Some(root.id.clone());
            }
            if root_table.is_none() {
                root_table = Some(table_block_to_node_table(t));
            }
        } else if let Some(child) = rebuild_block(b, &orig_nodes, mapping, &mut used_ids, &mut alloc_id, focused_block, &mut resolved_focus) {
            root.children.push(child);
        }
    }
    root.note = if root_note_parts.is_empty() { None } else { Some(root_note_parts.join("\n")) };
    root.table = root_table;
    remap_summaries(&base.root, &mut root);

    let mut live_ids = HashSet::new();
    reserve_ids(&root, &mut live_ids);
    for ft in &base.floating { reserve_ids(&ft.root, &mut live_ids); }

    let mut out = base.clone();
    out.root = root;
    out.relationships.retain(|r| live_ids.contains(&r.from) && live_ids.contains(&r.to));
    (out, resolved_focus)
}

/// Expand MarginNote inline markers (`==g:...==`, `[r:...]`, `__...__`, `{{...}}`) inside a
/// `RichText` that was already parsed by `paste::markdown_to_blocks`, merging with existing `Marks`.
fn expand_inline_marks_in_richtext(rt: &RichText) -> RichText {
    if rt.text.is_empty() { return RichText::default(); }
    let mut out = RichText::default();
    for (range, base_m) in rt.spans() {
        let seg = &rt.text[range];
        if seg.is_empty() { continue; }
        if base_m.code {
            if seg.contains("{{") && seg.contains("}}") {
                let mut rest = seg;
                while let Some(s) = rest.find("{{") {
                    if s > 0 {
                        out.push(&rest[..s], base_m.clone());
                    }
                    let after = &rest[s + 2..];
                    if let Some(e) = after.find("}}") && e > 0 {
                        let mut cm = base_m.clone();
                        cm.underline = true;
                        cm.bg_color = Some(ColorName(OUTLINE_CLOZE_BG.to_string()));
                        out.push(&after[..e], cm);
                        rest = &after[e + 2..];
                    } else {
                        out.push(&rest[s..], base_m.clone());
                        rest = "";
                        break;
                    }
                }
                if !rest.is_empty() {
                    out.push(rest, base_m.clone());
                }
            } else {
                out.push(seg, base_m.clone());
            }
            continue;
        }
        let sub = inline_to_richtext(seg);
        for (sr, sm_ref) in sub.spans() {
            let mut sm = sm_ref.clone();
            let text = &sub.text[sr];
            sm.bold |= base_m.bold;
            sm.italic |= base_m.italic;
            sm.underline |= base_m.underline;
            sm.strike |= base_m.strike;
            sm.code |= base_m.code;
            if sm.link.is_none() { sm.link = base_m.link.clone(); }
            if sm.text_color.is_none() { sm.text_color = base_m.text_color.clone(); }
            if sm.bg_color.is_none() { sm.bg_color = base_m.bg_color.clone(); }
            out.push(text, sm);
        }
    }
    out
}

/// Convert a MarginNote-style Card node into a native Quiet.md `Document` for the on-demand
/// Markdown `Editor` side drawer (reusing Quiet.md's native Markdown parser + rich highlights).
pub fn card_node_to_doc(node: &MindNode) -> Document {
    fn expand_block(b: &mut Block) {
        if !matches!(b.kind, BlockKind::Code { .. }) {
            b.text = expand_inline_marks_in_richtext(&b.text);
        }
        for c in &mut b.children {
            expand_block(c);
        }
    }
    let mut blocks = match node.note.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(raw) => {
            let mut bs = crate::paste::markdown_to_blocks(raw, crate::paste::Off { file: true, alt: true, ..Default::default() });
            for b in &mut bs { expand_block(b); }
            bs
        }
        None => vec![],
    };
    if blocks.is_empty() {
        blocks.push(Block::text(""));
    }
    Document {
        title: inline_to_richtext(&node.text),
        blocks,
        ..Default::default()
    }
}

/// Serialize a native Quiet.md `Document` edited in the Card side drawer back into
/// `(node.text, node.note)` Markdown + rich highlight/color syntax without losing formatting.
pub fn doc_to_card_node_fields(doc: &Document) -> (String, Option<String>) {
    fn write_blocks(blocks: &[Block], indent: usize, in_quote: bool, out: &mut Vec<String>) {
        let mut ord_seq = 0u32;
        for b in blocks {
            match &b.kind {
                BlockKind::Ordered { seq } => { ord_seq = seq.unwrap_or(ord_seq + 1); }
                _ => { ord_seq = 0; }
            }
            let pad = "    ".repeat(indent);
            let qpref = if in_quote { "> " } else { "" };
            match &b.kind {
                BlockKind::Divider => {
                    out.push(format!("{qpref}{pad}---"));
                }
                BlockKind::Code { lang, .. } => {
                    out.push(format!("{qpref}{pad}```{lang}"));
                    for line in b.text.text.split('\n') {
                        out.push(format!("{qpref}{pad}{line}"));
                    }
                    out.push(format!("{qpref}{pad}```"));
                }
                BlockKind::Quote | BlockKind::Callout { .. } => {
                    let t = richtext_to_inline(&b.text);
                    if !t.trim().is_empty() {
                        out.push(format!("> {t}"));
                    }
                    write_blocks(&b.children, indent, true, out);
                }
                BlockKind::Heading { level: lvl, .. } => {
                    let hashes = "#".repeat((*lvl).clamp(1, 6) as usize);
                    let t = richtext_to_inline(&b.text);
                    out.push(format!("{qpref}{pad}{hashes} {t}"));
                    if !b.children.is_empty() {
                        write_blocks(&b.children, indent, in_quote, out);
                    }
                }
                BlockKind::Bullet => {
                    let t = richtext_to_inline(&b.text);
                    out.push(format!("{qpref}{pad}- {t}"));
                    if !b.children.is_empty() {
                        write_blocks(&b.children, indent + 1, in_quote, out);
                    }
                }
                BlockKind::Ordered { .. } => {
                    let t = richtext_to_inline(&b.text);
                    out.push(format!("{qpref}{pad}{ord_seq}. {t}"));
                    if !b.children.is_empty() {
                        write_blocks(&b.children, indent + 1, in_quote, out);
                    }
                }
                BlockKind::Todo { done } => {
                    let mark = if *done { "x" } else { " " };
                    let t = richtext_to_inline(&b.text);
                    out.push(format!("{qpref}{pad}- [{mark}] {t}"));
                    if !b.children.is_empty() {
                        write_blocks(&b.children, indent + 1, in_quote, out);
                    }
                }
                _ => {
                    let t = richtext_to_inline(&b.text);
                    if !t.trim().is_empty() {
                        for line in t.split('\n') {
                            out.push(format!("{qpref}{pad}{line}"));
                        }
                    }
                    if !b.children.is_empty() {
                        write_blocks(&b.children, indent + usize::from(!t.trim().is_empty()), in_quote, out);
                    }
                }
            }
        }
    }

    let title = richtext_to_inline(&doc.title);
    let mut lines = vec![];
    write_blocks(&doc.blocks, 0, false, &mut lines);
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let body = if lines.is_empty() { None } else { Some(lines.join("\n")) };
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mindmap::{EdgeStyle, LayoutKind, MindMapEditor, NodeImage, NodeShape, NumberingKind, ThemeKind};

    #[test]
    fn inline_richtext_round_trip_preserves_marks_clozes_and_tags() {
        let src = "理解 ==**核心原理**== 与 [r:{{所有权}}] __借用__ ~~旧写法~~ #重点";
        let rt = inline_to_richtext(src);
        // Cloze is represented natively by warm-orange highlight + underline with NO literal `{{`/`}}`!
        assert!(!rt.text.contains("{{") && !rt.text.contains("}}"));
        assert!(rt.text.contains("所有权") && rt.text.contains("#重点"));
        assert!(rt.spans().any(|(r, m)| &rt.text[r] == "所有权" && is_outline_cloze_mark(m)));
        let back = richtext_to_inline(&rt);
        let p_src = parse_inline_rich(src);
        let p_back = parse_inline_rich(&back);
        assert_eq!(p_back.plain, p_src.plain);
        assert_eq!(p_back.clozes.len(), 1);
        assert_eq!(p_back.inline_tags, vec!["重点".to_string()]);
        assert!(p_back.spans.iter().any(|sp| sp.style.bold && sp.style.highlight.is_some()));
        assert!(p_back.spans.iter().any(|sp| sp.style.color == Some(InlineColor::Red) && sp.style.cloze_index == Some(0)));
        assert!(p_back.spans.iter().any(|sp| sp.style.underline));
        assert!(p_back.spans.iter().any(|sp| sp.style.strikethrough));
    }

    #[test]
    fn outline_round_trip_preserves_all_mindmap_metadata_and_syncs_edits() {
        let mut ed = MindMapEditor::new(MindMap::starter("产品架构"));
        ed.set_layout(LayoutKind::LogicRight);
        ed.set_theme(ThemeKind::Ocean);
        ed.set_edge_style(EdgeStyle::Orthogonal);
        ed.set_numbering(NumberingKind::Decimal);
        ed.set_show_notes(true);
        ed.set_node_color("n1", Some("#e11d48".into()));
        ed.set_node_icon("n1", Some("🎯".into()));
        ed.set_note("n1", Some("核心模块说明".into()));
        ed.set_link("n1", Some("https://quiet.md".into()));
        ed.toggle_tag("n1", "P0");
        ed.toggle_boundary("n1");
        ed.set_callout("n1", Some("重点".into()));
        ed.set_node_image("n1", Some(NodeImage { data_url: "data:image/png;base64,AA".into(), width: 100, height: 80, scale_pct: Some(120) }));
        ed.select("n1");
        ed.set_selected_shape(Some(NodeShape::Pill));
        ed.set_selected_priority(Some(1));
        ed.cycle_todo("n2");
        ed.toggle_todo_checked("n2");
        ed.add_child("n1", "子项 1");
        ed.toggle_collapse("n1");
        ed.add_relationship("n1", "n2", Some("依赖".into()));
        ed.add_floating("自由卡片", 240., -100.);

        // Convert to Quiet.md Document outline
        let (mut doc, mapping) = mindmap_to_outline_doc(&ed.map);
        assert_eq!(doc.title.plain_text(), "产品架构");
        assert_eq!(doc.blocks.len(), 3);
        assert!(doc.blocks[0].folded);
        assert!(matches!(doc.blocks[1].kind, BlockKind::Todo { done: true }));

        // Edit in Outline mode: rename n1, edit its note quote, uncheck n2, add a new sibling block
        doc.title = RichText::plain("产品架构 v2");
        doc.blocks[0].text = RichText::plain("核心引擎");
        doc.blocks[0].folded = false;
        doc.blocks[0].children[0].children[0].text = RichText::plain("更新后的备注");
        doc.blocks[1].kind = BlockKind::Todo { done: false };
        doc.blocks.push(Block::new(BlockKind::Bullet, RichText::plain("新增分支")));

        // Sync back to MindMap
        let synced = sync_outline_to_mindmap(&ed.map, &doc, &mapping);
        assert_eq!(synced.root.text, "产品架构 v2");
        assert_eq!(synced.layout, LayoutKind::LogicRight);
        assert_eq!(synced.theme, ThemeKind::Ocean);
        assert_eq!(synced.numbering, NumberingKind::Decimal);
        assert!(synced.show_notes);
        assert_eq!(synced.floating.len(), 1);
        assert_eq!(synced.relationships.len(), 1);
        assert_eq!(synced.root.children.len(), 4);

        // Verify n1 kept 100% of its mindmap metadata while reflecting outline edits!
        let n1 = synced.find("n1").unwrap();
        assert_eq!(n1.text, "核心引擎");
        assert!(!n1.collapsed);
        assert_eq!(n1.note.as_deref(), Some("更新后的备注"));
        assert_eq!(n1.color.as_deref(), Some("#e11d48"));
        assert_eq!(n1.icon.as_deref(), Some("🎯"));
        assert_eq!(n1.link.as_deref(), Some("https://quiet.md"));
        assert_eq!(n1.tags, vec!["P0"]);
        assert!(n1.boundary.is_some());
        assert_eq!(n1.callout.as_deref(), Some("重点"));
        assert!(n1.image.is_some());
        assert_eq!(n1.shape, Some(NodeShape::Pill));
        assert_eq!(n1.priority, Some(1));

        // Verify n2 todo toggled & new block added
        assert_eq!(synced.find("n2").unwrap().todo, Some(false));
        assert_eq!(synced.root.children[3].text, "新增分支");
    }

    #[test]
    fn outline_focus_preserves_existing_and_new_nodes() {
        let mut ed = MindMapEditor::new(MindMap::starter("焦点测试"));
        ed.set_note("n1", Some("备注行".into()));
        let (mut doc, mapping) = mindmap_to_outline_doc(&ed.map);
        let b_n1 = mapping.block_for_node("n1").expect("n1 block id");
        assert_eq!(doc.blocks[0].id, b_n1);
        let note_quote_id = doc.blocks[0].children[0].id;

        // Cursor on existing node block -> returns "n1"
        let (_, focused) = sync_outline_to_mindmap_with_focus(&ed.map, &doc, &mapping, Some(b_n1));
        assert_eq!(focused.as_deref(), Some("n1"));

        // Cursor inside note quote -> returns owning node "n1"
        let (_, focused_note) = sync_outline_to_mindmap_with_focus(&ed.map, &doc, &mapping, Some(note_quote_id));
        assert_eq!(focused_note.as_deref(), Some("n1"));

        // Cursor on a newly inserted outline block -> returns newly assigned NodeId
        let new_blk = Block::new(BlockKind::Bullet, RichText::plain("新节点"));
        let new_blk_id = new_blk.id;
        doc.blocks.push(new_blk);
        let (synced, focused_new) = sync_outline_to_mindmap_with_focus(&ed.map, &doc, &mapping, Some(new_blk_id));
        let new_id = focused_new.expect("new node focus id");
        assert_eq!(synced.find(&new_id).unwrap().text, "新节点");
    }

    #[test]
    fn outline_round_trip_preserves_and_syncs_node_table() {
        let mut ed = MindMapEditor::new(MindMap::starter("表格同步"));
        ed.insert_default_table("n1", 2, 2);
        ed.set_table_cell("n1", 0, 0, "项目".into());
        ed.set_table_cell("n1", 0, 1, "状态".into());
        ed.set_table_cell("n1", 1, 0, "导图表格".into());
        ed.set_table_cell("n1", 1, 1, "已完成".into());
        ed.add_table_row("n1", Some(1));
        ed.merge_table_cells("n1", (1, 0), (2, 0));
        ed.toggle_table_header_col("n1");
        ed.set_table_cells_bg("n1", (1, 0), (1, 0), Some("light-green".into()));
        ed.cycle_table_cells_valign("n1", (1, 0), (1, 0));
        ed.set_table_col_width("n1", 0, Some(160));
        ed.cycle_table_col_align("n1", 1); // Center

        let (mut doc, mapping) = mindmap_to_outline_doc(&ed.map);
        let tbl_blk = &mut doc.blocks[0].children[0];
        let cell_blk_id = match &mut tbl_blk.kind {
            BlockKind::Table(t) => {
                assert_eq!(t.rows.len(), 3);
                assert_eq!(t.header_rows, 1);
                assert!(t.header_col);
                assert_eq!(t.rows[1][0].rowspan, 2);
                assert!(t.rows[2][0].is_covered());
                assert_eq!(t.rows[1][0].bg.as_ref().map(|c| c.0.as_str()), Some("light-green"));
                assert_eq!(t.rows[1][0].valign.as_deref(), Some("middle"));
                assert_eq!(t.rows[1][0].blocks[0].text.plain_text(), "导图表格");
                t.rows[1][1].blocks[0].text = RichText::plain("已上线");
                t.rows[1][1].blocks[0].id
            }
            other => panic!("expected BlockKind::Table, got {other:?}"),
        };

        let (synced, focused) = sync_outline_to_mindmap_with_focus(&ed.map, &doc, &mapping, Some(cell_blk_id));
        assert_eq!(focused.as_deref(), Some("n1"));
        let nt = synced.find("n1").unwrap().table.as_ref().expect("node table synced");
        assert_eq!(nt.cell(1, 1), "已上线");
        assert_eq!(nt.align_of(1), TableAlign::Center);
        assert!(nt.header_row && nt.header_col);
        assert_eq!(nt.cell_ref(1, 0).unwrap().rowspan, 2);
        assert!(nt.rows[2][0].is_covered());
        assert_eq!(nt.cell_ref(1, 0).unwrap().bg.as_deref(), Some("light-green"));
        assert_eq!(nt.cell_ref(1, 0).unwrap().valign, Some(TableVAlign::Middle));
        assert_eq!(nt.manual_col_width(0), Some(160.));
    }
}
