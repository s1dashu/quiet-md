//! Immediate subheadings of the mark under the pointer (or keyboard focus).

use super::quick_navigation::{Mark, ROW};
use super::view::Editor;
use crate::design::{MenuItem, Popover};
use gpui::*;
use rustc_hash::FxHashMap;
use std::{rc::Rc, time::Duration};

const WIDTH: f32 = 236.;
const ROW_H: f32 = 28.;
const MAX_CHILDREN: usize = 8;

fn immediate_children(marks: &[Mark]) -> FxHashMap<usize, Rc<Vec<usize>>> {
    let mut stack = Vec::<(u8, usize)>::new();
    let mut children = FxHashMap::<_, Vec<_>>::default();
    for (ix, mark) in marks.iter().enumerate().filter(|(_, mark)| mark.level != 0) {
        while stack.last().is_some_and(|&(level, _)| level >= mark.level) { stack.pop(); }
        if let Some(&(_, parent)) = stack.last() { children.entry(parent).or_default().push(ix); }
        stack.push((mark.level, ix));
    }
    children.into_iter().map(|(parent, children)| (parent, Rc::new(children))).collect()
}

struct Open {
    row: usize,
    offset: Pixels,
    key: Option<usize>,
}

#[derive(Default)]
pub(super) struct RailBranch {
    pub(super) children: Rc<FxHashMap<usize, Rc<Vec<usize>>>>,
    open: Option<Open>,
    close_later: Option<Task<()>>,
    scroll: UniformListScrollHandle,
}

impl RailBranch {
    pub(super) fn reindex(&mut self, marks: &[Mark]) {
        self.children = Rc::new(immediate_children(marks));
        self.close();
    }

    pub(super) fn open_row(&self) -> Option<usize> { self.open.as_ref().map(|open| open.row) }

    pub(super) fn close(&mut self) -> bool {
        self.close_later = None;
        self.open.take().is_some()
    }
}

impl Editor {
    pub(super) fn open_rail_branch(&mut self, row: usize, keyboard: bool, cx: &mut Context<Self>) {
        let nav = &mut self.quick_nav;
        let branch = &mut nav.branch;
        if !branch.children.contains_key(&row) { return; }
        branch.close_later = None;
        if !keyboard && branch.open_row() == Some(row) { return; }
        branch.scroll = UniformListScrollHandle::default();
        branch.open = Some(Open { row, offset: nav.scroll.0.borrow().base_handle.offset().y, key: keyboard.then_some(0) });
        cx.notify();
    }

    fn dismiss_rail_branch_later(&mut self, cx: &mut Context<Self>) {
        if self.quick_nav.branch.open.as_ref().is_none_or(|open| open.key.is_some()) { return; }
        self.quick_nav.branch.close_later = Some(cx.spawn(async |editor, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            editor.update(cx, |ed, cx| {
                if ed.quick_nav.branch.open.take().is_some() { cx.notify(); }
            }).ok();
        }));
    }

    fn track_rail_branch(&mut self, row: usize, inside: bool, cx: &mut Context<Self>) {
        let branch = &mut self.quick_nav.branch;
        if branch.open_row() != Some(row) { return; }
        if inside { branch.close_later = None; }
        else if branch.close_later.is_none() { self.dismiss_rail_branch_later(cx); }
    }

    pub(super) fn selected_rail_branch(&self) -> Option<usize> {
        let branch = &self.quick_nav.branch;
        let open = branch.open.as_ref()?;
        let key = open.key?;
        if key == 0 { Some(open.row) } else { branch.children.get(&open.row)?.get(key - 1).copied() }
    }

    pub(super) fn step_rail_branch(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        let branch = &mut self.quick_nav.branch;
        let Some(open) = branch.open.as_mut() else { return false };
        let Some(key) = open.key.as_mut() else { return false };
        *key = key.saturating_add_signed(step).min(branch.children[&open.row].len());
        if *key > 0 { branch.scroll.scroll_to_item(*key - 1, ScrollStrategy::Nearest); }
        cx.notify();
        true
    }

    pub(super) fn render_rail_branch(&mut self, right: bool, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let nav = &mut self.quick_nav;
        let bounds = nav.scroll.0.borrow().base_handle.bounds();
        let offset = nav.scroll.0.borrow().base_handle.offset().y;
        let open = nav.branch.open.as_ref()?;
        if open.offset != offset || (open.key.is_some() && !nav.has_focus(window)) {
            nav.branch.close();
            return None;
        }
        let row = open.row;
        let top = bounds.top() + offset + px(row as f32 * ROW);
        if top + px(ROW) <= bounds.top() || top >= bounds.bottom() { nav.branch.close(); return None; }
        let keys = open.key;
        let children = nav.branch.children.get(&row)?.clone();
        let handle = nav.branch.scroll.clone();
        let marks = nav.marks.clone();
        let size = window.viewport_size();
        let width = px(WIDTH).min((size.width - px(16.)).max(px(0.)));
        let count = children.len();
        let visible = count.min(MAX_CHILDREN).min(((f32::from(size.height) - 66.) / ROW_H).max(1.) as usize);
        let height = px((visible + 1) as f32 * ROW_H + 8.);
        let x = if right { bounds.left() - width } else { bounds.right() };
        let at = point(x.clamp(px(8.), (size.width - width - px(8.)).max(px(8.))), top.clamp(px(8.), (size.height - height - px(8.)).max(px(8.))));
        let entity = cx.weak_entity();
        let target = entity.clone();
        let tracking = entity.clone();
        let trigger = bounds.intersect(&Bounds::new(point(bounds.left(), top), gpui::size(bounds.size.width, px(ROW))));
        let hover_zone = canvas(|area, _, _| area, move |_, area, window, _| {
            let tracking_move = tracking.clone();
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let inside = trigger.contains(&ev.position) || area.contains(&ev.position);
                    tracking_move.update(cx, |ed, cx| ed.track_rail_branch(row, inside, cx)).ok();
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    tracking.update(cx, |ed, cx| ed.track_rail_branch(row, false, cx)).ok();
                }
            });
        }).absolute().inset_0();
        let list = uniform_list("rail-branch-children", count, move |range, _, cx| {
            let Some(editor) = entity.upgrade() else { return vec![] };
            let ed = editor.read(cx);
            range.map(|ix| {
                let child = children[ix];
                let mark = marks[child];
                let label = format!("└  {}", ed.rail_preview(mark).replace('\n', " "));
                let target = entity.clone();
                MenuItem::new(("rail-branch-child", mark.id.0)).label(label).selected(keys == Some(ix + 1))
                    .h(px(ROW_H)).on_click(move |_, _, cx| { target.update(cx, |ed, cx| ed.jump_from_rail(child, cx)).ok(); })
            }).collect()
        }).track_scroll(&handle).w_full().h(px(visible as f32 * ROW_H));
        let mark = nav.marks[row];
        let parent = self.rail_preview(mark).replace('\n', " ");
        Some(deferred(anchored().position(at).child(
            Popover::new("rail-branch").menu().relative().w(width)
                .child(hover_zone)
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(MenuItem::new("rail-branch-parent").label(parent).selected(keys == Some(0)).h(px(ROW_H))
                    .on_click(move |_, _, cx| { target.update(cx, |ed, cx| ed.jump_from_rail(row, cx)).ok(); }))
                .child(list),
        )).with_priority(3).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::immediate_children;
    use crate::model::{Block, BlockKind, RichText};
    use super::Mark;

    #[test]
    fn branches_skip_paragraphs_and_grandchildren() {
        let marks: Vec<_> = [1, 0, 3, 4, 2, 4, 1].into_iter().enumerate().map(|(ix, level)| {
            let kind = if level == 0 { BlockKind::Text } else { BlockKind::Heading { level, seq_auto: false } };
            Mark::for_block(&Block::new(kind, RichText::plain("entry")), ix).unwrap()
        }).collect();
        let children = immediate_children(&marks);
        assert_eq!(children[&0].as_slice(), &[2, 4]);
        assert_eq!(children[&2].as_slice(), &[3]);
        assert_eq!(children[&4].as_slice(), &[5]);
        assert!(!children.contains_key(&6));
    }
}
