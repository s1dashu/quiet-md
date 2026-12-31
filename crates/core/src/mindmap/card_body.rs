//! Knowledge Card Markdown body parsing and cloze counting.
//!
//! Lives in `core/mindmap` (format layer) so `core/mindmap_model` (entity layer) stays free of
//! dependencies on `core/model` and `core/paste`.

use std::collections::HashSet;

use crate::mindmap_model::{
    CardBodyLine, CardBulletKind, HighlightColor, InlineClozeSpan, InlineColor, InlineSpan,
    MindMap, MindNode, NodeId, NodeShape, ParsedInlineText, card_body_cloze_count,
    inline_cloze_count, parse_code_line_with_clozes, parse_inline_rich,
};

/// Merge Quiet.md `RichText` marks (produced by `fdl_core::paste::markdown_to_blocks`) with
/// MarginNote inline markers (`==g:...==`, `[r:...]`, `__...__`, `{{...}}`, `#tag`) inside each span.
fn richtext_to_parsed_inline(rt: &crate::model::RichText) -> ParsedInlineText {
    let mut out = ParsedInlineText::default();
    let mut seen_tags = HashSet::new();
    for (range, m) in rt.spans() {
        let seg = &rt.text[range];
        if seg.is_empty() { continue; }
        let base_color = m.text_color.as_ref().and_then(|c| {
            let b = c.0.strip_prefix("light-").or_else(|| c.0.strip_prefix("medium-")).or_else(|| c.0.strip_prefix("deep-")).unwrap_or(&c.0);
            match b {
                "red" => Some(InlineColor::Red),
                "blue" => Some(InlineColor::Blue),
                "green" => Some(InlineColor::Green),
                "orange" | "yellow" | "amber" => Some(InlineColor::Amber),
                "purple" | "violet" => Some(InlineColor::Purple),
                _ => None,
            }
        });
        let base_hl = m.bg_color.as_ref().and_then(|c| HighlightColor::from_outline_bg(&c.0));
        let sub = if m.code {
            parse_code_line_with_clozes(seg)
        } else {
            parse_inline_rich(seg)
        };
        let off = out.plain.len();
        out.plain.push_str(&sub.plain);
        for t in sub.inline_tags {
            if seen_tags.insert(t.clone()) { out.inline_tags.push(t); }
        }
        for sp in sub.spans {
            let mut st = sp.style;
            st.bold |= m.bold;
            st.italic |= m.italic;
            st.underline |= m.underline || m.link.is_some();
            st.strikethrough |= m.strike;
            st.code |= m.code;
            if st.highlight.is_none() { st.highlight = base_hl; }
            if st.color.is_none() {
                st.color = base_color.or_else(|| m.link.as_ref().map(|_| InlineColor::Blue));
            }
            let start = off + sp.start;
            let end = off + sp.end;
            if let Some(last) = out.spans.last_mut()
                && last.end == start && last.style == st && last.tag == sp.tag
            {
                last.end = end;
            } else {
                out.spans.push(InlineSpan { start, end, style: st, tag: sp.tag });
            }
        }
        for c in sub.clozes {
            out.clozes.push(InlineClozeSpan { index: out.clozes.len(), start: off + c.start, end: off + c.end });
        }
    }
    out
}

/// Strip an optional leading `◆ ` / `◇ ` / `• ` / `● ` marker from a `RichText` paragraph.
fn strip_leading_symbol(rt: &crate::model::RichText) -> Option<(CardBulletKind, crate::model::RichText)> {
    let trimmed = rt.text.trim_start();
    let lead_ws = rt.text.len() - trimmed.len();
    let (kind, sym_len) = if let Some(rest) = trimmed.strip_prefix("◆ ").or_else(|| trimmed.strip_prefix("◇ ")) {
        (CardBulletKind::Diamond, trimmed.len() - rest.len())
    } else if let Some(rest) = trimmed.strip_prefix('◆').or_else(|| trimmed.strip_prefix('◇')) {
        let ws = rest.len() - rest.trim_start().len();
        (CardBulletKind::Diamond, trimmed.len() - rest.len() + ws)
    } else if let Some(rest) = trimmed.strip_prefix("• ").or_else(|| trimmed.strip_prefix("● ")) {
        (CardBulletKind::Dot, trimmed.len() - rest.len())
    } else {
        let rest = trimmed.strip_prefix('•').or_else(|| trimmed.strip_prefix('●'))?;
        let ws = rest.len() - rest.trim_start().len();
        (CardBulletKind::Dot, trimmed.len() - rest.len() + ws)
    };
    let mut copy = rt.clone();
    copy.replace(0..(lead_ws + sym_len), &crate::model::RichText::default());
    Some((kind, copy))
}

/// Parse a Card node's `note` directly through Quiet.md's native Markdown parser (`paste::markdown_to_blocks`)
/// combined with MarginNote inline rich text (`==g:...==`, `[r:...]`, `◆ `), producing cached layout lines.
pub fn parse_card_body(raw: &str) -> Vec<CardBodyLine> {
    if raw.trim().is_empty() { return vec![]; }
    let blocks = crate::paste::markdown_to_blocks(raw, crate::paste::Off { file: true, alt: true, ..Default::default() });
    let mut out = Vec::new();

    fn push_blocks(blocks: &[crate::model::Block], indent: u8, in_quote: bool, out: &mut Vec<CardBodyLine>) {
        let mut ord_seq = 0u32;
        for b in blocks {
            match &b.kind {
                crate::model::BlockKind::Ordered { seq } => {
                    ord_seq = seq.unwrap_or(ord_seq + 1);
                }
                _ => { ord_seq = 0; }
            }
            match &b.kind {
                crate::model::BlockKind::Divider => {
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Divider,
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed: ParsedInlineText::default(),
                    });
                }
                crate::model::BlockKind::Code { .. } => {
                    for line in b.text.text.split('\n') {
                        out.push(CardBodyLine {
                            bullet: CardBulletKind::Code,
                            indent_level: indent.min(4),
                            bullet_color: None,
                            parsed: parse_code_line_with_clozes(line),
                        });
                    }
                }
                crate::model::BlockKind::Quote => {
                    if !b.text.text.is_empty() {
                        let parsed = richtext_to_parsed_inline(&b.text);
                        out.push(CardBodyLine { bullet: CardBulletKind::Quote, indent_level: indent.min(4), bullet_color: None, parsed });
                    }
                    push_blocks(&b.children, indent, true, out);
                }
                crate::model::BlockKind::Heading { level: lvl, .. } => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Heading(*lvl),
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent, in_quote, out);
                    }
                }
                crate::model::BlockKind::Bullet => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Dot,
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
                crate::model::BlockKind::Ordered { .. } => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Ordered(ord_seq),
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
                crate::model::BlockKind::Todo { done } => {
                    let parsed = richtext_to_parsed_inline(&b.text);
                    out.push(CardBodyLine {
                        bullet: CardBulletKind::Todo(*done),
                        indent_level: indent.min(4),
                        bullet_color: None,
                        parsed,
                    });
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
                crate::model::BlockKind::Callout { .. } => {
                    if !b.text.text.is_empty() {
                        let parsed = richtext_to_parsed_inline(&b.text);
                        out.push(CardBodyLine { bullet: CardBulletKind::Quote, indent_level: indent.min(4), bullet_color: None, parsed });
                    }
                    push_blocks(&b.children, indent, true, out);
                }
                _ => {
                    if b.text.text.is_empty() && !b.children.is_empty() {
                        push_blocks(&b.children, indent, in_quote, out);
                        continue;
                    }
                    // Preserve explicit single-line breaks inside a paragraph (e.g., MarginNote lines without blank lines)
                    let mut start = 0usize;
                    let full = b.text.text.clone();
                    for part in full.split('\n') {
                        let end = start + part.len();
                        let sub_rt = b.text.slice(start..end);
                        start = end + 1;
                        let (bullet, parsed) = if let Some((sym, stripped)) = strip_leading_symbol(&sub_rt) {
                            (sym, richtext_to_parsed_inline(&stripped))
                        } else if in_quote {
                            (CardBulletKind::Quote, richtext_to_parsed_inline(&sub_rt))
                        } else {
                            (CardBulletKind::None, richtext_to_parsed_inline(&sub_rt))
                        };
                        out.push(CardBodyLine { bullet, indent_level: indent.min(4), bullet_color: None, parsed });
                    }
                    if !b.children.is_empty() {
                        push_blocks(&b.children, indent.saturating_add(1), in_quote, out);
                    }
                }
            }
        }
    }

    push_blocks(&blocks, 0, false, &mut out);
    while out.last().is_some_and(|l| l.bullet == CardBulletKind::None && l.parsed.plain.trim().is_empty()) {
        out.pop();
    }
    // Re-number inline `{{...}}` clozes sequentially across all lines of the card body
    // so multi-line cards never collide on `(node_id, cloze_index)`.
    let mut next_cloze = 0usize;
    for bl in &mut out {
        let mut remapped: Vec<(usize, usize)> = vec![];
        for sp in &mut bl.parsed.spans {
            if let Some(local) = sp.style.cloze_index {
                let global = if let Some(&(_, g)) = remapped.iter().find(|&&(l, _)| l == local) {
                    g
                } else {
                    let g = next_cloze;
                    next_cloze += 1;
                    remapped.push((local, g));
                    g
                };
                sp.style.cloze_index = Some(global);
            }
        }
        for cl in &mut bl.parsed.clozes {
            if let Some(&(_, g)) = remapped.iter().find(|&&(l, _)| l == cl.index) {
                cl.index = g;
            }
        }
    }
    out
}

impl MindNode {
    /// Number of inline `{{...}}` clozes inside this node's note / card body.
    pub fn note_cloze_count(&self) -> usize {
        let Some(nt) = self.note.as_deref() else { return 0 };
        if !nt.contains("{{") { return 0; }
        if self.shape == Some(NodeShape::Card) {
            card_body_cloze_count(&parse_card_body(nt))
        } else {
            inline_cloze_count(nt)
        }
    }

    /// Total number of inline `{{...}}` clozes across ALL text regions of this node
    /// (`text` -> `note`/card body -> `table` cells -> `callout` -> `boundary` -> `summary`).
    pub fn total_inline_cloze_count(&self) -> usize {
        self.text_cloze_count()
            + self.note_cloze_count()
            + self.table_cloze_count()
            + self.callout_cloze_count()
            + self.boundary_cloze_count()
            + self.summary_cloze_count()
    }

    /// Whether this node has any `{{...}}` cloze blank in any text field.
    pub fn has_any_inline_cloze(&self) -> bool {
        self.total_inline_cloze_count() > 0
    }
}

impl MindMap {
    pub fn inline_cloze_items(&self) -> Vec<(NodeId, usize)> {
        fn walk(n: &MindNode, out: &mut Vec<(NodeId, usize)>) {
            let count = n.total_inline_cloze_count();
            for i in 0..count {
                out.push((n.id.clone(), i));
            }
            if !n.collapsed {
                for c in &n.children { walk(c, out); }
                for sm in &n.summaries { walk(&sm.topic, out); }
            }
        }
        let mut out = vec![];
        walk(&self.root, &mut out);
        for f in &self.floating { walk(&f.root, &mut out); }
        for rel in &self.relationships {
            if let Some(lbl) = rel.label.as_deref().filter(|s| s.contains("{{")) {
                let count = inline_cloze_count(lbl);
                let key_id = Self::rel_cloze_key(&rel.id);
                for i in 0..count {
                    out.push((key_id.clone(), i));
                }
            }
        }
        out
    }
}
