//! A PDF opened from a folder (`Editor::pdf_file`), read in place: its pages one under another over
//! the whole pane, text to select and copy, 查找, the outline, links, a password asked for when it
//! has one; annotated and changed (`edit`), and saved as it is. A `PdfView` is the editor's, takes its focus and its keys;
//! the file itself is read in a process of its own (`quiet_pdf::worker`; the app's binary is it,
//! main.rs), so whatever is in it can't take the app down, and nothing here waits for it.
//!
//! `layout` is where the pages lie, `pages` what is drawn and when, `select` the text under the
//! pointer, `edit` changes and what makes them, `tools` how that looks, `find`, `outline` and `chrome`
//! what their names say.
//!
//! The idea of a PDF as a page of the library, with its pages over the pane, turned by the wheel and
//! the page's keys, is from #890 by vinhnt21.

mod blackout;
mod chrome;
mod clip;
mod content;
mod edit;
mod tools;
pub(crate) use edit::flush_all;
mod find;
mod forms;
mod layout;
mod lift;
mod notes;
mod dialogs;
mod outline;
mod side;
mod pages;
mod select;
#[cfg(test)]
mod tests;

use super::keymap as k;
use super::view::{Editor, EditorEvent};
use crate::editor_theme::{Theme, ca};
use crate::input::TextField;
use crate::l10n::tr;
use gpui::{prelude::FluentBuilder, *};
use layout::{Sheets, Zoom};
use outline::Shows;
use pages::{Cache, pixels};
use quiet_pdf::worker::{Client, WorkerLimits};
use quiet_pdf::{Error, Limits, Options, Reader, Target};
use select::{By, Pos, Sel};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// The largest file read (the whole of it is held, here and in the worker).
const MOST_BYTES: u64 = 512 << 20;
/// An arrow key's step, and what stays in sight of a page turned with the keys.
const LINE: f32 = 60.;
/// After the last scroll or pinch, how long until pages are drawn sharp; scrolling slower than `FAST`
/// (points a second) doesn't put it off.
const SETTLE: Duration = Duration::from_millis(120);
const FAST: f32 = 1500.;
/// How long a page or a file may take before a spinner shows.
const PATIENCE: Duration = Duration::from_millis(400);

/// How far a file was read, shared with its editor, which has the library remember it.
pub(super) type Place = Rc<Cell<Option<(usize, f32)>>>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Moving { Still, /// Scrolling fast, or pinching: small pictures only.
    Yes }

#[derive(Clone, Debug, PartialEq)]
enum Failure { Broken, Encryption, TooBig, Gone, Other }

enum State { Opening, Locked { wrong: bool, busy: bool }, Open, Failed(Failure) }

/// The left button held on the pages.
struct Drag { from: Point<Pixels>, now: Point<Pixels>, moved: bool, link: Option<Target>, _scroll: Option<Task<()>> }

/// What to keep where it is as the pages change size: a place on a page, and where in the pane it was.
#[derive(Clone, Copy)]
struct Hold { page: usize, pt: (f32, f32), at: (f32, f32) }

thread_local! {
    /// The size each file was last read at, for as long as the app runs.
    static SIZES: RefCell<std::collections::HashMap<PathBuf, Zoom>> = Default::default();
}

pub(super) struct PdfView {
    path: PathBuf,
    /// The file as it was read: its length and time.
    stamp: Option<(u64, Option<std::time::SystemTime>)>,
    owner: WeakEntity<Editor>,
    focus: FocusHandle,
    state: State,
    doc: Option<Arc<dyn Reader>>,
    _open: Option<Task<()>>,
    late_open: bool,
    password: Entity<TextField>,
    /// The password was asked for: its field took the keys once.
    asked: bool,
    _password: Subscription,

    zoom: Zoom,
    sheets: Rc<Sheets>,
    /// What `sheets` was made for: the pane, the size, the screen's scale.
    laid: Option<((f32, f32), Zoom, f32)>,
    hold: Option<Hold>,
    scroll: ScrollHandle,
    bar: Rc<crate::design::scroll::ScrollBar>,
    /// The room for the pages, and the whole pane (with a docked outline), as last drawn.
    area: Rc<Cell<Bounds<Pixels>>>,
    whole: Rc<Cell<(f32, f32)>>,
    sf: f32,
    place: Place,
    /// Where to start, once the pages are known.
    start: Option<(usize, f32)>,
    /// Where a link or the outline was followed from.
    back: Option<(usize, f32)>,
    /// The pages in sight.
    shown: std::ops::Range<usize>,
    moving: Moving,
    moved: Option<(Instant, f32)>,
    _settle: Option<Task<()>>,
    /// Counts frames: which pictures were used last.
    tick: u64,
    cache: Cache,
    /// Pages in sight still bare after `PATIENCE`, and since when each has been.
    late: HashSet<usize>,
    bare: std::collections::HashMap<usize, Instant>,
    _patience: Option<Task<()>>,

    /// What has been taken off its page to be dragged.
    lifts: lift::Lifts,
    notes: notes::Notes,
    sel: Option<Sel>,
    drag: Option<Drag>,
    /// Something dragged is held at the pane's edge: where, and with ⇧; scrolling on.
    edge: Option<(Point<Pixels>, bool, Task<()>)>,
    /// The selection's bar was put away (Esc, a hit left selected).
    bar_hidden: bool,
    hover: Hover,
    menu: Option<(Point<Pixels>, Option<Target>)>,
    find: Option<find::Find>,
    outline: outline::Outline,
    outline_on: bool,
    /// The outline over the pages, in a pane too narrow for it beside them.
    outline_over: bool,
    /// The outline's entry just gone to, and the scroll it left, so that one is marked and not a later one near it.
    jumped: Option<(usize, f32)>,
    page_field: Option<(Entity<TextField>, Subscription)>,
    zoom_menu: bool,
    zoom_at: Rc<Cell<Bounds<Pixels>>>,
    edit: edit::Editing,
    /// Where the tools' menus hang from.
    spots: tools::Spots,
    /// 图章's own words, being typed.
    stamp_words: Option<(Entity<TextField>, Subscription)>,
    side: side::Side,
    asking: Option<dialogs::Asking>,
    forms: forms::Forms,
    content: content::Content,
    black: blackout::Black,
}

#[derive(Clone, PartialEq, Default)]
enum Hover { #[default] None, Text, Link(usize, usize) }

fn stamp(p: &Path) -> Option<(u64, Option<std::time::SystemTime>)> { std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok())) }

type Opened = Result<(Arc<dyn Reader>, Option<(u64, Option<std::time::SystemTime>)>), Result<Error, Failure>>;

/// Reads the file and opens it in a worker; in this process, with tighter limits, only when none can be started.
fn read(path: &Path, password: Option<&str>) -> Opened {
    let was = stamp(path);
    match was { None => return Err(Err(Failure::Gone)), Some((n, _)) if n > MOST_BYTES => return Err(Err(Failure::TooBig)), _ => {} }
    let data = std::fs::read(path).map_err(|_| Err(Failure::Other))?;
    let here = |data: Vec<u8>| quiet_pdf::worker::Local::open(data, password, Options::default()).map(|d| (Arc::new(d) as Arc<dyn Reader>, was)).map_err(Ok);
    // the test binary is not a worker
    if cfg!(test) { return here(data) }
    let Ok(exe) = std::env::current_exe().and_then(|e| e.canonicalize()) else { return here(data) };
    match Client::open(exe, data.clone(), password, Limits::default(), WorkerLimits::default()) {
        Ok(c) => Ok((Arc::new(c), was)),
        Err(Error::Worker(e)) if e.starts_with("can't start") => { log::warn!("pdf worker: {e}"); here(data) }
        Err(e) => Err(Ok(e)),
    }
}

/// The first page of the file at `path`, `size.0` pixels across and cut at `size.1` down; `Err(true)`: it asks for a password, `Err(false)`: it can't be read.
pub(crate) fn first_page(path: &Path, size: (f32, f32)) -> Result<quiet_pdf::Bitmap, bool> {
    let (doc, _) = read(path, None).map_err(|e| matches!(e, Ok(Error::Password)))?;
    let p = *doc.pages().first().filter(|p| p.width > 0. && p.height > 0.).ok_or(false)?;
    let scale = size.0 / p.width;
    let h = (p.height * scale).round().max(1.);
    let mut req = quiet_pdf::RenderRequest::page(0, scale);
    if h > size.1 { req = req.region(quiet_pdf::Region { x: 0, y: 0, width: size.0 as u32, height: size.1 as u32 }) }
    doc.render(&req, None).map_err(|_| false)
}

impl Editor {
    /// For the release self-test: the open PDF's first page is drawn sharp, by a worker process (not in this one); why not, if it can't be read.
    pub(crate) fn pdf_drawn(&self, cx: &App) -> Result<Option<bool>, String> {
        let Some(v) = self.pdf.as_ref().map(|v| v.read(cx)) else { return Ok(None) };
        if let State::Failed(f) = &v.state { return Err(format!("{f:?}")) }
        Ok(v.doc.as_ref().filter(|_| v.cache.sharp.keys().any(|k| k.page == 0) && v.cache.texts.contains_key(&0)).map(|d| d.isolated()))
    }

    /// A PDF from a folder: its pages over the whole pane, in place of the document that stands for it.
    pub(super) fn pdf_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let path = self.pdf_file.clone().filter(|_| !self.preview)?;
        let view = match &self.pdf {
            Some(v) => v.clone(),
            None => {
                let (owner, focus, on, start) = (cx.entity().downgrade(), self.focus.clone(), self.cat_pinned, self.restore_top.take());
                self.pdf_place.set(start);
                let place = self.pdf_place.clone();
                let v = cx.new(|cx| PdfView::new(path, owner, focus, on, place, window, cx));
                self.pdf = Some(v.clone());
                v
            }
        };
        Some(div().size_full().child(view).into_any_element())
    }

    /// ⌘+ ⌘− ⌘0 with a PDF in front: its pages' size, not the text's.
    pub(super) fn zoom_pdf_view(&self, up: Option<bool>, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.pdf.clone().filter(|_| !self.preview) else { return false };
        v.update(cx, |v, cx| if v.doc.is_some() { match up { Some(up) => v.step_zoom(up, None, cx), None => v.set_zoom(Zoom::Auto, None, cx) } });
        true
    }
}

impl PdfView {
    fn new(path: PathBuf, owner: WeakEntity<Editor>, focus: FocusHandle, outline_on: bool, place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| { let mut f = TextField::new(tr("密码", "Password"), cx); f.masked = true; f });
        let _password = cx.subscribe_in(&password, window, |v, _, ev: &crate::input::TextFieldEvent, _, cx| match ev {
            crate::input::TextFieldEvent::Submit => v.try_password(cx),
            crate::input::TextFieldEvent::Changed => { if let State::Locked { wrong, .. } = &mut v.state { *wrong = false } cx.notify(); }
            _ => cx.notify(),
        });
        edit::opened(cx.entity().downgrade());
        cx.on_release(|v: &mut Self, cx| { v.save_leaving(cx); v.drop_cache(cx) }).detach();
        let mut v = PdfView {
            zoom: SIZES.with_borrow(|s| s.get(&path).copied()).unwrap_or_default(),
            start: place.get(), path, stamp: None, owner, focus, state: State::Opening, doc: None, _open: None, late_open: false, password, asked: false, _password,
            sheets: Default::default(), laid: None, hold: None, scroll: ScrollHandle::new(), bar: Default::default(), area: Default::default(), whole: Default::default(),
            sf: window.scale_factor(), place, back: None, shown: 0..0, moving: Moving::Still, moved: None, _settle: None, tick: 0, cache: Cache::default(),
            late: Default::default(), bare: Default::default(), _patience: None, lifts: Default::default(), edge: None, sel: None, drag: None, bar_hidden: false, hover: Hover::None, menu: None, find: None,
            outline: Default::default(), outline_on, outline_over: false, jumped: None, page_field: None, zoom_menu: false, zoom_at: Default::default(), edit: Default::default(), notes: Default::default(), spots: Default::default(), stamp_words: None, side: Default::default(), asking: None, forms: Default::default(), content: Default::default(), black: Default::default(),
        };
        v.open(None, cx);
        v
    }

    fn open(&mut self, password: Option<String>, cx: &mut Context<Self>) {
        let path = self.path.clone();
        if password.is_none() { self.state = State::Opening; self.late_open = false }
        let work = cx.background_executor().spawn(async move { read(&path, password.as_deref()).map_err(|e| (e, password.is_some())) });
        self._open = Some(cx.spawn(async move |this, cx| {
            let slow = cx.background_executor().timer(PATIENCE);
            let me = this.clone();
            let _slow = cx.spawn(async move |cx| { slow.await; let _ = me.update(cx, |v, cx| { v.late_open = true; cx.notify(); }); });
            let done = work.await;
            let _ = this.update(cx, |v, cx| {
                v.state = match done {
                    Ok((d, _)) if d.pages().is_empty() => State::Failed(Failure::Broken),
                    Ok((d, stamp)) => {
                        v.stamp = stamp;
                        v.laid = None;
                        v.doc = Some(d);
                        v.password.update(cx, |f, cx| f.set_text("", cx));
                        State::Open
                    }
                    Err((Ok(Error::Password), tried)) => State::Locked { wrong: tried, busy: false },
                    Err((Ok(e), _)) => { log::info!("pdf: {e}"); State::Failed(Failure::of(e)) }
                    Err((Err(f), _)) => State::Failed(f),
                };
                if v.doc.as_ref().is_some_and(|d| d.repaired()) && matches!(v.state, State::Open) {
                    let t = crate::design::Toast::new(crate::ui::ToastKind::Info, tr("这个文件有损坏，可能缺少一些页", "This file is damaged. Some pages may be missing."));
                    cx.defer({ let e = v.owner.clone(); move |cx| { let _ = e.update(cx, |e, cx| e.toast_with(t, cx)); } });
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn try_password(&mut self, cx: &mut Context<Self>) {
        let p = self.password.read(cx).text.clone();
        let State::Locked { busy, .. } = &mut self.state else { return };
        if p.is_empty() || *busy { return }
        *busy = true;
        self.open(Some(p), cx);
    }

    /// The file may have changed on disk: read again, at the same place.
    pub(super) fn file_changed(&mut self, cx: &mut Context<Self>) {
        let (path, was) = (self.path.clone(), self.stamp);
        // its own changes, on their way to the file or just there; another program's in the meantime
        // are found when these are saved (`edit::keep`)
        if matches!(self.state, State::Opening | State::Locked { .. }) || self.unsaved() { return }
        let now = cx.background_executor().spawn(async move { stamp(&path) });
        cx.spawn(async move |this, cx| {
            let now = now.await;
            let _ = this.update(cx, |v, cx| {
                // one that went away stays up as it was read
                if now.is_none() || now == was || v.stamp != was || v.unsaved() { return }
                v.reopen(cx);
            });
        }).detach();
    }

    /// Read from the disk again, at the same place.
    fn reopen(&mut self, cx: &mut Context<Self>) {
        self.start = self.place.get();
        self.doc = None;
        self.drop_cache(cx);
        (self.sel, self.drag, self.menu, self.back, self.jumped, self.page_field, self.find) = (None, None, None, None, None, None, None);
        self.outline = Default::default();
        self.side = side::Side::anew(self.side.tab, self.side.opened);
        self.asking = None;
        self.edit = Default::default();
        self.forms = forms::Forms::anew(self.forms.on);
        self.content = content::Content::anew(self.content.on);
        self.drop_lifts();
        self.open(None, cx);
    }

    // ---- where things are

    /// What of the pages the pane shows: its left and top in them, and its size.
    fn window_on(&self) -> (f32, f32, f32, f32) {
        let (o, s) = (self.scroll.offset(), self.area.get().size);
        (-f32::from(o.x), -f32::from(o.y), f32::from(s.width), f32::from(s.height))
    }
    fn top(&self) -> f32 { self.window_on().1 }

    fn scroll_to(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let (_, _, w, h) = self.window_on();
        let x = x.clamp(0., (self.sheets.width - w).max(0.));
        let y = y.clamp(0., (self.sheets.height + self.notes.room - h).max(0.));
        self.scroll.set_offset(point(px(-x), px(-y)));
        cx.notify();
    }
    fn scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) { let (x, y, ..) = self.window_on(); self.scroll_to(x, y + dy, cx) }

    /// A point of the window as a page and points on it; beside or between pages, the nearest page.
    fn on_page(&self, p: Point<Pixels>) -> Option<(usize, f32, f32)> {
        let (vx, vy, ..) = self.window_on();
        let at = p - self.area.get().origin;
        let (x, y) = (f32::from(at.x) + vx, f32::from(at.y) + vy);
        let mut n = self.sheets.at(y);
        // in the gap under a page: whichever is nearer
        if let (Some(a), Some(b)) = (self.sheets.all.get(n), self.sheets.all.get(n + 1)) && y > a.y + a.h && b.y - y < y - a.y - a.h { n += 1 }
        let s = self.sheets.all.get(n)?;
        Some((n, (x - s.x) / s.k, (y - s.y) / s.k))
    }

    fn link_at(&self, p: Point<Pixels>) -> Option<(usize, usize)> {
        let (n, x, y) = self.on_page(p)?;
        let i = self.cache.links.get(&n)?.iter().rposition(|l| x >= l.rect.x0 && x <= l.rect.x1 && y >= l.rect.y0 && y <= l.rect.y1)?;
        Some((n, i))
    }
    fn target_at(&self, p: Point<Pixels>) -> Option<Target> { let (n, i) = self.link_at(p)?; Some(self.cache.links.get(&n)?.get(i)?.target.clone()) }

    // ---- going places

    /// Page `n`'s top, or `pt` down it, to the top of the pane; `remember` leaves a way back.
    fn go(&mut self, n: usize, pt: Option<f32>, remember: bool, cx: &mut Context<Self>) {
        let Some(s) = self.sheets.all.get(n).copied() else { return };
        let (x, y, _, h) = self.window_on();
        let to = match pt { Some(pt) if pt > 0. => s.y + pt.min(s.h / s.k) * s.k - 16., _ => s.y - if n == 0 { layout::TOP } else { layout::GAP } };
        if remember {
            // one hop on the same screen needs no way back
            let from = self.sheets.place(y);
            self.back = ((to - y).abs() > h).then_some(from);
        }
        self.scroll_to(x, to, cx);
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.back.take() else { return };
        let (x, ..) = self.window_on();
        self.scroll_to(x, self.sheets.y_of(at), cx);
    }

    /// `b` of page `n` into view, in the middle if it wasn't.
    fn bring(&mut self, n: usize, b: quiet_pdf::Rect, cx: &mut Context<Self>) {
        let Some(s) = self.sheets.all.get(n).copied() else { return };
        let (x, y, w, h) = self.window_on();
        let (l, r, t, m) = (s.x + b.x0 * s.k, s.x + b.x1 * s.k, s.y + b.y0 * s.k, s.y + b.y1 * s.k);
        // clear of the bars over the pages
        let ty = if t < y + 56. || m > y + h - 72. { (t + m) / 2. - h / 2. } else { y };
        let tx = if l < x || r > x + w { (l + r) / 2. - w / 2. } else { x };
        self.scroll_to(tx, ty, cx);
    }

    fn follow(&mut self, t: &Target, _: &mut Window, cx: &mut Context<Self>) {
        self.follow_as(t, crate::shell::OpenIn::Here, cx)
    }

    /// Where a link goes. One out of the file goes through the window, as a document's links do:
    /// what may run something, or another app's, asks first there.
    fn follow_as(&mut self, t: &Target, how: crate::shell::OpenIn, cx: &mut Context<Self>) {
        let count = self.sheets.all.len();
        let (_, top, _, vh) = self.window_on();
        let here = self.sheets.reading(top, vh);
        match t {
            Target::Page(d) => self.go(d.page, d.y, true, cx),
            Target::Named(s) => match s.as_str() {
                "NextPage" => self.go((here + 1).min(count.saturating_sub(1)), None, false, cx),
                "PrevPage" => self.go(here.saturating_sub(1), None, false, cx),
                "FirstPage" => self.go(0, None, true, cx),
                "LastPage" => self.go(count.saturating_sub(1), None, true, cx),
                _ => {}
            },
            Target::Uri(u) => { let u = u.trim().to_string(); self.tell(cx, move |_, cx| cx.emit(EditorEvent::FollowLink(u, how))); }
            Target::File(f) => {
                // only a file beside this one or below it, as a relative link in a document
                let rel = Path::new(f);
                let ok = rel.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir));
                match self.path.parent().map(|d| d.join(rel)).filter(|p| ok && p.is_file()) {
                    Some(p) => { let u = crate::external_link::file_url(&p); self.tell(cx, move |_, cx| cx.emit(EditorEvent::FollowLink(u, how))) }
                    None => self.tell(cx, |e, cx| e.toast(tr("找不到链接指向的文件", "The file this link points to wasn’t found"), cx)),
                }
            }
        }
    }

    /// Runs `f` on the editor once this view's own update is over.
    fn tell(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Editor, &mut Context<Editor>) + 'static) {
        let e = self.owner.clone();
        cx.defer(move |cx| { let _ = e.update(cx, f); });
    }

    // ---- size

    /// The pages at size `z`, `at` (a point of the window; the pane's middle without one) staying where it is.
    fn set_zoom(&mut self, z: Zoom, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let area = self.area.get();
        // chosen from the menu, the top stays; a step or a pinch keeps what is under it
        if let Zoom::At(_) = z {
            let at = at.unwrap_or(area.center());
            if let Some((page, x, y)) = self.on_page(at) {
                let o = at - area.origin;
                self.hold = Some(Hold { page, pt: (x, y), at: (o.x.into(), o.y.into()) });
            }
        }
        self.zoom = z;
        SIZES.with_borrow_mut(|s| s.insert(self.path.clone(), z));
        cx.notify();
    }
    fn step_zoom(&mut self, up: bool, at: Option<Point<Pixels>>, cx: &mut Context<Self>) { self.set_zoom(Zoom::At(layout::step(self.sheets.zoom, up)), at, cx) }

    fn pinch(&mut self, by: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.doc.is_none() || self.menu.is_some() { return }
        self.moving = Moving::Yes;
        self.settle_later(cx);
        self.set_zoom(Zoom::At(layout::clamp(self.sheets.zoom * (1. + by).clamp(0.5, 2.))), Some(at), cx);
    }

    fn settle_later(&mut self, cx: &mut Context<Self>) {
        self._settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |v, cx| { v.moving = Moving::Still; v.moved = None; cx.notify(); });
        }));
    }

    /// The pages laid out for the pane and the size asked for, the same words staying in sight.
    fn lay_out(&mut self) {
        let Some(doc) = &self.doc else { return };
        let s = self.area.get().size;
        let view = (f32::from(s.width), f32::from(s.height));
        if view.0 < 1. || self.laid == Some((view, self.zoom, self.sf)) { return }
        let (x, y, ..) = self.window_on();
        let first = self.laid.is_none();
        let old = self.sheets.clone();
        self.sheets = Rc::new(Sheets::new(&doc.pages(), view, self.zoom, self.sf));
        self.laid = Some((view, self.zoom, self.sf));
        let new = &self.sheets;
        let (nx, ny) = if first {
            ((new.width - view.0) / 2., self.start.take().map_or(0., |at| new.y_of(at)))
        } else if let Some(h) = self.hold.take() && let Some(s) = new.all.get(h.page) {
            (s.x + h.pt.0 * s.k - h.at.0, s.y + h.pt.1 * s.k - h.at.1)
        } else {
            let mid = if old.width > 0. { (x + view.0 / 2.) / old.width } else { 0.5 };
            (mid * new.width - view.0 / 2., if y <= 0. { 0. } else { new.y_of(old.place(y)) })
        };
        let at = (nx.clamp(0., (new.width - view.0).max(0.)), ny.clamp(0., (new.height - view.1).max(0.)));
        self.scroll.set_offset(point(px(-at.0), px(-at.1)));
        if let Some(m) = &mut self.moved { m.1 = at.1 }
    }

    // ---- selecting

    fn short_selection(&self) -> Option<String> {
        let s = self.sel.filter(|s| !s.is_empty())?;
        let (a, b) = s.ends();
        if a.page != b.page { return None }
        let t = self.cache.plain.get(&a.page)?;
        let r = s.on(a.page, t.len())?;
        let t = t.get(r)?.trim();
        (!t.is_empty() && !t.contains('\n') && t.chars().count() <= 100).then(|| t.to_string())
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let last = self.sheets.all.len();
        if last == 0 { return }
        self.sel = Some(Sel::new((Pos::default(), Pos { page: last - 1, at: usize::MAX }), By::Char));
        self.bar_hidden = true;
        cx.notify();
    }

    /// The first and last boxes in sight of what is selected, as their middles, tops and bottoms in the pages.
    fn selected_ends(&self) -> Option<((f32, f32), (f32, f32))> {
        let sel = self.sel.filter(|s| !s.is_empty())?;
        let (_, vy, _, vh) = self.window_on();
        let mut out: Option<((f32, f32), (f32, f32))> = None;
        for n in self.shown.clone() {
            let (Some(t), Some(s)) = (self.cache.texts.get(&n), self.sheets.all.get(n)) else { continue };
            let Some(r) = sel.on(n, t.text.len()) else { continue };
            for b in t.rects(r) {
                let (top, bottom, x) = (s.y + b.y0 * s.k, s.y + b.y1 * s.k, s.x + (b.x0 + b.x1) / 2. * s.k);
                if bottom < vy || top > vy + vh { continue }
                out = Some(match out { None => ((x, top), (x, bottom)), Some((a, _)) => (a, (x, bottom)) });
            }
        }
        out
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (Some(sel), Some(doc)) = (self.sel.filter(|s| !s.is_empty()), self.doc.clone()) else { return };
        let (a, b) = sel.ends();
        let known: Vec<(usize, Option<Arc<str>>)> = (a.page..=b.page).map(|n| (n, self.cache.plain.get(&n).cloned())).collect();
        let join = move |pages: Vec<(usize, Arc<str>)>| pages.iter().filter_map(|(n, t)| t.get(sel.on(*n, t.len())?)).collect::<Vec<_>>().join("\n");
        if known.iter().all(|(_, t)| t.is_some()) {
            let s = join(known.into_iter().filter_map(|(n, t)| Some((n, t?))).collect());
            if !s.is_empty() { cx.write_to_clipboard(ClipboardItem::new_string(s)); }
            return
        }
        // pages not read yet (全选 in a long file): off the main thread, then the clipboard
        let n = known.len();
        let work = cx.background_executor().spawn(async move {
            join(known.into_iter().map(|(n, t)| (n, t.unwrap_or_else(|| doc.text(n).map(|t| t.text).unwrap_or_default().into()))).collect())
        });
        cx.spawn(async move |this, cx| {
            let s = work.await;
            let _ = this.update(cx, |v, cx| {
                if !s.is_empty() { cx.write_to_clipboard(ClipboardItem::new_string(s)); }
                v.tell(cx, move |e, cx| e.toast_kind(crate::ui::ToastKind::Success, &crate::localized_count!(n, "已复制 {} 页文字", "Copied the text of {} page", "Copied the text of {} pages", n), cx));
            });
        }).detach();
    }

    fn press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        window.prevent_default();
        cx.stop_propagation();
        self.menu = None;
        self.side.keys = false;
        self.page_field = None;
        self.bar_hidden = false;
        if self.outline_over { self.outline_over = false }
        if self.black_press(ev, cx) || self.content_press(ev, cx) || self.form_press(ev, window, cx) || self.edit_press(ev, window, cx) { return }
        let link = (ev.click_count == 1 && !ev.modifiers.shift).then(|| self.target_at(ev.position)).flatten().filter(|_| self.edit.tool.is_none());
        self.drag = Some(Drag { from: ev.position, now: ev.position, moved: false, link, _scroll: None });
        cx.notify();
        let by = match ev.click_count { 0 | 1 => By::Char, 2 => By::Word, _ => By::Line };
        let at = self.on_page(ev.position).and_then(|(n, x, y)| select::span(&**self.cache.texts.get(&n)?, n, x, y, by));
        match (at, &mut self.sel) {
            (Some(at), Some(s)) if ev.modifiers.shift && by == By::Char => s.head = at,
            (Some(at), s) => *s = Some(Sel::new(at, by)),
            (None, s) => *s = None,
        }
    }

    fn act_drag(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) -> bool { self.black_drag(p, cx) || self.content_drag(p, shift, cx) || self.form_drag(p, shift, cx) || self.edit_drag(p, shift, cx) }

    /// Something dragged to the pane's top or bottom has its page scroll on, as far as the page goes.
    fn edge_scroll(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let past = |v: &Self, p: Point<Pixels>| -> f32 {
            let Some(s) = v.dragged_on().and_then(|n| v.sheets.all.get(n)) else { return 0. };
            let (a, (_, vy, _, vh)) = (v.area.get(), v.window_on());
            let (up, down) = (f32::from(a.top() - p.y) + 24., f32::from(p.y - a.bottom()) + 24.);
            if up > 0. && s.y < vy { -up } else if down > 0. && s.y + s.h > vy + vh { down } else { 0. }
        };
        if past(self, p) == 0. { self.edge = None; return }
        let running = self.edge.take();
        self.edge = Some((p, shift, match running { Some((.., t)) => t, None => cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let on = this.update(cx, |v, cx| {
                let Some((p, shift)) = v.edge.as_ref().map(|e| (e.0, e.1)) else { return false };
                let by = past(v, p);
                if by == 0. { return true }
                v.scroll_by((by * 0.3).clamp(-24., 24.), cx);
                v.act_drag(p, shift, cx)
            });
            if !matches!(on, Ok(true)) { return }
        }) }));
    }

    fn drag_to(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        if self.act_drag(p, shift, cx) { return self.edge_scroll(p, shift, cx) }
        let Some(d) = &mut self.drag else { return };
        if !d.moved && f32::from((p.x - d.from.x).abs() + (p.y - d.from.y).abs()) < 3. { return }
        (d.moved, d.now) = (true, p);
        self.extend(cx);
        // past the pane's top or bottom it scrolls on for as long as the pointer stays there
        let a = self.area.get();
        let out = p.y < a.top() + px(8.) || p.y > a.bottom() - px(8.);
        let Some(d) = &mut self.drag else { return };
        if !out { d._scroll = None; return }
        if d._scroll.is_some() { return }
        d._scroll = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let on = this.update(cx, |v, cx| {
                let Some(p) = v.drag.as_ref().map(|d| d.now) else { return false };
                let a = v.area.get();
                let by = if p.y < a.top() + px(8.) { p.y - a.top() - px(8.) } else { p.y - a.bottom() + px(8.) };
                v.scroll_by((f32::from(by) * 0.25).clamp(-40., 40.), cx);
                v.extend(cx);
                true
            });
            if !matches!(on, Ok(true)) { return }
        }));
    }

    /// The selection as far as the pointer held down.
    fn extend(&mut self, cx: &mut Context<Self>) {
        let (Some(d), Some(s)) = (&self.drag, self.sel) else { return };
        // a page whose words aren't read yet leaves it where it was
        if let Some(at) = self.on_page(d.now).and_then(|(n, x, y)| select::span(&**self.cache.texts.get(&n)?, n, x, y, s.by)) && let Some(s) = &mut self.sel { s.head = at }
        cx.notify();
    }

    fn release(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.edge = None;
        if self.black_release(ev, cx) || self.content_release(window, cx) || self.form_release(cx) || self.edit_release(window, cx) { return }
        let Some(d) = self.drag.take() else { return };
        if self.sel.is_some_and(|s| s.is_empty()) { self.sel = None }
        if let Some(edit::Tool::Mark(k)) = self.edit.tool { self.mark_selection(k, None, cx) }
        else if !d.moved && let Some(t) = d.link { self.sel = None; self.follow_as(&t, crate::shell::OpenIn::click(&ev.modifiers, cx), cx) }
        // a click on words marked picks what marks them
        else if !d.moved && self.sel.is_none() && let Some(m) = self.mark_at(ev.position).filter(|m| edit::is_markup(m)) {
            let (at, said) = ((m.page, m.index), m.text.is_some());
            self.edit.picked = Some(at);
            if said { self.open_card(edit::Of::Mark(at), window, cx) }
        }
        cx.notify();
    }

    fn right_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.stop_propagation();
        // the words selected, when it is on them; else what is under it that can be picked
        let on_sel = self.on_page(ev.position).and_then(|(n, x, y)| { let t = self.cache.texts.get(&n).filter(|t| select::on_text(t, x, y))?; let at = select::nearest(t, x, y)?; self.sel.filter(|s| !s.is_empty())?.on(n, t.text.len()).map(|r| r.start <= at && at <= r.end) }).unwrap_or(false);
        if !on_sel && self.thing_press(ev.position, cx) { self.menu = Some((ev.position, None)); return cx.notify() }
        // on words not selected yet: the word, as macOS's own
        if let Some((n, x, y)) = self.on_page(ev.position) && let Some(t) = self.cache.texts.get(&n) && select::on_text(t, x, y) {
            let at = select::nearest(t, x, y).unwrap_or(0);
            let inside = self.sel.and_then(|s| s.on(n, t.text.len())).is_some_and(|r| r.start <= at && at <= r.end);
            if !inside { self.sel = select::span(t, n, x, y, By::Word).map(|s| Sel::new(s, By::Word)) }
        }
        self.menu = Some((ev.position, self.target_at(ev.position)));
        cx.notify();
    }

    fn point_at(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let now = if let Some((n, i)) = self.link_at(p) { Hover::Link(n, i) }
            else if self.on_page(p).is_some_and(|(n, x, y)| self.cache.texts.get(&n).is_some_and(|t| select::on_text(t, x, y))) { Hover::Text } else { Hover::None };
        if now != self.hover { self.hover = now; cx.notify(); }
    }

    // ---- the page's number, typed

    fn type_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (_, top, _, vh) = self.window_on();
        let now = self.sheets.reading(top, vh) + 1;
        let f = cx.new(|cx| { let mut f = TextField::new("", cx); f.digits = true; f.max_len = Some(6); f.set_text(&now.to_string(), cx); f });
        let sub = cx.subscribe_in(&f, window, |v, f, ev: &crate::input::TextFieldEvent, window, cx| match ev {
            crate::input::TextFieldEvent::Submit => {
                let n = f.read(cx).text.parse::<usize>().ok();
                v.page_field = None;
                window.focus(&v.focus, cx);
                if let Some(n) = n { v.go(n.clamp(1, v.sheets.all.len().max(1)) - 1, None, true, cx) }
                cx.notify();
            }
            crate::input::TextFieldEvent::Cancel => { v.page_field = None; window.focus(&v.focus, cx); cx.notify(); }
            _ => cx.notify(),
        });
        window.focus(&f.focus_handle(cx), cx);
        f.update(cx, |f, cx| f.select_all_text(cx));
        self.page_field = Some((f, sub));
        cx.notify();
    }

    fn turn(&mut self, by: isize, cx: &mut Context<Self>) {
        let (x, y, w, h) = self.window_on();
        // zoomed in past the pane, ← and → move across the page
        if self.sheets.width > w + 1. { return self.scroll_to(x + by as f32 * LINE, y, cx) }
        let here = self.sheets.reading(y, h);
        self.go(here.saturating_add_signed(by).min(self.sheets.all.len().saturating_sub(1)), None, false, cx)
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edge = None;
        // the menu first, what it is about staying picked
        if self.menu.take().is_some() { return cx.notify() }
        // what is being dragged goes back, and stays picked
        if self.edit.act.take().is_some() || self.drop_field(cx) { return cx.notify() }
        if self.close_side(cx) || self.close_black(window, cx) || self.close_content(cx) { return }
        if self.edit.menu.is_none() && self.edit.tool.is_none() && self.close_form(cx) { return }
        if self.edit.menu.take().is_some() || self.edit.card.take().is_some() || self.edit.picked.take().is_some() { return cx.notify() }
        if self.edit.tool.is_some() { return self.take_tool(None, cx) }
        if std::mem::take(&mut self.zoom_menu) || std::mem::take(&mut self.outline_over) || self.sel.take().is_some() {}
        else if self.find.is_some() { return self.close_find(window, cx) }
        else { return self.tell(cx, |_, cx| cx.emit(EditorEvent::FocusEscape)) }
        cx.notify();
    }

    // ---- drawing

    /// Keeps track of what is in sight, how fast it moves and what is still bare; then the next job.
    fn follow_scroll(&mut self, cx: &mut Context<Self>) {
        let (_, y, _, h) = self.window_on();
        self.shown = self.sheets.within(y, y + h);
        self.place.set((y > 0.).then(|| self.sheets.place(y)));
        // the way back goes once you are there again
        if self.back.is_some_and(|b| (self.sheets.y_of(b) - y).abs() < 1.) { self.back = None }
        let now = Instant::now();
        match self.moved {
            Some((at, was)) if was != y => {
                let fast = (y - was).abs() / now.duration_since(at).as_secs_f32().max(0.004) > FAST;
                if fast { self.moving = Moving::Yes }
                self.moved = Some((now, y));
                self.settle_later(cx);
            }
            None => self.moved = Some((now, y)),
            _ => {}
        }
        let (shown, cache) = (self.shown.clone(), &self.cache);
        self.bare.retain(|n, _| shown.contains(n));
        for n in shown {
            if cache.failed.contains_key(&n) || cache.previews.contains_key(&n) || cache.sharp.keys().any(|k| k.page == n) { self.bare.remove(&n); } else { self.bare.entry(n).or_insert(now); }
        }
        self.late = self.bare.iter().filter(|(_, at)| now.duration_since(**at) >= PATIENCE).map(|(n, _)| *n).collect();
        if self.bare.len() > self.late.len() && self._patience.is_none() {
            self._patience = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(cx, |v, cx| { v._patience = None; cx.notify(); });
            }));
        }
        self.pump(cx);
    }

    /// What to paint: each page in sight with its pictures, back to front, and the marks on it.
    fn paint_list(&mut self) -> Vec<Painted> {
        self.tick += 1;
        let (tick, sf) = (self.tick, self.sf);
        self.shown.clone().filter_map(|n| {
            let s = *self.sheets.all.get(n)?;
            let w = pixels(s.w, s.h, sf).0;
            let mut pictures = vec![];
            if let Some(p) = self.cache.previews.get_mut(&n).or_else(|| self.cache.thumbs.get_mut(&n)) { p.used = tick; pictures.push(((0., 0., s.w, s.h), p.im.clone())); }
            // those of the size before, stretched, then those of this one
            let mut keys: Vec<pages::Key> = self.cache.sharp.keys().filter(|k| k.page == n).copied().collect();
            keys.sort_by_key(|k| (k.w == w, k.w, k.tile));
            for k in keys {
                let Some(p) = self.cache.sharp.get_mut(&k) else { continue };
                p.used = tick;
                let z = p.im.size(0);
                let f = s.w / k.w as f32;
                pictures.push(((k.tile.0 as f32 * pages::TILE as f32 * f, k.tile.1 as f32 * pages::TILE as f32 * f, z.width.0 as f32 * f, z.height.0 as f32 * f), p.im.clone()));
            }
            let mut marks = vec![];
            if let Some(t) = self.cache.texts.get(&n) {
                let mut mark = |r: std::ops::Range<usize>, c: Hsla| marks.extend(t.rects(r).into_iter().map(|b| ((b.x0 * s.k, b.y0 * s.k, (b.x1 - b.x0) * s.k, (b.y1 - b.y0) * s.k), c)));
                if let Some(f) = &self.find {
                    // as the document's (render.rs)
                    for (i, h) in f.hits.get(&n).into_iter().flatten().enumerate() { mark(h.clone(), if f.current == Some((n, i)) { ca(0xff9200, 0.45) } else { ca(0xfff100, 0.35) }) }
                }
                if let Some(r) = self.sel.and_then(|s| s.on(n, t.text.len())) { mark(r, Theme::selection()) }
            }
            Some(Painted { sheet: (s.x, s.y, s.w, s.h), k: s.k, pictures, marks, over: self.overlay(n), frame: self.content_frame(n).or_else(|| self.field_frame(n)).or_else(|| self.picked_frame(n)), fields: if self.black.on { self.black_boxes(n) } else if self.content.on { self.content_boxes(n) } else { let mut f = self.field_boxes(n); f.extend(self.picked_words(n)); f.extend(self.band(n)); f } })
        }).collect()
    }
}

type Box4 = (f32, f32, f32, f32);
struct Painted { sheet: Box4, k: f32, pictures: Vec<(Box4, Arc<RenderImage>)>, marks: Vec<(Box4, Hsla)>, over: Vec<edit::Seen>, frame: Option<tools::Frame>, fields: Vec<(quiet_pdf::Rect, Option<Hsla>, Option<Hsla>)> }

fn paint(list: Vec<Painted>, area: Bounds<Pixels>, scroll: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let sf = window.scale_factor();
    // a sheet starts on a device pixel wherever the scroll stands, so its picture isn't resampled
    let snap = |v: Pixels| px((f32::from(v) * sf).round() / sf);
    window.with_content_mask(Some(ContentMask { bounds: area }), |window| for p in list {
        let (x, y, w, h) = p.sheet;
        let at = area.origin + scroll + point(px(x), px(y));
        let at = point(snap(at.x), snap(at.y));
        let sheet = Bounds::new(at, size(px(w), px(h)));
        let on = |b: Box4| Bounds::new(at + point(px(b.0), px(b.1)), size(px(b.2), px(b.3)));
        // paper is white in the dark as well
        window.paint_quad(fill(sheet, gpui::white()));
        window.with_content_mask(Some(ContentMask { bounds: sheet }), |window| {
            for (b, im) in &p.pictures { let _ = window.paint_image(on(*b), on(*b), Corners::default(), im.clone(), 0, false); }
            for s in &p.over { tools::paint_seen(s, at, p.k, &p.pictures, window, cx) }
            for (r, ground, edge) in &p.fields {
                let b = on((r.x0 * p.k, r.y0 * p.k, r.width() * p.k, r.height() * p.k));
                if let Some(c) = ground { window.paint_quad(fill(b, *c)) }
                if let Some(c) = edge { window.paint_quad(outline(b, *c, BorderStyle::Solid)) }
            }
            for (b, c) in p.marks { window.paint_quad(fill(on(b), c)); }
        });
        // over the sheet's edge too: a handle there is whole
        if let Some(f) = &p.frame { tools::paint_frame(f, at, p.k, window) }
    });
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sf = window.scale_factor();
        // the others are picked only as long as the first is
        if self.edit.picked.is_none_or(|p| self.edit.more.with(&p).is_empty()) { self.edit.more = Default::default() }
        let (whole, me) = (self.whole.clone(), cx.entity().downgrade());
        let seen = canvas(move |b, _, cx| {
            let now = (f32::from(b.size.width), f32::from(b.size.height));
            // a notify during the draw is dropped: sent once the frame is done
            if whole.replace(now) != now { cx.spawn(async move |cx| { let _ = me.update(cx, |_, cx| cx.notify()); }).detach(); }
        }, |_, _, _, _| {}).absolute().inset_0();
        let root = div().relative().size_full().overflow_hidden().bg(crate::design::color::muted()).font_family(crate::editor_theme::ui_family()).track_focus(&self.focus).key_context("EditorRO")
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| if matches!(v.state, State::Open) { window.focus(&v.focus, cx) }))
            .child(seen);
        if !matches!(self.state, State::Open) {
            // the password's field takes the keys as it appears
            // (from a click in the sidebar too; walked to there with the keys, the list keeps them)
            let first = matches!(self.state, State::Locked { .. }) && !std::mem::replace(&mut self.asked, true) && !window.last_input_was_keyboard();
            if matches!(self.state, State::Locked { busy: false, .. }) && (first || self.focus.is_focused(window)) { let f = self.password.read(cx).focus_handle(cx); window.focus(&f, cx); }
            return root.child(self.instead(window, cx)).into_any_element()
        }
        self.sweep_lifts(cx);
        self.make_room(cx);
        self.lay_out();
        self.follow_scroll(cx);
        let notes = if self.laid.is_some() { self.notes_view(window, cx) } else { None };
        let (pane_w, pane_h) = self.whole.get();
        let shows = self.outline_shows(pane_w);
        let right = crate::prefs::prefs().outline_right;
        let laid = self.laid.is_some();
        let list = if laid { self.paint_list() } else { vec![] };
        let (area, scroll, me) = (self.area.clone(), self.scroll.clone(), cx.entity().downgrade());
        let (dragging, held) = (self.drag.is_some(), cx.entity().downgrade());
        let sheets = canvas(move |b, _, cx| {
            if area.replace(b) != b { cx.spawn(async move |cx| { let _ = me.update(cx, |_, cx| cx.notify()); }).detach(); }
        }, move |b, _, window, cx| {
            paint(list, b, scroll.offset(), window, cx);
            // held: followed out of the pane and the window too. Always listening, as a press and its
            // release can come within one frame
            let (up, two) = (held.clone(), held.clone());
            window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| if phase == DispatchPhase::Capture { let _ = held.update(cx, |v, cx| if !v.dialog_drag(ev.position, cx) && !v.side_drag(ev.position, cx) { v.drag_to(ev.position, ev.modifiers.shift, cx) }); });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| if phase == DispatchPhase::Capture && ev.button == MouseButton::Left { let _ = up.update(cx, |v, cx| if !v.dialog_release() && !v.side_release(cx) { v.release(ev, window, cx) }); });
            // not `on_pinch`, deaf after a key until the pointer moves; not left to the window either,
            // which sizes the app's text by it
            window.on_mouse_event(move |ev: &PinchEvent, phase, _, cx| if phase == DispatchPhase::Capture && b.contains(&ev.position) {
                cx.stop_propagation();
                let _ = two.update(cx, |v, cx| v.pinch(ev.delta, ev.position, cx));
            });
        }).absolute().inset_0();
        let cursor = self.black_cursor().or_else(|| self.content_cursor()).or_else(|| self.form_cursor()).filter(|_| self.edit.tool.is_none()).or_else(|| self.edit_cursor()).unwrap_or(match self.hover { _ if dragging => CursorStyle::IBeam, Hover::None => CursorStyle::Arrow, Hover::Text => CursorStyle::IBeam, Hover::Link(..) => CursorStyle::PointingHand });
        let over = div().id("pdf-over").absolute().inset_0().cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_press))
            .on_mouse_move(cx.listener(|v, ev: &MouseMoveEvent, _, cx| { if v.black_hover(ev.position, cx) || v.content_hover(ev.position, cx) { return } v.form_hover(ev.position, cx); v.edit_hover(ev.position, cx); v.point_at(ev.position, cx) }))
            // ⌘ and the wheel, Ctrl on a PC: the size, as in a browser
            .on_scroll(cx.listener(|v, ev: &ScrollEvent, _, cx| {
                if !ev.modifiers.secondary(cx) { return }
                cx.stop_propagation();
                v.pinch(f32::from(ev.delta.pixel_delta(px(20.)).y) * 0.005, ev.position, cx);
            }));
        let hovered = match &self.hover { Hover::Link(n, i) if !dragging => self.link_tip(*n, *i), _ => None };
        let content = div().id("pdf-pages").size_full().overflow_scroll().track_scroll(&self.scroll).child(div().w(px(self.sheets.width)).h(px(self.sheets.height + self.notes.room)));
        let mut pages = div().relative().flex_1().min_w_0().h_full().overflow_hidden().child(content).child(sheets).child(over).children(hovered);
        if laid {
            pages = pages.children(self.page_notes(cx)).child(self.bar.render(&self.scroll))
                .when(shows == Shows::Button, |d| d.child(self.outline_corner(right, cx)))
                .children(self.form_view(cx)).children(self.content_view(cx)).children(self.worded(cx)).children(self.words_view(cx)).children(self.selection_bar(cx)).children(self.picked_bar(cx)).child(self.bar(cx)).children(self.find_bar(cx)).children(self.card_view(window, cx)).children(self.notes_tab(cx));
        }
        let panel = matches!(shows, Shows::Docked | Shows::Floating).then(|| self.side_panel(shows, if shows == Shows::Floating { pane_h - 16. } else { pane_h }, window, cx));
        let row = div().absolute().inset_0().flex().map(|d| match (shows, panel) {
            (Shows::Floating, Some(p)) => d.child(pages).children(notes).child(div().absolute().top(px(8.)).map(|d| if right { d.right(px(8.)) } else { d.left(px(8.)) }).child(p)),
            (_, p) if right => d.child(pages).children(notes).children(p),
            (_, p) => d.children(p).child(pages).children(notes),
        });
        let page = |v: &Self| (v.window_on().3 - LINE).max(LINE);
        root
            .on_action(cx.listener(|v, _: &k::MoveUp, _, cx| if !v.nudge_content((0., -1.), cx) && !v.nudge_field((0., -1.), cx) && !v.turn_choice(-1, cx) && !v.nudge(0., -1., cx) { v.scroll_by(-LINE, cx) }))
            .on_action(cx.listener(|v, _: &k::MoveDown, _, cx| if !v.nudge_content((0., 1.), cx) && !v.nudge_field((0., 1.), cx) && !v.turn_choice(1, cx) && !v.nudge(0., 1., cx) { v.scroll_by(LINE, cx) }))
            .on_action(cx.listener(|v, _: &k::MoveLeft, _, cx| if !v.nudge_content((-1., 0.), cx) && !v.nudge_field((-1., 0.), cx) && !v.nudge(-1., 0., cx) { v.turn(-1, cx) }))
            .on_action(cx.listener(|v, _: &k::MoveRight, _, cx| if !v.nudge_content((1., 0.), cx) && !v.nudge_field((1., 0.), cx) && !v.nudge(1., 0., cx) { v.turn(1, cx) }))
            .on_action(cx.listener(move |v, _: &k::PageUp, _, cx| { let h = page(v); v.scroll_by(-h, cx) }))
            .on_action(cx.listener(move |v, _: &k::PageDown, _, cx| { let h = page(v); v.scroll_by(h, cx) }))
            .on_action(cx.listener(|v, _: &k::LineStart, _, cx| { let x = v.window_on().0; v.scroll_to(x, 0., cx) }))
            .on_action(cx.listener(|v, _: &k::LineEnd, _, cx| { let x = v.window_on().0; v.scroll_to(x, f32::MAX, cx) }))
            .on_action(cx.listener(|v, _: &k::DocStart, _, cx| { let x = v.window_on().0; v.scroll_to(x, 0., cx) }))
            .on_action(cx.listener(|v, _: &k::DocEnd, _, cx| { let x = v.window_on().0; v.scroll_to(x, f32::MAX, cx) }))
            .on_action(cx.listener(|v, _: &k::SelectAll, _, cx| if !v.side_all(cx) && !v.pick_all(cx) { v.select_all(cx) }))
            .on_action(cx.listener(|v, _: &k::Undo, _, cx| v.step_edit(true, cx)))
            .on_action(cx.listener(|v, _: &k::Redo, _, cx| v.step_edit(false, cx)))
            .on_action(cx.listener(|v, _: &k::Copy, window, cx| if !v.copy_picked(clip::To::Clipboard, window, cx) { v.copy(cx) }))
            .on_action(cx.listener(|v, _: &k::Cut, window, cx| { v.copy_picked(clip::To::Cut, window, cx); }))
            .on_action(cx.listener(|v, _: &k::AddComment, window, cx| if v.can_edit() { v.comment_selection(window, cx) }))
            .on_action(cx.listener(|v, _: &k::Paste, window, cx| { v.paste(None, window, cx); }))
            .on_action(cx.listener(|v, _: &k::Escape, window, cx| v.escape(window, cx)))
            // space, as a browser's page
            .on_key_down(cx.listener(move |v, ev: &KeyDownEvent, window, cx| {
                let m = ev.keystroke.modifiers;
                if m.secondary(cx) && !m.shift && !m.alt && v.focus.is_focused(window) && match ev.keystroke.key.as_str() { "x" => v.copy_picked(clip::To::Cut, window, cx), "d" => v.copy_picked(clip::To::Twice, window, cx), "v" => v.paste(None, window, cx), _ => false } { return cx.stop_propagation() }
                // a document's own keys for its lines
                let line = match (ev.keystroke.key.as_str(), m.shift) { ("u", false) => Some(quiet_pdf::edit::Markup::Underline), ("x", true) => Some(quiet_pdf::edit::Markup::StrikeOut), _ => None };
                if let Some(k) = line && m.secondary(cx) && !m.alt && v.can_edit() && v.focus.is_focused(window) && v.sel.is_some() { v.mark_selection(k, None, cx); return cx.stop_propagation() }
                if matches!(ev.keystroke.key.as_str(), "backspace" | "delete") && v.focus.is_focused(window) && (v.side_key(&ev.keystroke.key, cx) || v.remove_content(cx) || v.remove_field(cx) || v.remove_picked(cx)) { return cx.stop_propagation() }
                if ev.keystroke.key == "enter" && v.content.on && v.focus.is_focused(window) { if let Some(c) = v.content.crop { v.alter(quiet_pdf::edit::Alter::Crop(c), vec![], cx) } else { v.type_content(None, window, cx) } return cx.stop_propagation() }
                if !m.platform && !m.control && !m.alt && v.focus.is_focused(window) && v.field_key(&ev.keystroke.key, m.shift, window, cx) { return cx.stop_propagation() }
                if ev.keystroke.key != "space" || m.platform || m.control || m.alt || !v.focus.is_focused(window) { return }
                let h = page(v);
                v.scroll_by(if m.shift { -h } else { h }, cx);
                cx.stop_propagation();
            }))
            .child(row).children(self.zoom_list(cx)).children(self.right_click_menu(cx)).children(self.tool_menu(window, cx)).children(self.tool_submenu(cx)).children(self.side_menu(cx)).children(self.signing_dialog(window, cx)).children(self.dialog(window, cx)).children(self.black_dialog(window, cx)).children(self.field_menu(cx)).children(self.field_dialog(window, cx)).into_any_element()
    }
}

impl PdfView {
    /// Where the link under the pointer goes, as its tooltip: an address can't hide behind the words.
    fn link_tip(&self, n: usize, i: usize) -> Option<AnyElement> {
        use crate::design::tooltip::{TipExt, TipSide};
        let l = self.cache.links.get(&n)?.get(i)?;
        let s = self.sheets.all.get(n)?;
        let say = match &l.target {
            Target::Uri(u) => { let mut u: String = u.chars().filter(|c| !c.is_control()).take(120).collect(); if u.len() >= 120 { u.push('…') } u }
            Target::Page(d) => { let to = d.page + 1; crate::localized_format!("第 {} 页", "Page {}", to) }
            Target::File(f) => f.chars().take(120).collect(),
            Target::Named(_) => return None,
        };
        let (vx, vy, ..) = self.window_on();
        Some(div().id(("pdf-link", n * 10_000 + i)).absolute().left(px(s.x + l.rect.x0 * s.k - vx)).top(px(s.y + l.rect.y0 * s.k - vy))
            .w(px((l.rect.x1 - l.rect.x0) * s.k)).h(px((l.rect.y1 - l.rect.y0) * s.k)).cursor(CursorStyle::PointingHand).tip_label(say, TipSide::Below).into_any_element())
    }
}
