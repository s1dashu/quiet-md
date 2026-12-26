//! 涂黑: words and areas chosen on the pages, then taken out of the file for good, black in their
//! place (`quiet_pdf::edit::Edit::Redact`). A mode, as 编辑内容 is: words are dragged over, anything
//! else has a box drawn round it, a click takes one back, 查找 chooses every hit. Nothing changes
//! until 涂黑 is pressed and answered for.

use super::PdfView;
use super::edit::{Seen, boxed, inside};
use super::select::{self, By, Sel};
use crate::design::toolbar::Toolbar;
use crate::design::tooltip::{TipExt, TipSide};
use crate::design::{Button, ButtonGroupSeparator, Dialog, DialogFocus, color};
use crate::l10n::{text, tr};
use gpui::*;
use quiet_pdf::Rect;
use quiet_pdf::edit::{Edit, Pt};

/// One thing chosen: the lines of some words, or a box.
type Area = Vec<(usize, Rect)>;
enum Held { Words(Sel), Box { page: usize, from: Pt, to: Pt } }

#[derive(Default)]
pub(super) struct Black {
    pub on: bool,
    pub areas: Vec<Area>,
    held: Option<(Held, Point<Pixels>, bool)>,
    over: Option<usize>,
    /// The pointer is on words.
    on_words: bool,
    asking: Option<DialogFocus>,
    /// On their way out of the file, to come back if they can't be; and the words of them.
    sent: Vec<Area>,
    said: Vec<String>,
    choosing: Option<Task<()>>,
}

impl Black { pub fn anew(on: bool) -> Self { Black { on, ..Default::default() } } }

impl PdfView {
    pub(super) fn black_out(&mut self, on: bool, cx: &mut Context<Self>) {
        if on && !self.can_edit() { return self.say(tr("这个文件现在不能编辑", "This file can’t be edited now"), cx) }
        self.take_tool(None, cx);
        if self.content.on { self.edit_content(false, cx) }
        if self.forms.on { self.make_form(false, cx) }
        self.sel = None;
        self.black = Black { on, sent: std::mem::take(&mut self.black.sent), said: std::mem::take(&mut self.black.said), ..Default::default() };
        cx.notify();
    }

    fn area_at(&self, p: Point<Pixels>) -> Option<usize> {
        let (n, x, y) = self.on_page(p)?;
        self.black.areas.iter().rposition(|a| a.iter().any(|(page, r)| *page == n && inside(r, (x, y), 1.)))
    }

    /// Whether words are under a point, or close beside: a drag from there goes along them.
    fn words_at(&self, p: Point<Pixels>) -> bool { self.on_page(p).is_some_and(|(n, x, y)| self.cache.texts.get(&n).is_some_and(|t| select::on_text(t, x, y))) }

    pub(super) fn black_press(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.black.on { return false }
        let by = match ev.click_count { 0 | 1 => By::Char, 2 => By::Word, _ => By::Line };
        // the third click of a line takes the place of the word the second chose
        if by == By::Line && self.words_at(ev.position) { self.black.areas.pop(); }
        let held = self.on_page(ev.position).and_then(|(n, x, y)| Some(if self.words_at(ev.position) { Held::Words(Sel::new(select::span(&**self.cache.texts.get(&n)?, n, x, y, by)?, by)) } else { Held::Box { page: n, from: (x, y), to: (x, y) } }));
        self.black.held = held.map(|h| (h, ev.position, by != By::Char));
        cx.notify();
        true
    }

    pub(super) fn black_drag(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if !self.black.on { return false }
        let to = self.on_page(p);
        let Some((held, from, moved)) = &mut self.black.held else { return true };
        if !*moved && f32::from((p.x - from.x).abs() + (p.y - from.y).abs()) < 3. { return true }
        *moved = true;
        match held {
            Held::Words(s) => if let Some(at) = to.and_then(|(n, x, y)| select::span(&**self.cache.texts.get(&n)?, n, x, y, s.by)) { s.head = at },
            Held::Box { page, to: end, .. } => if let Some(s) = self.sheets.all.get(*page) {
                // held to its own page
                let (vx, vy) = (f32::from(-self.scroll.offset().x), f32::from(-self.scroll.offset().y));
                let a = self.area.get();
                let (x, y) = (f32::from(p.x - a.left()) + vx - s.x, f32::from(p.y - a.top()) + vy - s.y);
                *end = (x.clamp(0., s.w) / s.k, y.clamp(0., s.h) / s.k);
            },
        }
        cx.notify();
        true
    }

    pub(super) fn black_release(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) -> bool {
        if !self.black.on { return false }
        let Some((held, _, moved)) = self.black.held.take() else { return true };
        if !moved { if let Some(i) = self.area_at(ev.position) { self.black.areas.remove(i); self.black.over = None } }
        else { let a = self.held_area(&held); if !a.is_empty() { self.black.areas.push(a) } }
        cx.notify();
        true
    }

    fn held_area(&self, h: &Held) -> Area {
        match h {
            Held::Words(s) => { let (a, b) = s.ends(); (a.page..=b.page).filter_map(|n| Some((n, self.cache.texts.get(&n)?))).flat_map(|(n, t)| s.on(n, t.text.len()).map(|r| t.rects(r)).unwrap_or_default().into_iter().map(move |r| (n, r))).collect() }
            Held::Box { page, from, to } => { let r = boxed(*from, *to); if r.width() < 2. || r.height() < 2. { vec![] } else { vec![(*page, r)] } }
        }
    }

    pub(super) fn black_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if !self.black.on { return false }
        let now = (self.area_at(p), self.words_at(p));
        if now != (self.black.over, self.black.on_words) { (self.black.over, self.black.on_words) = now; cx.notify() }
        true
    }
    pub(super) fn black_cursor(&self) -> Option<CursorStyle> {
        if !self.black.on { return None }
        Some(match &self.black.held { Some((Held::Words(_), ..)) => CursorStyle::IBeam, Some(_) => CursorStyle::Crosshair, None if self.black.over.is_some() => CursorStyle::PointingHand, None if self.black.on_words => CursorStyle::IBeam, None => CursorStyle::Crosshair })
    }

    /// What is chosen on page `n`: its ground, and its edge.
    pub(super) fn black_boxes(&self, n: usize) -> Vec<(Rect, Option<Hsla>, Option<Hsla>)> {
        let held = self.black.held.as_ref().filter(|h| h.2).map(|h| self.held_area(&h.0)).unwrap_or_default();
        let one = |over: bool| { let red = color::destructive(); move |r: Rect| (r, Some(gpui::black().opacity(if over { 0.3 } else { 0.55 })), Some(red)) };
        self.black.areas.iter().enumerate().flat_map(|(i, a)| { let one = one(self.black.held.is_none() && self.black.over == Some(i)); a.iter().filter(move |a| a.0 == n).map(move |a| one(a.1)) })
            .chain(held.into_iter().filter(|a| a.0 == n).map(|a| one(false)(a.1))).collect()
    }

    /// Escape: the question, what is being drawn, 查找, then the mode.
    pub(super) fn close_black(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.black.on { return false }
        if self.black.asking.is_some() { self.ask_black(false, window, cx) }
        else if self.black.held.take().is_some() {}
        else if self.find.is_some() { self.close_find(window, cx); self.sel = None }
        else { self.black_out(false, cx) }
        cx.notify();
        true
    }
    /// ⌘Z here takes back the last thing chosen.
    pub(super) fn black_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.black.on { return false }
        if self.black.areas.pop().is_some() { self.black.over = None; cx.notify() }
        true
    }

    /// Every hit of 查找, chosen.
    pub(super) fn black_hits(&mut self, cx: &mut Context<Self>) {
        let (Some(f), Some(doc)) = (&self.find, self.doc.clone()) else { return };
        let hits: Vec<(usize, Vec<std::ops::Range<usize>>)> = f.hits.iter().map(|(p, h)| (*p, h.clone())).collect();
        let known: std::collections::HashMap<_, _> = hits.iter().filter_map(|(p, _)| Some((*p, self.cache.texts.get(p)?.clone()))).collect();
        let work = cx.background_executor().spawn(async move {
            hits.into_iter().flat_map(|(p, h)| {
                let t = known.get(&p).cloned().or_else(|| doc.text(p).ok().map(std::sync::Arc::new));
                h.into_iter().filter_map(move |r| Some(t.as_ref()?.rects(r).into_iter().map(|b| (p, b)).collect::<Area>())).collect::<Vec<_>>()
            }).filter(|a| !a.is_empty()).collect::<Vec<_>>()
        });
        self.black.choosing = Some(cx.spawn(async move |this, cx| {
            let all = work.await;
            let _ = this.update(cx, |v, cx| {
                v.black.choosing = None;
                if !v.black.on { return }
                for a in all { if !v.black.areas.contains(&a) { v.black.areas.push(a) } }
                cx.notify();
            });
        }));
    }

    fn ask_black(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on && self.black.areas.is_empty() { return }
        match (on, self.black.asking.take()) {
            (true, was) => { let mut f = was.unwrap_or_else(|| DialogFocus::new(cx)); f.sync(true, window, cx); self.black.asking = Some(f) }
            (false, Some(mut f)) => { f.sync(false, window, cx); window.focus(&self.focus, cx) }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn apply_black(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_black(false, window, cx);
        let areas = std::mem::take(&mut self.black.areas);
        let mut pages: std::collections::BTreeMap<usize, Vec<Rect>> = Default::default();
        for (n, r) in areas.iter().flatten() { pages.entry(*n).or_default().push(*r) }
        if pages.is_empty() { return }
        // to look for afterwards where a page's words are said again
        let mut said: Vec<String> = areas.iter().filter_map(|a| {
            let words: String = a.iter().filter_map(|(n, r)| { let t = self.cache.texts.get(n)?; Some(t.glyphs.iter().filter(|g| inside(r, ((g.rect.x0 + g.rect.x1) / 2., (g.rect.y0 + g.rect.y1) / 2.), 0.)).filter_map(|g| t.text.get(g.start as usize..g.end as usize)).collect::<String>()) }).collect();
            let words = solid(&words);
            (words.chars().count() >= 4 || words.chars().count() >= 2 && !words.is_ascii()).then_some(words)
        }).collect();
        said.sort_unstable();
        said.dedup();
        if self.find.is_some() { self.close_find(window, cx) }
        self.black_out(false, cx);
        (self.black.sent, self.black.said) = (areas, said);
        let shown: Vec<(usize, Seen)> = pages.iter().map(|(n, r)| (*n, Seen::Black(r.clone()))).collect();
        self.ask_seen(Edit::Redact(pages.into_iter().collect()), vec![], shown, false, cx);
    }

    /// It is done, or it couldn't be: what there is to say about it.
    pub(super) fn blacked(&mut self, done: Result<&quiet_pdf::Edited, ()>, cx: &mut Context<Self>) {
        let (sent, said) = (std::mem::take(&mut self.black.sent), std::mem::take(&mut self.black.said));
        let Ok(done) = done else { (self.black.on, self.black.areas) = (true, sent); return };
        let again = |s: &str| { let s = solid(s); said.iter().any(|w| s.contains(w.as_str())) };
        let mut places = vec![];
        if self.outline.titles().any(again) { places.push(tr("目录", "the outline")) }
        if self.edit.marks.iter().flat_map(|m| m.iter()).any(|m| m.text.as_deref().is_some_and(again)) { places.push(tr("批注", "comments")) }
        if self.forms.fields.iter().flat_map(|f| f.iter()).any(|f| f.value.iter().any(|v| again(v))) { places.push(tr("表单", "the form")) }
        if again(&self.path.file_stem().unwrap_or_default().to_string_lossy()) { places.push(tr("文件名", "the file’s name")) }
        let mut say = vec![];
        if !places.is_empty() { let p = places.join(tr("、", ", ")); say.push(crate::localized_format!("涂黑的文字在{}里还有", "The words blacked out are still in {}", p)) }
        if !done.pictured.is_empty() { let p = super::side::written(&done.pictured.iter().copied().collect()); say.push(crate::localized_format!("第 {} 页没法只去掉一部分，已整页转成图片", "Page {} had to become a picture", p)) }
        if !say.is_empty() { let t = crate::design::Toast::new(crate::ui::ToastKind::Info, say.join(tr("；", ". "))); self.tell(cx, move |e, cx| e.toast_with(t, cx)) }
    }

    pub(super) fn black_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.black.on { return None }
        let n = self.black.areas.len();
        let sep = || ButtonGroupSeparator::new().my(px(6.));
        let said = if n == 0 { tr("拖选文字，或拖出方框", "Drag over words, or draw a box").to_string() } else { crate::localized_count!(n, "已选 {} 处", "{} area", "{} areas", n) };
        let bar = Toolbar::new("pdf-black-tools").wraps().occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().h(px(32.)).px(px(8.)).flex().items_center().text_size(px(13.)).text_color(if n == 0 { color::muted_foreground() } else { color::foreground() }).whitespace_nowrap().child(said))
            .child(sep())
            .child(Button::ghost("pdf-k-find").icon("search").label(text("查找")).selected(self.find.is_some()).tip_label(tr("找出一个词，全部选中", "Find a word and choose every one").into(), TipSide::Below).on_click(cx.listener(|v, _, window, cx| if v.find.is_some() { v.close_find(window, cx); v.sel = None } else { v.open_find(window, cx) })))
            .child(Button::ghost("pdf-k-back").icon("arrow-undo").disabled(n == 0).tip_label(crate::design::tooltip::doc_tip(tr("去掉上一处", "Take back the last"), Some("⌘ + Z"), None), TipSide::Below).on_click(cx.listener(|v, _, _, cx| { v.black_back(cx); })))
            .child(sep())
            .child(Button::ghost("pdf-k-no").label(text("取消")).on_click(cx.listener(|v, _, window, cx| { window.focus(&v.focus, cx); v.black_out(false, cx) })))
            .child(Button::destructive("pdf-k-yes").label(tr("涂黑", "Black out")).disabled(n == 0).on_click(cx.listener(|v, _, window, cx| v.ask_black(true, window, cx))));
        let top = if self.find.is_some() { 56. } else { 8. };
        Some(div().absolute().top(px(top)).left_0().right_0().px(px(8.)).flex().justify_center().child(bar).into_any_element())
    }

    pub(super) fn black_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focus = self.black.asking.as_ref()?;
        let n = self.black.areas.len();
        let me = cx.entity().downgrade();
        let (esc, enter) = (me.clone(), me);
        let buttons = vec![
            Button::outline("pdf-k-ask-no").label(text("取消")).on_click(cx.listener(|v, _, window, cx| v.ask_black(false, window, cx))).into_any_element(),
            Button::destructive("pdf-k-ask-yes").label(tr("涂黑", "Black out")).on_click(cx.listener(|v, _, window, cx| v.apply_black(window, cx))).into_any_element(),
        ];
        let dialog = Dialog::new("pdf-black-dialog").title(crate::localized_count!(n, "涂黑 {} 处？", "Black out {} area?", "Black out {} areas?", n)).w(px(420.)).max_w_full()
            .keys(focus, move |window, cx| { let _ = esc.update(cx, |v, cx| v.ask_black(false, window, cx)); }, Some(move |window: &mut Window, cx: &mut App| { let _ = enter.update(cx, |v, cx| v.apply_black(window, cx)); }))
            .child(div().text_size(px(14.)).line_height(px(22.)).text_color(color::muted_foreground()).child(crate::design::ui_text::ui_para(tr("方框里的文字、图片和批注会从文件里真正删掉。关闭文件后就不能撤销了，需要原件的话先复制一份。", "The words, pictures and comments under the boxes are removed from the file itself. This can’t be undone once the file is closed, so copy it first if you need the original.").to_string())))
            .footer(crate::design::dialog::footer_buttons(window, false, buttons));
        Some(crate::design::dialog::scrim().child(dialog).into_any_element())
    }
}

/// Letters only, small: how words are compared where they are broken and spaced otherwise.
fn solid(s: &str) -> String { s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect() }
