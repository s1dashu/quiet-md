//! A PDF's outline (its bookmarks), beside the pages as a document's 目录 is: the same rows, the
//! same button, on the same side. Docked while the pane has room, else a panel over the pages.

use super::PdfView;
use crate::design::{Button, ButtonSize, Pointer, color};
use crate::design::tooltip::{TipExt, TipSide};
use crate::editor_theme::{self as theme, Theme};
use crate::editor_ui::icon;
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::{OutlineItem, Target};
use std::rc::Rc;

/// As the catalogue's (catalogue.rs).
const ROW_H: f32 = 30.;
const FOOT: f32 = 44.;
const INDENT: f32 = 14.;
pub(super) const WIDTH: f32 = 236.;
/// What the pages keep beside a docked outline; with less it floats.
const LEAST: f32 = 440.;
pub(super) const HEAD: f32 = 40.;
/// Rows kept of a broken or hostile outline.
const MOST: usize = 20_000;

pub(super) struct Entry { title: SharedString, level: usize, target: Option<Target>, /// Page and points down it.
    at: Option<(usize, f32)>, parent: bool, folded: bool, /// Its place among its parent's, all the way down.
    path: Vec<usize> }

#[derive(Default)]
pub(super) struct Outline { all: Vec<Entry>, list: UniformListScrollHandle, bar: Rc<crate::design::scroll::ScrollBar>, active: Option<usize> }

fn flat(items: Vec<OutlineItem>, under: &[usize], out: &mut Vec<Entry>) {
    for (n, i) in items.into_iter().enumerate() {
        if out.len() >= MOST { return }
        let title = i.title.split_whitespace().collect::<Vec<_>>().join(" ");
        let at = match &i.target { Some(Target::Page(d)) => Some((d.page, d.y.unwrap_or(0.))), _ => None };
        let path: Vec<usize> = under.iter().copied().chain([n]).collect();
        out.push(Entry { title: title.into(), level: under.len(), target: i.target, at, parent: !i.children.is_empty(), folded: !i.open && !i.children.is_empty(), path: path.clone() });
        flat(i.children, &path, out);
    }
}

impl Outline {
    pub fn is_empty(&self) -> bool { self.all.is_empty() }
    pub fn title(&self, i: usize) -> Option<SharedString> { self.all.get(i).map(|e| e.title.clone()) }
    pub fn path(&self, i: usize) -> Option<Vec<usize>> { self.all.get(i).map(|e| e.path.clone()) }
    /// The pages the top headings are on, and their words.
    pub fn titles(&self) -> impl Iterator<Item = &str> { self.all.iter().map(|e| e.title.as_ref()) }
    pub fn top_level(&self) -> Vec<(usize, String)> { self.all.iter().filter(|e| e.level == 0).filter_map(|e| Some((e.at?.0, e.title.to_string()))).collect() }
}

/// The rows not under a folded one.
fn rows(all: &[Entry]) -> Vec<usize> {
    let mut out = vec![];
    let mut under: Option<usize> = None;
    for (i, e) in all.iter().enumerate() {
        if under.is_some_and(|l| e.level > l) { continue }
        under = (e.parent && e.folded).then_some(e.level);
        out.push(i);
    }
    out
}

/// The entry a place is under: the last one at or above it.
fn active(all: &[Entry], at: (usize, f32)) -> Option<usize> {
    all.iter().enumerate().filter(|(_, e)| e.at.is_some_and(|(p, y)| p < at.0 || p == at.0 && y <= at.1))
        .max_by(|a, b| a.1.at.partial_cmp(&b.1.at).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0))).map(|(i, _)| i)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Shows { No, Button, Docked, Floating }

impl PdfView {
    pub(super) fn set_outline(&mut self, items: Vec<OutlineItem>) {
        let mut all = vec![];
        flat(items, &[], &mut all);
        self.outline = Outline { all, ..Default::default() };
        // the reader asked and there is none: don't ask again
        self.cache.outline = Some(vec![]);
    }

    /// How the panel shows in a pane `w` wide.
    pub(super) fn outline_shows(&self, w: f32) -> Shows {
        // not known yet whether there is one
        if !self.is_open() || self.cache.outline.is_none() && self.outline.all.is_empty() && !self.side.opened { Shows::No }
        else if w < WIDTH + LEAST { if self.outline_over { Shows::Floating } else { Shows::Button } }
        else if self.outline_on && (self.side.opened || !self.outline.all.is_empty()) { Shows::Docked } else { Shows::Button }
    }

    pub(super) fn toggle_outline(&mut self, on: bool, cx: &mut Context<Self>) {
        self.side.opened = on;
        // over the pages in a narrow pane only for now; beside them it is this file's setting, as a document's
        if self.whole.get().0 < WIDTH + LEAST { self.outline_over = on } else {
            self.outline_on = on;
            let _ = self.owner.update(cx, |e, cx| e.set_cat_pinned(on, cx));
        }
        cx.notify();
    }

    pub(super) fn outline_button(&self, open: bool, cx: &mut Context<Self>) -> Button {
        Button::ghost(("pdf-outline", open as usize)).sized(ButtonSize::Xs)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(if open { "catalogue-collapse" } else { "catalogue-list" }, 16., color::muted_foreground()))
            .tip_label(if open { crate::l10n::tr("收起侧栏", "Hide panel") } else { crate::l10n::tr("页面、目录和批注", "Pages, outline and annotations") }.into(), TipSide::Below)
            .on_click(cx.listener(move |v, _, _, cx| v.toggle_outline(!open, cx)))
    }

    /// The folded outline's button: bare beside the pages, on a surface of its own over one.
    pub(super) fn outline_corner(&self, right: bool, cx: &mut Context<Self>) -> Div {
        let (vx, _, vw, _) = self.window_on();
        let over = self.sheets.all.iter().skip(self.shown.start).take(self.shown.len()).any(|s| if right { s.x + s.w - vx > vw - 46. } else { s.x - vx < 46. });
        let button = self.outline_button(false, cx);
        let side = |d: Div, by: f32| if right { d.right(px(by)) } else { d.left(px(by)) };
        if over { side(div().absolute().top(px(8.)), 8.).child(crate::design::Popover::new("pdf-outline-corner").still().occlude().p(px(4.)).child(button)) }
        else { side(div().absolute().top(px(10.)), 14.).child(button) }
    }

    /// The outline's rows, in a panel with `h` for them.
    pub(super) fn outline_rows(&mut self, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let edits = self.can_edit();
        let add = |cx: &mut Context<Self>| Button::ghost("pdf-bookmark-add").sized(ButtonSize::Sm).icon("plus").label(crate::l10n::tr("把当前页加进目录", "Add this page")).on_click(cx.listener(|v, _, window, cx| v.add_bookmark(window, cx)));
        if self.outline.all.is_empty() { let b = edits.then(|| add(cx).into_any_element()); return self.nothing(crate::l10n::tr("这个文件没有目录", "This file has no outline"), h, b) }
        if let Some((_, f, _)) = &self.side.naming && !f.read(cx).focus_handle(cx).is_focused(window) { self.end_naming(cx) }
        let right = crate::prefs::prefs().outline_right;
        // the entry read now: the last one at or above a quarter down the pane
        let (_, top, _, vh) = self.window_on();
        let now = self.jumped.filter(|j| j.1 == self.top()).map(|j| j.0).or_else(|| active(&self.outline.all, self.sheets.place(top + vh * 0.25)));
        let shown = rows(&self.outline.all);
        // under a folded one: that one
        let now = now.and_then(|n| shown.iter().rev().copied().find(|i| *i <= n));
        if now != self.outline.active {
            self.outline.active = now;
            if let Some(n) = now.and_then(|n| shown.iter().position(|i| *i == n)) { self.outline.list.scroll_to_item(n, ScrollStrategy::Center) }
        }
        let w = WIDTH;
        let me = cx.entity();
        let n = shown.len();
        let list_h = (h - if edits { FOOT } else { 0. }).max(ROW_H);
        let text_w = w - 14. - crate::design::scroll::room_for(0.);
        let list = uniform_list("pdf-outline-rows", n, cx.processor(move |v: &mut Self, range: std::ops::Range<usize>, window, _| {
            let mut style = window.text_style();
            style.font_family = theme::ui_family().into();
            range.filter_map(|ix| {
                let i = *shown.get(ix)?;
                let e = v.outline.all.get(i)?;
                let on = v.outline.active == Some(i);
                let strong = on || e.level == 0 && e.parent;
                let indent = INDENT * e.level.min(6) as f32;
                let size = 13.;
                let full = f32::from(window.text_system().shape_line(e.title.clone(), px(size), &crate::editor_ui::ui_runs(&e.title, &TextStyle { font_size: px(size).into(), ..style.clone() }, &[], style.color), None).width);
                let group = SharedString::from(format!("pdf-row-{ix}"));
                let (fold, go) = (me.clone(), me.clone());
                let folded = e.folded;
                if let Some(f) = v.bookmark_field(i) { return Some(div().id(("pdf-row", ix)).w(px(text_w)).h(px(ROW_H)).pl(px(indent + 8.)).flex().child(f)) }
                let row = div().id(("pdf-row", ix)).group(group.clone()).w(px(text_w)).h(px(ROW_H)).pb(px(8.)).pl(px(indent)).flex().cursor_control()
                    .child(div().id(("pdf-fold", ix)).flex_none().w(px(16.)).h(px(22.)).px(px(3.)).py(px(6.)).when(e.parent, |d| d
                        .child(div().size(px(10.)).when(!folded, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                            .child(icon(if folded { "triangle-right" } else { "triangle-down" }, 10., Theme::icon()).hover(|s| s.text_color(Theme::text()))))
                        .on_click(move |_, _, cx| { cx.stop_propagation(); fold.update(cx, |v, cx| { if let Some(e) = v.outline.all.get_mut(i) { e.folded = !e.folded } cx.notify(); }) })))
                    .child(div().flex_1().min_w_0().h(px(22.)).text_size(px(size)).line_height(px(22.)).when(strong, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if on { Theme::text() } else { Theme::text_caption() }).hover(|s| s.text_color(Theme::text()))
                        .whitespace_nowrap().overflow_hidden().text_ellipsis().child(crate::editor_ui::ui_text(e.title.clone())))
                    .on_mouse_down(MouseButton::Right, { let menu = me.clone(); move |ev, _, cx| { cx.stop_propagation(); menu.update(cx, |v, cx| if v.can_edit() { v.open_side_menu(Bounds::new(ev.position, Size::default()), super::side::SideMenu::Bookmark(i), cx) }) } })
                    .on_click(move |_, window, cx| go.update(cx, |v, cx| {
                        v.side.keys = false;
                        let Some(t) = v.outline.all.get(i).and_then(|e| e.target.clone()) else { return };
                        if v.outline_shows(v.whole.get().0) == Shows::Floating { v.outline_over = false }
                        v.follow(&t, window, cx);
                        v.jumped = Some((i, v.top()));
                    }));
                Some(if full > text_w - indent - 16. { row.tip_label(e.title.to_string(), if right { TipSide::Below } else { TipSide::Right }) } else { row })
            }).collect::<Vec<_>>()
        })).track_scroll(&self.outline.list).w(px(w - 14.)).h(px((n as f32 * ROW_H + 22.).min(list_h))).pb(px(22.));
        let handle = self.outline.list.0.borrow().base_handle.clone();
        div().w(px(w)).pl(px(14.)).child(div().relative().w(px(w - 14.)).h(px(list_h)).child(list).child(self.outline.bar.render(&handle)))
            .when(edits, |d| d.child(div().h(px(FOOT)).flex().items_center().child(add(cx).ml(px(-6.))))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{active, flat, rows};
    use quiet_pdf::{Dest, OutlineItem, Target};

    fn item(title: &str, page: usize, y: f32, open: bool, children: Vec<OutlineItem>) -> OutlineItem {
        OutlineItem { title: title.into(), target: Some(Target::Page(Dest { page, x: None, y: Some(y), zoom: None })), open, children }
    }

    #[test]
    fn rows_and_the_one_being_read() {
        let mut all = vec![];
        flat(vec![item("One\n  part", 0, 0., true, vec![item("1.1", 0, 300., true, vec![]), item("1.2", 2, 50., true, vec![])]), item("Two", 4, 0., false, vec![item("2.1", 5, 0., true, vec![])])], &[], &mut all);
        assert_eq!(all[0].title.as_ref(), "One part");
        assert_eq!(rows(&all), vec![0, 1, 2, 3]);
        assert_eq!(active(&all, (0, 100.)), Some(0));
        assert_eq!(active(&all, (1, 0.)), Some(1));
        assert_eq!(active(&all, (4, 10.)), Some(3));
        assert_eq!(active(&all[1..], (0, 0.)), None);
    }
}
