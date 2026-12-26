//! What is picked on a page, copied, cut, put down again and made twice (`quiet_pdf::clip` does it to
//! the file); a picture or words from another app put on a page; and the menu a right click on any of it
//! opens. Several can be picked, all on one page, with ⇧ or ⌘, by a box drawn around them, or with ⌘A.

use super::content::What;
use super::edit::{self, At, Seen, Style, moves};
use super::lift::{Kind, Piece, shifted};
use super::tools::Pick;
use super::PdfView;
use crate::design::tooltip::{TipExt, TipSide};
use crate::design::{Button, MenuItem, MenuSeparator, Popover, Toolbar};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::Rect;
use quiet_pdf::clip::Thing;
use quiet_pdf::edit::{Alter, Edit, Image, Look, Paragraph, Pt, Shape, Type};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The others picked along with one, for as long as that one is.
#[derive(Clone)]
pub(super) struct More<K, T> { lead: Option<K>, rest: Vec<T> }
impl<K, T> Default for More<K, T> { fn default() -> Self { More { lead: None, rest: vec![] } } }
impl<K: PartialEq, T> More<K, T> {
    pub fn new(lead: K, rest: Vec<T>) -> Self { More { lead: Some(lead), rest } }
    pub fn with(&self, lead: &K) -> &[T] { if self.lead.as_ref() == Some(lead) { &self.rest } else { &[] } }
}

/// What was copied last, and what the clipboard has of it: another copy since, and it isn't this.
struct Clip { bytes: Arc<Vec<u8>>, path: PathBuf, page: usize, rect: Rect, marks: usize, words: Vec<Paragraph>, pictures: Vec<Image>, /// As it looks.
    piece: Option<Piece>, said: (String, usize), times: usize }
/// A copy as it is asked for: the same without the file's part.
struct Taken { page: usize, things: Vec<Thing>, rect: Rect, marks: usize, words: Vec<Paragraph>, pictures: Vec<Image>, text: String, piece: Option<Piece> }

thread_local! { static CLIP: RefCell<Option<Clip>> = const { RefCell::new(None) }; }

#[derive(Clone, Copy, PartialEq)]
pub(super) enum To { Clipboard, Cut, Twice }

/// How far a copy stands from what it was made of.
const STEP: f32 = 18.;

pub(super) fn around(all: &[Rect]) -> Option<Rect> { all.iter().copied().reduce(|a, b| a.union(&b)) }
/// The box drawn around things reaches this one.
pub(super) fn meets(a: &Rect, b: &Rect) -> bool { a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0 }

/// The clipboard's text and its picture, or a script's stand-in.
fn clipboard(cx: &App) -> (String, Option<Vec<u8>>) {
    if let Some(f) = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_ref() { return (f.text.clone(), f.images.first().map(|i| i.bytes().to_vec())) }
    let Some(item) = cx.read_from_clipboard() else { return Default::default() };
    (item.text().unwrap_or_default(), item.entries().iter().find_map(|e| match e { ClipboardEntry::Image(i) => Some(i.bytes().to_vec()), _ => None }))
}
fn onto_clipboard(words: String, png: Option<Vec<u8>>, cx: &mut App) {
    let image = png.map(|b| gpui::Image::from_bytes(ImageFormat::Png, b));
    if let Some(f) = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() { return *f = crate::clipboard::FakeClipboard { text: words, images: image.into_iter().collect(), html: None } }
    let mut entries = vec![];
    if !words.is_empty() || image.is_none() { entries.push(ClipboardEntry::String(ClipboardString::new(words))) }
    entries.extend(image.map(ClipboardEntry::Image));
    cx.write_to_clipboard(ClipboardItem { entries });
}
fn png_of(im: &RenderImage) -> Option<Vec<u8>> {
    let z = im.size(0);
    let mut px = image::RgbaImage::from_raw(z.width.0 as u32, z.height.0 as u32, im.as_bytes(0)?.to_vec())?;
    for p in px.pixels_mut() { p.0.swap(0, 2) }
    let mut out = std::io::Cursor::new(vec![]);
    px.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

impl PdfView {
    /// Every annotation picked, the first one first.
    pub(super) fn marks_picked(&self) -> Vec<At> { self.edit.picked.into_iter().flat_map(|p| std::iter::once(p).chain(self.edit.more.with(&p).iter().copied())).collect() }
    pub(super) fn pick_marks(&mut self, all: Vec<At>) {
        let mut all = all.into_iter();
        self.edit.picked = all.next();
        self.edit.more = self.edit.picked.map_or_else(Default::default, |p| More::new(p, all.collect()));
    }
    /// The annotations a box or ⌘A picks: marked words go with the words they are on.
    pub(super) fn marks_in(&self, n: usize, r: Option<&Rect>) -> Vec<At> {
        self.edit.marks.iter().flat_map(|m| m.iter()).filter(|m| m.page == n && moves(m) && m.reply_to.is_none() && m.kind != "Popup" && r.is_none_or(|r| meets(&m.rect, r))).map(|m| (m.page, m.index)).collect()
    }

    /// Several picked: their page and where each is.
    pub(super) fn several(&self) -> Option<(usize, Vec<Rect>)> {
        let all: Vec<(usize, Rect)> = if self.content.on { self.content_picked().iter().map(|p| (p.page, p.rect)).collect() }
            else { self.marks_picked().into_iter().filter_map(|at| Some((at.0, self.mark(at)?.rect))).collect() };
        (all.len() > 1).then(|| (all[0].0, all.into_iter().map(|a| a.1).collect()))
    }
    /// The change that takes all of them off their page, with the box around them.
    pub(super) fn several_off(&self) -> Option<(usize, Rect, Edit)> {
        let (page, rects) = self.several()?;
        let edit = if self.content.on { self.content_off()? } else { Edit::Remove(self.marks_picked()) };
        Some((page, around(&rects)?, edit))
    }

    /// `then`, once page `n` has been read as it is now and nothing is on its way.
    pub(super) fn once_read(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let ready = move |v: &Self| if v.content.on { v.contents_fresh(n).is_some() } else { v.quiet_now() };
        if ready(self) { return then(self, window, cx) }
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..300 {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                match this.update(cx, |v, _| ready(v)) { Ok(true) => break, Ok(false) => {} Err(_) => return }
            }
            let _ = this.update_in(cx, |v, window, cx| if ready(v) { then(v, window, cx) });
        }).detach();
    }

    // ---- copied

    fn taken(&self) -> Option<Taken> {
        let (mut words, mut pictures, mut things, mut said) = (vec![], vec![], vec![], vec![]);
        let (page, rects) = if self.content.on {
            let all = self.content_picked();
            let page = all.first()?.page;
            let c = self.contents_fresh(page)?;
            for p in &all { match p.what {
                What::Words(at) => { let w = c.words.get(at)?; things.push(Thing::Words { at, was: w.text.clone() }); words.push(w.clone()) }
                What::Picture(i) => { let w = c.images.get(i)?; things.push(Thing::Image(w.at)); pictures.push(w.clone()) }
            } }
            // read out from the top
            let mut lines: Vec<&Paragraph> = words.iter().collect();
            lines.sort_by(|a, b| a.rect.y0.total_cmp(&b.rect.y0));
            said.extend(lines.into_iter().map(|w| w.text.clone()));
            (page, all.iter().map(|p| p.rect).collect::<Vec<_>>())
        } else {
            let all = self.marks_picked();
            for at in &all { let m = self.mark(*at)?; things.push(Thing::Mark(at.1)); said.extend(m.text.clone()) }
            (all.first()?.0, all.iter().filter_map(|a| Some(self.mark(*a)?.rect)).collect())
        };
        let rect = around(&rects)?;
        let kind = if rects.len() > 1 { Kind::Group } else if !self.content.on { Kind::Mark } else if words.is_empty() { Kind::Picture } else { Kind::Words };
        let piece = self.lifted(page, kind, &rect).map(|l| l.piece());
        Some(Taken { page, marks: if self.content.on { 0 } else { things.len() }, things, rect, words, pictures, text: said.join("\n"), piece })
    }

    /// What is picked is copied, and gone if it was cut, or there twice. Whether there was any.
    pub(super) fn copy_picked(&mut self, to: To, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.edit.menu = None;
        if self.content.on && self.content.typing.is_some() { return false }
        let Some(page) = (if self.content.on { self.content.picked.map(|p| p.page) } else { self.edit.picked.map(|p| p.0) }) else { return false };
        // marked words are copied as the words they are
        if !self.content.on && let [at] = self.marks_picked()[..] && let Some(m) = self.mark(at).filter(|m| edit::is_markup(m)) {
            if to != To::Clipboard { return false }
            crate::clipboard::write_text(self.marked_words(m), cx);
            return true
        }
        if to != To::Clipboard && !self.can_edit() { self.say(tr("这个文件现在不能编辑", "This file can’t be edited now"), cx); return true }
        self.once_read(page, window, cx, move |v, _, cx| {
            let (Some(t), Some(doc)) = (v.taken(), v.doc.clone()) else { return };
            // a paste asked for before it is there waits for it
            v.edit.copying += 1;
            let work = cx.background_executor().spawn(async move { let png = t.piece.as_ref().filter(|_| t.text.is_empty()).and_then(|p| png_of(&p.im)); (doc.copy(t.page, &t.things), t, png) });
            cx.spawn(async move |this, cx| {
                let (done, t, png) = work.await;
                let _ = this.update(cx, |v, cx| {
                    v.edit.copying -= 1;
                    let Ok(bytes) = done else { return v.say(tr("没能复制", "Couldn’t copy"), cx) };
                    let mut clip = Clip { bytes: Arc::new(bytes), path: v.path.clone(), page: t.page, rect: t.rect, marks: t.marks, words: t.words, pictures: t.pictures, piece: t.piece, said: (t.text.clone(), png.as_ref().map_or(0, |p| p.len())), times: 0 };
                    if to == To::Twice { return v.put_clip(&mut clip, None, true, cx) }
                    if to == To::Cut { if !v.remove_content(cx) { v.remove_picked(cx); } clip.times = usize::MAX }
                    onto_clipboard(t.text, png, cx);
                    // as it reads back: what the system keeps may not be what it was given
                    let (words, image) = clipboard(cx);
                    clip.said = (words, image.map_or(0, |i| i.len()));
                    CLIP.set(Some(clip));
                });
            }).detach();
        });
        true
    }

    // ---- put down

    /// There is something to put down here.
    pub(super) fn can_paste(&self, cx: &App) -> bool { self.can_edit() && { let (words, image) = clipboard(cx); image.is_some() || !words.trim().is_empty() || CLIP.with_borrow(|c| c.as_ref().is_some_and(|c| c.said == (words, 0))) } }

    pub(super) fn paste(&mut self, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !(self.content.on || self.edit.on) || self.black.on || self.forms.on || self.content.typing.is_some() || self.edit.words.is_some() { return false }
        if !self.can_edit() { self.say(tr("这个文件现在不能编辑", "This file can’t be edited now"), cx); return true }
        self.edit.menu = None;
        if self.edit.copying > 0 {
            cx.spawn_in(window, async move |this, cx| {
                for _ in 0..300 { cx.background_executor().timer(Duration::from_millis(16)).await; if !matches!(this.update(cx, |v, _| v.edit.copying > 0), Ok(true)) { break } }
                let _ = this.update_in(cx, |v, window, cx| if v.edit.copying == 0 { v.paste(at, window, cx); });
            }).detach();
            return true
        }
        let (words, image) = clipboard(cx);
        let said = (words, image.as_ref().map_or(0, |i| i.len()));
        if let Some(mut c) = CLIP.with_borrow_mut(|c| c.take_if(|c| c.said == said)) {
            self.put_clip(&mut c, at, false, cx);
            CLIP.set(Some(c));
            return true
        }
        let Some((n, p)) = self.spot_for(at) else { return true };
        if let Some(b) = image {
            let read = cx.background_executor().spawn(async move { edit::Carried::read(b, String::new()) });
            cx.spawn(async move |this, cx| {
                let read = read.await;
                let _ = this.update(cx, |v, cx| match read { Some(c) => v.put_picture(n, p, c, cx), None => v.say(tr("剪贴板里的图片打不开", "The picture on the clipboard can’t be read"), cx) });
            }).detach();
        } else if !said.0.trim().is_empty() { self.put_words(n, p, said.0.trim().to_string(), cx) }
        true
    }

    /// Where something new goes: under the pointer, or in the middle of what is in sight.
    fn spot_for(&self, at: Option<Point<Pixels>>) -> Option<(usize, Pt)> {
        let p = at.unwrap_or_else(|| self.area.get().center());
        let n = self.on_page(p)?.0;
        Some((n, self.within(n, p)?))
    }

    fn put_clip(&mut self, c: &mut Clip, at: Option<Point<Pixels>>, here: bool, cx: &mut Context<Self>) {
        // it is picked where such things are
        if c.marks > 0 && self.content.on { self.edit_content(false, cx); self.edit.on = true }
        if c.marks == 0 && !self.content.on { self.edit_content(true, cx) }
        let Some((n, p)) = self.spot_for(at) else { return };
        let n = if here { c.page } else { n };
        let Some(s) = self.sheets.all.get(n).copied() else { return };
        let r = c.rect;
        let home = c.path == self.path && c.page == n;
        c.times = c.times.wrapping_add(1);
        let off = STEP * if home { c.times } else { c.times.saturating_sub(1) } as f32;
        // near the one it was made of while that is in sight, else where one looks
        let there = shifted(&r, (off, off));
        let seen = self.in_pane(n, &there).is_some_and(|b| b.bottom() > px(0.) && b.top() < px(self.window_on().3));
        let mid = (p.0 - (r.x0 + r.x1) / 2., p.1 - (r.y0 + r.y1) / 2.);
        let by = if at.is_some() { mid } else if seen || here { (off, off) } else { mid };
        let hold = |a: f32, b: f32, by: f32, most: f32| if b - a >= most { -a } else { by.clamp(-a, most - b) };
        let by = (hold(r.x0, r.x1, by.0, s.w / s.k), hold(r.y0, r.y1, by.1, s.h / s.k));
        (self.sel, self.edit.picked) = (None, None);
        if c.marks == 0 { self.put_ahead(n, c.words.iter().map(|w| Paragraph { z: usize::MAX, rect: shifted(&w.rect, by), ..w.clone() }).collect(), c.pictures.iter().map(|i| Image { at: usize::MAX, z: usize::MAX, rect: shifted(&i.rect, by), ..i.clone() }).collect()) }
        let seen = c.piece.as_ref().map(|l| (n, Seen::Sheet(Piece { at: shifted(&l.at, by), im: l.im.clone() })));
        self.ask(Edit::Paste { page: n, by }, c.bytes.to_vec(), seen, c.marks > 0, cx);
    }

    /// A picture with its middle at `p`, picked.
    pub(super) fn put_picture(&mut self, n: usize, p: Pt, c: edit::Carried, cx: &mut Context<Self>) {
        let r = self.picture_box(n, p, c.tall);
        if self.content.on { return self.put_on_page(n, r, c.bytes, c.im, cx) }
        self.edit.tool = None;
        let seen = c.im.map(|im| (n, self.laid_on(n, Kind::Mark, r, im)));
        self.ask(Edit::Add { page: n, shape: Shape::Picture(r), look: Look::default(), text: String::new() }, c.bytes.to_vec(), seen, true, cx)
    }

    fn put_words(&mut self, n: usize, p: Pt, words: String, cx: &mut Context<Self>) {
        let wide = self.sheets.all.get(n).map_or(595., |s| s.w / s.k);
        let w = 300_f32.min(wide - 24.);
        let x = (p.0 - w / 2.).clamp(12., (wide - w - 12.).max(12.));
        if self.content.on {
            let rect = Rect { x0: x, y0: p.1, x1: x + w, y1: p.1 + 16. };
            self.content_wanted(n, vec![(words.clone(), rect)], vec![]);
            return self.ask(Edit::Write { page: n, rect, text: words, set: Type { size: Some(12.), ..Type::default() } }, vec![], None, false, cx)
        }
        let (l, size) = edit::look(Style::Words);
        self.edit.tool = None;
        self.ask(Edit::Add { page: n, shape: Shape::Text { rect: Rect { x0: x, y0: p.1, x1: x + w, y1: p.1 + size * 1.4 }, size }, look: l, text: words }, vec![], None, true, cx)
    }

    // ---- all of a page's

    /// ⌘A among what can be picked: whether it is that and not the text.
    pub(super) fn pick_all(&mut self, cx: &mut Context<Self>) -> bool {
        if self.content.on { if self.content.typing.is_none() { self.pick_contents(cx) } return true }
        let Some(at) = self.edit.picked.filter(|at| self.mark(*at).is_some_and(moves)) else { return false };
        let mut all = self.marks_in(at.0, None);
        all.sort_by_key(|a| *a != at);
        self.pick_marks(all);
        cx.notify();
        true
    }

    // ---- the menu

    /// The right button on a thing that can be picked: it is, unless it was. Whether the menu is about that.
    pub(super) fn thing_press(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.black.on || self.forms.on || self.edit.tool.is_some() { return false }
        if self.content.on { self.content_right(p, cx); return true }
        self.finish_words(cx);
        self.close_card(cx);
        let Some(at) = self.mark_at(p).map(|m| (m.page, m.index)) else { self.edit.picked = None; return false };
        if !self.marks_picked().contains(&at) { self.pick_marks(vec![at]) }
        self.sel = None;
        true
    }

    /// The rows for what is picked.
    pub(super) fn thing_menu(&self, at: Point<Pixels>, list: Popover, cx: &mut Context<Self>) -> Popover {
        fn row(id: &'static str, icon: Option<&'static str>, label: &str, keys: &'static str, cx: &mut Context<PdfView>, f: impl Fn(&mut PdfView, &mut Window, &mut Context<PdfView>) + 'static) -> MenuItem {
            let m = MenuItem::new(id).label(label.to_string()).on_click(cx.listener(move |v, _, window, cx| { v.menu = None; window.focus(&v.focus, cx); f(v, window, cx); cx.notify() }));
            let m = match icon { Some(i @ ("comment" | "replace")) => m.editor_icon(i), Some(i) => m.icon(i), None => m.inset() };
            if keys.is_empty() { m } else { m.shortcut(keys) }
        }
        let some = if self.content.on { self.content.picked.is_some() } else { self.edit.picked.is_some() };
        let paste = self.can_paste(cx);
        let many = self.several().is_some();
        let one = self.edit.picked.filter(|_| !self.content.on && !many).and_then(|at| self.mark(at));
        let markup = one.is_some_and(edit::is_markup);
        let (locked, noted, file) = (one.is_some_and(|m| m.locked), one.is_some_and(|m| m.text.is_some()), one.is_some_and(|m| m.kind == "FileAttachment"));
        let words_box = one.is_some_and(|m| m.kind == "FreeText");
        let id = self.edit.picked;
        let mut l = list;
        if !many && self.content.on {
            if self.paragraph().is_some() { l = l.child(row("pdf-t-type", Some("pen-line"), tr("改文字", "Edit text"), "↩", cx, |v, window, cx| v.type_content(None, window, cx))).child(MenuSeparator::new()) }
            else if let Some(whole) = self.picture().map(|p| p.1.rect) {
                l = l.child(row("pdf-t-swap", Some("replace"), tr("替换图片", "Replace picture"), "", cx, |v, _, cx| v.pick_file(Pick::Instead, cx)))
                    .child(row("pdf-t-crop", Some("excalidraw/crop"), tr("裁剪", "Crop"), "", cx, move |v, _, _| v.content.crop = Some(whole))).child(MenuSeparator::new())
            }
        }
        if let Some(id) = id.filter(|_| one.is_some()) {
            if !words_box { l = l.child(row("pdf-t-note", Some("comment"), if noted { tr("查看批注", "Show comment") } else { tr("写批注", "Add a comment") }, "", cx, move |v, window, cx| v.open_card(edit::Of::Mark(id), window, cx))) }
            if file { l = l.child(row("pdf-t-save", Some("export"), tr("把附件另存出来", "Save the attached file"), "", cx, move |v, _, cx| v.save_attached(id, cx))) }
            if !words_box || file { l = l.child(MenuSeparator::new()) }
        }
        let whole = some && !markup;
        l.when(whole && !locked, |l| l.child(row("pdf-t-cut", None, tr("剪切", "Cut"), "⌘X", cx, |v, window, cx| { v.copy_picked(To::Cut, window, cx); })))
            .when(some, |l| l.child(row("pdf-t-copy", Some("copy"), if markup { tr("复制文字", "Copy text") } else { text("复制") }, "⌘C", cx, |v, window, cx| { v.copy_picked(To::Clipboard, window, cx); })))
            .when(self.content.on || self.edit.on, |l| l.child(row("pdf-t-paste", None, tr("粘贴", "Paste"), "⌘V", cx, move |v, window, cx| { v.paste(Some(at), window, cx); }).disabled(!paste)))
            .when(whole, |l| l.child(row("pdf-t-twice", None, tr("创建副本", "Duplicate"), "⌘D", cx, |v, window, cx| { v.copy_picked(To::Twice, window, cx); })))
            .when(!many && self.content.on && self.picture().is_some(), |l| l.child(MenuSeparator::new())
                .child(row("pdf-t-front", Some("excalidraw/bring-to-front"), tr("移到最前", "Bring to front"), "", cx, |v, _, cx| v.alter(Alter::Front, vec![], cx)))
                .child(row("pdf-t-back", Some("excalidraw/send-to-back"), tr("移到最后", "Send to back"), "", cx, |v, _, cx| v.alter(Alter::Back, vec![], cx))))
            .when(!some, |l| l.child(row("pdf-t-all", Some("batch"), text("全选"), "⌘A", cx, |v, _, cx| { v.pick_all(cx); })))
            .when(some && !locked, |l| l.child(MenuSeparator::new()).child(row("pdf-t-x", Some("bin"), text("删除"), "⌫", cx, |v, _, cx| { if !v.remove_content(cx) { v.remove_picked(cx); } }).destructive(true)))
    }

    /// By several picked.
    pub(super) fn several_bar(&self, cx: &mut Context<Self>) -> Toolbar {
        let tool = |id: &'static str, icon: &'static str, tip: &str, keys: &str| Button::ghost(id).icon(icon).tip_label(crate::design::tooltip::doc_tip(tip, Some(keys), None), TipSide::Above);
        Toolbar::new("pdf-several").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(tool("pdf-s-copy", "copy", text("复制"), "⌘ + C").on_click(cx.listener(|v, _, window, cx| { v.copy_picked(To::Clipboard, window, cx); })))
            .child(tool("pdf-s-x", "bin", text("删除"), "⌫").on_click(cx.listener(|v, _, _, cx| { if !v.remove_content(cx) { v.remove_picked(cx); } })))
    }
}

/// Moved: one by itself, or several, one step to undo.
pub(super) fn all_by(all: &[At], by: Pt) -> Edit { if let [at] = all { return Edit::Move { at: *at, by } } Edit::Together(all.iter().map(|at| Edit::Move { at: *at, by }).collect()) }
