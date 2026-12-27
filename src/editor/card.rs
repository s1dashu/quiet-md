//! A card's text on a 卡片墙 (`crate::card_wall`): the same Markdown page without what a page has
//! around its text (title, outline, references), as tall as what is written. It never asks for a
//! name: the file takes its first line's when the card is put away (`name_of`).
use super::core::{Pos, Selection, TITLE};
use super::view::Editor;
use crate::model::{Block, Document};
use gpui::{ListAlignment, ListState, px};

/// Characters of the first line the file is named after.
const NAME: usize = 24;

/// Room beside the text, and over and under it, inside the card.
pub struct CardText { pub pad_x: f32, pub pad_y: f32 }

/// What a card is called: the start of its first line with words in it.
pub fn name_of(doc: &Document) -> String {
    fn first(blocks: &[Block]) -> Option<&str> {
        blocks.iter().find_map(|b| Some(b.text.text.trim()).filter(|t| t.chars().any(|c| c.is_alphanumeric())).or_else(|| first(&b.children)))
    }
    let line = first(&doc.blocks).unwrap_or_default().replace('\u{fffc}', "");
    let line = line.split(['。', '！', '？', '\n']).find(|s| !s.trim().is_empty()).unwrap_or_default().trim();
    let cut: String = line.chars().take(NAME).collect();
    cut.trim().to_string()
}

impl Editor {
    /// Shown as a card from here on.
    pub fn become_card(&mut self, pad_x: f32, pad_y: f32) {
        // every line measured, not only those in view: the card is as tall as they are (`card_height`)
        if self.card.is_none() { self.list = ListState::new(0, ListAlignment::Top, px(0.)).measure_all(); self.items_key = None; }
        self.card = Some(CardText { pad_x, pad_y });
        (self.cat_pinned, self.no_comments) = (false, true);
        self.keep_out_of_title();
    }

    /// How tall the text was when last drawn, its room over and under included.
    pub fn card_height(&self) -> Option<f32> {
        let (view, over) = (self.list.viewport_bounds(), f32::from(self.list.max_offset_for_scrollbar().y));
        if over > 0. { return Some(f32::from(view.size.height) + over) }
        let (first, last) = (self.list.bounds_for_item(0)?, self.list.bounds_for_item(self.list.item_count().checked_sub(1)?)?);
        Some(f32::from(last.bottom() - first.top()))
    }

    /// Something is being composed (an input method's candidates, a dictation still being rewritten).
    pub fn composing(&self) -> bool { self.marked.is_some() }

    /// The caret to the end of the text.
    pub fn caret_to_end(&mut self) {
        let units = self.core.units();
        let mut last = units.iter().rev().filter(|u| u.scope.is_none()).map(|u| u.id);
        let Some(mut at) = last.next() else { return };
        // over a last line of tags, not in it
        if units.len() > 2 && self.core.text_of(at).is_some_and(|t| !t.text.trim().is_empty() && t.text.split_whitespace().all(|w| w.starts_with('#') && w.len() > 1)) { at = last.next().filter(|b| *b != TITLE).unwrap_or(at); }
        let last = at;
        let end = self.core.text_of(last).map_or(0, |t| t.text.len());
        self.core.sel = Selection { anchor: Pos::new(last, end), head: Pos::new(last, end) };
        self.keep_out_of_title();
    }

    /// The caret to the text at `p`. False while it has not been drawn.
    pub fn caret_at(&mut self, p: gpui::Point<gpui::Pixels>, cx: &mut gpui::Context<Self>) -> bool {
        if self.cache.borrow().is_empty() { return false }
        if let Some((at, _)) = self.pos_at(p) && at.block != TITLE { self.set_caret(at, false); cx.notify(); }
        true
    }

    /// The caret's line on the screen, top and bottom, as last drawn.
    pub fn caret_y(&self) -> Option<(f32, f32)> {
        let head = self.core.sel.head;
        let cache = self.cache.borrow();
        let l = cache.get(&head.block)?;
        let y = f32::from(l.position_for(head.offset).y);
        Some((y, y + f32::from(l.line_height)))
    }

    /// The title is not shown, so the caret never rests in it (↑ or ⌫ from the first line would).
    pub(super) fn keep_out_of_title(&mut self) {
        if self.card.is_none() || self.core.sel.head.block != TITLE && self.core.sel.anchor.block != TITLE { return }
        let Some(first) = self.core.units().get(1).map(|u| u.id) else { return };
        let to = |p: Pos| if p.block == TITLE { Pos::new(first, 0) } else { p };
        self.core.sel = Selection { anchor: to(self.core.sel.anchor), head: to(self.core.sel.head) };
    }
}

#[cfg(test)]
mod tests {
    use super::name_of;
    use crate::model::{Block, Document};

    #[test]
    fn a_card_is_named_after_its_first_words() {
        let doc = |lines: &[&str]| Document { blocks: lines.iter().map(|l| Block::text(l)).collect(), ..Default::default() };
        assert_eq!(name_of(&doc(&["", "  下雪了。第一片落在手背上", "x"])), "下雪了");
        assert_eq!(name_of(&doc(&["……", "a b"])), "a b");
        assert_eq!(name_of(&doc(&[&"长".repeat(40)])).chars().count(), 24);
        assert_eq!(name_of(&doc(&[""])), "");
    }
}
