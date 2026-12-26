//! The panel beside a PDF's pages: small pictures of them to pick, drag into another order, turn and
//! take out; the outline (`outline`); and every annotation in the file. What is asked in a dialog
//! (a header, a watermark, a file split…) is `dialogs`.

use super::dialogs::Kind;
use super::edit::At;
use super::outline::{HEAD, Shows, WIDTH};
use super::pages::Pic;
use super::{PdfView, State};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Field, FieldSize, MenuItem, MenuSeparator, Pointer as _, Popover, color, menu};
use crate::design::tooltip::{TipExt, TipSide};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::edit::{Edit, Mark, Print};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

/// The pages, two across: a cell, the picture's most in it, and the room at the left.
const CELL: (f32, f32) = (104., 150.);
const THUMB: (f32, f32) = (88., 116.);
const LEFT: f32 = 10.;
const ACROSS: usize = 2;
const FOOT: f32 = 48.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tab { Pages, Outline, Marks }

/// Pages held by the pointer.
struct Lift { from: Point<Pixels>, now: Point<Pixels>, moved: bool, page: usize, /// Where they would go, and where that shows: a row, and which cell's left edge.
    to: Option<(usize, (usize, usize))>, _scroll: Option<Task<()>> }

#[derive(Clone, PartialEq, Debug)]
pub(super) enum SideMenu { Pages, Insert, File, Bookmark(usize) }

#[derive(Default)]
pub(super) struct Side {
    /// `None` until one is chosen: the outline, or the pages of a file without one.
    pub tab: Option<Tab>,
    /// Opened by hand: a file without an outline keeps its panel closed until then.
    pub opened: bool,
    pub picked: BTreeSet<usize>,
    anchor: usize,
    /// The keys are the panel's: Delete takes the picked pages out, ⌘A picks them all.
    pub keys: bool,
    lift: Option<Lift>,
    list: UniformListScrollHandle,
    bar: Rc<crate::design::scroll::ScrollBar>,
    body: Rc<Cell<Bounds<Pixels>>>,
    /// The pages whose pictures are in sight, and the size they are drawn at.
    pub seen: std::ops::Range<usize>,
    pub reading: Option<usize>,
    /// Open, and what it hangs from: a button, or the pointer.
    menu: Option<(Bounds<Pixels>, SideMenu)>,
    /// Where the buttons with a menu are: 插入页面, 更多, and the tool bar's.
    pub spots: [Rc<Cell<Bounds<Pixels>>>; 3],
    marks: UniformListScrollHandle,
    marks_bar: Rc<crate::design::scroll::ScrollBar>,
    /// A bookmark's new name, being typed.
    pub naming: Option<(usize, Entity<TextField>, Subscription)>,
}

impl Side { pub fn anew(tab: Option<Tab>, opened: bool) -> Self { Side { tab, opened, ..Default::default() } } }

/// Which page each page was before `e`, in a file of `was` pages that has `now`; the ones whose looks
/// changed come second. `None` when it can't be told.
pub(super) fn before(e: &Edit, was: usize, now: usize) -> Option<(Vec<Option<usize>>, Vec<usize>)> {
    let same = || (0..was).map(Some).collect::<Vec<_>>();
    let into = |at: usize, n: usize| { let mut v = same(); v.splice(at.min(was)..at.min(was), std::iter::repeat_n(None, n)); v };
    let (map, new) = match e {
        Edit::MovePages { pages, to } => {
            let at = to - pages.iter().filter(|p| *p < to).count();
            let mut v: Vec<Option<usize>> = (0..was).filter(|p| !pages.contains(p)).map(Some).collect();
            let mut held = pages.clone();
            held.sort_unstable();
            v.splice(at..at, held.into_iter().map(Some));
            (v, vec![])
        }
        Edit::DeletePages(pages) => ((0..was).filter(|p| !pages.contains(p)).map(Some).collect(), vec![]),
        Edit::DuplicatePages(pages) => (into(pages.iter().max()? + 1, pages.len()), vec![]),
        Edit::InsertBlank { at, .. } => (into(*at, 1), vec![]),
        Edit::InsertFile { at, .. } => (into(*at, now.checked_sub(was)?), vec![]),
        Edit::Rotate { pages, .. } | Edit::CropPages { pages, .. } | Edit::ResizePages { pages, .. } => (same(), pages.clone()),
        _ => return None,
    };
    (map.len() == now).then_some((map, new))
}

/// `1-3, 5, 9-` of `n` pages; nothing written is all of them.
pub(super) fn ranges(s: &str, n: usize) -> Option<Vec<std::ops::Range<usize>>> {
    let s = s.replace(['，', '、', ';', '；'], ",").replace(['–', '—', '~', '～'], "-");
    if s.trim().is_empty() { return Some(std::iter::once(0..n).collect()) }
    s.split(',').map(str::trim).filter(|p| !p.is_empty()).map(|p| {
        let num = |t: &str, or: usize| if t.trim().is_empty() { Some(or) } else { t.trim().parse::<usize>().ok() };
        let (a, b) = match p.split_once('-') { Some((a, b)) => (num(a, 1)?, num(b, n)?), None => { let v = num(p, 0)?; (v, v) } };
        (a >= 1 && a <= b && b <= n).then(|| a - 1..b)
    }).collect()
}
/// The other way round.
pub(super) fn written(pages: &BTreeSet<usize>) -> String {
    let mut out: Vec<(usize, usize)> = vec![];
    for p in pages { match out.last_mut() { Some(l) if l.1 + 1 == *p => l.1 = *p, _ => out.push((*p, *p)) } }
    out.iter().map(|(a, b)| if a == b { format!("{}", a + 1) } else { format!("{}-{}", a + 1, b + 1) }).collect::<Vec<_>>().join(", ")
}

pub(super) fn kind_name(m: &Mark) -> &'static str {
    match m.kind.as_str() {
        "Highlight" => tr("高亮", "Highlight"), "Underline" | "Squiggly" => tr("下划线", "Underline"), "StrikeOut" => tr("删除线", "Strikethrough"),
        "Text" => tr("便签", "Note"), "FreeText" => tr("文本框", "Text box"), "Ink" => tr("手写", "Drawing"), "Square" => tr("矩形", "Rectangle"), "Circle" => tr("椭圆", "Oval"),
        "Line" => tr("线条", "Line"), "Stamp" => tr("图章", "Stamp"), "FileAttachment" => tr("附件", "Attachment"), "Redact" => tr("涂黑", "Redaction"), _ => tr("批注", "Annotation"),
    }
}
fn kind_icon(m: &Mark) -> (&'static str, bool) {
    match m.kind.as_str() {
        "Highlight" => ("pdf-highlight", false), "Underline" | "Squiggly" => ("underline", false), "StrikeOut" => ("strikethrough", false), "Text" => ("sticky-note", false), "FreeText" => ("type", true),
        "Ink" => ("pen-line", false), "Square" => ("shape-square", false), "Circle" => ("shape-circle", false), "Line" => ("shape-line", false), "Stamp" => ("pdf-stamp", false), "FileAttachment" => ("paperclip", true), _ => ("comment", true),
    }
}

impl PdfView {
    /// The tab shown.
    pub(super) fn tab(&self) -> Tab { self.side.tab.unwrap_or(if self.outline.is_empty() { Tab::Pages } else { Tab::Outline }) }

    /// The panel, `h` tall: its tabs, and the one shown.
    pub(super) fn side_panel(&mut self, shows: Shows, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let right = crate::prefs::prefs().outline_right;
        let floating = shows == Shows::Floating;
        let tab = self.tab();
        let body = match tab {
            Tab::Pages => self.page_pictures(h - HEAD, cx),
            Tab::Outline => self.outline_rows(h - HEAD, window, cx),
            Tab::Marks => self.mark_rows(h - HEAD, cx),
        };
        let one = |id: &'static str, icon: &'static str, editor: bool, tip: &str, t: Tab, cx: &mut Context<Self>| {
            let b = Button::ghost(id).sized(ButtonSize::Xs).on_wash();
            (if editor { b.editor_icon(icon) } else { b.icon(icon) }).selected(tab == t).tip_label(tip.to_string(), TipSide::Below)
                .on_click(cx.listener(move |v, _, _, cx| { v.side.tab = Some(t); v.side.reading = None; v.side.menu = None; cx.notify() }))
        };
        let tabs = div().flex().gap(px(4.))
            .child(one("pdf-tab-pages", "view-grid", false, tr("页面", "Pages"), Tab::Pages, cx))
            .child(one("pdf-tab-outline", "list-tree", true, text("目录"), Tab::Outline, cx))
            .child(one("pdf-tab-marks", "comment", true, tr("批注", "Annotations"), Tab::Marks, cx));
        let button = self.outline_button(true, cx);
        div().id("pdf-side").relative().flex_none().w(px(WIDTH)).pt(px(HEAD)).cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| { cx.stop_propagation(); window.focus(&v.focus, cx) }))
            .map(|d| if floating {
                let mut sh = crate::design::shadow::popover();
                if let Some(r) = sh.first_mut() { r.spread_radius = r.spread_radius.max(px(1. / window.scale_factor())); }
                d.occlude().bg(color::popover()).rounded(px(crate::design::R)).shadow(sh)
            } else { d.h_full() })
            .child(div().absolute().top(px(10.)).left(px(14.)).right(px(14.)).flex().items_center().justify_between().map(|d| if right { d.child(tabs).child(button) } else { d.child(button).child(tabs) }))
            .child(body).into_any_element()
    }

    // ---- the pages

    /// The size page `n`'s picture has in its cell.
    fn thumb(&self, n: usize) -> (f32, f32) {
        let (w, h) = self.sheets.all.get(n).map_or((1., 1.4), |s| (s.w, s.h));
        let k = (THUMB.0 / w).min(THUMB.1 / h);
        ((w * k).max(4.), (h * k).max(4.))
    }
    /// The device pixels across it.
    pub(super) fn thumb_px(&self, n: usize) -> u32 { super::pixels(self.thumb(n).0, 1., self.sf).0 }

    /// The first page in sight whose small picture is missing or old.
    pub(super) fn thumb_wanted(&self) -> Option<(usize, u32)> {
        if !self.side_open() || self.tab() != Tab::Pages { return None }
        let n = self.side.seen.clone().find(|n| *n < self.sheets.all.len() && !self.cache.failed.contains_key(n) && self.cache.thumbs.get(n).is_none_or(|p: &Pic| p.rev != self.rev(*n)))?;
        Some((n, self.thumb_px(n)))
    }

    pub(super) fn side_open(&self) -> bool { matches!(self.outline_shows(self.whole.get().0), Shows::Docked | Shows::Floating) }

    /// The page a point of the window is on in the panel, and whether it is in the cell's right half.
    fn cell_at(&self, p: Point<Pixels>) -> (usize, usize, bool) {
        let at = p - self.side.body.get().origin;
        let y = f32::from(at.y) - f32::from(self.side.list.0.borrow().base_handle.offset().y);
        let x = f32::from(at.x) - LEFT;
        let col = ((x / CELL.0).floor().max(0.) as usize).min(ACROSS - 1);
        ((y / CELL.1).floor().max(0.) as usize, col, x - col as f32 * CELL.0 > CELL.0 / 2.)
    }
    #[cfg(test)]
    pub(super) fn cell_middle(&self, n: usize) -> Point<Pixels> { self.side.body.get().origin + point(px(LEFT + (n % ACROSS) as f32 * CELL.0 + CELL.0 / 2.), px((n / ACROSS) as f32 * CELL.1 + CELL.1 / 2.)) }
    fn page_under(&self, p: Point<Pixels>) -> Option<usize> { let (r, c, _) = self.cell_at(p); Some(r * ACROSS + c).filter(|n| *n < self.sheets.all.len()) }

    fn pages_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        self.side.menu = None;
        self.side.keys = true;
        (self.edit.picked, self.sel) = (None, None);
        let Some(n) = self.page_under(ev.position) else { self.side.picked.clear(); return cx.notify() };
        let s = &mut self.side;
        if ev.modifiers.shift { s.picked = (s.anchor.min(n)..=s.anchor.max(n)).collect(); return cx.notify() }
        else if ev.modifiers.secondary(cx) { if !s.picked.remove(&n) { s.picked.insert(n); } s.anchor = n; return cx.notify() }
        // one of several picked: they may be dragged together, so they stay until the button is up
        else if !s.picked.contains(&n) { s.picked = [n].into(); s.anchor = n }
        self.side.lift = Some(Lift { from: ev.position, now: ev.position, moved: false, page: n, to: None, _scroll: None });
        cx.notify();
    }

    fn drop_place(&self, p: Point<Pixels>) -> (usize, (usize, usize)) {
        let n = self.sheets.all.len();
        let (r, c, right) = self.cell_at(p);
        let to = (r * ACROSS + c + right as usize).min(n);
        let edge = if to == n && r * ACROSS + c + right as usize > n { (n.saturating_sub(1) / ACROSS, n.saturating_sub(1) % ACROSS + 1) } else { (r, c + right as usize) };
        (to, edge)
    }

    /// The pointer moved with pages held; whether there were any.
    pub(super) fn side_drag(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(l) = &mut self.side.lift else { return false };
        l.now = p;
        if !l.moved {
            if (p - l.from).magnitude() < 5. || !self.can_edit() { return true }
            if let Some(l) = &mut self.side.lift { l.moved = true }
        }
        let to = self.side.body.get().dilate(px(24.)).contains(&p).then(|| self.drop_place(p));
        if let Some(l) = &mut self.side.lift { l.to = to }
        self.side_creep(cx);
        cx.notify();
        true
    }

    /// Held near the top or the bottom, the pages come along.
    fn side_creep(&mut self, cx: &mut Context<Self>) {
        let b = self.side.body.get();
        let Some(l) = &mut self.side.lift else { return };
        let (up, down) = (f32::from(b.top() + px(36.) - l.now.y), f32::from(l.now.y - b.bottom() + px(36.)));
        let by = if up > 0. { -up.min(36.) / 3. } else if down > 0. { down.min(36.) / 3. } else { 0. };
        if by == 0. || !l.moved { l._scroll = None; return }
        if l._scroll.is_some() { return }
        l._scroll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
            let more = this.update(cx, |v, cx| {
                let b = v.side.body.get();
                let Some(now) = v.side.lift.as_ref().map(|l| l.now) else { return false };
                let (up, down) = (f32::from(b.top() + px(36.) - now.y), f32::from(now.y - b.bottom() + px(36.)));
                let by = if up > 0. { -up.min(36.) / 3. } else if down > 0. { down.min(36.) / 3. } else { if let Some(l) = &mut v.side.lift { l._scroll = None } return false };
                let h = v.side.list.0.borrow().base_handle.clone();
                let most = f32::from(h.max_offset().y).max(0.);
                let at = h.offset();
                h.set_offset(point(at.x, px((f32::from(at.y) - by).clamp(-most, 0.))));
                let to = v.drop_place(now);
                if let Some(l) = &mut v.side.lift { l.to = Some(to) }
                cx.notify();
                true
            });
            if !matches!(more, Ok(true)) { return }
        }));
    }

    pub(super) fn side_release(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(l) = self.side.lift.take() else { return false };
        cx.notify();
        if !l.moved {
            self.side.picked = [l.page].into();
            self.side.anchor = l.page;
            self.go(l.page, None, false, cx);
            return true
        }
        let Some((to, _)) = l.to else { return true };
        let pages: Vec<usize> = self.side.picked.iter().copied().collect();
        // back where they were
        let (Some(a), Some(b)) = (pages.first(), pages.last()) else { return true };
        if b - a + 1 == pages.len() && to >= *a && to <= b + 1 { return true }
        self.ask(Edit::MovePages { pages, to }, vec![], None, false, cx);
        true
    }

    /// The pages picked, or the one being read.
    pub(super) fn picked_pages(&self) -> Vec<usize> {
        if !self.side.picked.is_empty() && self.side_open() && self.tab() == Tab::Pages { return self.side.picked.iter().copied().collect() }
        let (_, top, _, vh) = self.window_on();
        vec![self.sheets.reading(top, vh)]
    }

    pub(super) fn turn_pages(&mut self, by: i32, cx: &mut Context<Self>) { let pages = self.picked_pages(); self.ask(Edit::Rotate { pages, by }, vec![], None, false, cx) }
    pub(super) fn delete_pages(&mut self, cx: &mut Context<Self>) {
        let pages = self.picked_pages();
        if pages.len() >= self.sheets.all.len() { return self.say(tr("至少要留一页", "A file keeps at least one page"), cx) }
        self.ask(Edit::DeletePages(pages), vec![], None, false, cx)
    }
    fn blank_page(&mut self, cx: &mut Context<Self>) {
        let after = self.picked_pages().last().copied().unwrap_or(0);
        let (w, h) = self.doc.as_ref().and_then(|d| d.pages().get(after).map(|p| (p.width, p.height))).unwrap_or((595., 842.));
        self.ask(Edit::InsertBlank { at: after + 1, width: w, height: h }, vec![], None, false, cx)
    }

    /// Other PDFs, all their pages, after the ones picked.
    pub(super) fn insert_files(&mut self, paths: Option<Vec<PathBuf>>, at: Option<usize>, cx: &mut Context<Self>) {
        let at = at.unwrap_or_else(|| self.picked_pages().last().copied().unwrap_or(0) + 1);
        let picked = paths.or_else(crate::devtools::take_pick);
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(tr("插入", "Insert").into()), extensions: Some(vec!["pdf".into()]) }));
        cx.spawn(async move |this, cx| {
            let Some(all) = (match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked }) else { return };
            // from the last, each at the same place: they end up in the order they were given
            for p in all.into_iter().rev() {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let read = cx.background_executor().spawn(async move { std::fs::metadata(&p).ok().filter(|m| m.len() <= super::MOST_BYTES).and_then(|_| std::fs::read(&p).ok()) }).await;
                let _ = this.update(cx, |v, cx| match read {
                    Some(b) => v.ask(Edit::InsertFile { at, name, password: None }, b, None, false, cx),
                    None => v.say(tr("这个文件读不出来，或者太大了", "This file can’t be read, or is too large"), cx),
                });
            }
        }).detach();
    }

    /// The pages picked, as a file of their own.
    pub(super) fn extract_pages(&mut self, cx: &mut Context<Self>) {
        let (pages, Some(doc)) = (self.picked_pages(), self.doc.clone()) else { return };
        let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let which = written(&pages.iter().copied().collect());
        let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
        let dir = self.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let rx = picked.is_none().then(|| cx.prompt_for_new_path(&dir, Some(&crate::localized_format!("{} 第 {} 页.pdf", "{} p{}.pdf", stem, which))));
        cx.spawn(async move |this, cx| {
            let to = match rx { Some(rx) => rx.await.ok().and_then(Result::ok).flatten(), None => picked };
            let Some(to) = to else { return };
            let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let done = cx.background_executor().spawn(async move { doc.extract(&pages).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&to, b).map_err(|e| e.to_string())) }).await;
            let _ = this.update(cx, |v, cx| v.wrote(done, crate::localized_format!("已存为「{}」", "Saved as “{}”", name), cx));
        }).detach();
    }

    /// The file attached at `at`, saved where it is asked for.
    pub(super) fn save_attached(&mut self, at: super::edit::At, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.clone() else { return };
        let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
        let dir = self.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let work = cx.background_executor().spawn(async move { doc.attached(at) });
        cx.spawn(async move |this, cx| {
            let (name, bytes) = match work.await { Ok(f) => f, Err(e) => { let _ = this.update(cx, |v, cx| { log::info!("pdf attachment: {e}"); v.say(tr("这个附件读不出来", "The attached file can’t be read"), cx) }); return } };
            // the name is the file's to say: only a name, never a way elsewhere
            let name: String = name.rsplit(['/', '\\']).next().unwrap_or_default().chars().map(|c| if c.is_control() || ":*?\"<>|".contains(c) { ' ' } else { c }).take(120).collect();
            let name = name.trim().trim_start_matches('.').to_string();
            let name = if name.is_empty() { tr("附件", "Attachment").to_string() } else { name };
            let to = match picked { Some(p) => Some(p), None => { let rx = cx.update(|cx| cx.prompt_for_new_path(&dir, Some(&name))); rx.await.ok().and_then(Result::ok).flatten() } };
            let Some(to) = to else { return };
            let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let done = cx.background_executor().spawn(async move { std::fs::write(&to, bytes).map_err(|e| e.to_string()) }).await;
            let _ = this.update(cx, |v, cx| v.wrote(done, crate::localized_format!("已存为「{}」", "Saved as “{}”", name), cx));
        }).detach();
    }

    pub(super) fn wrote(&mut self, done: Result<(), String>, say: String, cx: &mut Context<Self>) {
        match done {
            Ok(()) => { let t = crate::design::Toast::new(crate::ui::ToastKind::Success, say); self.tell(cx, move |e, cx| e.toast_with(t, cx)) }
            Err(e) => { log::warn!("pdf: {e}"); self.say(tr("没能存成新文件", "The new file couldn’t be saved"), cx) }
        }
    }

    /// Keys while the panel has them.
    pub(super) fn side_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.side.keys || self.side.picked.is_empty() || !self.side_open() || self.tab() != Tab::Pages { return false }
        match key { "backspace" | "delete" => self.delete_pages(cx), _ => return false }
        true
    }
    /// ⌘A in the panel.
    pub(super) fn side_all(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.side.keys || !self.side_open() || self.tab() != Tab::Pages { return false }
        self.side.picked = (0..self.sheets.all.len()).collect();
        cx.notify();
        true
    }

    fn page_pictures(&mut self, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let n = self.sheets.all.len();
        let (_, top, _, vh) = self.window_on();
        let now = self.sheets.reading(top, vh);
        if self.side.reading != Some(now) {
            self.side.reading = Some(now);
            if self.side.lift.is_none() { self.side.list.scroll_to_item(now / ACROSS, ScrollStrategy::Nearest) }
        }
        let edits = self.can_edit();
        let list_h = (h - if edits { FOOT } else { 0. }).max(CELL.1);
        // (the list asks for its first row alone as well, to measure: not what is in sight)
        let up = -f32::from(self.side.list.0.borrow().base_handle.offset().y).min(0.);
        self.side.seen = (up / CELL.1) as usize * ACROSS..(((up + list_h) / CELL.1).ceil() as usize * ACROSS).min(n);
        let list = uniform_list("pdf-thumbs", n.div_ceil(ACROSS), cx.processor(move |v: &mut Self, rows: std::ops::Range<usize>, _, _| {
            let tick = v.tick;
            let held = v.side.lift.as_ref().is_some_and(|l| l.moved);
            let line = v.side.lift.as_ref().and_then(|l| l.to).map(|t| t.1);
            rows.map(|r| {
                let mut row = div().relative().h(px(CELL.1)).w(px(WIDTH)).pl(px(LEFT)).flex();
                for i in r * ACROSS..((r + 1) * ACROSS).min(n) {
                    let (w, h) = v.thumb(i);
                    let on = v.side.picked.contains(&i);
                    let im = v.cache.thumbs.get_mut(&i).map(|p| { p.used = tick; p.im.clone() }).or_else(|| v.cache.previews.get(&i).map(|p| p.im.clone()));
                    let ring = if on { color::primary() } else { color::border() };
                    row = row.child(div().id(("pdf-thumb", i)).w(px(CELL.0)).h(px(CELL.1)).pt(px(8.)).flex().flex_col().items_center().gap(px(4.)).when(on && held, |d| d.opacity(0.4))
                        .child(div().w(px(THUMB.0)).h(px(THUMB.1)).flex().items_center().justify_center()
                            .child(div().relative().w(px(w)).h(px(h)).bg(gpui::white())
                                .children(im.map(|im| img(im).size_full()))
                                .child(div().absolute().inset(px(if on { -2. } else { -0.5 })).border(px(if on { 2. } else { 0.5 })).border_color(ring).when(on, |d| d.rounded(px(2.))))))
                        .child(div().h(px(18.)).px(px(6.)).rounded(px(4.)).flex().items_center().text_size(px(11.)).map(|d| if i == now { d.bg(crate::design::alpha(color::foreground(), 0.08)).text_color(color::foreground()).font_weight(FontWeight::MEDIUM) } else { d.text_color(color::muted_foreground()) })
                            .child(format!("{}", i + 1))))
                }
                row.when_some(line.filter(|l| l.0 == r), |d, l| d.child(div().absolute().left(px(LEFT + l.1 as f32 * CELL.0 - 1.)).top(px(6.)).w(px(2.)).h(px(THUMB.1 + 4.)).rounded_full().bg(color::primary())))
            }).collect::<Vec<_>>()
        })).track_scroll(&self.side.list).w(px(WIDTH)).h(px(list_h));
        let handle = self.side.list.0.borrow().base_handle.clone();
        let body = self.side.body.clone();
        let count = self.side.picked.len();
        let ghost = self.side.lift.as_ref().filter(|l| l.moved).map(|l| {
            let (w, h) = self.thumb(l.page);
            let im = self.cache.thumbs.get(&l.page).map(|p| p.im.clone());
            deferred(anchored().position(l.now + point(px(10.), px(10.))).child(div().relative().w(px(w * 0.7)).h(px(h * 0.7)).bg(gpui::white()).shadow(crate::design::shadow::popover()).children(im.map(|im| img(im).size_full()))
                .when(count > 1, |d| d.child(div().absolute().top(px(-8.)).right(px(-8.)).h(px(18.)).min_w(px(18.)).px(px(5.)).rounded_full().bg(color::primary()).text_color(color::primary_foreground()).text_size(px(11.)).flex().items_center().justify_center().child(format!("{count}")))))).with_priority(crate::design::layer::MENU)
        });
        div().flex().flex_col()
            .child(div().id("pdf-thumbs-body").relative().w(px(WIDTH)).h(px(list_h)).child(canvas(move |b, _, _| body.set(b), |_, _, _, _| {}).absolute().inset_0())
                .on_mouse_down(MouseButton::Left, cx.listener(Self::pages_press))
                .on_mouse_down(MouseButton::Right, cx.listener(|v, ev: &MouseDownEvent, window, cx| {
                    window.focus(&v.focus, cx);
                    cx.stop_propagation();
                    let Some(n) = v.page_under(ev.position) else { return };
                    if !v.side.picked.contains(&n) { v.side.picked = [n].into(); v.side.anchor = n }
                    v.side.keys = true;
                    if v.can_edit() { v.side.menu = Some((Bounds::new(ev.position, Size::default()), SideMenu::Pages)) }
                    cx.notify();
                }))
                .on_drop(cx.listener(|v, paths: &ExternalPaths, window, cx| {
                    let pdfs: Vec<PathBuf> = paths.paths().iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))).cloned().collect();
                    if pdfs.is_empty() { return }
                    cx.stop_propagation();
                    let at = v.drop_place(window.mouse_position()).0;
                    v.insert_files(Some(pdfs), Some(at), cx)
                }))
                .child(list).child(self.side.bar.render(&handle)))
            .when(edits, |d| d.child(self.page_tools(cx)))
            .children(ghost).into_any_element()
    }

    /// What can be done with the pages picked, under them.
    fn page_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let tool = |id: &'static str, icon: &'static str, tip: &str| Button::ghost(id).on_wash().icon(icon).tip_label(tip.to_string(), TipSide::Above);
        let open = |i: usize, m: SideMenu| move |v: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| { v.side.menu = Some((v.side.spots[i].get(), m.clone())); cx.notify() };
        let spot = |i: usize| { let s = self.side.spots[i].clone(); canvas(move |b, _, _| s.set(b), |_, _, _, _| {}).absolute().inset_0() };
        div().h(px(FOOT)).w(px(WIDTH)).flex().items_center().justify_center().gap(px(4.)).border_t_1().border_color(color::border())
            .child(tool("pdf-pg-left", "pdf-turn-left", tr("向左转", "Rotate left")).on_click(cx.listener(|v, _, _, cx| v.turn_pages(-90, cx))))
            .child(tool("pdf-pg-right", "pdf-turn-right", tr("向右转", "Rotate right")).on_click(cx.listener(|v, _, _, cx| v.turn_pages(90, cx))))
            .child(tool("pdf-pg-insert", "plus", tr("插入页面", "Insert pages")).has_popup().child(spot(0)).on_click(cx.listener(open(0, SideMenu::Insert))))
            .child(tool("pdf-pg-out", "export", tr("提取为新文件", "Extract to a new file")).on_click(cx.listener(|v, _, _, cx| v.extract_pages(cx))))
            .child(tool("pdf-pg-delete", "bin", text("删除")).on_click(cx.listener(|v, _, _, cx| v.delete_pages(cx))))
            .child(ButtonGroupSeparator::new().my(px(14.)))
            .child(tool("pdf-pg-more", "ellipsis", tr("更多", "More")).has_popup().child(spot(1)).on_click(cx.listener(open(1, SideMenu::File))))
            .into_any_element()
    }

    /// The menus of the panel, and what the tool bar's `…` holds.
    pub(super) fn side_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, what) = self.side.menu.clone()?;
        let me = cx.entity().downgrade();
        let list = Popover::new("pdf-side-menu").menu().w(px(crate::design::menu_w::SM)).modal(move |_, cx| { let _ = me.update(cx, |v, cx| { v.side.menu = None; cx.notify() }); });
        let row = |id: &'static str, icon: &'static str, label: &str, f: fn(&mut Self, &mut Window, &mut Context<Self>), cx: &mut Context<Self>| MenuItem::new(id).icon(icon).label(label.to_string())
            .on_click(cx.listener(move |v, _, window, cx| { v.side.menu = None; f(v, window, cx); cx.notify() }));
        let blank = |cx: &mut Context<Self>| row("pdf-s-blank", "doc", tr("空白页", "Blank page"), |v, _, cx| v.blank_page(cx), cx);
        let other = |cx: &mut Context<Self>| row("pdf-s-file", "doc-pdf", tr("其他 PDF…", "Another PDF…"), |v, _, cx| v.insert_files(None, None, cx), cx);
        let size = |cx: &mut Context<Self>| row("pdf-s-size", "page-width", tr("页面尺寸…", "Page size…"), |v, w, cx| v.open_dialog(Kind::Size, w, cx), cx);
        let crop = |cx: &mut Context<Self>| row("pdf-s-crop", "excalidraw/crop", tr("裁剪…", "Crop…"), |v, w, cx| v.open_dialog(Kind::Crop, w, cx), cx);
        let list = match what {
            SideMenu::Pages => list
                .child(row("pdf-s-right", "pdf-turn-right", tr("向右转", "Rotate right"), |v, _, cx| v.turn_pages(90, cx), cx))
                .child(row("pdf-s-left", "pdf-turn-left", tr("向左转", "Rotate left"), |v, _, cx| v.turn_pages(-90, cx), cx))
                .child(crop(cx)).child(size(cx))
                .child(MenuSeparator::new())
                .child(row("pdf-s-copy", "copy", tr("复制一份", "Duplicate"), |v, _, cx| { let p = v.picked_pages(); v.ask(Edit::DuplicatePages(p), vec![], None, false, cx) }, cx))
                .child(blank(cx).label(tr("插入空白页", "Insert a blank page"))).child(other(cx).label(tr("插入其他 PDF…", "Insert another PDF…")))
                .child(row("pdf-s-out", "export", tr("提取为新文件…", "Extract to a new file…"), |v, _, cx| v.extract_pages(cx), cx))
                .child(MenuSeparator::new())
                .child(row("pdf-s-delete", "bin", text("删除"), |v, _, cx| v.delete_pages(cx), cx).destructive(true)),
            SideMenu::Insert => list.child(blank(cx)).child(other(cx)),
            SideMenu::File => list
                .child(row("pdf-s-header", "ft-number", tr("页码和页眉页脚…", "Page numbers and headers…"), |v, w, cx| v.open_dialog(Kind::Header, w, cx), cx))
                .child(row("pdf-s-mark", "ft-text", tr("水印…", "Watermark…"), |v, w, cx| v.open_dialog(Kind::Watermark, w, cx), cx))
                .child(row("pdf-s-ground", "palette", tr("背景颜色…", "Background…"), |v, w, cx| v.open_dialog(Kind::Background, w, cx), cx))
                .child(crop(cx)).child(size(cx))
                .child(MenuSeparator::new())
                .child(row("pdf-s-merge", "doc-pdf", tr("并入其他 PDF…", "Merge in another PDF…"), |v, _, cx| { let n = v.sheets.all.len(); v.insert_files(None, Some(n), cx) }, cx))
                .child(row("pdf-s-split", "excalidraw/distribute-vertically", tr("拆成多个文件…", "Split into files…"), |v, w, cx| v.open_dialog(Kind::Split, w, cx), cx))
                .child(MenuSeparator::new())
                .child(row("pdf-s-content", "pdf-content", tr("编辑文字和图片", "Edit text and pictures"), |v, _, cx| v.edit_content(true, cx), cx))
                .child(row("pdf-s-black", "pdf-blackout", tr("涂黑", "Black out"), |v, _, cx| v.black_out(true, cx), cx))
                .child(row("pdf-s-form", "ft-check", tr("编辑表单", "Edit form"), |v, _, cx| v.make_form(true, cx), cx))
                .when(self.has_form(), |l| l.child(row("pdf-s-form-clear", "eraser", tr("清空填写的内容", "Clear the form"), |v, _, cx| v.ask(Edit::ClearForm, vec![], None, false, cx), cx)))
                .child(MenuSeparator::new())
                .child(row("pdf-s-lock", "lock", tr("密码…", "Password…"), |v, w, cx| v.open_dialog(Kind::Password, w, cx), cx))
                .child(row("pdf-s-info", "info", tr("文档信息…", "Document info…"), |v, w, cx| v.open_dialog(Kind::Info, w, cx), cx)),
            SideMenu::Bookmark(i) => list
                .child(MenuItem::new("pdf-b-name").icon("pen-line").label(text("重命名")).on_click(cx.listener(move |v, _, window, cx| { v.side.menu = None; v.name_bookmark(i, window, cx) })))
                .child(MenuItem::new("pdf-b-delete").icon("bin").label(text("删除")).destructive(true).on_click(cx.listener(move |v, _, _, cx| { v.side.menu = None; if let Some(p) = v.outline.path(i) { v.ask(Edit::DeleteBookmark(p), vec![], None, false, cx) } cx.notify() }))),
        };
        let (rows, seps) = match self.side.menu.as_ref()?.1 { SideMenu::Pages => (9, 2), SideMenu::Insert | SideMenu::Bookmark(_) => (2, 0), SideMenu::File => (12 + self.has_form() as usize, 3) };
        let (p, corner) = menu::hang(at, menu::Align::Start, Some(2. * menu::PAD + rows as f32 * menu::ROW_H + seps as f32 * menu::SEP_H));
        Some(deferred(anchored().position(p).anchor(corner).snap_to_window_with_margin(menu::margin())
            .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list.fit(menu::room(p, corner))))).with_priority(crate::design::layer::MENU).into_any_element())
    }
    pub(super) fn open_side_menu(&mut self, at: Bounds<Pixels>, m: SideMenu, cx: &mut Context<Self>) { self.side.menu = Some((at, m)); cx.notify() }
    pub(super) fn close_side(&mut self, cx: &mut Context<Self>) -> bool {
        if self.side.lift.take().is_some() || self.side.menu.take().is_some() || self.side.naming.take().is_some() { cx.notify(); return true }
        if self.side.keys && self.side.picked.len() > 1 { self.side.picked.clear(); cx.notify(); return true }
        false
    }

    // ---- bookmarks

    pub(super) fn add_bookmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = { let (_, top, _, vh) = self.window_on(); self.sheets.reading(top, vh) };
        // called by the words selected, else by the page's first line
        let t = self.cache.texts.get(&page).cloned();
        let sel = self.sel.and_then(|s| { let t = t.as_ref()?; t.text.get(s.on(page, t.text.len())?).map(str::to_string) });
        let title = sel.or_else(|| t.and_then(|t| t.text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string))).unwrap_or_default();
        let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
        let title = if title.is_empty() { let n = page + 1; crate::localized_format!("第 {} 页", "Page {}", n) } else { title };
        window.focus(&self.focus, cx);
        self.ask(Edit::AddBookmark { title, page }, vec![], None, false, cx)
    }

    pub(super) fn name_bookmark(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(was) = self.outline.title(i) else { return };
        let f = cx.new(|cx| { let mut f = TextField::new("", cx); f.max_len = Some(200); f.set_text(&was, cx); f.select_all_text(cx); f });
        let sub = cx.subscribe_in(&f, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => { v.end_naming(cx); window.focus(&v.focus, cx); cx.notify() }
            TextFieldEvent::Cancel => { v.side.naming = None; window.focus(&v.focus, cx); cx.notify() }
            _ => cx.notify(),
        });
        window.focus(&f.focus_handle(cx), cx);
        self.side.naming = Some((i, f, sub));
        cx.notify();
    }
    /// Its new name, once its field is left.
    pub(super) fn end_naming(&mut self, cx: &mut Context<Self>) {
        let Some((i, f, _)) = self.side.naming.take() else { return };
        let t = f.read(cx).text.trim().to_string();
        if !t.is_empty() && self.outline.title(i).is_some_and(|w| w.as_ref() != t) && let Some(path) = self.outline.path(i) { self.ask(Edit::RenameBookmark { path, title: t }, vec![], None, false, cx) }
    }
    pub(super) fn bookmark_field(&self, i: usize) -> Option<AnyElement> {
        let (n, f, _) = self.side.naming.as_ref()?;
        (*n == i).then(|| Field::new("pdf-bookmark").sized(FieldSize::Sm).focused(true).flex_1().child(f.clone()).into_any_element())
    }

    // ---- the annotations

    fn mark_rows(&mut self, h: f32, cx: &mut Context<Self>) -> AnyElement {
        const ROW: f32 = 52.;
        let mut all: Vec<Mark> = self.edit.marks.iter().flat_map(|m| m.iter()).filter(|m| m.reply_to.is_none() && m.kind != "Popup").cloned().collect();
        all.sort_by(|a, b| a.page.cmp(&b.page).then(a.rect.y0.total_cmp(&b.rect.y0)).then(a.index.cmp(&b.index)));
        if all.is_empty() { return self.nothing(tr("还没有批注", "No annotations yet"), h, None) }
        let replies = |at: At| self.edit.marks.iter().flat_map(|m| m.iter()).filter(|m| m.reply_to == Some(at)).count();
        let rows: Vec<(Mark, usize)> = all.into_iter().map(|m| { let r = replies((m.page, m.index)); (m, r) }).collect();
        let n = rows.len();
        let list = uniform_list("pdf-mark-rows", n, cx.processor(move |v: &mut Self, range: std::ops::Range<usize>, _, cx| range.filter_map(|i| {
            let (m, replies) = rows.get(i)?;
            let at = (m.page, m.index);
            let on = v.edit.picked == Some(at);
            let (icon, editor) = kind_icon(m);
            // what is marked says more than that it is
            let words = m.text.clone().filter(|t| !t.trim().is_empty()).or_else(|| {
                let (t, q) = (v.cache.texts.get(&m.page)?, m.quads.first()?);
                let end = m.quads.last()?;
                let y = |r: &quiet_pdf::Rect| (r.y0 + r.y1) / 2.;
                let (a, b) = (super::select::nearest(t, q.x0 + 1., y(q))?, super::select::nearest(t, end.x1 - 1., y(end))?);
                t.text.get(a..b.max(a)).map(str::to_string).filter(|s| !s.trim().is_empty())
            }).unwrap_or_else(|| kind_name(m).into());
            let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
            let page = m.page + 1;
            let mut sub = crate::localized_format!("第 {} 页", "Page {}", page);
            if let Some(a) = m.author.as_ref().filter(|a| !a.trim().is_empty()) { sub = format!("{sub} · {a}") }
            if *replies > 0 { let r = *replies; sub = format!("{sub} · {}", crate::localized_count!(r, "{r} 条回复", "{r} reply", "{r} replies")) }
            let tint = m.color.filter(|_| m.kind != "Text").map(super::tools::hsla);
            Some(div().h(px(ROW)).w(px(WIDTH)).px(px(8.)).child(div().id(("pdf-mark", i)).h(px(ROW - 2.)).px(px(8.)).rounded(px(crate::design::R - 2.)).flex().items_center().gap(px(8.)).cursor_control()
                .when(on, |d| d.bg(color::accent())).when(!on, |d| d.hover(|s| s.bg(color::muted())))
                .child(div().flex_none().relative().size(px(16.)).child(if editor { crate::editor_ui::icon(icon, 16., color::muted_foreground()).into_any_element() } else { crate::ui::icon(icon, 16., color::muted_foreground()).into_any_element() })
                    .children(tint.map(|c| div().absolute().right(px(-2.)).bottom(px(-2.)).size(px(6.)).rounded_full().bg(c))))
                .child(div().flex_1().min_w_0().child(div().text_size(px(13.)).line_height(px(20.)).text_color(color::foreground()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(crate::editor_ui::ui_text(words)))
                    .child(div().text_size(px(12.)).line_height(px(16.)).text_color(color::muted_foreground()).whitespace_nowrap().overflow_hidden().text_ellipsis().child(sub)))
                .on_click(cx.listener(move |v, _, _, cx| {
                    let Some((page, y)) = v.mark(at).map(|m| (m.page, m.rect.y0)) else { return };
                    v.edit.card = None;
                    v.edit.picked = Some(at);
                    v.side.keys = false;
                    if v.outline_shows(v.whole.get().0) == Shows::Floating { v.outline_over = false }
                    v.go(page, Some((y - 120.).max(0.)), false, cx)
                }))).into_any_element())
        }).collect::<Vec<_>>())).track_scroll(&self.side.marks).w(px(WIDTH)).h(px((n as f32 * ROW).min(h)));
        let handle = self.side.marks.0.borrow().base_handle.clone();
        div().relative().w(px(WIDTH)).child(list).child(self.side.marks_bar.render(&handle)).into_any_element()
    }

    pub(super) fn nothing(&self, say: &'static str, h: f32, more: Option<AnyElement>) -> AnyElement {
        div().w(px(WIDTH)).h(px(h.min(200.))).px(px(16.)).flex().flex_col().items_center().justify_center().gap(px(12.)).text_size(px(13.)).text_color(color::muted_foreground()).child(say).children(more).into_any_element()
    }

    /// What the file carries of ours goes.
    pub(super) fn remove_print(&mut self, what: Print, cx: &mut Context<Self>) { let pages = (0..self.sheets.all.len()).collect(); self.ask(Edit::RemovePrint { pages, what }, vec![], None, false, cx) }
    pub(super) fn is_open(&self) -> bool { matches!(self.state, State::Open) }
}

#[cfg(test)]
mod tests {
    use super::{before, ranges, written};
    use quiet_pdf::edit::Edit;

    #[test]
    fn where_pages_were() {
        let b = |e: Edit, was, now| before(&e, was, now).map(|(m, n)| (m.into_iter().map(|p| p.map_or(-1, |p| p as i32)).collect::<Vec<_>>(), n));
        assert_eq!(b(Edit::MovePages { pages: vec![0, 1], to: 4 }, 5, 5), Some((vec![2, 3, 0, 1, 4], vec![])));
        assert_eq!(b(Edit::MovePages { pages: vec![3, 1], to: 0 }, 5, 5), Some((vec![1, 3, 0, 2, 4], vec![])));
        assert_eq!(b(Edit::DeletePages(vec![1]), 3, 2), Some((vec![0, 2], vec![])));
        assert_eq!(b(Edit::DuplicatePages(vec![0, 1]), 3, 5), Some((vec![0, 1, -1, -1, 2], vec![])));
        assert_eq!(b(Edit::InsertFile { at: 9, name: String::new(), password: None }, 2, 4), Some((vec![0, 1, -1, -1], vec![])));
        assert_eq!(b(Edit::Rotate { pages: vec![1], by: 90 }, 2, 2), Some((vec![0, 1], vec![1])));
        // not what was expected: nothing is said rather than something wrong
        assert_eq!(b(Edit::DeletePages(vec![1]), 3, 3), None);
    }

    #[test]
    fn pages_as_they_are_written() {
        let r = |s: &str| ranges(s, 10).map(|v| v.into_iter().map(|r| (r.start, r.end)).collect::<Vec<_>>());
        assert_eq!(r(""), Some(vec![(0, 10)]));
        assert_eq!(r("1-3，5、9-"), Some(vec![(0, 3), (4, 5), (8, 10)]));
        for bad in ["0", "11", "3-2", "a", "1-99"] { assert_eq!(r(bad), None, "{bad}") }
        assert_eq!(written(&[0, 1, 2, 6].into()), "1-3, 7");
    }
}
