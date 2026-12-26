//! Changing a PDF: the tool in hand and what it draws, the annotation picked, moved and resized, the
//! changes on their way to the reader (`quiet_pdf::edit`, one after another off the main thread), undo,
//! and the file saved after each. What the tools look like is `tools`.
//!
//! A change shows at once: what was drawn stays over the page (`Ghost`) until the page's own picture
//! has it.

use super::clip::{More, all_by};
use super::lift::{Kind, shifted};
use super::pages::Key;
use super::{Hover, PdfView};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::tr;
use gpui::*;
use quiet_pdf::Rect;
use quiet_pdf::edit::{Edit, Look, Mark, Markup, Outline, Pt, Shape, Tick, Touched};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// After the last change, the file is saved.
const SAVE: Duration = Duration::from_millis(700);
/// Strokes drawn with less than this between them are one drawing: a word, not its letters.
const PEN_UP: Duration = Duration::from_millis(1100);
/// How near a line a press has to be, on screen.
const NEAR: f32 = 5.;
/// The handles of what is picked.
pub(super) const HANDLE: f32 = 8.;

pub(super) type Rgb = [f32; 3];
const fn rgb(hex: u32) -> Rgb { [((hex >> 16) & 255) as f32 / 255., ((hex >> 8) & 255) as f32 / 255., (hex & 255) as f32 / 255.] }
/// What is written into the file, the same in the light and the dark: Radix Colors' scales, step 9
/// for lines and words, step 5–6 for highlights (which multiply over the page).
pub(super) const INKS: [Rgb; 7] = [rgb(0x1c2024), rgb(0xe5484d), rgb(0xf76b15), rgb(0xffc53d), rgb(0x30a46c), rgb(0x0090ff), rgb(0x8e4ec6)];
pub(super) const LIGHTS: [Rgb; 5] = [rgb(0xffe770), rgb(0xb4ebb9), rgb(0xb3dcff), rgb(0xffc4d6), rgb(0xe0c8f7)];
pub(super) const WIDTHS: [f32; 3] = [1., 2., 4.];
pub(super) const SIZES: [f32; 10] = [9., 10., 12., 14., 16., 18., 24., 32., 48., 72.];

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Tool { Mark(Markup), Note, Text, Callout, Pen, Marker, Eraser, Box(Outline), Line { arrow: bool }, Tick(Tick), Stamp(String), Sign(Vec<Vec<Pt>>), Picture, File }

impl Tool {
    /// Stays in hand after use; the others put one thing down and leave it picked.
    fn stays(&self) -> bool { matches!(self, Tool::Mark(_) | Tool::Pen | Tool::Marker | Tool::Eraser | Tool::Tick(_)) }
    /// What of `Looks` it draws with.
    pub fn style(&self) -> Option<Style> {
        Some(match self {
            Tool::Mark(Markup::Highlight) | Tool::Marker => Style::Light,
            Tool::Mark(_) => Style::Under,
            Tool::Text | Tool::Callout => Style::Words,
            Tool::Pen | Tool::Tick(_) => Style::Pen,
            Tool::Box(_) | Tool::Line { .. } => Style::Shape,
            Tool::Stamp(_) => Style::Stamp,
            Tool::Sign(_) => Style::Sign,
            Tool::Note | Tool::File | Tool::Picture | Tool::Eraser => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Style { Light, Under, Words, Pen, Shape, Stamp, Sign }

thread_local! {
    /// How each kind of tool draws, as last chosen, for as long as the app runs.
    static LOOKS: std::cell::RefCell<HashMap<Style, (Look, f32)>> = Default::default();
    /// The views open, which may have changes their files don't yet.
    static OPEN: std::cell::RefCell<Vec<WeakEntity<PdfView>>> = Default::default();
}

pub(super) fn look(s: Style) -> (Look, f32) {
    LOOKS.with_borrow(|l| l.get(&s).copied()).unwrap_or_else(|| {
        let was = if cfg!(test) { None } else { crate::prefs::prefs().pdf_colors.get(&format!("{s:?}")).and_then(|c| u32::from_str_radix(c.strip_prefix('#')?, 16).ok()).map(rgb) };
        let look = |color, width| Look { color: was.unwrap_or(color), width, ..Look::default() };
        match s {
            Style::Light => (look(LIGHTS[0], 12.), 14.),
            Style::Under => (look(INKS[0], 1.), 14.),
            Style::Words => (look(INKS[0], 1.), 14.),
            Style::Pen => (look(INKS[0], 2.), 14.),
            Style::Shape | Style::Stamp => (look(INKS[1], 2.), 14.),
            Style::Sign => (look(INKS[0], 2.), 14.),
        }
    })
}
/// A colour chosen, on its way to what draws with it and to the next launch.
pub(super) fn set_look(s: Style, l: Look, size: f32) {
    if !cfg!(test) { let [r, g, b] = l.color.map(|v| (v * 255.).round() as u8); crate::prefs::remember_pdf_color(&format!("{s:?}"), format!("#{r:02x}{g:02x}{b:02x}")) }
    LOOKS.with_borrow_mut(|m| { m.insert(s, (l, size)); })
}

/// An annotation: its page, and its place among that page's.
pub(super) type At = (usize, usize);

/// What the button held down is doing.
pub(super) enum Act {
    Stroke { page: usize, pts: Vec<Pt> },
    Draw { page: usize, from: Pt, to: Pt },
    Erase { page: usize, path: Vec<Pt> },
    Move { at: At, from: Pt, by: Pt },
    /// A box around what is to be picked, along with what was.
    Band { page: usize, from: Pt, to: Pt, base: Vec<At> },
    /// Which corner or side: -1, 0 or 1 across and down.
    Size { at: At, side: (i8, i8), to: Rect },
    End { at: At, which: usize, points: Vec<Pt> },
}

/// Drawn over a page until its picture has it.
pub(super) struct Ghost { pub id: u64, pub page: usize, pub what: Seen, until: Option<u32> }
#[derive(Clone)]
pub(super) enum Seen {
    New(Shape, Look),
    /// What was typed in a form's field, over what it had.
    Words { rect: Rect, text: String, size: f32, lines: bool, align: u8 },
    /// What was typed in the page itself (`content`), its field left over it.
    Typed(std::rc::Rc<super::content::Typed>),
    /// What is on its way out of the file (`blackout`).
    Black(Vec<Rect>),
    /// What was taken off the page, there; gone from it (`None`), or only `clip` of it left (`lift`).
    Lifted { it: std::rc::Rc<super::lift::Lifted>, to: Option<Rect>, clip: Option<Rect> },
    /// What couldn't be: the page's own picture of `from` at `to`, and the paper's colour where it was.
    Moved { from: Rect, to: Rect, ground: Rgb },
    /// An annotation's words as they were typed.
    Worded(std::rc::Rc<Words>),
    /// A part of the page as it is about to be.
    Sheet(super::lift::Piece),
}

/// The change being made: whoever has the lock makes it. The app closing, the main thread waits for
/// the one at it, or takes it over.
type Making = Arc<std::sync::Mutex<Option<Ask>>>;
fn make(doc: &dyn quiet_pdf::Reader, m: &Making) -> Option<(Ask, Result<Option<quiet_pdf::Edited>, quiet_pdf::Error>)> {
    let mut m = m.lock().unwrap_or_else(|p| p.into_inner());
    let ask = m.take()?;
    let done = match &ask { Ask::Do { edit, with, .. } => doc.edit(edit, with).map(Some), Ask::Step(back) => doc.step(*back) };
    Some((ask, done))
}

enum Ask { Do { edit: Edit, with: Vec<u8>, ghost: Option<u64>, pick: bool, quiet: bool }, Step(bool) }

/// Words being typed on a page: a new box, one there already, or a callout's.
pub(super) struct Words { pub page: usize, pub rect: Rect, pub size: f32, pub look: Look, pub at: Option<At>, pub point: Option<Pt>, was: String, pub field: Entity<TextField>, _sub: Subscription }

/// The card with an annotation's words and the answers to it, or a new note's.
pub(super) struct Card { pub of: Of, pub field: Entity<TextField>, _sub: Subscription, /// Its own words are being changed, not answered.
    pub again: bool }
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Of { New(usize, Pt), Mark(At) }

struct Pen { page: usize, marker: bool, strokes: Vec<Vec<Pt>>, look: Look, _up: Task<()> }

#[derive(Default)]
pub(super) struct Editing {
    /// The tools show.
    pub on: bool,
    pub tool: Option<Tool>,
    pub marks: Option<Arc<Vec<Mark>>>,
    pub picked: Option<At>,
    /// The others picked with it, on the same page.
    pub more: More<At, At>,
    /// Copies on their way to the clipboard.
    pub copying: usize,
    pub over: super::tools::Over,
    pub act: Option<Act>,
    pub ghosts: Vec<Ghost>,
    pub words: Option<Words>,
    pub card: Option<Card>,
    pub menu: Option<super::tools::Menu>,
    pub signing: Option<super::tools::Signing>,
    /// The bytes a picture or an attached file is made of, its name, and a picture's height for its width.
    pub carry: Option<Carried>,
    /// The pointer, for what the tool will put down.
    pub pointer: Option<(usize, Pt)>,
    pen: Option<Pen>,
    queue: VecDeque<Ask>,
    busy: Option<(Task<()>, Making)>,
    /// The change being made may leave others at other places among their page's.
    shifts: bool,
    ghost_id: u64,
    /// What of its pictures a page has outgrown.
    revs: HashMap<usize, u32>,
    pub undo: usize,
    pub redo: usize,
    unsaved: bool,
    writing: bool,
    _save: Option<Task<()>>,
}

pub(super) enum Kept { Done((u64, Option<std::time::SystemTime>)), /// Another program changed it: ours is beside it.
    Beside(PathBuf), Gone, Failed(String) }

/// The changed file to its place, unless it is no longer the one that was read.
fn keep(path: &Path, was: Option<(u64, Option<std::time::SystemTime>)>, bytes: &quiet_pdf::Bytes) -> Kept {
    let now = super::stamp(path);
    let [base, tail] = bytes.parts();
    if now.is_none() { return Kept::Gone }
    if now != was {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let name = |n: usize| { let n = if n == 0 { String::new() } else { format!(" {}", n + 1) }; path.with_file_name(format!("{stem} ({}{n}).pdf", tr("我的修改", "my changes"))) };
        let to = (0..1000).map(name).find(|p| !p.exists()).unwrap_or_else(|| name(1000));
        return match std::fs::write(&to, [base, tail].concat()) { Ok(()) => Kept::Beside(to), Err(e) => Kept::Failed(e.to_string()) }
    }
    match fdl_core::disk::replace_tail(path, base, tail) { Ok(()) => super::stamp(path).map_or(Kept::Gone, Kept::Done), Err(e) => Kept::Failed(format!("{e:#}")) }
}

/// A view opened.
pub(super) fn opened(v: WeakEntity<PdfView>) { OPEN.with_borrow_mut(|o| { o.retain(|v| v.upgrade().is_some()); o.push(v) }) }

/// Writes what the open PDFs' files don't have yet (the app is closing, or saving all).
pub(crate) fn flush_all(cx: &mut App) {
    let open = OPEN.with_borrow(|o| o.clone());
    for v in open.into_iter().filter_map(|v| v.upgrade()) { v.update(cx, |v, cx| v.save_now(cx)) }
}

fn hit_line(a: Pt, b: Pt, p: Pt) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = if dx == 0. && dy == 0. { 0. } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0., 1.) };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}
pub(super) fn inside(r: &Rect, p: Pt, by: f32) -> bool { p.0 >= r.x0 - by && p.0 <= r.x1 + by && p.1 >= r.y0 - by && p.1 <= r.y1 + by }

/// Whether a press at `p` is on `m`; `by` is what counts as near, in points.
pub(super) fn on_mark(m: &Mark, p: Pt, by: f32) -> bool {
    match m.kind.as_str() {
        _ if m.reply_to.is_some() || m.kind == "Popup" => false,
        "Highlight" | "Underline" | "StrikeOut" | "Squiggly" => m.quads.iter().any(|q| inside(q, p, 0.)),
        "Line" if m.points.len() == 2 => hit_line(m.points[0], m.points[1], p) <= by + m.width.unwrap_or(1.) / 2.,
        // hollow: what is inside it stays in reach
        "Square" | "Circle" if m.fill.is_none() => inside(&m.rect, p, by) && !inside(&m.rect, p, -(by + m.width.unwrap_or(1.))),
        _ => inside(&m.rect, p, by / 2.),
    }
}
pub(super) fn is_markup(m: &Mark) -> bool { matches!(m.kind.as_str(), "Highlight" | "Underline" | "StrikeOut" | "Squiggly") }
pub(super) fn is_line(m: &Mark) -> bool { m.kind == "Line" && m.points.len() == 2 }
/// Its size is its own to choose; an icon's isn't.
pub(super) fn sizes(m: &Mark) -> bool { !is_markup(m) && !is_line(m) && !m.locked && !matches!(m.kind.as_str(), "Text" | "FileAttachment") && !(m.kind == "FreeText" && !m.points.is_empty()) }
pub(super) fn moves(m: &Mark) -> bool { !is_markup(m) && !m.locked }

/// `r` with the corner or side `side` at `p`; `even` keeps its proportions.
pub(super) fn sized(r: &Rect, side: (i8, i8), p: Pt, even: bool) -> Rect {
    const LEAST: f32 = 6.;
    let mut o = *r;
    match side.0 { -1 => o.x0 = p.0.min(o.x1 - LEAST), 1 => o.x1 = p.0.max(o.x0 + LEAST), _ => {} }
    match side.1 { -1 => o.y0 = p.1.min(o.y1 - LEAST), 1 => o.y1 = p.1.max(o.y0 + LEAST), _ => {} }
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    if even && side.0 != 0 && side.1 != 0 && w > 0. && h > 0. {
        let k = ((o.x1 - o.x0) / w).max((o.y1 - o.y0) / h);
        if side.0 < 0 { o.x0 = o.x1 - w * k } else { o.x1 = o.x0 + w * k }
        if side.1 < 0 { o.y0 = o.y1 - h * k } else { o.y1 = o.y0 + h * k }
    }
    o
}

/// A box from one corner to the other, a square with ⇧; for a line, ⇧ keeps to the eighths of a turn.
pub(super) fn boxed(a: Pt, b: Pt) -> Rect { Rect { x0: a.0.min(b.0), y0: a.1.min(b.1), x1: a.0.max(b.0), y1: a.1.max(b.1) } }
fn squared(a: Pt, b: Pt) -> Pt { let d = (b.0 - a.0).abs().max((b.1 - a.1).abs()); (a.0 + d.copysign(b.0 - a.0), a.1 + d.copysign(b.1 - a.1)) }
fn turned(a: Pt, b: Pt) -> Pt {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let step = std::f32::consts::FRAC_PI_4;
    let t = (dy.atan2(dx) / step).round() * step;
    let l = dx * t.cos() + dy * t.sin();
    (a.0 + l * t.cos(), a.1 + l * t.sin())
}

/// Strokes scaled into a box `w` wide with its middle at `at`. They come in a unit of their own width.
pub(super) fn placed(strokes: &[Vec<Pt>], at: Pt, w: f32) -> Vec<Vec<Pt>> {
    let h = strokes.iter().flatten().map(|p| p.1).fold(0., f32::max);
    strokes.iter().map(|s| s.iter().map(|p| (at.0 + (p.0 - 0.5) * w, at.1 + (p.1 - h / 2.) * w)).collect()).collect()
}
/// How wide a signature is put down.
pub(super) const SIGN_W: f32 = 140.;
pub(super) const STAMP_H: f32 = 34.;
pub(super) const TICK: f32 = 16.;

impl Editing { pub(super) fn anew(on: bool) -> Self { Editing { on, ..Default::default() } } }

impl PdfView {
    // ---- the pages' pictures

    /// How many changes page `n` has had: a picture made before the last is out of date.
    pub(super) fn rev(&self, n: usize) -> u32 { self.edit.revs.get(&n).copied().unwrap_or(0) }

    /// Page `n` shows itself as it is now: what stood in for it goes.
    pub(super) fn settle_ghosts(&mut self, n: usize) {
        if self.edit.ghosts.is_empty() { return }
        let rev = self.rev(n);
        let up = self.tiles_seen(n).iter().all(|(k, _): &(Key, _)| self.cache.sharp.get(k).is_some_and(|p| p.rev == rev));
        if up {
            self.edit.ghosts.retain(|g| g.page != n || g.until.is_none_or(|u| u > rev));
            if !self.edit.ghosts.iter().any(|g| g.page == n) && self.quiet_now() { self.lifts_settled(n) }
        }
    }

    /// No change is on its way.
    pub(super) fn quiet_now(&self) -> bool { self.edit.busy.is_none() && self.edit.queue.is_empty() }

    pub(super) fn can_edit(&self) -> bool { cfg!(test) || self.doc.as_ref().is_some_and(|d| d.isolated()) }

    pub(super) fn mark(&self, at: At) -> Option<&Mark> { self.edit.marks.as_ref()?.iter().find(|m| (m.page, m.index) == at) }

    /// Every annotation keeps its place among its page's through the changes on their way.
    fn in_place(&self) -> bool { !(self.edit.busy.is_some() && self.edit.shifts) && !self.edit.queue.iter().any(shifts) }

    /// The top annotation under a point of the window.
    pub(super) fn mark_at(&self, p: Point<Pixels>) -> Option<&Mark> {
        if !self.in_place() { return None }
        let (n, x, y) = self.on_page(p)?;
        let k = self.sheets.all.get(n)?.k;
        self.edit.marks.as_ref()?.iter().rev().find(|m| m.page == n && on_mark(m, (x, y), NEAR / k))
    }

    // ---- changes on their way

    pub(super) fn ask(&mut self, edit: Edit, with: Vec<u8>, seen: Option<(usize, Seen)>, pick: bool, cx: &mut Context<Self>) { self.ask_seen(edit, with, seen.into_iter().collect(), pick, cx) }
    /// `ask` for a change seen on several pages.
    pub(super) fn ask_seen(&mut self, edit: Edit, with: Vec<u8>, seen: Vec<(usize, Seen)>, pick: bool, cx: &mut Context<Self>) {
        if !self.can_edit() { return self.say(tr("这个文件现在不能编辑", "This file can’t be edited now"), cx) }
        let ghost = self.show_ahead(seen);
        self.ask_shown(edit, with, ghost, pick, cx)
    }
    /// Stands on the pages from now on, until they show it themselves: the change is asked for with it.
    pub(super) fn show_ahead(&mut self, seen: Vec<(usize, Seen)>) -> Option<u64> {
        if seen.is_empty() { return None }
        self.edit.ghost_id += 1;
        let id = self.edit.ghost_id;
        self.edit.ghosts.extend(seen.into_iter().map(|(page, what)| Ghost { id, page, what, until: None }));
        Some(id)
    }
    pub(super) fn ask_shown(&mut self, edit: Edit, with: Vec<u8>, ghost: Option<u64>, pick: bool, cx: &mut Context<Self>) {
        let quiet = matches!(edit, Edit::Erase { .. });
        self.edit.queue.push_back(Ask::Do { edit, with, ghost, pick, quiet });
        self.next_ask(cx);
        cx.notify();
    }

    pub(super) fn step_edit(&mut self, back: bool, cx: &mut Context<Self>) {
        // a stroke not in the file yet is the last thing done
        if back && let Some(p) = &mut self.edit.pen {
            p.strokes.pop();
            if p.strokes.is_empty() { self.edit.pen = None }
            return cx.notify()
        }
        if back && self.black_back(cx) { return }
        self.lift_pen(cx);
        if self.doc.is_none() || (if back { self.edit.undo } else { self.edit.redo }) == 0 && self.edit.queue.is_empty() && self.edit.busy.is_none() { return }
        self.finish_content(cx);
        // what is picked stays so if it is still there afterwards
        (self.edit.card, self.content.crop) = (None, None);
        self.drop_due();
        self.edit.queue.push_back(Ask::Step(back));
        self.next_ask(cx);
        cx.notify();
    }

    fn next_ask(&mut self, cx: &mut Context<Self>) {
        if self.edit.busy.is_some() { return }
        let Some(doc) = self.doc.clone() else { return };
        let Some(ask) = self.edit.queue.pop_front() else { return };
        self.edit.shifts = shifts(&ask);
        let making: Making = Arc::new(std::sync::Mutex::new(Some(ask)));
        let m = making.clone();
        let work = cx.background_executor().spawn(async move {
            let (ask, done) = make(&*doc, &m)?;
            let marks = if matches!(done, Ok(Some(_))) { doc.marks().ok() } else { None };
            let form = match (&done, &ask) { (Ok(Some(d)), Ask::Do { edit, .. }) => super::forms::touches(edit) || d.touched == Touched::All, (Ok(Some(_)), _) => true, _ => false };
            let fields = if form { doc.fields().ok() } else { None };
            Some((ask, done, marks, fields))
        });
        self.edit.busy = Some((cx.spawn(async move |this, cx| {
            let Some((ask, done, marks, fields)) = work.await else { return };
            let _ = this.update(cx, |v, cx| {
                v.edit.busy = None;
                v.asked(ask, done, marks, fields, cx);
                v.next_ask(cx);
                v.run_due(cx);
                cx.notify();
            });
        }), making));
    }

    fn asked(&mut self, ask: Ask, done: Result<Option<quiet_pdf::Edited>, quiet_pdf::Error>, marks: Option<Vec<Mark>>, fields: Option<Vec<quiet_pdf::edit::Field>>, cx: &mut Context<Self>) {
        let (ghost, pick, quiet) = match &ask { Ask::Do { ghost, pick, quiet, .. } => (*ghost, *pick, *quiet), Ask::Step(_) => (None, false, false) };
        match done {
            Ok(None) => {}
            Ok(Some(done)) => {
                (self.edit.undo, self.edit.redo) = (done.undo, done.redo);
                let had: Vec<At> = if let Ask::Do { edit: Edit::Paste { page, .. }, .. } = &ask { self.edit.marks.iter().flat_map(|m| m.iter()).filter(|m| m.page == *page).map(|m| (m.page, m.index)).collect() } else { vec![] };
                if let Some(mut m) = marks {
                    // taken back or made again: one more or one less, and the picked one's place may be another's
                    if let (Ask::Step(_), Some((p, _)), Some(was)) = (&ask, self.edit.picked, &self.edit.marks) && m.iter().filter(|m| m.page == p).count() != was.iter().filter(|m| m.page == p).count() { self.edit.picked = None }
                    // what is asked for already is where it is going
                    for a in &self.edit.queue { if let Ask::Do { edit, .. } = a { ahead(&mut m, edit) } }
                    self.edit.marks = Some(Arc::new(m))
                }
                if let Some(f) = fields { self.fields_came(f, match &ask { Ask::Do { edit, .. } => Some(edit), _ => None }, cx) }
                match &done.touched {
                    Touched::Pages(pages) => for p in pages {
                        *self.edit.revs.entry(*p).or_insert(0) += 1;
                        self.cache.failed.remove(p);
                        // its words are others now: read again, and looked through again
                        if matches!(&ask, Ask::Step(_)) || matches!(&ask, Ask::Do { edit, .. } if super::content::rewrites(edit)) { self.cache.texts.remove(p); self.cache.plain.remove(p); self.sel = None; if self.find.is_some() { self.find = None } }
                    },
                    Touched::All => { let edit = match &ask { Ask::Do { edit, .. } => Some(edit), _ => None }; self.pages_changed(edit, cx) }
                }
                // bookmarks come with the pages, or on their own
                if matches!(&ask, Ask::Step(_) | Ask::Do { edit: Edit::AddBookmark { .. } | Edit::RenameBookmark { .. } | Edit::DeleteBookmark(_), .. }) { self.cache.outline = None }
                if let Some(id) = ghost {
                    let revs = &self.edit.revs;
                    for g in self.edit.ghosts.iter_mut().filter(|g| g.id == id) { g.until = Some(revs.get(&g.page).copied().unwrap_or(0)) }
                }
                if let Touched::Pages(pages) = &done.touched { for p in pages { self.lifts_after(*p, ghost) } }
                if pick && let Ask::Do { edit: Edit::Add { page, .. }, .. } = &ask {
                    self.edit.picked = self.edit.marks.as_ref().and_then(|m| m.iter().rfind(|m| m.page == *page && m.reply_to.is_none())).map(|m| (m.page, m.index));
                }
                // what was put down is picked
                if pick && let Ask::Do { edit: Edit::Paste { page, .. }, .. } = &ask {
                    let new = self.edit.marks.iter().flat_map(|m| m.iter()).filter(|m| m.page == *page && m.reply_to.is_none() && m.kind != "Popup" && !had.contains(&(m.page, m.index))).map(|m| (m.page, m.index)).collect();
                    self.pick_marks(new);
                }
                if self.marks_picked().iter().any(|at| self.mark(*at).is_none()) { self.edit.picked = None }
                if let Some(Card { of: Of::Mark(at), .. }) = self.edit.card && self.mark(at).is_none() { self.edit.card = None }
                if matches!(&ask, Ask::Do { edit: Edit::Redact(_), .. }) { self.blacked(Ok(&done), cx) }
                if let Ask::Do { edit: Edit::SetPassword(p), .. } = &ask { let t = crate::design::Toast::new(crate::ui::ToastKind::Success, if p.is_some() { tr("密码已设置", "Password set") } else { tr("密码已去掉", "Password removed") }); self.tell(cx, move |e, cx| e.toast_with(t, cx)) }
                self.changed(cx);
            }
            Err(e) => {
                if matches!(&ask, Ask::Do { edit: Edit::Redact(_), .. }) { self.blacked(Err(()), cx) }
                // what was shown of it ahead isn't so
                self.drop_due();
                self.content.lost();
                self.drop_lifts();
                if matches!(&ask, Ask::Do { edit: Edit::Move { .. } | Edit::Resize { .. } | Edit::Reshape { .. } | Edit::Together(_), .. }) { self.edit.marks = None }
                if let Some(id) = ghost { self.edit.ghosts.retain(|g| g.id != id) }
                if cfg!(test) { eprintln!("pdf edit: {e}") }
                log::info!("pdf edit: {e}");
                if quiet { return }
                let words = matches!(&ask, Ask::Do { edit, .. } if super::content::rewrites(edit));
                let filled = matches!(&ask, Ask::Do { edit: Edit::Fill { .. }, .. });
                self.say(match e {
                    quiet_pdf::Error::Nothing => tr("没有找到可以填写的地方", "Nothing to fill in was found"),
                    quiet_pdf::Error::Refused(_) if words => tr("这段文字改不了，里面有这台电脑写不出来的字", "These words can’t be changed here. No font on this computer can write some of them."),
                    quiet_pdf::Error::Refused(_) if filled => tr("这里填不了这个内容，检查一下格式", "That doesn’t fit this field. Check how it is written."),
                    quiet_pdf::Error::Remains(_) => tr("没能确认这些内容已经删干净，文件没有改动", "It couldn’t be confirmed that everything was removed, so the file wasn’t changed"),
                    quiet_pdf::Error::Forbidden => tr("文件的作者不允许修改", "The file’s author doesn’t allow changes"),
                    quiet_pdf::Error::Password => tr("那个文件有密码，先在 Quiet 里打开它，去掉密码再插入", "That file has a password. Take it off first, then insert it."),
                    _ => tr("没能修改这个文件", "The change couldn’t be made"),
                }, cx);
            }
        }
    }

    /// Pages came, went, moved or turned: everything is read again, the same place staying in sight.
    fn pages_changed(&mut self, edit: Option<&Edit>, cx: &mut Context<Self>) {
        self.start = self.place.get();
        let (was, now) = (self.sheets.all.len(), self.doc.as_ref().map_or(0, |d| d.pages().len()));
        match edit.and_then(|e| super::side::before(e, was, now)) {
            Some((map, new)) => {
                self.move_cache(&map, &new, cx);
                // the page being read is found where it went; one taken out, the next left
                if let Some((p, y)) = self.start { self.start = map.iter().position(|m| *m == Some(p)).map(|n| (n, y)).or_else(|| map.iter().position(|m| m.is_some_and(|m| m > p)).map(|n| (n, 0.))).or(Some((now.saturating_sub(1), 0.))) }
                let came = |n: &usize| map.get(*n).is_some_and(|m| m.is_none());
                self.side.picked = match edit { Some(Edit::DuplicatePages(_) | Edit::InsertBlank { .. } | Edit::InsertFile { .. }) => (0..now).filter(came).collect(), _ => map.iter().enumerate().filter(|(_, m)| m.is_some_and(|m| self.side.picked.contains(&m))).map(|(n, _)| n).collect() };
            }
            None => { self.drop_cache(cx); self.side.picked.clear() }
        }
        self.side.reading = None;
        self.black = super::blackout::Black::anew(self.black.on);
        self.content = super::content::Content::anew(self.content.on);
        self.edit.revs.clear();
        self.edit.ghosts.clear();
        self.drop_lifts();
        (self.laid, self.sel, self.back, self.jumped, self.edit.picked, self.edit.pointer) = (None, None, None, None, None, None);
        if self.find.is_some() { self.find = None }
    }

    pub(super) fn say(&self, s: &'static str, cx: &mut Context<Self>) { self.tell(cx, move |e, cx| e.toast(s, cx)) }

    // ---- saving

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.edit.unsaved = true;
        self.edit._save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE).await;
            let _ = this.update(cx, |v, cx| v.save(cx));
        }));
    }

    pub(super) fn unsaved(&self) -> bool { self.edit.unsaved || self.edit.writing }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.edit.writing || !self.edit.unsaved { return }
        let Some(bytes) = self.doc.as_ref().and_then(|d| d.bytes()) else { return };
        (self.edit.unsaved, self.edit.writing) = (false, true);
        let (path, was) = (self.path.clone(), self.stamp);
        let work = cx.background_executor().spawn(async move { keep(&path, was, &bytes) });
        // detached: closed meanwhile, it is still written
        cx.spawn(async move |this, cx| {
            let kept = work.await;
            let _ = this.update(cx, |v, cx| {
                v.edit.writing = false;
                v.kept(kept, cx);
                if v.edit.unsaved { v.changed(cx) }
            });
        }).detach();
    }

    /// Saved before going on: the window or the app closes.
    pub(super) fn save_now(&mut self, cx: &mut Context<Self>) {
        self.finish_words(cx);
        self.finish_content(cx);
        self.end_typing(cx);
        self.lift_pen(cx);
        // what is still on its way, here and now
        if let Some(doc) = self.doc.clone() {
            // its answer, if it got that far, is still on its way here: it is changed whatever it was
            let first = self.edit.busy.take().map(|b| b.1);
            self.edit.unsaved |= first.is_some();
            let queue = std::mem::take(&mut self.edit.queue);
            for m in first.into_iter().chain(queue.into_iter().map(|a| Arc::new(std::sync::Mutex::new(Some(a))))) {
                if let Some((a, done)) = make(&*doc, &m) {
                    let (marks, fields) = (doc.marks().ok(), doc.fields().ok());
                    self.asked(a, done, marks, fields, cx);
                }
            }
            if !self.edit.unsaved && !self.edit.writing { return }
            if let Some(b) = doc.bytes() {
                // one being written lands first or not at all: the same bytes or older ones
                for _ in 0..200 { if !self.edit.writing || super::stamp(&self.path) != self.stamp { break } std::thread::sleep(Duration::from_millis(5)) }
                if self.edit.writing { self.stamp = super::stamp(&self.path) }
                let k = keep(&self.path, self.stamp, &b);
                (self.edit.unsaved, self.edit.writing) = (false, false);
                self.kept(k, cx);
            }
        }
    }

    fn kept(&mut self, k: Kept, cx: &mut Context<Self>) {
        match k {
            Kept::Done(stamp) => self.stamp = Some(stamp),
            Kept::Beside(p) => {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let t = crate::design::Toast::new(crate::ui::ToastKind::Info, tr("另一个程序改了这个文件", "Another program changed this file"))
                    .description(crate::localized_format!("你的修改另存成了「{}」", "Your changes were saved as “{}”", name));
                self.tell(cx, move |e, cx| e.toast_with(t, cx));
                self.reopen(cx);
            }
            Kept::Gone => { self.edit.unsaved = true; self.say(tr("文件已移走或删除，修改没有保存", "The file was moved or deleted. Your changes aren’t saved."), cx) }
            Kept::Failed(e) => { log::warn!("pdf save: {e}"); self.edit.unsaved = true; self.say(tr("没能保存这个 PDF，下次修改时会再试", "This PDF couldn’t be saved. Quiet will try again after your next change."), cx) }
        }
    }

    /// The view goes: what it hasn't saved is, off the main thread.
    pub(super) fn save_leaving(&mut self, cx: &mut App) {
        let words = self.words_edit(cx).or_else(|| self.typing_edit(cx)).or_else(|| self.content_edit(cx));
        let pen = self.edit.pen.take().map(|p| (pen_edit(&p), Vec::new()));
        let first = self.edit.busy.take().map(|b| b.1);
        let queue: Vec<Ask> = std::mem::take(&mut self.edit.queue).into();
        if !self.edit.unsaved && queue.is_empty() && first.is_none() && words.is_none() && pen.is_none() { return }
        let Some(doc) = self.doc.clone() else { return };
        let (path, mut was, writing) = (self.path.clone(), self.stamp, self.edit.writing);
        cx.background_executor().spawn(async move {
            for m in first.into_iter().chain(queue.into_iter().map(|a| Arc::new(std::sync::Mutex::new(Some(a))))) { make(&*doc, &m); }
            for (e, with) in words.into_iter().map(|e| (e, Vec::new())).chain(pen) { let _ = doc.edit(&e, &with); }
            if writing {
                for _ in 0..400 { if super::stamp(&path) != was { break } std::thread::sleep(Duration::from_millis(5)) }
                was = super::stamp(&path);
            }
            if let Some(b) = doc.bytes() && let Kept::Failed(e) = keep(&path, was, &b) { log::warn!("pdf save: {e}") }
        }).detach();
    }

    // ---- the tools at work

    pub(super) fn take_tool(&mut self, t: Option<Tool>, cx: &mut Context<Self>) {
        self.finish_words(cx);
        self.end_typing(cx);
        self.close_card(cx);
        self.lift_pen(cx);
        // signed where the form asks for it
        if let Some(Tool::Sign(s)) = &t && let Some((page, r)) = self.forms.sign.take() {
            let tall = s.iter().flatten().map(|p| p.1).fold(0.01, f32::max);
            let w = (r.width() * 0.9).min(r.height() * 0.9 / tall);
            let shape = Shape::Signature(placed(s, ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.), w));
            let l = look(Style::Sign).0;
            self.edit.menu = None;
            return self.ask(Edit::Add { page, shape: shape.clone(), look: l, text: String::new() }, vec![], Some((page, Seen::New(shape, l))), true, cx)
        }
        self.forms.sign = None;
        if t.is_some() { self.black.on = false; (self.forms.on, self.forms.at, self.forms.choosing) = (false, None, None); if self.content.on { self.finish_content(cx); self.content.on = false } }
        // words selected first, then the tool: they are marked, and the tool stays away
        if let Some(Tool::Mark(k)) = &t && self.sel.is_some_and(|s| !s.is_empty()) { self.mark_selection(*k, None, cx); return }
        self.edit.on |= t.is_some();
        self.edit.tool = t;
        (self.edit.picked, self.edit.act, self.edit.menu, self.edit.pointer, self.sel) = (None, None, None, None, None);
        self.hover = Hover::None;
        cx.notify();
    }

    /// The words selected highlighted (or underlined…), in `color` or the one last used.
    pub(super) fn mark_selection(&mut self, kind: Markup, color: Option<Rgb>, cx: &mut Context<Self>) {
        let Some(sel) = self.sel.filter(|s| !s.is_empty()) else { return };
        let style = if kind == Markup::Highlight { Style::Light } else { Style::Under };
        let (mut l, size) = look(style);
        if let Some(c) = color { l.color = c; set_look(style, l, size) }
        l.width = 1.;
        // a line drawn: picked, its colours over it (a highlight had them over the words)
        let pick = kind != Markup::Highlight && self.edit.tool.is_none();
        let (a, b) = sel.ends();
        for n in a.page..=b.page.min(self.sheets.all.len().saturating_sub(1)) {
            let Some(t) = self.cache.texts.get(&n) else { continue };
            let Some(r) = sel.on(n, t.text.len()) else { continue };
            let rects = t.rects(r);
            if rects.is_empty() { continue }
            let line = |up: f32| rects.iter().map(|r| { let (y, w) = (r.y1 - r.height() * up, (r.height() * 0.07).clamp(0.5, 3.) / 2.); Rect { y0: y - w, y1: y + w, ..*r } }).collect::<Vec<_>>();
            let all = rects[1..].iter().fold(rects[0], |a, r| a.union(r));
            let tint = match kind { Markup::Highlight => self.tinted(n, &rects, &all, l.color, false), Markup::Underline => self.tinted(n, &line(0.08), &all, l.color, true), Markup::StrikeOut => self.tinted(n, &line(0.42), &all, l.color, true), _ => None };
            let shape = Shape::Markup { kind, rects };
            let seen = match tint { Some(all) => all.into_iter().map(|p| (n, Seen::Sheet(p))).collect(), None => vec![(n, Seen::New(shape.clone(), l))] };
            self.ask_seen(Edit::Add { page: n, shape, look: l, text: String::new() }, vec![], seen, pick, cx);
        }
        self.sel = None;
        cx.notify();
    }

    fn add(&mut self, page: usize, shape: Shape, l: Look, text: String, with: Vec<u8>, seen: bool, cx: &mut Context<Self>) {
        let stays = self.edit.tool.as_ref().is_some_and(|t| t.stays());
        // as it was in the hand
        let p = match &shape { Shape::Stamp { at, .. } | Shape::File { at, .. } => Some(*at), Shape::Tick(_, r) => Some(((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.)), _ => None };
        let ghost = p.and_then(|p| self.put_seen(page, p)).or_else(|| seen.then(|| Seen::New(shape.clone(), l))).map(|s| (page, s));
        if !stays { self.edit.tool = None }
        self.ask(Edit::Add { page, shape, look: l, text }, with, ghost, !stays, cx);
    }

    /// A point of the window on page `n`, kept inside it.
    pub(super) fn within(&self, n: usize, p: Point<Pixels>) -> Option<Pt> {
        let (vx, vy, ..) = self.window_on();
        let at = p - self.area.get().origin;
        let s = self.sheets.all.get(n)?;
        Some((((f32::from(at.x) + vx - s.x) / s.k).clamp(0., s.w / s.k), ((f32::from(at.y) + vy - s.y) / s.k).clamp(0., s.h / s.k)))
    }

    /// The handle of what is picked under the pointer.
    pub(super) fn handle_at(&self, p: Point<Pixels>) -> Option<(At, Handle)> {
        let at = self.edit.picked.filter(|_| self.several().is_none())?;
        let m = self.mark(at).filter(|m| !m.locked)?;
        let s = self.sheets.all.get(at.0)?;
        let q = self.within(at.0, p)?;
        let near = |c: Pt| (c.0 - q.0).abs() * s.k <= HANDLE && (c.1 - q.1).abs() * s.k <= HANDLE;
        if is_line(m) { return m.points.iter().position(|c| near(*c)).map(|i| (at, Handle::End(i))) }
        if !sizes(m) { return None }
        handles(&m.rect).into_iter().find(|(_, c)| near(*c)).map(|(side, _)| (at, Handle::Side(side)))
    }

    /// The left button went down: whether the tool, or an annotation, took it.
    pub(super) fn edit_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.edit.menu = None;
        let typed = self.edit.words.is_some();
        self.finish_words(cx);
        let carded = self.edit.card.is_some();
        self.close_card(cx);
        let Some((n, x, y)) = self.on_page(ev.position) else { return false };
        let Some(p) = self.within(n, ev.position) else { return false };
        let off = (x - p.0).abs() > 0.5 || (y - p.1).abs() > 0.5;
        if let Some(t) = self.edit.tool.clone() {
            // a click that ended typing only ended it
            if off || typed && matches!(t, Tool::Text | Tool::Callout) { return true }
            match t {
                Tool::Mark(k) => {
                    // a scan has no words to follow: a highlighter by hand
                    let bare = self.cache.texts.get(&n).is_some_and(|t| t.glyphs.is_empty());
                    if !(bare && k == Markup::Highlight) { return false }
                    self.edit.act = Some(Act::Stroke { page: n, pts: vec![p] });
                }
                Tool::Pen | Tool::Marker => self.edit.act = Some(Act::Stroke { page: n, pts: vec![p] }),
                Tool::Eraser => self.edit.act = Some(Act::Erase { page: n, path: vec![p] }),
                Tool::Text | Tool::Callout | Tool::Box(_) | Tool::Line { .. } => self.edit.act = Some(Act::Draw { page: n, from: p, to: p }),
                Tool::Note => { self.edit.tool = None; self.open_card(Of::New(n, p), window, cx) }
                Tool::Tick(k) => { let h = TICK / 2.; self.add(n, Shape::Tick(k, Rect { x0: p.0 - h, y0: p.1 - h, x1: p.0 + h, y1: p.1 + h }), look(Style::Pen).0, String::new(), vec![], false, cx) }
                Tool::Stamp(w) => self.add(n, Shape::Stamp { at: p, height: STAMP_H, words: w }, look(Style::Stamp).0, String::new(), vec![], false, cx),
                Tool::Sign(s) => self.add(n, Shape::Signature(placed(&s, p, SIGN_W)), look(Style::Sign).0, String::new(), vec![], true, cx),
                Tool::Picture => if let Some(c) = self.edit.carry.take() { self.put_picture(n, p, c, cx) }
                Tool::File => if let Some(c) = self.edit.carry.take() { self.add(n, Shape::File { at: p, name: c.name }, Look { color: INKS[5], ..Look::default() }, String::new(), c.bytes.to_vec(), false, cx) }
            }
            cx.notify();
            return true
        }
        if off { self.edit.picked = None; return carded }
        if let Some((at, h)) = self.handle_at(ev.position) {
            let Some(m) = self.mark(at).cloned() else { return false };
            self.edit.act = Some(match h { Handle::Side(side) => Act::Size { at, side, to: m.rect }, Handle::End(which) => Act::End { at, which, points: m.points } });
            return true
        }
        let hit = self.mark_at(ev.position).cloned();
        // under words marked, the words are still there to select: a plain click picks the mark (`edit_release`)
        if let Some(m) = hit.filter(|m| !is_markup(m)) {
            let at = (m.page, m.index);
            self.sel = None;
            let mut all = self.marks_picked();
            if (ev.modifiers.shift || ev.modifiers.secondary(cx)) && moves(&m) {
                // one more, or one less; those of one page at a time
                all.retain(|a| a.0 == at.0 && self.mark(*a).is_some_and(moves));
                match all.iter().position(|a| *a == at) { Some(i) => { all.remove(i); } None => all.push(at) }
                self.pick_marks(all);
                cx.notify();
                return true
            }
            // one of several: they go together
            if ev.click_count == 1 && all.len() > 1 && all.contains(&at) { self.edit.act = Some(Act::Move { at, from: p, by: (0., 0.) }); cx.notify(); return true }
            self.pick_marks(vec![at]);
            if ev.click_count == 2 && m.kind == "FreeText" && !m.locked {
                self.edit_words(&m, window, cx);
                if let Some(w) = &self.edit.words { w.field.update(cx, |f, cx| f.caret_to(ev.position, window, cx)) }
                return true
            }
            if ev.click_count == 2 || m.kind == "Text" && !moves(&m) { self.open_card(Of::Mark(at), window, cx) }
            else if moves(&m) { self.edit.act = Some(Act::Move { at, from: p, by: (0., 0.) }) }
            cx.notify();
            return true
        }
        // away from the words, among annotations: a box around some of them
        let adds = ev.modifiers.shift || ev.modifiers.secondary(cx);
        let far = self.edit.on && self.target_at(ev.position).is_none() && !self.cache.texts.get(&n).is_some_and(|t| [(0., 0.), (12., 0.), (-12., 0.), (0., 8.), (0., -8.)].iter().any(|d| super::select::on_text(t, x + d.0, y + d.1)));
        if far && !self.marks_in(n, None).is_empty() {
            let base = if adds { self.marks_picked().into_iter().filter(|a| a.0 == n).collect() } else { vec![] };
            self.sel = None;
            self.pick_marks(base.clone());
            self.edit.act = Some(Act::Band { page: n, from: p, to: p, base });
            cx.notify();
            return true
        }
        self.edit.picked = None;
        false
    }

    pub(super) fn picture_box(&self, n: usize, p: Pt, tall: f32) -> Rect {
        let (w, h) = self.sheets.all.get(n).map_or((595., 842.), |s| (s.w / s.k, s.h / s.k));
        let wide = (w * 0.35).min(h * 0.5 / tall.max(0.01));
        let (w2, h2) = (wide / 2., wide * tall / 2.);
        Rect { x0: p.0 - w2, y0: p.1 - h2, x1: p.0 + w2, y1: p.1 + h2 }
    }

    /// The pointer moved with the button down; whether it was the tool's or the annotation's.
    pub(super) fn edit_drag(&mut self, p: Point<Pixels>, shift: bool, cx: &mut Context<Self>) -> bool {
        let page = match &self.edit.act { None => return false, Some(Act::Stroke { page, .. } | Act::Draw { page, .. } | Act::Erase { page, .. } | Act::Band { page, .. }) => *page, Some(Act::Move { at, .. } | Act::Size { at, .. } | Act::End { at, .. }) => at.0 };
        let Some(p) = self.within(page, p) else { return true };
        let k = self.sheets.all.get(page).map_or(1., |s| s.k);
        let line = matches!(self.edit.tool, Some(Tool::Line { .. }));
        let rect = match &self.edit.act { Some(Act::Size { at, .. }) => self.mark(*at).map(|m| (m.rect, m.kind == "Stamp")), _ => None };
        let far = |a: &Pt| (a.0 - p.0).hypot(a.1 - p.1) * k > 1.2;
        if let Some(Act::Band { from, to, base, .. }) = &mut self.edit.act {
            *to = p;
            let (r, mut all) = (boxed(*from, p), base.clone());
            all.extend(self.marks_in(page, Some(&r)).into_iter().filter(|a| !all.contains(a)).collect::<Vec<_>>());
            self.pick_marks(all);
            cx.notify();
            return true
        }
        match self.edit.act.as_mut() {
            Some(Act::Stroke { pts, .. }) => if shift { let a = pts[0]; *pts = vec![a, turned(a, p)] } else if pts.last().is_none_or(far) { pts.push(p) },
            Some(Act::Erase { path, .. }) => if path.last().is_none_or(far) { path.push(p) },
            Some(Act::Draw { from, to, .. }) => *to = if !shift { p } else if line { turned(*from, p) } else { squared(*from, p) },
            Some(Act::Move { from, by, .. }) => { *by = (p.0 - from.0, p.1 - from.1); if shift { if by.0.abs() > by.1.abs() { by.1 = 0. } else { by.0 = 0. } } }
            // a picture or a signature keeps its shape, a box doesn't; ⇧ the other way round
            Some(Act::Size { side, to, .. }) => if let Some((r, even)) = rect { *to = sized(&r, *side, p, even != shift) },
            Some(Act::End { which, points, .. }) => { let other = points[1 - (*which).min(1)]; if let Some(q) = points.get_mut(*which) { *q = if shift { turned(other, p) } else { p } } }
            Some(Act::Band { .. }) | None => {}
        }
        cx.notify();
        true
    }

    pub(super) fn edit_release(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(act) = self.edit.act.take() else { return false };
        match act {
            Act::Stroke { page, pts } => {
                let marker = self.edit.tool != Some(Tool::Pen);
                // a dot is a stroke as well
                let pts = if pts.len() == 1 { vec![pts[0], (pts[0].0 + 0.1, pts[0].1)] } else { pts };
                let mut l = look(if marker { Style::Light } else { Style::Pen }).0;
                if marker { l.opacity = 0.5 }
                if self.edit.pen.as_ref().is_some_and(|p| p.page != page || p.marker != marker || p.look != l) { self.lift_pen(cx) }
                let mut strokes = self.edit.pen.take().map(|p| p.strokes).unwrap_or_default();
                strokes.push(pts);
                let up = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PEN_UP).await;
                    let _ = this.update(cx, |v, cx| if !matches!(v.edit.act, Some(Act::Stroke { .. })) { v.lift_pen(cx) });
                });
                self.edit.pen = Some(Pen { page, marker, strokes, look: l, _up: up });
            }
            Act::Draw { page, from, to } => {
                let k = self.sheets.all.get(page).map_or(1., |s| s.k);
                let click = (from.0 - to.0).hypot(from.1 - to.1) * k < 4.;
                let r = boxed(from, to);
                match self.edit.tool.clone() {
                    Some(Tool::Box(o)) => {
                        let r = if click { Rect { x0: from.0, y0: from.1, x1: from.0 + 100., y1: from.1 + 60. } } else { r };
                        self.add(page, Shape::Box(o, r), look(Style::Shape).0, String::new(), vec![], true, cx)
                    }
                    Some(Tool::Line { arrow }) => if !click { self.add(page, Shape::Line { from, to, arrow }, look(Style::Shape).0, String::new(), vec![], true, cx) },
                    Some(Tool::Text) => {
                        let (_, size) = look(Style::Words);
                        let wide = self.sheets.all.get(page).map_or(595., |s| s.w / s.k);
                        let r = if click || r.x1 - r.x0 < 20. { Rect { x0: from.0, y0: from.1 - size * 0.7, x1: (from.0 + 220.).min(wide - 8.).max(from.0 + 40.), y1: from.1 } } else { r };
                        self.type_words(page, r, None, None, "", window, cx)
                    }
                    Some(Tool::Callout) => {
                        // from what it is about to where its words go
                        let at = if click { (from.0 + 60., from.1 - 40.) } else { to };
                        let left = at.0 < from.0;
                        let r = Rect { x0: if left { at.0 - 140. } else { at.0 }, y0: at.1 - 12., x1: if left { at.0 } else { at.0 + 140. }, y1: at.1 + 12. };
                        self.type_words(page, r, None, Some(from), "", window, cx)
                    }
                    _ => {}
                }
            }
            Act::Erase { page, path } => {
                let k = self.sheets.all.get(page).map_or(1., |s| s.k);
                let radius = 7. / k;
                // a quick one's points are far apart: where it went between them counts
                let trail = path.iter().fold(Rect { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN }, |b, p| Rect { x0: b.x0.min(p.0), y0: b.y0.min(p.1), x1: b.x1.max(p.0), y1: b.y1.max(p.1) });
                let near = |r: &Rect| r.x0 - radius <= trail.x1 && r.x1 + radius >= trail.x0 && r.y0 - radius <= trail.y1 && r.y1 + radius >= trail.y0;
                let mut hit: Vec<At> = self.edit.marks.iter().flat_map(|m| m.iter()).filter(|m| m.page == page && m.kind == "Ink" && !m.locked && near(&m.rect)).map(|m| (m.page, m.index)).collect();
                // from the last: one rubbed out whole goes, and those after it move up
                hit.sort_unstable();
                for at in hit.into_iter().rev() { self.ask(Edit::Erase { at, path: path.clone(), radius }, vec![], None, false, cx) }
            }
            Act::Band { .. } => {}
            Act::Move { at, by, .. } => if (by.0.hypot(by.1)) * self.sheets.all.get(at.0).map_or(1., |s| s.k) >= 2. { self.move_mark(at, by, cx) }
                else if self.several().is_some() { self.pick_marks(vec![at]) }
                // a note is read when it is clicked, and moved when it is dragged
                else if self.mark(at).is_some_and(|m| m.kind == "Text") { self.open_card(Of::Mark(at), window, cx) },
            Act::Size { at, to, .. } => if let Some(r) = self.mark(at).map(|m| m.rect) && r != to { let landed = self.land(at.0, Kind::Mark, r, to); let seen = self.tried(at.0).unwrap_or(landed); self.ask_ahead(Edit::Resize { at, rect: to }, Some((at.0, seen)), cx) },
            Act::End { at, points, .. } => if self.mark(at).is_some_and(|m| m.points != points) { let seen = self.tried(at.0).map(|s| (at.0, s)).or_else(|| self.line_seen(at, &points)); self.ask_ahead(Edit::Reshape { at, points }, seen, cx) },
        }
        cx.notify();
        true
    }

    /// The one at `at`, and those picked with it.
    fn move_mark(&mut self, at: At, by: Pt, cx: &mut Context<Self>) {
        let picked = self.marks_picked();
        let all = if picked.contains(&at) { picked } else { vec![at] };
        let rects: Vec<Rect> = all.iter().filter_map(|a| Some(self.mark(*a)?.rect)).collect();
        let Some(r) = super::clip::around(&rects) else { return };
        let seen = self.land(at.0, if all.len() > 1 { Kind::Group } else { Kind::Mark }, r, shifted(&r, by));
        // the arrow held down: one change, not one for every time it repeats
        let was = match self.edit.queue.back() {
            Some(Ask::Do { edit: Edit::Move { at: a, by }, .. }) if all == [*a] => Some(*by),
            Some(Ask::Do { edit: Edit::Together(each), .. }) if each.len() == all.len() && each.iter().zip(&all).all(|(e, a)| matches!(e, Edit::Move { at, .. } if at == a)) => if let Some(Edit::Move { by, .. }) = each.first() { Some(*by) } else { None },
            _ => None,
        };
        if let Some(b) = was {
            self.edit.queue.pop_back();
            if let Some(m) = &mut self.edit.marks { ahead(Arc::make_mut(m).as_mut_slice(), &all_by(&all, by)) }
            let ghost = self.show_ahead(vec![(at.0, seen)]);
            return self.ask_shown(all_by(&all, (b.0 + by.0, b.1 + by.1)), vec![], ghost, false, cx)
        }
        self.ask_ahead(all_by(&all, by), Some((at.0, seen)), cx);
    }

    /// A change to where an annotation is: it is there from now on.
    fn ask_ahead(&mut self, edit: Edit, seen: Option<(usize, Seen)>, cx: &mut Context<Self>) {
        if self.can_edit() && let Some(all) = &mut self.edit.marks { ahead(Arc::make_mut(all).as_mut_slice(), &edit) }
        self.ask(edit, vec![], seen, false, cx)
    }

    /// The page something is being dragged or drawn on.
    pub(super) fn dragged_on(&self) -> Option<usize> { if let Some(Act::Draw { page, .. } | Act::Band { page, .. }) = &self.edit.act { return Some(*page) } self.in_hand_at().map(|h| h.0).or_else(|| self.content_drawn()) }

    /// Something on a page is held, about to be dragged if it isn't already.
    pub(super) fn held(&self) -> bool { self.in_hand_at().is_some() }
    /// Where what is held was taken from.
    fn in_hand_at(&self) -> Option<(usize, Kind, Rect)> {
        if let Some(Act::Move { .. }) = &self.edit.act && let Some((n, all)) = self.several() { return Some((n, Kind::Group, super::clip::around(&all)?)) }
        if let Some(Act::Move { at, .. } | Act::Size { at, .. } | Act::End { at, .. }) = &self.edit.act { return self.mark(*at).map(|m| (at.0, Kind::Mark, m.rect)) }
        self.content_held().or_else(|| self.field_held())
    }
    pub(super) fn in_hand(&self) -> Option<&std::rc::Rc<super::lift::Lifted>> { let (n, k, r) = self.in_hand_at()?; self.lifted(n, k, &r) }

    /// The change an annotation's size or a line's end being dragged comes to, and the part of the page it is seen in.
    pub(super) fn sizing_mark(&self) -> Option<(usize, Edit, Rect)> {
        match self.edit.act.as_ref()? {
            // a picture is only stretched
            Act::Size { at, to, .. } => { let m = self.mark(*at).filter(|m| m.kind != "Stamp" && m.rect != *to)?; Some((at.0, Edit::Resize { at: *at, rect: *to }, m.rect.union(to))) }
            Act::End { at, points, .. } => {
                let m = self.mark(*at).filter(|m| m.points != *points)?;
                let r = boxed(*points.first()?, *points.get(1)?);
                let head = 8. * m.width.unwrap_or(1.).max(1.);
                Some((at.0, Edit::Reshape { at: *at, points: points.clone() }, m.rect.union(&Rect { x0: r.x0 - head, y0: r.y0 - head, x1: r.x1 + head, y1: r.y1 + head })))
            }
            _ => None,
        }
    }

    /// A line whose ends are elsewhere now, over the page without it.
    pub(super) fn line_seen(&self, at: At, points: &[Pt]) -> Option<(usize, Seen)> {
        let m = self.mark(at)?;
        let shape = Shape::Line { from: *points.first()?, to: *points.get(1)?, arrow: false };
        Some((at.0, Seen::New(shape, Look { color: m.color.unwrap_or(INKS[0]), width: m.width.unwrap_or(1.), opacity: m.opacity, fill: None })))
    }

    /// The arrows, with something picked.
    pub(super) fn nudge(&mut self, x: f32, y: f32, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.edit.picked.filter(|at| self.mark(*at).is_some_and(moves)) else { return false };
        self.move_mark(at, (x, y), cx);
        true
    }

    pub(super) fn remove_picked(&mut self, cx: &mut Context<Self>) -> bool {
        let all = self.marks_picked();
        let Some(at) = self.edit.picked.take() else { return false };
        self.edit.card = None;
        let rects: Vec<Rect> = all.iter().filter_map(|a| Some(self.mark(*a)?.rect)).collect();
        let seen = super::clip::around(&rects).and_then(|r| self.cut(at.0, if all.len() > 1 { Kind::Group } else { Kind::Mark }, &r, None)).map(|s| (at.0, s));
        self.ask(Edit::Remove(all), vec![], seen, false, cx);
        true
    }

    /// The pen has been up for a while, or another tool is taken: what it drew is one drawing.
    pub(super) fn lift_pen(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.edit.pen.take() else { return };
        let Edit::Add { shape, .. } = pen_edit(&p) else { return };
        self.ask(pen_edit(&p), vec![], Some((p.page, Seen::New(shape, p.look))), false, cx);
    }

    /// The strokes not in the file yet.
    pub(super) fn wet(&self) -> Option<(usize, Shape, Look)> {
        self.edit.pen.as_ref().map(|p| (p.page, if p.marker { Shape::Marker(p.strokes.clone()) } else { Shape::Ink(p.strokes.clone()) }, p.look))
    }

    // ---- words typed on a page

    #[allow(clippy::too_many_arguments)]
    fn type_words(&mut self, page: usize, rect: Rect, at: Option<At>, point: Option<Pt>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (l, size) = look(Style::Words);
        self.edit.tool = None;
        let field = cx.new(|cx| {
            let mut f = TextField::new("", cx);
            (f.wrap, f.multiline, f.max_len) = (true, true, Some(20_000));
            f.font = Some(if cfg!(target_os = "linux") { "DejaVu Sans" } else { "Arial" });
            f.set_text(text, cx);
            f
        });
        let _sub = cx.subscribe_in(&field, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Cancel | TextFieldEvent::SecondarySubmit => { v.finish_words(cx); window.focus(&v.focus, cx); cx.notify() }
            _ => cx.notify(),
        });
        window.focus(&field.focus_handle(cx), cx);
        self.edit.words = Some(Words { page, rect, size, look: l, at, point, was: text.into(), field, _sub });
        cx.notify();
    }

    fn edit_words(&mut self, m: &Mark, window: &mut Window, cx: &mut Context<Self>) {
        // a callout's box is part of its rectangle: its words are changed in the card
        if !m.points.is_empty() { return self.open_card(Of::Mark((m.page, m.index)), window, cx) }
        self.type_words(m.page, m.rect, Some((m.page, m.index)), None, m.text.as_deref().unwrap_or(""), window, cx);
        if let Some(w) = &mut self.edit.words { w.size = m.size.unwrap_or(12.); if let Some(c) = m.color { w.look.color = c } }
    }

    fn words_edit(&self, cx: &App) -> Option<Edit> {
        let w = self.edit.words.as_ref()?;
        let text = w.field.read(cx).text.trim_end().to_string();
        if text == w.was { return None }
        Some(match (w.at, w.point) {
            (Some(at), _) if text.trim().is_empty() => Edit::Remove(vec![at]),
            (Some(at), _) => Edit::SetText { at, text },
            _ if text.trim().is_empty() => return None,
            (None, Some(point)) => Edit::Add { page: w.page, shape: Shape::Callout { rect: w.rect, point, size: w.size }, look: w.look, text },
            (None, None) => Edit::Add { page: w.page, shape: Shape::Text { rect: Rect { y1: w.rect.y0 + 4., ..w.rect }, size: w.size }, look: w.look, text },
        })
    }

    pub(super) fn finish_words(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.words_edit(cx) else { self.edit.words = None; return };
        let Some(w) = self.edit.words.take() else { return };
        let pick = matches!(e, Edit::Add { .. });
        let page = w.page;
        let seen = if let Edit::Remove(_) = &e { self.cut(page, Kind::Mark, &w.rect, None) } else { Some(Seen::Worded(std::rc::Rc::new(w))) };
        self.ask(e, vec![], seen.map(|s| (page, s)), pick, cx);
    }

    // ---- the card

    pub(super) fn open_card(&mut self, of: Of, window: &mut Window, cx: &mut Context<Self>) {
        let empty = match of { Of::New(..) => true, Of::Mark(at) => self.mark(at).is_none_or(|m| m.text.is_none()) };
        let field = cx.new(|cx| {
            let mut f = TextField::new(if empty { tr("写批注", "Add a comment") } else { crate::l10n::text("回复") }, cx);
            (f.wrap, f.shift_newline, f.max_len) = (true, true, Some(20_000));
            f
        });
        let _sub = cx.subscribe_in(&field, window, |v, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit | TextFieldEvent::SecondarySubmit => { v.send_card(window, cx) }
            TextFieldEvent::Cancel => { v.edit.card = None; window.focus(&v.focus, cx); cx.notify() }
            _ => cx.notify(),
        });
        // beside the pages, one with something said is only shown: typing starts with a click in its box
        if empty || !self.notes_fit() { window.focus(&field.focus_handle(cx), cx) }
        self.edit.card = Some(Card { of, field, _sub, again: false });
        cx.notify();
    }

    /// The words already there, to be changed.
    pub(super) fn card_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Card { of: Of::Mark(at), field, .. }) = &self.edit.card else { return };
        let (text, field) = (self.mark(*at).and_then(|m| m.text.clone()).unwrap_or_default(), field.clone());
        field.update(cx, |f, cx| { f.set_text(&text, cx); f.select_all_text(cx) });
        window.focus(&field.focus_handle(cx), cx);
        if let Some(c) = &mut self.edit.card { c.again = true }
        cx.notify();
    }

    pub(super) fn send_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = matches!(&self.edit.card, Some(c) if matches!(c.of, Of::New(..)));
        self.put_card(cx);
        if new { self.edit.card = None; window.focus(&self.focus, cx) }
        cx.notify();
    }

    fn put_card(&mut self, cx: &mut Context<Self>) {
        let Some(c) = &mut self.edit.card else { return };
        let text = c.field.read(cx).text.trim().to_string();
        if text.is_empty() { return }
        let (of, again) = (c.of, std::mem::take(&mut c.again));
        // whose it is, as a document's comment has it
        let me = || crate::editor::comments::author().into_bytes();
        c.field.update(cx, |f, cx| f.set_text("", cx));
        match of {
            Of::New(page, p) => { let seen = self.put_seen(page, p); self.ask(Edit::Add { page, shape: Shape::Note(p), look: Look { color: INKS[3], ..Look::default() }, text }, me(), Some((page, seen.unwrap_or(Seen::New(Shape::Note(p), Look { color: INKS[3], ..Look::default() })))), true, cx) }
            Of::Mark(at) => {
                let bare = self.mark(at).is_none_or(|m| m.text.is_none());
                self.ask(if bare || again { Edit::SetText { at, text } } else { Edit::Reply { at, text } }, if bare || !again { me() } else { vec![] }, None, false, cx)
            }
        }
    }

    /// Clicked away: what was written stays.
    pub(super) fn close_card(&mut self, cx: &mut Context<Self>) { self.put_card(cx); self.edit.card = None }

    // ---- what is picked, or in hand, looks otherwise

    pub(super) fn restyle(&mut self, color: Option<Rgb>, width: Option<f32>, fill: Option<Option<Rgb>>, size: Option<f32>, cx: &mut Context<Self>) {
        let style = match self.edit.picked.and_then(|at| self.mark(at)) { Some(m) => style_of(m), None => self.edit.tool.as_ref().and_then(|t| t.style()) };
        if let Some(s) = style {
            let (mut l, mut z) = look(s);
            if let Some(c) = color { l.color = c }
            if let Some(w) = width { l.width = w }
            if let Some(f) = fill { l.fill = f }
            if let Some(n) = size { z = n }
            set_look(s, l, z);
        }
        if let Some(at) = self.edit.picked { self.ask(Edit::Restyle { at, color, opacity: None, width, fill, size }, vec![], None, false, cx) }
        cx.notify();
    }
}

/// Whether a change may leave annotations at other places among their page's than they had.
fn shifts(a: &Ask) -> bool { match a { Ask::Do { edit: Edit::Together(all), .. } => !all.iter().all(stays), Ask::Do { edit, .. } => !stays(edit), _ => true } }
fn stays(e: &Edit) -> bool { matches!(e, Edit::Paste { .. } | Edit::Move { .. } | Edit::Resize { .. } | Edit::Reshape { .. } | Edit::Restyle { .. } | Edit::SetText { .. } | Edit::Add { .. } | Edit::Reply { .. } | Edit::Fill { .. } | Edit::Reword { .. } | Edit::Write { .. } | Edit::Image { .. } | Edit::PutImage { .. }) }

/// `edit` made to what is known of the annotations, before the file has it.
fn ahead(all: &mut [Mark], edit: &Edit) {
    if let Edit::Together(each) = edit { for e in each { ahead(all, e) } return }
    let at = match edit { Edit::Move { at, .. } | Edit::Resize { at, .. } | Edit::Reshape { at, .. } => *at, _ => return };
    let Some(m) = all.iter_mut().find(|m| (m.page, m.index) == at) else { return };
    match edit {
        Edit::Move { by, .. } => {
            m.rect = shifted(&m.rect, *by);
            for p in &mut m.points { *p = (p.0 + by.0, p.1 + by.1) }
            for q in &mut m.quads { *q = shifted(q, *by) }
        }
        Edit::Resize { rect, .. } => m.rect = *rect,
        Edit::Reshape { points, .. } => { m.points = points.clone(); if let [a, b] = points[..] { let w = m.width.unwrap_or(1.); let r = boxed(a, b); m.rect = Rect { x0: r.x0 - w, y0: r.y0 - w, x1: r.x1 + w, y1: r.y1 + w } } }
        _ => {}
    }
}

/// A file chosen to be put on a page: a picture's shape, and itself as it is seen meanwhile.
#[derive(Clone)]
pub(super) struct Carried { pub bytes: Arc<Vec<u8>>, pub name: String, pub tall: f32, pub im: Option<Arc<RenderImage>> }

impl Carried {
    /// A picture's bytes, as sharp as it is likely to be seen on the way.
    pub fn read(b: Vec<u8>, name: String) -> Option<Carried> {
        let read = || image::ImageReader::new(std::io::Cursor::new(&b)).with_guessed_format().ok();
        let (w, h) = read()?.into_dimensions().ok()?;
        let im = (w as u64 * h as u64 <= 120_000_000).then(|| read()?.decode().ok()).flatten().map(|i| {
            let mut px = if w.max(h) > 1600 { i.thumbnail(1600, 1600) } else { i }.into_rgba8();
            for p in px.pixels_mut() { p.0.swap(0, 2) }
            Arc::new(RenderImage::new(vec![image::Frame::new(px)]))
        });
        Some(Carried { bytes: Arc::new(b), name, tall: h as f32 / w.max(1) as f32, im })
    }
}

fn pen_edit(p: &Pen) -> Edit {
    Edit::Add { page: p.page, shape: if p.marker { Shape::Marker(p.strokes.clone()) } else { Shape::Ink(p.strokes.clone()) }, look: p.look, text: String::new() }
}

pub(super) fn style_of(m: &Mark) -> Option<Style> {
    Some(match m.kind.as_str() {
        "Highlight" => Style::Light,
        "Underline" | "StrikeOut" | "Squiggly" => Style::Under,
        "FreeText" => Style::Words,
        "Ink" => Style::Pen,
        "Square" | "Circle" | "Line" => Style::Shape,
        "Stamp" if m.restylable && m.color.is_some() => Style::Stamp,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Handle { Side((i8, i8)), End(usize) }

pub(super) fn handles(r: &Rect) -> [((i8, i8), Pt); 8] {
    let (cx, cy) = ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.);
    [((-1, -1), (r.x0, r.y0)), ((1, -1), (r.x1, r.y0)), ((-1, 1), (r.x0, r.y1)), ((1, 1), (r.x1, r.y1)), ((0, -1), (cx, r.y0)), ((0, 1), (cx, r.y1)), ((-1, 0), (r.x0, cy)), ((1, 0), (r.x1, cy))]
}

#[cfg(test)]
mod tests {
    use super::{Rect, hit_line, placed, sized, squared, turned};

    #[test]
    fn boxes_and_lines_as_they_are_dragged() {
        let r = Rect { x0: 10., y0: 10., x1: 30., y1: 20. };
        assert_eq!(sized(&r, (1, 1), (50., 40.), false), Rect { x0: 10., y0: 10., x1: 50., y1: 40. });
        // in proportion, whichever way it grew more
        assert_eq!(sized(&r, (1, 1), (50., 60.), true), Rect { x0: 10., y0: 10., x1: 110., y1: 60. });
        // past its other side it stops
        assert_eq!(sized(&r, (-1, 0), (90., 0.), false), Rect { x0: 24., ..r });
        assert_eq!(squared((0., 0.), (-10., 4.)), (-10., 10.));
        let t = turned((0., 0.), (10., 1.));
        assert!(t.1.abs() < 0.001 && (t.0 - 10.).abs() < 0.001);
        assert!(hit_line((0., 0.), (10., 0.), (5., 3.)) == 3. && hit_line((0., 0.), (10., 0.), (13., 4.)) == 5.);
        assert_eq!(placed(&[vec![(0., 0.), (1., 0.5)]], (100., 100.), 40.), vec![vec![(80., 90.), (120., 110.)]]);
    }
}
