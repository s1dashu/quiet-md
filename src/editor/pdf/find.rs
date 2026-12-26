//! 查找 in a PDF: the pages' words are read from the one on screen on, hits show as they are found.

use super::PdfView;
use crate::design::{Button, ButtonSize, Popover};
use crate::design::input::TextFieldEvent;
use crate::design::tooltip::TipExt;
use crate::editor_theme::Theme;
use crate::input::TextField;
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::TextPage;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

/// Hits past this aren't counted.
const MOST: usize = 5000;

pub(super) struct Find {
    pub field: Entity<TextField>,
    _sub: Subscription,
    query: String,
    pub hits: BTreeMap<usize, Vec<Range<usize>>>,
    searched: HashSet<usize>,
    total: usize,
    /// The page the search began on: the first hit from there on is the one gone to.
    origin: usize,
    pub current: Option<(usize, usize)>,
    /// The current hit is still to be brought into view (its page's boxes are being read).
    pub reveal: bool,
    task: Option<Task<()>>,
}

/// The hits of `q` in a page's words.
fn hits(q: &str, words: &str) -> Vec<Range<usize>> { TextPage { text: words.to_string(), glyphs: vec![] }.find(q) }

/// `count` pages from `origin` on, and round again.
fn round(origin: usize, count: usize) -> impl Iterator<Item = usize> { (origin..count).chain(0..origin.min(count)) }

impl Find {
    fn done(&self, count: usize) -> bool { self.searched.len() >= count || self.total >= MOST }
    /// The current hit's number, from 1.
    fn number(&self) -> usize { self.current.map_or(0, |(p, i)| self.hits.range(..p).map(|(_, h)| h.len()).sum::<usize>() + i + 1) }
    fn add(&mut self, page: usize, h: Vec<Range<usize>>) {
        if !self.searched.insert(page) || self.total >= MOST { return }
        self.total += h.len();
        if !h.is_empty() { self.hits.insert(page, h); }
    }
    /// Picks the first hit from `origin` on once every page before it has been looked through.
    fn settle(&mut self, count: usize) -> bool {
        if self.current.is_some() { return false }
        for p in round(self.origin, count) {
            if !self.searched.contains(&p) { return false }
            if self.hits.contains_key(&p) { self.current = Some((p, 0)); return true }
        }
        false
    }
}

impl PdfView {
    pub(in crate::editor) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.is_none() { return }
        let picked = self.short_selection();
        if self.find.is_none() {
            let field = cx.new(|cx| TextField::new(crate::l10n::tr("查找", "Find"), cx));
            let sub = cx.subscribe_in(&field, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Changed => v.search(cx),
                TextFieldEvent::Submit => v.step_find(true, cx),
                TextFieldEvent::ShiftSubmit => v.step_find(false, cx),
                TextFieldEvent::Cancel => v.close_find(window, cx),
                _ => cx.notify(),
            });
            self.find = Some(Find { field, _sub: sub, query: String::new(), hits: Default::default(), searched: Default::default(), total: 0, origin: 0, current: None, reveal: false, task: None });
        }
        let Some(f) = &self.find else { return };
        let field = f.field.clone();
        if let Some(s) = picked { field.update(cx, |f, cx| f.set_text(&s, cx)); }
        window.focus(&field.focus_handle(cx), cx);
        field.update(cx, |f, cx| f.select_all_text(cx));
        self.menu = None;
        self.search(cx);
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.find.take() else { return };
        // the hit stays, selected, as the document's 查找 leaves it
        if let Some((page, r)) = f.current.and_then(|(p, i)| Some((p, f.hits.get(&p)?.get(i)?.clone()))) {
            use super::select::{By, Pos, Sel};
            self.sel = Some(Sel::new((Pos { page, at: r.start }, Pos { page, at: r.end }), By::Char));
            self.bar_hidden = true;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The query changed: what has been read is searched at once, off the main thread; the rest as it is read.
    fn search(&mut self, cx: &mut Context<Self>) {
        let (count, origin) = (self.sheets.all.len(), self.shown.start);
        let Some(f) = &mut self.find else { return };
        let q = f.field.read(cx).text.trim().to_string();
        if q == f.query { return }
        f.query = q.clone();
        (f.hits, f.searched, f.total, f.current, f.origin, f.reveal, f.task) = (Default::default(), Default::default(), 0, None, origin, false, None);
        cx.notify();
        if q.is_empty() { return }
        let words: Vec<_> = round(origin, count).filter_map(|p| Some((p, self.cache.plain.get(&p)?.clone()))).collect();
        let work = cx.background_executor().spawn(async move { words.into_iter().map(|(p, t)| (p, hits(&q, &t))).collect::<Vec<_>>() });
        f.task = Some(cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |v, cx| {
                let Some(f) = &mut v.find else { return };
                for (p, h) in found { f.add(p, h); }
                f.task = None;
                v.found(cx);
            });
        }));
    }

    /// Pages whose words are still to be read for 查找.
    pub(super) fn to_scan(&self, most: usize) -> Vec<usize> {
        let count = self.sheets.all.len();
        let Some(f) = self.find.as_ref().filter(|f| !f.query.is_empty() && !f.done(count)) else { return vec![] };
        round(f.origin, count).filter(|p| !self.cache.plain.contains_key(p)).take(most).collect()
    }

    /// Words of `pages` came in.
    pub(super) fn scanned(&mut self, pages: &[usize], cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        // a search of what was there is under way: these are searched after it
        if f.query.is_empty() { return }
        for p in pages { if let Some(t) = self.cache.plain.get(p) && !f.searched.contains(p) { let h = hits(&f.query, t); f.add(*p, h); } }
        self.found(cx);
    }

    fn found(&mut self, cx: &mut Context<Self>) {
        let count = self.sheets.all.len();
        if let Some(f) = &mut self.find && f.task.is_none() && f.settle(count) { self.show_hit(cx) }
        cx.notify();
    }

    pub(super) fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        let Some((p, i)) = f.current else { return };
        let n = f.hits.get(&p).map_or(0, Vec::len);
        let first = |m: &BTreeMap<usize, Vec<Range<usize>>>| m.keys().next().map(|p| (*p, 0));
        let last = |m: &BTreeMap<usize, Vec<Range<usize>>>| m.iter().next_back().map(|(p, h)| (*p, h.len() - 1));
        f.current = if forward {
            if i + 1 < n { Some((p, i + 1)) } else { f.hits.range(p + 1..).next().map(|(p, _)| (*p, 0)).or_else(|| first(&f.hits)) }
        } else if i > 0 { Some((p, i - 1)) } else { f.hits.range(..p).next_back().map(|(p, h)| (*p, h.len() - 1)).or_else(|| last(&f.hits)) };
        self.show_hit(cx);
        cx.notify();
    }

    /// Brings the current hit into view: at once when its page's boxes are known, else as they come.
    fn show_hit(&mut self, cx: &mut Context<Self>) {
        let Some((p, i)) = self.find.as_ref().and_then(|f| f.current) else { return };
        let Some(t) = self.cache.texts.get(&p).cloned() else {
            if let Some(f) = &mut self.find { f.reveal = true }
            if !self.shown.contains(&p) { self.go(p, None, false, cx) }
            return
        };
        let Some(f) = &mut self.find else { return };
        f.reveal = false;
        let Some(r) = f.hits.get(&p).and_then(|h| h.get(i)).cloned() else { return };
        if let Some(b) = t.rects(r).into_iter().reduce(|a, b| a.union(&b)) { self.bring(p, b, cx) }
    }

    /// The page 查找 needs the boxes of next.
    pub(super) fn waits_for_text(&self) -> Option<usize> { self.find.as_ref().filter(|f| f.reveal).and_then(|f| f.current).map(|(p, _)| p) }

    pub(super) fn text_came(&mut self, p: usize, cx: &mut Context<Self>) {
        self.scanned(&[p], cx);
        if self.waits_for_text() == Some(p) { self.show_hit(cx) }
    }

    /// The bar, as a table's 查找.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let count = self.sheets.all.len();
        let none = f.total == 0;
        let done = f.done(count);
        let said = if f.query.is_empty() { String::new() }
            else if none && done { crate::l10n::text("无结果").to_string() }
            else if none { "…".into() }
            else { format!("{}/{}{}", f.number(), f.total.min(MOST), if f.total >= MOST { "+" } else if !done { "…" } else { "" }) };
        let step = |id: &'static str, icon: &'static str, tip: &'static str, keys: &'static str, on: bool| Button::ghost(id).sized(ButtonSize::Xs).icon(icon).disabled(none)
            .tip_label(crate::design::tooltip::doc_tip(crate::l10n::text(tip), Some(keys), None), crate::design::tooltip::TipSide::Below)
            .on_click(cx.listener(move |v, _, _, cx| v.step_find(on, cx)));
        Some(div().absolute().top(px(8.)).left(px(8.)).right(px(16.)).flex().justify_end().child(Popover::new("pdf-find").still().occlude().h(px(40.)).w(px(320.)).max_w_full().px(px(10.)).flex().items_center().gap(px(6.))
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(crate::editor_ui::icon("search", 14., Theme::text_placeholder()))
            .child(div().flex_1().min_w_0().child(f.field.clone()))
            .child(div().flex_none().text_size(px(12.)).text_color(Theme::text_caption()).child(said))
            .when(self.black.on, |d| d.child(Button::outline("pdf-find-black").sized(ButtonSize::Xs).label(crate::l10n::tr("全部选中", "Choose all")).disabled(none).on_click(cx.listener(|v, _, _, cx| v.black_hits(cx)))))
            .child(step("pdf-find-prev", "chevron-left", "上一处", "Shift + Enter", false)).child(step("pdf-find-next", "chevron-right", "下一处", "Enter", true))
            .child(Button::ghost("pdf-find-close").sized(ButtonSize::Xs).icon("x").on_click(cx.listener(|v, _, window, cx| v.close_find(window, cx))))).into_any_element())
    }
}
