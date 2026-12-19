//! What an agent's panel attaches from this editor (`crate::agent_panel`; the desktop attaches
//! nothing): the selection now — text, a 数据表's cells, rows or columns, the open 画板's
//! elements — as a passage for the model context, and the passages kept by ⌘-selecting marked
//! in the page (`attached`). Nothing is stored in the document.

#![cfg_attr(not(target_family = "wasm"), allow(dead_code))]

use super::core::{Pos, Selection};
use super::view::Editor;
use crate::agent_context as panel;
use crate::agent_context::{Doc, Passage};
use crate::model::BlockId;
use gpui::*;

impl Editor {
    /// The selection now, as a passage: in the open board, else in a table that has the focus,
    /// else the text selected. `doc` is this page.
    pub fn live_pick(&self, doc: &Doc, window: &Window, cx: &App) -> Option<Passage> {
        if let Some((id, items)) = self.board_pick(cx) {
            if items.is_empty() { return None }
            let at = if self.board_file { None } else { fdl_core::block_ref::pin_of(&self.core.doc, id) };
            let ids = items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>().join(",");
            return Some(Passage { key: format!("b:{}:{id:?}:{ids}", doc.path), block: panel::board_block(doc, at.as_deref(), &items), mark: None });
        }
        if let Some((id, p)) = self.table_pick(window, cx) {
            let p = p?;
            let at = if self.table_file { None } else { fdl_core::block_ref::pin_of(&self.core.doc, id) };
            let rows = p.rows.iter().map(|r| r.0.to_string()).collect::<Vec<_>>().join(",");
            return Some(Passage { key: format!("d:{}:{id:?}:{}:{rows}:{}", doc.path, p.table, p.header.join("|")), block: panel::table_block(doc, at.as_deref(), &p), mark: None });
        }
        if self.read_only { return None }
        let p = panel::picked(&self.core)?;
        let (s, e) = self.core.ordered_in(&self.core.units());
        Some(Passage { key: format!("t:{}:{:?}:{}:{:?}:{}", doc.path, s.block, s.offset, e.block, e.offset), block: panel::text_block(doc, &p), mark: Some(Selection { anchor: s, head: e }) })
    }

    /// The kept passages' part of block `id` (`units`: the page's), to mark: clamped to its text,
    /// as the page may have changed under them.
    pub(super) fn attached_in(&self, id: BlockId, units: &[super::core::Unit]) -> Vec<std::ops::Range<usize>> {
        if self.attached.is_empty() { return vec![] }
        let at = |b: BlockId| units.iter().position(|u| u.id == b);
        let (Some(i), len) = (at(id), self.core.len_of(id)) else { return vec![] };
        self.attached.iter().filter_map(|m| {
            let (Pos { block: sb, offset: so }, Pos { block: eb, offset: eo }) = (m.anchor, m.head);
            let (si, ei) = (at(sb)?, at(eb)?);
            if i < si || i > ei { return None }
            let a = if i == si { so.min(len) } else { 0 };
            let b = if i == ei { eo.min(len) } else { len };
            (a < b).then_some(a..b)
        }).collect()
    }
}
