//! 评论 beside the pages, as a document's (`editor::comments`, whose cards and measures these are): one
//! card for each annotation something is said about, level with it, pushed apart so none overlap, the
//! one picked exactly level. 设置 › 编辑 › 评论栏 says whether they are always there or come when one is
//! opened; folded, a tab at the right edge. A pane too narrow for them has the one card (`tools::card_view`).

use super::edit::{At, Card, Of};
use super::layout::BOTTOM;
use super::outline::{Shows, WIDTH};
use super::{PdfView, select, side, tools};
use crate::design::{Avatar, color};
use crate::editor::comments::{CARD_GAP, CARD_H, COLUMN_MIN_PANE, ColResize, HEAD, PAD, SLIDE, TAB_H, TAB_TOP, TOOL_H, card, card_width, column_width, ease, icon_btn, init_wanted_width, input_box, on_demand, send_row, set_wanted_width, wanted_width};
use crate::editor_ui::TipExt;
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::Rect;
use quiet_pdf::edit::{Edit, Mark};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use web_time::Instant;

/// One being written has no place in the file yet.
const NEW: At = (usize::MAX, 0);

#[derive(Default)]
pub(super) struct Notes {
    /// Put away or brought out by hand; else as 评论栏 says.
    folded: Option<bool>,
    heights: Rc<RefCell<HashMap<At, f32>>>,
    /// Each card's way below its mark: from, to, since when.
    slide: HashMap<At, (f32, f32, Instant)>,
    /// How far below its mark a card clicked stood: it stays there.
    pin: Option<(At, f32)>,
    shown: HashMap<At, f32>,
    /// What the column took from `area` when the pages were last laid out.
    taken: f32,
    resize: Option<ColResize>,
    card_w_seen: f32,
    /// What the cards reach past the last page.
    pub room: f32,
}

/// Something is said about it: its own words, or an answer to it.
fn speaks(all: &[Mark], m: &Mark) -> bool {
    m.reply_to.is_none() && !matches!(m.kind.as_str(), "Popup" | "FreeText" | "Redact") && m.text.as_ref().is_some_and(|t| !t.trim().is_empty())
        || m.reply_to.is_none() && all.iter().any(|r| r.reply_to == Some((m.page, m.index)))
}

impl PdfView {
    /// The annotations with cards, down the pages.
    fn threads(&self) -> Vec<&Mark> {
        let Some(all) = &self.edit.marks else { return vec![] };
        let mut out: Vec<&Mark> = all.iter().filter(|m| speaks(all, m)).collect();
        out.sort_by(|a, b| a.page.cmp(&b.page).then(a.rect.y0.total_cmp(&b.rect.y0)).then(a.index.cmp(&b.index)));
        out
    }

    fn notes_pane_w(&self) -> f32 {
        let w = self.whole.get().0;
        w - if self.outline_shows(w) == Shows::Docked { WIDTH } else { 0. }
    }
    /// There is room for them beside the pages.
    pub(super) fn notes_fit(&self) -> bool {
        !crate::theme::compact(self.whole.get().0) && self.notes_pane_w() >= COLUMN_MIN_PANE
    }
    pub(super) fn notes_shown(&self) -> bool {
        self.notes_fit() && (self.edit.card.is_some() || !self.notes.folded.unwrap_or_else(on_demand) && !self.threads().is_empty())
    }
    fn notes_column_width(&self, cx: &App) -> f32 {
        column_width(wanted_width(cx), self.notes_pane_w())
    }
    /// They come, go or change width: the pages have that much less or more room in this very frame, not the next.
    pub(super) fn make_room(&mut self, cx: &mut Context<Self>) {
        init_wanted_width(cx);
        let now = if self.notes_shown() { self.notes_column_width(cx) } else { 0. };
        let was = std::mem::replace(&mut self.notes.taken, now);
        if (was - now).abs() < 0.5 { return }
        let mut b = self.area.get();
        b.size.width += px(was - now);
        if b.size.width > px(60.) { self.area.set(b) }
    }
    fn fold_notes(&mut self, on: bool, cx: &mut Context<Self>) {
        if on { self.close_card(cx) }
        self.notes.folded = Some(on);
        cx.notify();
    }

    /// The tab they come back by.
    pub(super) fn notes_tab(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.notes_fit() || self.notes_shown() || self.threads().is_empty() { return None }
        // clear of the outline's button, when that is in the same corner
        let top = TAB_TOP + if crate::prefs::prefs().outline_right { 40. } else { 0. };
        Some(div().id("pdf-notes-tab").absolute().top(px(top)).right_0().w(px(40.)).h(px(TAB_H)).flex().items_center().justify_center()
            .rounded_l(px(crate::design::R - 2.)).border_1().border_r_0().border_color(color::border()).bg(color::background()).cursor_pointer().hover(|s| s.bg(color::accent_hover()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|v, _, _, cx| v.fold_notes(false, cx)))
            .child(crate::design::icon("comment", 16., color::muted_foreground())).tip(tr("展开评论", "Show comments"), None).into_any_element())
    }

    pub(super) fn notes_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.notes_shown() { (self.notes.room, self.notes.pin, self.notes.resize) = (0., None, None); self.notes.slide.clear(); return None }
        let col_w = self.notes_column_width(cx);
        let card_w = card_width(col_w);
        let (_, vy, _, vh) = self.window_on();
        let y = |page: usize, r: &Rect| self.sheets.all.get(page).map(|s| s.y + r.y0 * s.k - vy);
        let (open, mut at_new) = (self.edit.card.as_ref().map(|c| c.of), None);
        let mut cards: Vec<(At, f32)> = self.threads().iter().filter_map(|m| Some(((m.page, m.index), y(m.page, &m.rect)?))).collect();
        match open {
            Some(Of::New(page, p)) => if let Some(y) = y(page, &Rect { x0: p.0, y0: p.1, x1: p.0, y1: p.1 }) { cards.push((NEW, y)); at_new = Some(NEW) },
            Some(Of::Words(sel)) => if let Some(y) = self.first_words(&sel).and_then(|(n, r)| y(n, &r)) { cards.push((NEW, y)); at_new = Some(NEW) },
            // the first thing said about it
            Some(Of::Mark(at)) if !cards.iter().any(|c| c.0 == at) => if let Some(y) = self.mark(at).and_then(|m| y(at.0, &m.rect)) { cards.push((at, y)) },
            _ => {}
        }
        let n = cards.len();
        cards.sort_by(|a, b| a.1.total_cmp(&b.1));
        let active = at_new.or(match open { Some(Of::Mark(at)) => Some(at), _ => self.edit.picked }).filter(|a| cards.iter().any(|c| c.0 == *a));
        let heights = self.notes.heights.borrow().clone();
        let h = |id: &At| heights.get(id).copied().unwrap_or(CARD_H);
        let pin = active.and_then(|a| cards.iter().position(|c| c.0 == a));
        let mut ys: Vec<f32> = cards.iter().map(|c| c.1).collect();
        if self.notes.pin.is_some_and(|p| Some(p.0) != active) { self.notes.pin = None }
        if let (Some(i), Some((_, off))) = (pin, self.notes.pin) { ys[i] += off }
        let start = pin.unwrap_or(0);
        for i in start + 1..ys.len() { ys[i] = ys[i].max(ys[i - 1] + h(&cards[i - 1].0) + CARD_GAP) }
        for i in (0..start).rev() { ys[i] = ys[i].min(ys[i + 1] - h(&cards[i].0) - CARD_GAP) }
        // the pages scroll on until the last card is whole
        let low = cards.iter().zip(&ys).map(|(c, y)| y + h(&c.0)).fold(f32::MIN, f32::max) + vy;
        let room = (low - self.sheets.height + BOTTOM).max(0.).ceil();
        if (room - self.notes.room).abs() > 1. { self.notes.room = room; window.request_animation_frame() }
        let now = Instant::now();
        let settled = cards.iter().all(|c| heights.contains_key(&c.0));
        let resizing = self.notes.resize.is_some();
        let mut moving = false;
        let slide = &mut self.notes.slide;
        slide.retain(|k, _| cards.iter().any(|c| c.0 == *k));
        for (y, (id, anchor)) in ys.iter_mut().zip(&cards) {
            let to = *y - anchor;
            let at = |&(a, b, since): &(f32, f32, Instant)| { let t = now.duration_since(since).as_secs_f32() / SLIDE; if t >= 1. { b } else { a + (b - a) * ease(t) } };
            let e = match slide.get(id) { Some(e) if (e.1 - to).abs() < 0.5 => *e, Some(e) if settled && !resizing => (at(e), to, now), _ => (to, to, now) };
            slide.insert(*id, e);
            let off = at(&e);
            moving |= (off - to).abs() > 0.25;
            *y = anchor + off;
        }
        if moving { window.request_animation_frame() }
        self.notes.shown = cards.iter().zip(&ys).map(|(c, y)| (c.0, y - c.1)).collect();
        if (self.notes.card_w_seen - card_w).abs() > 0.5 {
            self.notes.card_w_seen = card_w;
            let shown: std::collections::HashSet<At> = cards.iter().zip(&ys).filter(|(c, y)| **y <= vh + 40. && **y + h(&c.0) >= -40.).map(|(c, _)| c.0).collect();
            self.notes.heights.borrow_mut().retain(|k, _| shown.contains(k));
        }
        let mut body = div().absolute().top(px(HEAD)).left_0().right_0().bottom_0().overflow_hidden();
        for ((id, _), y) in cards.iter().zip(ys) {
            if y > vh + 40. || y + h(id) < -40. { continue }
            let (key, hs, me) = (*id, self.notes.heights.clone(), cx.entity_id());
            let measure = canvas(move |b, window, cx| {
                let now = f32::from(b.size.height);
                if hs.borrow_mut().insert(key, now).is_none_or(|w| (w - now).abs() > 0.5) { cx.defer(move |cx| cx.notify(me)); window.refresh() }
            }, |_, _, _, _| {}).absolute().size_full();
            body = body.child(div().absolute().left(px(PAD)).top(px(y - HEAD)).w(px(card_w)).child(div().relative().child(self.note_card(*id, active == Some(*id), window, cx)).child(measure)));
        }
        let title = if matches!(crate::l10n::lang(), crate::l10n::Lang::Zh | crate::l10n::Lang::ZhTw) { format!("评论（{n}）") } else { format!("{} ({n})", tr("评论", "Comments")) };
        let dragging = self.notes.resize.is_some();
        let (me_move, me_up) = (cx.weak_entity(), cx.weak_entity());
        let follow = canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture {
                let _ = me_move.update(cx, |v, cx| {
                    let Some(drag) = v.notes.resize else { return };
                    if ev.pressed_button != Some(MouseButton::Left) { return v.end_notes_resize(window, cx) }
                    let to = drag.width_at(f32::from(ev.position.x), v.notes_pane_w());
                    if wanted_width(cx) != to { set_wanted_width(to, false, cx); cx.notify(); }
                });
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                let _ = me_up.update(cx, |v, cx| v.end_notes_resize(window, cx));
            });
        }).absolute().size_0();
        let handle = div().id("pdf-notes-resize").absolute().top_0().bottom_0().left(px(-2.)).w(px(11.)).group("pdf-notes-resize").cursor(CursorStyle::ResizeLeftRight)
            .child(div().absolute().top_0().bottom_0().left(px(1.)).w(px(2.)).rounded(px(1.))
                .when(dragging, |d| d.bg(crate::theme::Theme::primary()))
                .group_hover("pdf-notes-resize", |s| s.bg(crate::theme::Theme::primary())))
            .child(follow)
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if ev.click_count >= 2 { v.notes.resize = None; set_wanted_width(None, true, cx); window.refresh(); cx.notify(); return }
                v.notes.resize = Some(ColResize { from_x: f32::from(ev.position.x), start_w: col_w, kept: wanted_width(cx) });
                cx.notify();
            }));
        let overlay = self.notes.resize.map(|_| deferred(div().id("pdf-notes-resize-overlay").absolute().inset_0().occlude().cursor(CursorStyle::ResizeLeftRight))
            .with_priority(crate::design::layer::LIFT).into_any_element());
        Some(div().id("pdf-notes").relative().flex_none().h_full().w(px(col_w)).cursor_default().on_mouse_move(|_, _, cx| cx.stop_propagation())
            // on the column's own ground: the card open is put down
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| { cx.stop_propagation(); window.focus(&v.focus, cx); v.close_card(cx); v.edit.picked = None; cx.notify() }))
            .on_scroll(cx.listener(|v, ev: &ScrollEvent, _, cx| v.scroll_by(-f32::from(ev.delta.pixel_delta(px(20.)).y), cx)))
            .child(body)
            .child(div().absolute().top_0().left_0().right_0().h(px(HEAD)).pl(px(PAD)).pr(px(PAD - 4.)).flex().items_center().bg(color::muted())
                .child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(title))
                .child(icon_btn("pdf-notes-fold", "chevrons-right").tip(tr("收起评论", "Hide comments"), None).on_click(cx.listener(|v, _, _, cx| v.fold_notes(true, cx)))))
            .child(handle)
            .children(overlay)
            .into_any_element())
    }

    fn end_notes_resize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notes.resize.take().is_none() { return }
        set_wanted_width(wanted_width(cx), true, cx);
        window.refresh();
        cx.notify();
    }

    /// The words an annotation marks, or what it is.
    pub(super) fn marked_words(&self, m: &Mark) -> String {
        let y = |r: &Rect| (r.y0 + r.y1) / 2.;
        let words = self.cache.texts.get(&m.page).zip(m.quads.first().zip(m.quads.last())).and_then(|(t, (q, end))| {
            let (a, b) = (select::nearest(t, q.x0 + 1., y(q))?, select::nearest(t, end.x1 - 1., y(end))?);
            t.text.get(a..b.max(a)).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        });
        words.filter(|w| !w.is_empty()).unwrap_or_else(|| side::kind_name(m).into())
    }

    fn note_card(&self, id: At, active: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let m = self.mark(id);
        let mine = self.edit.card.as_ref().filter(|c| match c.of { Of::New(..) | Of::Words(_) => id == NEW, Of::Mark(at) => at == id });
        let words = mine.and_then(|c| if let Of::Words(sel) = c.of { let t = self.cache.texts.get(&self.first_words(&sel)?.0)?; let n = self.first_words(&sel)?.0; t.text.get(sel.on(n, t.text.len())?).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")) } else { None });
        let light = words.as_ref().map(|_| tools::hsla(super::edit::look(super::edit::Style::Light).0.color));
        let quote = words.unwrap_or_else(|| m.map_or_else(|| tr("便签", "Note").to_string(), |m| self.marked_words(m)));
        let group = SharedString::from(format!("pdf-note-{}-{}", id.0, id.1));
        let tint = light.or(m.and_then(|m| m.color).map(tools::hsla)).unwrap_or_else(color::border);
        // the document's quote line (`Editor::quote_line`), its bar in the mark's own colour: which one it is about
        let head = div().h(px(TOOL_H)).flex().items_center().child(div().flex_1().flex().items_center().gap(px(6.)).min_w_0().h(px(18.)).text_size(px(12.)).text_color(color::muted_foreground())
            .child(div().flex_none().w(px(2.)).h(px(12.)).rounded(px(1.)).bg(tint))
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(crate::editor_ui::ui_text(quote))));
        let mut c = card(SharedString::from(format!("{group}-card")), active).child(head);
        if let (Some(m), Some(all)) = (m, &self.edit.marks) {
            let again = mine.is_some_and(|c| c.again);
            if m.text.as_ref().is_some_and(|t| !t.trim().is_empty()) && !again { c = c.child(self.said(m, true, cx)) }
            let mut answers: Vec<&Mark> = all.iter().filter(|r| r.reply_to.is_some_and(|to| tools::thread(all, to) == id)).collect();
            if answers.len() > 2 && !active {
                let n = answers.len();
                answers.clear();
                c = c.child(div().pl(px(36.)).text_size(px(12.)).text_color(color::muted_foreground()).child(crate::localized_count!(n, "展开 {n} 条回复", "Show {n} reply", "Show {n} replies")));
            }
            for r in answers { c = c.child(self.said(r, false, cx)) }
        }
        if let Some(Card { field, again, .. }) = mine {
            let focused = field.read(cx).focus_handle(cx).is_focused(window);
            let empty = field.read(cx).text.trim().is_empty();
            // the first thing said: whose it will be, as the document's
            if !*again && !m.is_some_and(|m| self.edit.marks.as_ref().is_some_and(|all| speaks(all, m))) {
                let who = crate::editor::comments::author();
                c = c.child(div().flex().items_center().gap(px(8.)).child(Avatar::new(&who).tinted(&who).picture(crate::profile::picture_of(&who)).sized(28.)).child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(who)));
            }
            c = c.child(input_box("pdf-note-box", field, focused, cx))
                .when(!empty, |c| c.child(send_row("pdf-note", cx.listener(|v, _, window, cx| { v.edit.card = None; window.focus(&v.focus, cx); cx.notify() }), cx.listener(|v, _, window, cx| v.send_card(window, cx)), if *again { text("保存") } else { text("发送") })));
        }
        c.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |v, _, window, cx| if id != NEW && v.edit.card.as_ref().is_none_or(|c| c.of != Of::Mark(id)) { v.pick_note(id, window, cx) }))
            .into_any_element()
    }

    /// A card clicked: its mark picked, and brought into sight if it isn't.
    fn pick_note(&mut self, id: At, window: &mut Window, cx: &mut Context<Self>) {
        self.close_card(cx);
        self.edit.act = None;
        self.sel = None;
        self.edit.picked = Some(id);
        self.notes.pin = self.notes.shown.get(&id).map(|off| (id, *off));
        window.focus(&self.focus, cx);
        self.open_card(Of::Mark(id), window, cx);
        if let Some(b) = self.mark(id).map(|m| m.rect).and_then(|r| self.in_pane(id.0, &r)) {
            let (_, y, _, vh) = self.window_on();
            let (top, bottom) = (f32::from(b.top()), f32::from(b.bottom()));
            if bottom < HEAD || top > vh - BOTTOM { self.notes.pin = None; let x = self.window_on().0; self.scroll_to(x, y + top - vh / 3., cx) }
        }
        cx.notify();
    }

    /// One thing said: whose, when, the words; to be changed or taken away.
    pub(super) fn said(&self, m: &Mark, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let at = (m.page, m.index);
        let group = SharedString::from(format!("pdf-said-{}-{}", m.page, m.index));
        let who = m.author.clone().filter(|w| !w.trim().is_empty());
        let time = m.modified.as_deref().and_then(tools::when).unwrap_or_default();
        let mut buttons = div().flex().gap(px(2.)).invisible().group_hover(group.clone(), |s| s.visible());
        if first { buttons = buttons.child(icon_btn(("pdf-said-edit", at.0 * 10_000 + at.1), "pen-line").tip(text("编辑"), None).on_click(cx.listener(move |v, _, window, cx| {
            cx.stop_propagation();
            if v.edit.card.as_ref().is_none_or(|c| c.of != Of::Mark(at)) { v.close_card(cx); v.edit.picked = Some(at); v.open_card(Of::Mark(at), window, cx) }
            v.card_again(window, cx)
        }))) }
        buttons = buttons.child(icon_btn(("pdf-said-x", at.0 * 10_000 + at.1), "bin").tip(text("删除"), None)
            .on_click(cx.listener(move |v, _, _, cx| { cx.stop_propagation(); if first { v.edit.card = None } v.ask(Edit::Remove(vec![at]), vec![], None, false, cx) })));
        div().group(group).flex().gap(px(8.))
            .children(who.as_ref().map(|w| Avatar::new(w).tinted(w).picture(crate::profile::picture_of(w)).sized(28.)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().h(px(TOOL_H)).flex().items_center().gap(px(6.))
                    .children(who.map(|w| div().flex_none().max_w(px(110.)).overflow_hidden().text_ellipsis().whitespace_nowrap().text_size(px(13.)).text_color(color::foreground()).child(w)))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(12.)).text_color(color::muted_foreground()).child(time)).child(buttons))
                .child(div().text_size(px(14.)).line_height(px(22.)).text_color(color::foreground()).child(crate::design::ui_text::ui_para(m.text.clone().unwrap_or_default()))))
            .into_any_element()
    }
}
