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
const INDENT: f32 = 14.;
pub(super) const WIDTH: f32 = 236.;
/// What the pages keep beside a docked outline; with less it floats.
const LEAST: f32 = 440.;
const HEAD: f32 = 40.;
/// Rows kept of a broken or hostile outline.
const MOST: usize = 20_000;

pub(super) struct Entry { title: SharedString, level: usize, target: Option<Target>, /// Page and points down it.
    at: Option<(usize, f32)>, parent: bool, folded: bool }

#[derive(Default)]
pub(super) struct Outline { all: Vec<Entry>, list: UniformListScrollHandle, bar: Rc<crate::design::scroll::ScrollBar>, active: Option<usize> }

fn flat(items: Vec<OutlineItem>, level: usize, out: &mut Vec<Entry>) {
    for i in items {
        if out.len() >= MOST { return }
        let title = i.title.split_whitespace().collect::<Vec<_>>().join(" ");
        let at = match &i.target { Some(Target::Page(d)) => Some((d.page, d.y.unwrap_or(0.))), _ => None };
        out.push(Entry { title: title.into(), level, target: i.target, at, parent: !i.children.is_empty(), folded: !i.open && !i.children.is_empty() });
        flat(i.children, level + 1, out);
    }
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
        flat(items, 0, &mut all);
        self.outline = Outline { all, ..Default::default() };
        // the reader asked and there is none: don't ask again
        self.cache.outline = Some(vec![]);
    }

    /// How the outline shows in a pane `w` wide.
    pub(super) fn outline_shows(&self, w: f32) -> Shows {
        if self.outline.all.is_empty() { Shows::No }
        else if w < WIDTH + LEAST { if self.outline_over { Shows::Floating } else { Shows::Button } }
        else if self.outline_on { Shows::Docked } else { Shows::Button }
    }

    fn toggle_outline(&mut self, on: bool, cx: &mut Context<Self>) {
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
            .tip_label(if open { crate::l10n::text("收起目录") } else { crate::l10n::text("展开目录") }.into(), TipSide::Below)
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

    /// The panel, `h` tall.
    pub(super) fn outline_panel(&mut self, shows: Shows, h: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
        let floating = shows == Shows::Floating;
        let w = WIDTH;
        let me = cx.entity();
        let n = shown.len();
        let list_h = (h - HEAD).max(ROW_H);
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
                let row = div().id(("pdf-row", ix)).group(group.clone()).w(px(text_w)).h(px(ROW_H)).pb(px(8.)).pl(px(indent)).flex().cursor_control()
                    .child(div().id(("pdf-fold", ix)).flex_none().w(px(16.)).h(px(22.)).px(px(3.)).py(px(6.)).when(e.parent, |d| d
                        .child(div().size(px(10.)).when(!folded, |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
                            .child(icon(if folded { "triangle-right" } else { "triangle-down" }, 10., Theme::icon()).hover(|s| s.text_color(Theme::text()))))
                        .on_click(move |_, _, cx| { cx.stop_propagation(); fold.update(cx, |v, cx| { if let Some(e) = v.outline.all.get_mut(i) { e.folded = !e.folded } cx.notify(); }) })))
                    .child(div().flex_1().min_w_0().h(px(22.)).text_size(px(size)).line_height(px(22.)).when(strong, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if on { Theme::text() } else { Theme::text_caption() }).hover(|s| s.text_color(Theme::text()))
                        .whitespace_nowrap().overflow_hidden().text_ellipsis().child(crate::editor_ui::ui_text(e.title.clone())))
                    .on_click(move |_, window, cx| go.update(cx, |v, cx| {
                        let Some(t) = v.outline.all.get(i).and_then(|e| e.target.clone()) else { return };
                        if v.outline_shows(v.whole.get().0) == Shows::Floating { v.outline_over = false }
                        v.follow(&t, window, cx);
                        v.jumped = Some((i, v.top()));
                    }));
                Some(if full > text_w - indent - 16. { row.tip_label(e.title.to_string(), if right { TipSide::Below } else { TipSide::Right }) } else { row })
            }).collect::<Vec<_>>()
        })).track_scroll(&self.outline.list).w(px(w - 14.)).h(px((n as f32 * ROW_H + 22.).min(list_h))).pb(px(22.));
        let handle = self.outline.list.0.borrow().base_handle.clone();
        let button = self.outline_button(true, cx);
        div().id("pdf-outline-panel").relative().flex_none().w(px(w)).pt(px(HEAD)).cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| { cx.stop_propagation(); window.focus(&v.focus, cx) }))
            .map(|d| if floating {
                let mut sh = crate::design::shadow::popover();
                if let Some(r) = sh.first_mut() { r.spread_radius = r.spread_radius.max(px(1. / window.scale_factor())); }
                d.occlude().bg(color::popover()).rounded(px(crate::design::R)).shadow(sh)
            } else { d.h_full() })
            .child(button.absolute().top(px(10.)).map(|b| if right { b.right(px(14.)) } else { b.left(px(14.)) }))
            .child(div().relative().w(px(w)).pl(px(14.)).child(list).child(self.outline.bar.render(&handle)))
            .into_any_element()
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
        flat(vec![item("One\n  part", 0, 0., true, vec![item("1.1", 0, 300., true, vec![]), item("1.2", 2, 50., true, vec![])]), item("Two", 4, 0., false, vec![item("2.1", 5, 0., true, vec![])])], 0, &mut all);
        assert_eq!(all[0].title.as_ref(), "One part");
        assert_eq!(rows(&all), vec![0, 1, 2, 3]);
        assert_eq!(active(&all, (0, 100.)), Some(0));
        assert_eq!(active(&all, (1, 0.)), Some(1));
        assert_eq!(active(&all, (4, 10.)), Some(3));
        assert_eq!(active(&all[1..], (0, 0.)), None);
    }
}
