//! Compact, independently scrollable navigation for the editor's visible rows.

use super::catalogue::{BAR_LANE, CatMode, PIN_H};
use super::quick_navigation_branch::RailBranch;
use super::render::{Item, Reveal};
use super::view::Editor;
use crate::design::{color, scroll};
use crate::editor_ui::{TipExt, TipSide};
use crate::model::{Block, BlockId, BlockKind};
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

const WIDTH: f32 = 36.;
/// Leave the sidebar's resize target (9pt over the note) clear.
const LEFT_INSET: f32 = 10.;
pub(super) const ROW: f32 = 12.;
const PREVIEW_COLUMNS: usize = 28;
const PREVIEW_LEN: usize = 3 * PREVIEW_COLUMNS;

actions!(quick_navigation, [FocusRail, Previous, Next, First, Last, Activate, OpenBranch, CloseBranch, Back]);

pub(super) fn bind_keys(cx: &mut App) {
    for context in ["Editor", "EditorRO", "EditorVim"] {
        cx.bind_keys([KeyBinding::new("alt-shift-o", FocusRail, Some(context))]);
    }
    let context = Some("QuickNavigation");
    cx.bind_keys([
        KeyBinding::new("up", Previous, context),
        KeyBinding::new("down", Next, context),
        KeyBinding::new("home", First, context),
        KeyBinding::new("end", Last, context),
        KeyBinding::new("enter", Activate, context),
        KeyBinding::new("space", Activate, context),
        KeyBinding::new("right", OpenBranch, context),
        KeyBinding::new("left", CloseBranch, context),
        KeyBinding::new("escape", Back, context),
    ]);
}

#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub(super) id: BlockId,
    item: usize,
    pub(super) level: u8,
}

impl Mark {
    pub(super) fn for_block(block: &Block, item: usize) -> Option<Self> {
        let level = match block.kind {
            BlockKind::Heading { level, .. } => level.max(1),
            BlockKind::Text if !block.text.text.trim().is_empty() => 0,
            _ => return None,
        };
        Some(Self { id: block.id, item, level })
    }

    fn width(self) -> f32 {
        if self.level == 0 { 10. } else { 21. - 3. * f32::from((self.level - 1).min(3)) }
    }
}

/// Collects marks in the same pass that builds the editor's visible rows.
#[derive(Default)]
pub(super) struct RailIndex {
    marks: Vec<Mark>,
    has_heading: bool,
}

impl RailIndex {
    pub(super) fn push(&mut self, block: &Block, item: usize) {
        let heading = matches!(block.kind, BlockKind::Heading { .. });
        if self.has_heading && !heading { return; }
        if heading && !self.has_heading {
            self.marks.clear();
            self.has_heading = true;
        }
        if let Some(mark) = Mark::for_block(block, item) { self.marks.push(mark); }
    }
}

fn mark_at(marks: &[Mark], item: usize) -> Option<usize> {
    marks.partition_point(|m| m.item <= item).checked_sub(1)
}

fn preview(text: &str) -> String {
    let mut chars = text.trim_start().graphemes(true);
    let mut summary = String::new();
    let mut space = false;
    let mut columns = 0;
    for g in chars.by_ref().take(PREVIEW_LEN) {
        if g.chars().all(|c| c.is_whitespace() || c.is_control()) {
            space = !summary.is_empty();
        } else {
            if columns >= PREVIEW_COLUMNS {
                summary.push('\n');
                columns = 0;
            } else if space {
                summary.push(' ');
                columns += 1;
            }
            summary.push_str(g);
            columns += 1;
            space = false;
        }
    }
    if chars.next().is_some() { summary.push('…'); }
    if summary.is_empty() { summary.push_str(crate::settings::tr("空标题", "Empty heading")); }
    summary
}

pub(super) struct QuickNavigation {
    pub(super) marks: Rc<Vec<Mark>>,
    pub(super) branch: RailBranch,
    generation: Option<u64>,
    pub(super) scroll: UniformListScrollHandle,
    bar: Rc<scroll::ScrollBar>,
    focus: FocusHandle,
    cursor: Option<usize>,
    active: Option<usize>,
    seen_top: Option<usize>,
    jumping: bool,
    showing: bool,
}

impl QuickNavigation {
    pub(super) fn new(cx: &mut App) -> Self {
        Self { marks: Rc::default(), branch: RailBranch::default(), generation: None, scroll: UniformListScrollHandle::new(), bar: Rc::default(),
            focus: cx.focus_handle().tab_stop(true), cursor: None, active: None, seen_top: None, jumping: false, showing: false }
    }

    pub(super) fn needs_index(&self, generation: u64) -> bool { self.generation != Some(generation) }

    pub(super) fn set_index(&mut self, generation: u64, RailIndex { marks, has_heading }: RailIndex) {
        let had_heading = self.marks.first().is_some_and(|mark| mark.level != 0);
        if has_heading != had_heading {
            self.scroll.0.borrow().base_handle.set_offset(point(px(0.), px(0.)));
        }
        self.branch.reindex(&marks);
        self.generation = Some(generation);
        self.marks = Rc::new(marks);
        self.seen_top = None;
        self.active = None;
        self.cursor = None;
        self.jumping = false;
    }

    pub(super) fn has_focus(&self, window: &Window) -> bool { self.focus.is_focused(window) }

    pub(super) fn keyboard_row(&self) -> usize {
        let handle = &self.scroll.0.borrow().base_handle;
        let first = (-f32::from(handle.offset().y) / ROW).max(0.) as usize;
        let last = first + (f32::from(handle.bounds().size.height) / ROW).ceil() as usize;
        self.cursor.or(self.active.filter(|ix| (first..=last).contains(ix))).unwrap_or(first)
            .min(self.marks.len().saturating_sub(1))
    }

    fn move_cursor(&mut self, ix: usize, cx: &mut Context<Editor>) {
        self.cursor = Some(ix.min(self.marks.len().saturating_sub(1)));
        self.scroll.scroll_to_item(self.keyboard_row(), ScrollStrategy::Nearest);
        cx.notify();
    }
}

impl Editor {
    pub(super) fn focus_quick_navigation(&mut self, _: &FocusRail, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_nav.showing {
            self.quick_nav.focus.focus(window, cx);
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// Uses the virtualized page's logical scroll position, not estimated pixel heights.
    pub(super) fn update_quick_navigation(&mut self) -> bool {
        let nav = &mut self.quick_nav;
        if !nav.showing { return false; }
        let item = self.list.logical_scroll_top().item_ix;
        let scrolled = nav.seen_top.replace(item) != Some(item);
        if nav.jumping {
            nav.jumping = self.reveal.is_some();
            return false;
        }
        if !scrolled { return false; }
        let before = nav.active;
        nav.active = mark_at(&nav.marks, item);
        if nav.active == before { return false; }
        if let Some(ix) = nav.active && nav.cursor.is_none() {
            nav.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        true
    }

    pub(super) fn jump_from_rail(&mut self, ix: usize, cx: &mut Context<Self>) {
        let nav = &mut self.quick_nav;
        nav.branch.close();
        let Some(mark) = nav.marks.get(ix) else { return };
        nav.active = Some(ix);
        nav.jumping = true;
        self.list.scroll_to(ListOffset { item_ix: mark.item, offset_in_item: px(0.) });
        self.reveal = Some((Reveal::Block(mark.id), 0));
        cx.notify();
    }

    pub(super) fn rail_preview(&self, mark: Mark) -> String {
        let Some(Item::Block { path, .. }) = self.items.get(mark.item) else { return String::new() };
        let mut list = self.core.doc.blocks.as_slice();
        let mut block = None;
        for &ix in path {
            let Some(b) = list.get(ix) else { return String::new() };
            block = Some(b);
            list = &b.children;
        }
        block.map_or_else(String::new, |b| preview(&b.text.text))
    }

    pub(super) fn render_quick_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pane = self.pane_size();
        let right = self.layout.right;
        let collapsed = self.layout.cat == CatMode::Unpinned;
        let top = self.catalogue_top(window) + if collapsed { PIN_H + 8. } else { 0. };
        let h = f32::from(pane.height) - top - 8.;
        let nav = &mut self.quick_nav;
        nav.showing = matches!(self.layout.cat, CatMode::None | CatMode::Unpinned)
            && h >= ROW && !nav.marks.is_empty() && !self.focus_mode && !self.touch.on
            && !crate::theme::compact(f32::from(pane.width)) && !crate::settings::prefs().hide_outline;
        if !nav.showing { nav.cursor = None; nav.branch.close(); return None; }
        let focus = nav.focus.clone();
        let focused = focus.is_focused(window);
        if !focused { nav.cursor = None; }
        let key_row = focused.then(|| nav.keyboard_row());
        let marks = nav.marks.clone();
        let active = nav.active;
        let bar = nav.bar.clone();
        let handle = nav.scroll.0.borrow().base_handle.clone();
        let branches = nav.branch.children.clone();
        let open = nav.branch.open_row();
        let entity = cx.entity();
        let list = uniform_list("quick-navigation-items", marks.len(), move |range, _, cx| {
            let editor = entity.read(cx);
            range.map(|ix| {
                let mark = marks[ix];
                let active = active == Some(ix);
                let focused = key_row == Some(ix);
                let marker = div().w(px(mark.width())).h(px(if mark.level == 0 { 2. } else { 3. }))
                    .rounded_full().bg(if active { color::primary() } else { color::muted_foreground() });
                let target = entity.downgrade();
                let hover = target.clone();
                let label = editor.rail_preview(mark);
                div().id(("quick-navigation-mark", mark.id.0)).w(px(WIDTH - scroll::BAR)).h(px(ROW))
                    .role(Role::ListBoxOption).aria_label(label.replace('\n', " ")).aria_selected(active)
                    .aria_position_in_set(ix + 1).aria_size_of_set(marks.len())
                    .when(focused, |d| d.aria_active_descendant())
                    .flex().items_center().pl(px(4.)).rounded(px(2.)).cursor_pointer()
                    .when(focused, |d| d.bg(color::accent()).border_1().border_color(color::ring()).pl(px(3.)))
                    .when(open == Some(ix), |d| d.bg(color::accent()))
                    .hover(|d| d.bg(color::accent()))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, _, cx| { target.update(cx, |ed, cx| ed.jump_from_rail(ix, cx)).ok(); })
                    .child(marker)
                    .when_else(branches.contains_key(&ix), |d| d.aria_expanded(open == Some(ix))
                        .on_hover(move |over, _, cx| {
                            if *over { hover.update(cx, |ed, cx| ed.open_rail_branch(ix, false, cx)).ok(); }
                        }),
                        |d| d.tip_label(label, TipSide::Right))
            }).collect()
        }).track_scroll(&nav.scroll).w(px(WIDTH)).h(px(h.min(nav.marks.len() as f32 * ROW)));
        let popup = self.render_rail_branch(right, window, cx);
        Some(div().id("quick-navigation").key_context("QuickNavigation").track_focus(&focus)
            .role(Role::ListBox).aria_label(crate::settings::tr("文档快速导航", "Document quick navigation"))
            .aria_keyshortcuts("Alt+Shift+O")
            .absolute().top(px(top)).map(|d| if right { d.right(px(BAR_LANE)) } else { d.left(px(LEFT_INSET)) })
            .w(px(WIDTH)).block_mouse_except_scroll().cursor(CursorStyle::Arrow)
            .on_scroll(cx.listener(|ed, _, _, cx| {
                if ed.quick_nav.branch.close() { cx.notify(); }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|ed, _: &Previous, _, cx| if !ed.step_rail_branch(-1, cx) { ed.quick_nav.move_cursor(ed.quick_nav.keyboard_row().saturating_sub(1), cx); }))
            .on_action(cx.listener(|ed, _: &Next, _, cx| if !ed.step_rail_branch(1, cx) { ed.quick_nav.move_cursor(ed.quick_nav.keyboard_row() + 1, cx); }))
            .on_action(cx.listener(|ed, _: &First, _, cx| if !ed.step_rail_branch(isize::MIN, cx) { ed.quick_nav.move_cursor(0, cx); }))
            .on_action(cx.listener(|ed, _: &Last, _, cx| if !ed.step_rail_branch(isize::MAX, cx) { ed.quick_nav.move_cursor(ed.quick_nav.marks.len().saturating_sub(1), cx); }))
            .on_action(cx.listener(|ed, _: &Activate, _, cx| ed.jump_from_rail(ed.selected_rail_branch().unwrap_or_else(|| ed.quick_nav.keyboard_row()), cx)))
            .on_action(cx.listener(|ed, _: &OpenBranch, _, cx| ed.open_rail_branch(ed.quick_nav.keyboard_row(), true, cx)))
            .on_action(cx.listener(|ed, _: &CloseBranch, _, cx| { if ed.quick_nav.branch.close() { cx.notify(); } }))
            .on_action(cx.listener(|ed, _: &Back, window, cx| {
                if ed.quick_nav.branch.close() { cx.notify(); } else { ed.focus.focus(window, cx); }
            }))
            .child(list).child(bar.render_narrow(&handle)).children(popup).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, BlockId, BlockKind, Mark, PREVIEW_COLUMNS, RailIndex, mark_at, preview};
    use crate::model::RichText;

    #[test]
    fn marks_use_headings_when_present_and_paragraphs_otherwise() {
        let first = Block::text("Opening paragraph");
        let second = Block::text("A paragraph in the section");
        let whitespace = Block::text(" \t");
        let rule = Block::new(BlockKind::Divider, RichText::default());
        let heading = |level, text| Block::new(BlockKind::Heading { level, seq_auto: false }, RichText::plain(text));
        let chapter = heading(1, "Chapter");
        let section = heading(2, "Section");
        let marks = |blocks: &[&Block]| {
            let mut rail = RailIndex::default();
            for (row, block) in blocks.iter().enumerate() { rail.push(block, row + 1); }
            rail.marks.into_iter().map(|mark| (mark.id, mark.item)).collect::<Vec<_>>()
        };
        assert_eq!(marks(&[&first, &whitespace, &rule, &second]), [(first.id, 1), (second.id, 4)]);
        assert_eq!(marks(&[&first, &chapter, &second, &section]), [(chapter.id, 2), (section.id, 4)]);
        assert!(marks(&[&whitespace, &rule]).is_empty());
    }

    #[test]
    fn sparse_marks_follow_document_order_even_in_a_long_note() {
        let marks: Vec<_> = (1..=20_000).map(|i| Mark { id: BlockId((20_001 - i) as u64), item: i * 3, level: 0 }).collect();
        assert_eq!(mark_at(&marks, 0), None);
        assert_eq!(mark_at(&marks, 3), Some(0));
        assert_eq!(mark_at(&marks, 29_999), Some(9_998));
        assert_eq!(mark_at(&marks, 1_000_000), Some(19_999));
    }

    #[test]
    fn previews_fit_a_line_without_splitting_unicode() {
        assert_eq!(preview("  中文\n  段落 👩‍💻"), "中文 段落 👩‍💻");
        let long = "👩‍💻".repeat(1000);
        let line = "👩‍💻".repeat(PREVIEW_COLUMNS);
        assert_eq!(preview(&long), format!("{line}\n{line}\n{line}…"));
    }
}
