//! 卡片墙: a folder shown as a wall of cards, each card one Markdown file in it. What marks the
//! folder is in the library's index (`Meta::wall`); the files carry nothing, so the Finder, the
//! `quiet` CLI and an older version see an ordinary folder. The first card is always blank with the
//! caret in it. At rest a card is drawn from its text (`folder_page::thumb_block`); the blank one and
//! the one being edited are whole editors (`writing.rs`). The window makes the wall, tells it the
//! folder it shows, and does what it asks (`WallEvent`).
mod layout;
mod writing;

use crate::design::motion::Spring;
use crate::design::{alpha, color, shadow};
use crate::editor::keymap::{MoveDown, Paste, ToggleTodo};
use crate::folder_page::cards::{CardAct, CardEnv};
use crate::folder_page::{Thumb, ThumbContent, thumb_block, thumb_blocks};
use crate::l10n::tr;
use crate::model::{Block, BlockKind, Document};
use crate::shared_store::SharedStore;
use crate::page_order::{NEWEST, Order, SortSpec};
use crate::shell::OpenIn;
use crate::store::Entry;
use crate::theme::Theme;
use crate::folder_page::bs as bs;
use gpui::{prelude::FluentBuilder, *};
use rustc_hash::FxHashMap;
use std::rc::Rc;
use writing::Writing;

/// The names people see, in one place.
pub(crate) fn wall_label() -> &'static str { tr("卡片笔记夹", "Card Folder") }
pub(crate) fn untitled_wall() -> &'static str { tr("未命名卡片笔记夹", "Untitled Card Folder") }

/// A card's least width; the columns stretch to fill the page.
const CARD_W: f32 = 232.;
const GAP: f32 = 14.;
const SIDE: f32 = 22.;
const TOP: f32 = 6.;
const PAD_X: f32 = 20.;
const PAD_Y: f32 = 18.;
/// The blank card before anything is written.
const BLANK_H: f32 = 160.;
/// The room the blank card's hint takes under its text.
const HINT_ROOM: f32 = 20.;
/// The least a written card is: three lines, so one with a few words is still a card, not a strip
/// (the maintainer, 2026-12-27). One of a picture alone is as tall as the picture.
const CARD_H: f32 = 104.;
/// A card in 宫格, the blank one too, `tall` times as high as it is wide, up to a height that a few
/// wide columns don't outgrow. What doesn't fit fades out at rest and scrolls inside while it is written.
fn cell_h(w: f32, tall: f32) -> f32 { (w * tall).min(400.).round() }
/// The foot of the blank cell, kept clear of its text for the hint.
const CELL_HINT: f32 = 32.;
/// A card's text at most, 16 lines, so one long note never takes a column to itself; the rest
/// shows when it is opened.
const FOLD: f32 = 16. * 24.;
/// Folded only when that hides a few lines, not one.
const FOLD_ROOM: f32 = 50.;
/// Text on the wall, and on the one card shown large.
const TEXT: f32 = 15.;
const BIG_TEXT: f32 = 17.;
const BIG_W: f32 = 560.;
const BIG_X: f32 = 44.;
const BIG_Y: f32 = 36.;
/// The editor is drawn this much taller than its card, which clips it: a new line then fits before
/// the card has grown, so the text never scrolls inside.
const SLACK: f32 = 600.;
/// Faces read from disk at a time, and kept.
const READ: usize = 24;
const FACES: usize = 600;

pub(crate) enum WallEvent {
    Open(String, OpenIn),
    Relative(String, OpenIn),
    Link(String, OpenIn),
    File(std::path::PathBuf),
    /// Cards were made or dropped: the library's lists are read again.
    Listed,
    Saved(Box<crate::table::NoteSaved>),
    Failed(String),
    Delete(Vec<String>),
}
impl EventEmitter<WallEvent> for CardWall {}

/// A card at rest: its text as drawn.
struct Face { modified: u64, thumb: Thumb, used: u64 }

/// A card's height at a width, and whether it was laid out or only guessed from its text.
#[derive(Clone, Copy)]
struct High { modified: u64, w: f32, h: f32, measured: bool }

pub(crate) struct CardWall {
    store: SharedStore,
    pub(crate) focus: FocusHandle,
    folder: String,
    /// The card being written is shown large.
    big: bool,
    blank: Option<Writing>,
    edit: Option<Writing>,
    /// The cards at rest, in `sort`'s order, and what they were listed from.
    cards: Rc<Vec<Entry>>,
    from: (u64, Option<String>, Option<String>),
    sort: SortSpec,
    /// 宫格: every card one size, this many times as high as wide.
    grid: Option<f32>,
    /// Where the blank card and the one opened were drawn, for files dragged over them.
    spots: Rc<std::cell::Cell<[Option<Bounds<Pixels>>; 2]>>,
    /// Files are over the blank card.
    files_over: bool,
    /// Cards made here this session, in order: two within a second keep it.
    made: FxHashMap<String, u64>,
    env: Option<CardEnv>,
    width: f32,
    /// The card just put away and its text: drawn from it at once.
    fresh: Option<(String, Document)>,
    faces: FxHashMap<String, Face>,
    heights: FxHashMap<String, High>,
    reading: Option<Task<()>>,
    failed: FxHashMap<String, u64>,
    springs: FxHashMap<String, Spring<4>>,
    last: Option<web_time::Instant>,
    laid: Vec<(String, [f32; 4])>,
    scroll: ScrollHandle,
    bar: Rc<crate::design::ScrollBar>,
    cursor: Option<String>,
    /// Only the cards with this tag.
    filter: Option<String>,
    /// The caret is kept in sight on the next frames.
    follow: bool,
    /// The width and size the cards were last written at, and the frames still to draw since they
    /// changed: the editor learns its width from the frame before, its rows' heights from the one after.
    size: (bool, u32, u8),
    /// The editor takes the keyboard on the next frame; where its card was clicked.
    grab: bool,
    click: Option<Point<Pixels>>,
    tick: u64,
}

/// `f` with text drawn at `size`: the editor and a card at rest alike, so opening one moves nothing.
fn at_size<R>(size: f32, f: impl FnOnce() -> R) -> R {
    let k = size / crate::themes::with_card_text(None, crate::editor_theme::body_size).max(1.);
    crate::themes::with_card_text(Some(k), || bs::with_scale(1., f))
}

/// Its child laid out and drawn with the document's type at a size (`at_size`).
struct Sized(AnyElement, f32);
impl Element for Sized {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (at_size(self.1, || self.0.request_layout(window, cx)), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        at_size(self.1, || { self.0.prepaint(window, cx); })
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        at_size(self.1, || self.0.paint(window, cx))
    }
}

/// The page under the cards (the maintainer, 2026-12-27): the tab strip's light grey over it, the
/// cards white on it; in the dark blacker than a page, so they still stand out. Not the window's
/// glass: over a whole page the desktop shows through too strongly to read on.
pub(crate) fn ground() -> Hsla { if crate::theme::dark() { Theme::bg_body().blend(alpha(gpui::black(), 0.3)) } else { Theme::bg_overlay() } }
/// A card's own colour.
fn paper() -> Hsla { color::card() }

/// A card's corner: a folder page's card's.
const RADIUS: f32 = 32.;
/// Far enough in from a card's edges for a square corner to lie within its round one.
const FOOT: f32 = 10.;
/// The ring round a card under the pointer, or being written on.
const RING: f32 = 3.;

/// A card as a folder page draws one (`folder_page::cards`), on its own `paper`: a hairline and
/// the faintest lift. `ring`: always there, else only under the pointer (in `group`).
fn sheet_of(group: &'static str, ring: Option<Hsla>, inside: AnyElement) -> Div {
    div().size_full().relative()
        .child(div().absolute().left(px(6.)).right(px(6.)).top(px(10.)).bottom_0().rounded(px(RADIUS * 0.6)).shadow(shadow::sheet()))
        .child(crate::ui::squircle_surface(RADIUS, paper()).size_full().overflow_hidden().child(inside))
        .child(crate::ui::squircle_outline(RADIUS, 0.5, Theme::line_sheet()))
        .child(div().absolute().left(px(-RING)).right(px(-RING)).top(px(-RING)).bottom(px(-RING))
            .when(ring.is_none(), |d| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
            .child(crate::ui::squircle_outline(RADIUS + RING, RING, ring.unwrap_or_else(Theme::ring_sheet))))
}

/// A page of text, written on the wall; a board, a database or a folder put in it opens as anywhere.
fn is_card(e: &Entry) -> bool { e.meta.folder.is_none() && e.meta.kind.is_doc() && !e.meta.read_only_file() }

/// How tall a card is likely to be, from its plain text: until it is laid out.
fn guess(body: &str, w: f32) -> f32 {
    let room = (w - PAD_X * 2.).max(40.);
    let mut h = 0.;
    for l in body.lines().filter(|l| !l.trim().is_empty()) {
        let run: f32 = l.chars().map(|c| if c.is_ascii() { TEXT * 0.52 } else { TEXT }).sum();
        h += (run / room).ceil() * 24. + 6.;
        if h > FOLD + FOLD_ROOM { return FOLD + PAD_Y * 2. }
    }
    (h.max(25.) + PAD_Y * 2.).max(CARD_H)
}

/// The card `key` points to from `at`: the nearest the way it points, those in line first.
fn step(laid: &[(String, [f32; 4])], at: Option<&str>, key: &str) -> Option<String> {
    let Some(cur) = at.and_then(|a| laid.iter().find(|c| c.0 == a)) else { return laid.iter().min_by(|a, b| (a.1[1], a.1[0]).partial_cmp(&(b.1[1], b.1[0])).unwrap_or(std::cmp::Ordering::Equal)).map(|c| c.0.clone()) };
    let r = cur.1;
    let score = |t: &[f32; 4]| -> Option<f32> {
        let (dx, dy) = (t[0] - r[0], t[1] - r[1]);
        let same_col = dx.abs() < r[2] / 2.;
        match key {
            "up" if same_col && dy < 0. => Some(-dy),
            "down" if same_col && dy > 0. => Some(dy),
            // the next column's card level with this one's top
            "left" if dx < -r[2] / 2. => Some(-dx * 100. + level(r[1], t)),
            "right" if dx > r[2] / 2. => Some(dx * 100. + level(r[1], t)),
            _ => None,
        }
    };
    fn level(y: f32, t: &[f32; 4]) -> f32 { let y = y + 20.; if y < t[1] { t[1] - y } else { (y - t[1] - t[3]).max(0.) } }
    laid.iter().filter_map(|c| score(&c.1).map(|s| (s, &c.0))).min_by(|a, b| a.0.total_cmp(&b.0)).map(|c| c.1.clone())
}

impl CardWall {
    pub(crate) fn new(store: SharedStore, cx: &mut Context<Self>) -> Self {
        CardWall {
            store, focus: cx.focus_handle().tab_stop(true), folder: String::new(), big: false, blank: None, edit: None, cards: Default::default(), from: (u64::MAX, None, None),
            sort: NEWEST, grid: None, spots: Default::default(), files_over: false, made: Default::default(), env: None, width: 0., fresh: None, faces: Default::default(), heights: Default::default(), reading: None, failed: Default::default(),
            springs: Default::default(), last: None, laid: vec![], scroll: ScrollHandle::new(), bar: Rc::new(crate::design::ScrollBar::corners(0., crate::design::scroll::WINDOW_R)), cursor: None, filter: None,
            follow: false, size: (false, 0, 0), grab: false, click: None, tick: 0,
        }
    }

    pub(crate) fn folder(&self) -> &str { &self.folder }

    /// Wall `folder` is come to: its blank card has the caret.
    pub(crate) fn arrive(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.leave(cx);
        self.turn_to(folder);
        (self.big, self.grab) = (false, true);
        cx.notify();
    }

    /// The caret in the blank card (the wall's "+").
    pub(crate) fn to_blank(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        (self.filter, self.cursor, self.grab) = (None, None, true);
        cx.notify();
    }

    /// A press beside the cards, the page's header too: the caret nowhere (the maintainer, 2026-12-27).
    /// The card opened is put away; what is on the blank one stays there, ⌘↩ makes it a card. The
    /// arrows and Enter still work.
    pub(crate) fn blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.big { return }
        self.put_away(false, cx);
        self.save(true, cx);
        (self.cursor, self.grab) = (None, false);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The keys left where they are for now: the wall's name is being typed.
    pub(crate) fn wait(&mut self) { self.grab = false; }

    fn turn_to(&mut self, folder: &str) {
        if self.folder == folder { return }
        self.folder = folder.to_string();
        self.from = (u64::MAX, None, None);
        self.cards = Default::default();
        self.springs.clear();
        self.laid.clear();
        (self.cursor, self.filter, self.last) = (None, None, None);
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// The page is left: both cards put away. False: one could not be written, and stays.
    pub(crate) fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        let ok = self.settle(cx);
        if ok { self.big = false; }
        ok
    }

    /// Both cards put away, the wall still shown. False: one could not be written.
    fn settle(&mut self, cx: &mut Context<Self>) -> bool {
        self.put_away(false, cx);
        let was = self.blank_rect();
        if let Some(id) = self.put_away(true, cx) { self.landed(id, was); }
        cx.notify();
        self.edit.is_none() && self.blank.is_none()
    }

    /// The new card starts where it was written.
    fn landed(&mut self, id: String, from: [f32; 4]) {
        self.made.insert(id.clone(), self.made.len() as u64 + 1);
        self.springs.insert(id, Spring::new(from));
    }

    fn blank_rect(&self) -> [f32; 4] { [0., 0., self.columns().1, self.blank_h()] }
    fn blank_h(&self) -> f32 { if let Some(tall) = self.grid { return cell_h(self.columns().1, tall) } self.blank.as_ref().map_or(BLANK_H, |b| (b.h + HINT_ROOM).max(BLANK_H)) }
    fn columns(&self) -> (usize, f32) { crate::masonry::layout::columns((self.width - SIDE * 2.).max(120.), CARD_W, GAP) }

    /// ⌘↩: this card put away, the next blank one under the caret.
    fn next(&mut self, cx: &mut Context<Self>) {
        if [&self.blank, &self.edit].into_iter().flatten().any(|w| w.editor.read(cx).composing()) { return }
        if !self.settle(cx) { return }
        (self.big, self.grab, self.filter, self.cursor) = (false, true, None, None);
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// Esc: the card put away; from the large one, back to the wall; with nothing written, among the cards.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.big { (self.big, self.grab) = (false, true); return }
        let at = self.edit.as_ref().or(self.blank.as_ref()).and_then(|w| w.id.clone());
        self.settle(cx);
        self.cursor = at.filter(|id| self.store.file_path(id).is_some()).or_else(|| step(&self.laid, None, "down"));
        window.focus(&self.focus, cx);
    }

    fn open_at(&mut self, id: &str, click: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.as_ref().is_some_and(|e| e.id.as_deref() == Some(id)) { return }
        self.settle(cx);
        if self.edit.is_some() { return }
        let Some(mut w) = self.open_card(id, window, cx) else { return };
        w.h = self.laid.iter().find(|c| c.0 == id).map_or(BLANK_H, |c| c.1[3]);
        self.edit = Some(w);
        (self.cursor, self.grab, self.click) = (Some(id.to_string()), true, click);
        cx.notify();
    }

    /// The card in `id`, or the one being written, shown large.
    fn enlarge(&mut self, cx: &mut Context<Self>) { (self.big, self.grab) = (true, true); cx.notify(); }

    /// The nth to-do of card `id` ticked where it lies.
    fn tick_todo(&mut self, id: &str, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        fn nth(blocks: &[Block], n: &mut usize) -> Option<crate::model::BlockId> {
            blocks.iter().find_map(|b| {
                if matches!(b.kind, BlockKind::Todo { .. }) { if *n == 0 { return Some(b.id) } *n -= 1; }
                nth(&b.children, n)
            })
        }
        let Some(mut w) = self.open_card(id, window, cx) else { return };
        w.editor.update(cx, |e, _| { let mut n = n; if let Some(b) = nth(&e.core.doc.blocks, &mut n) { e.core.checkpoint(fdl_core::editor::core::EditKind::Other); e.core.toggle_todo(b); } });
        w.dirty = true;
        let was = self.edit.replace(w);
        self.put_away(false, cx);
        self.edit = was;
        cx.notify();
    }

    /// What the page shows this frame: the wall's entries, the window's side of a card.
    pub(crate) fn show(&mut self, entries: &Rc<Vec<Entry>>, sort: SortSpec, grid: Option<f32>, env: CardEnv, width: f32) {
        if self.grid != grid {
            self.grid = grid;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        if self.sort != sort {
            self.sort = sort;
            self.from.0 = u64::MAX;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        let from = (env.entries.generation(), self.blank.as_ref().and_then(|b| b.id.clone()), self.filter.clone());
        if self.from != from {
            let mut cards: Vec<Entry> = entries.iter().filter(|e| Some(&e.id) != from.1.as_ref() && self.filter.as_ref().is_none_or(|t| has_tag(e, t))).cloned().collect();
            // newest first is by the second, then as they were made here; the others as any list's
            let order = Order { field: sort.field, dir: sort.dir, folders_first: false };
            if sort != NEWEST { cards.sort_by(|a, b| order.cmp(a, b)); }
            else { cards.sort_by(|a, b| b.meta.created.cmp(&a.meta.created).then_with(|| self.made.get(&b.id).cmp(&self.made.get(&a.id))).then_with(|| b.id.cmp(&a.id))); }
            self.cards = Rc::new(cards);
            self.from = from;
        }
        (self.env, self.width) = (Some(env), width);
    }

    fn face_of(&self, doc: &Document, modified: u64) -> Face {
        let mut blocks = doc.blocks.clone();
        while blocks.last().is_some_and(|b| b.kind == BlockKind::Text && b.text.text.trim().is_empty() && b.children.is_empty()) { blocks.pop(); }
        let (mut eqnos, mut grids, mut budget) = (Default::default(), Default::default(), 40);
        let numbers = crate::editor::equation_numbers(doc);
        let blocks = thumb_blocks(&blocks, &mut budget, 0, &numbers, &mut eqnos, &mut grids);
        Face { modified, thumb: Rc::new(ThumbContent { blocks, eqnos, grids, has_subpages: false, tables: vec![], listed: (0, 0), boxes: Default::default(), #[cfg(any(target_os = "macos", windows, target_os = "linux"))] cover: None }), used: self.tick }
    }

    /// The faces of `want` read off the main thread, a batch at a time.
    fn read(&mut self, want: Vec<(String, u64)>, cx: &mut Context<Self>) {
        if self.reading.is_some() || want.is_empty() { return }
        let jobs: Vec<_> = want.into_iter().take(READ).map(|(id, m)| { let job = self.store.preview_load(&id); (id, m, job) }).collect();
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = cx.background_executor().spawn(async move { jobs.into_iter().map(|(id, m, job)| (id, m, job.map(|j| j.run()))).collect::<Vec<_>>() }).await;
            let _ = this.update(cx, |w, cx| {
                for (id, modified, read) in read {
                    let doc = match read { Some(r) => r.and_then(|r| w.store.finish_preview(&id, r)), None => w.store.load(&id) };
                    match doc {
                        Ok(d) => { let f = w.face_of(&d, modified); w.faces.insert(id, f); }
                        Err(e) => { log::warn!("卡片读不出 {id}: {e:#}"); w.failed.insert(id, modified); }
                    }
                }
                if w.faces.len() > FACES {
                    let mut used: Vec<u64> = w.faces.values().map(|f| f.used).collect();
                    used.sort_unstable();
                    let old = used[used.len() - FACES * 3 / 4];
                    w.faces.retain(|_, f| f.used >= old);
                }
                w.reading = None;
                cx.notify();
            });
        }));
    }

    /// A card's inside at rest.
    fn inside(&self, e: &Entry, w: f32) -> Option<AnyElement> {
        if !is_card(e) {
            return Some(div().w(px(w)).px(px(PAD_X)).py(px(PAD_Y)).flex().items_center().child(crate::folder_page::entry_icon(e))
                .child(div().min_w_0().text_size(px(TEXT)).line_height(px(25.)).text_color(color::foreground()).truncate().child(crate::l10n::display_title(&e.title))).into_any_element())
        }
        let f = self.faces.get(&e.id)?;
        Some(at_size(TEXT, || {
            let mut d = div().w(px(w)).px(px(PAD_X)).py(px(PAD_Y)).flex().flex_col();
            for (b, mt) in f.thumb.blocks.iter().zip(crate::editor::render::card_gaps(&f.thumb.blocks)) {
                d = d.child(div().flex_none().w_full().mt(px(mt)).child(thumb_block(b, 0, None, false, &f.thumb)));
            }
            // (its runs are coloured when it is laid out)
            Sized(d.into_any_element(), TEXT).into_any_element()
        }))
    }

    /// The card being written, `h` tall as its box is now.
    fn sheet(&self, first: bool, w: f32, h: f32, big: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let wr = if first { self.blank.as_ref() } else { self.edit.as_ref() }?;
        let (editor, was, weak) = (wr.editor.clone(), wr.h, cx.weak_entity());
        // all of it in sight: drawn taller and clipped; a large one too tall for the window scrolls inside
        let whole = wr.h <= h + 0.5;
        Some(div().relative().w(px(w)).h(px(h)).overflow_hidden()
            .child(div().absolute().top_0().left_0().w(px(w)).h(px(if whole { h + SLACK } else { h })).child(Sized(editor.clone().into_any_element(), if big { BIG_TEXT } else { TEXT })))
            .child(canvas(|_, _, _| {}, move |_, _, window, cx| {
                let Some(now) = editor.read(cx).card_height() else { return };
                if (now - was).abs() < 0.5 { return }
                window.on_next_frame(move |_, cx| { let _ = weak.update(cx, |t, cx| {
                    if let Some(w) = t.writing(first) { w.h = now; }
                    cx.notify();
                }); });
            }).absolute().size_0())
            .into_any_element())
    }

    /// The caret of the card being written kept in sight as the card grows.
    fn keep_caret(&mut self, window: &Window, cx: &App) {
        let Some(w) = self.edit.as_ref().or(self.blank.as_ref()).filter(|w| !self.big && w.editor.read(cx).focus.is_focused(window)) else { return };
        let Some((top, bottom)) = w.editor.read(cx).caret_y() else { return };
        let (vp, o) = (self.scroll.bounds(), self.scroll.offset());
        let (lo, hi) = (f32::from(vp.top()) + 12., f32::from(vp.bottom()) - 28.);
        let by = if bottom > hi { hi - bottom } else if top < lo { lo - top } else { 0. };
        if by != 0. { self.scroll.set_offset(point(o.x, (o.y + px(by)).min(px(0.)))); }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) { return }
        let m = ev.keystroke.modifiers;
        if m.control || m.alt || m.platform { return }
        match ev.keystroke.key.as_str() {
            k @ ("up" | "down" | "left" | "right") => {
                match step(&self.laid, self.cursor.as_deref(), k) {
                    Some(id) => { self.show_card(&id); self.cursor = Some(id); }
                    // over the first card of a column: the blank one
                    None if k == "up" => { self.cursor = None; self.grab = true; self.scroll.set_offset(point(px(0.), px(0.))); }
                    None => {}
                }
            }
            "enter" => match self.cursor.clone() { Some(id) => self.click_card(&id, None, Modifiers::default(), window, cx), None => self.grab = true },
            "space" => if let Some(id) = self.cursor.clone() { self.open_at(&id, None, window, cx); if self.edit.is_some() { self.enlarge(cx); } },
            "backspace" | "delete" => if let Some(id) = self.cursor.clone() {
                self.cursor = step(&self.laid, Some(&id), "down").or_else(|| step(&self.laid, Some(&id), "up"));
                cx.emit(WallEvent::Delete(vec![id]));
            },
            "escape" => { self.cursor = None; self.grab = true; }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn show_card(&self, id: &str) {
        let Some((_, r)) = self.laid.iter().find(|c| c.0 == id) else { return };
        let (h, o) = (f32::from(self.scroll.bounds().size.height), self.scroll.offset());
        let top = -f32::from(o.y);
        let to = if r[1] < top { r[1] } else if r[1] + r[3] + TOP + GAP > top + h { (r[1] + r[3] + TOP + GAP - h).min(r[1]) } else { return };
        self.scroll.set_offset(point(o.x, px(-to)));
    }

    fn click_card(&mut self, id: &str, at: Option<Point<Pixels>>, modifiers: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else { return };
        let Some(e) = self.cards.iter().find(|e| e.id == id) else { return };
        let page = is_card(e);
        if !page || modifiers.platform || modifiers.control || env.batch.read(cx).on() {
            let (id, folder) = (id.to_string(), e.meta.folder.is_some());
            return window.defer(cx, move |window, cx| (env.to)(CardAct::Click { id, modifiers, folder, double: false }, window, cx));
        }
        self.open_at(id, at, window, cx);
    }

    fn card(&self, e: &Entry, i: usize, p: [f32; 4], full: f32, env: &CardEnv, inside: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let [x, y, w, h] = p;
        let paper = paper();
        let folded = full > h + 1. && if self.grid.is_some() { !self.pictures_only(&e.id) } else { full > FOLD + PAD_Y * 2. + FOLD_ROOM };
        let picked = self.cursor.as_deref() == Some(&e.id);
        let on = picked || env.menu.as_ref().is_some_and(|m| m.0 == e.id);
        let (id, id2, id3, id4) = (e.id.clone(), e.id.clone(), e.id.clone(), e.id.clone());
        let (arm, menu) = (env.to.clone(), env.to.clone());
        let clear = { let mut c = paper; c.a = 0.; c };
        let ring = on.then(|| if picked { color::ring() } else { Theme::ring_sheet() });
        // a clip is square: what runs over ends within the round corners, a picture with its margin
        let foot = if folded { FOOT } else if full > h + 1. { PAD_Y } else { 0. };
        let inside = div().absolute().top_0().left_0().right_0().bottom(px(foot)).overflow_hidden().child(inside)
            .when(folded, |d| d.child(div().absolute().left(px(FOOT)).right(px(FOOT)).bottom_0().h(px(64.)).bg(linear_gradient(180., linear_color_stop(clear, 0.), linear_color_stop(paper, 0.8)))));
        div().id(("wall-card", i)).group("wall-card").absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).cursor(CursorStyle::IBeam)
            .child(sheet_of("wall-card", ring, inside.into_any_element()))
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| { cx.stop_propagation(); arm(CardAct::Arm(id.clone(), ev.position), window, cx) })
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| { cx.stop_propagation(); menu(CardAct::Menu(id2.clone(), ev.position), window, cx) })
            .on_click(cx.listener(move |t, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 { return }
                if let Some(n) = t.todo_at(&id3, ev.position()) { return t.tick_todo(&id3, n, window, cx) }
                t.click_card(&id3, Some(ev.position()), ev.modifiers(), window, cx)
            }))
            .children(self.check(&id4, e, env, cx))
            .into_any_element()
    }

    fn pictures_only(&self, id: &str) -> bool { self.faces.get(id).is_some_and(|f| !f.thumb.blocks.is_empty() && f.thumb.blocks.iter().all(|b| matches!(b.kind, BlockKind::Image { .. }))) }

    fn check(&self, _: &str, e: &Entry, env: &CardEnv, cx: &App) -> Option<AnyElement> {
        Some(div().absolute().top(px(8.)).right(px(8.)).child(env.batch.read(cx).card_check(e)?).into_any_element())
    }

    /// The to-do whose box is at `p` on card `id` at rest, counted from the card's first.
    fn todo_at(&self, id: &str, p: Point<Pixels>) -> Option<usize> {
        fn nth(blocks: &[Block], id: crate::model::BlockId, n: &mut usize) -> bool {
            blocks.iter().any(|b| b.id == id || { if matches!(b.kind, BlockKind::Todo { .. }) { *n += 1; } nth(&b.children, id, n) })
        }
        let thumb = &self.faces.get(id)?.thumb;
        let hit = thumb.boxes.borrow().iter().find(|(_, b)| b.dilate(px(4.)).contains(&p)).map(|(id, _)| *id)?;
        let mut n = 0;
        nth(&thumb.blocks, hit, &mut n).then_some(n)
    }

    fn wall(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(env) = self.env.clone() else { return div().into_any_element() };
        let (cols, col_w) = self.columns();
        let cards = self.cards.clone();
        let editing = self.edit.as_ref().filter(|_| !self.big).and_then(|e| e.id.clone());
        // ---- heights: laid out once a card's text is here and it is near the view, guessed before
        if let Some((id, doc)) = self.fresh.take() {
            let modified = cards.iter().find(|e| e.id == id).map(|e| e.meta.modified);
            match modified { Some(m) => { let f = self.face_of(&doc, m); self.faces.insert(id, f); } None => self.fresh = Some((id, doc)) }
        }
        let vp = self.scroll.bounds();
        let view_h = if vp.size.height > px(0.) { f32::from(vp.size.height) } else { f32::from(window.viewport_size().height) };
        let top = -f32::from(self.scroll.offset().y) - TOP;
        let first = self.blank_h();
        let near = |r: &[f32; 4]| r[1] + r[3] >= top - view_h && r[1] <= top + view_h * 2.;
        let mut placed;
        let mut rounds = 0;
        loop {
            let hs: Vec<f32> = cards.iter().map(|e| {
                if editing.as_ref() == Some(&e.id) { return self.edit.as_ref().map_or(BLANK_H, |w| w.h.max(CARD_H)) }
                let (m, k) = (e.meta.modified, self.heights.get(&e.id));
                // a card changed keeps its height until its new text is laid out
                let h = k.filter(|k| k.w == col_w && (k.measured || k.modified == m)).copied().unwrap_or_else(|| {
                    let h = High { modified: m, w: col_w, h: guess(&e.body, col_w), measured: false };
                    self.heights.insert(e.id.clone(), h);
                    h
                }).h;
                if h > FOLD + PAD_Y * 2. + FOLD_ROOM { FOLD + PAD_Y * 2. } else { h }
            }).collect();
            placed = if self.grid.is_some() { layout::grid(cards.len(), first, cols, col_w, GAP) } else { layout::rows(&hs, first, BLANK_H, cols, col_w, GAP) };
            let mut more = false;
            for (e, r) in cards.iter().zip(&placed.rects) {
                if !near(r) || self.heights.get(&e.id).is_some_and(|k| k.measured && k.modified == e.meta.modified && k.w == col_w) { continue }
                if self.faces.get(&e.id).is_none_or(|f| f.modified != e.meta.modified) && is_card(e) { continue }
                let Some(mut el) = self.inside(e, col_w) else { continue };
                let h = f32::from(el.layout_as_root(size(AvailableSpace::Definite(px(col_w)), AvailableSpace::MinContent), window, cx).height);
                let h = if is_card(e) && !self.pictures_only(&e.id) { h.max(CARD_H) } else { h };
                self.heights.insert(e.id.clone(), High { modified: e.meta.modified, w: col_w, h, measured: true });
                more = true;
            }
            rounds += 1;
            if !more || rounds > 3 { break }
        }
        // the first card in view stays where it is when those over it turn out taller
        if top > first && self.laid.len() == cards.len() && let Some((i, old)) = self.laid.iter().enumerate().find(|(i, (id, r))| r[1] + r[3] > top && *id == cards[*i].id) {
            let by = placed.rects[i][1] - old.1[1];
            if by != 0. && editing.is_none() {
                let o = self.scroll.offset();
                self.scroll.set_offset(point(o.x, o.y - px(by)));
                for s in self.springs.values_mut() { s.p[1] += by; }
            }
        }
        // ---- the springs that carry them
        let now = crate::design::motion::now();
        let dt = self.last.map_or(0., |t| now.duration_since(t).as_secs_f32()).min(1. / 30.);
        self.last = Some(now);
        self.tick += 1;
        let still = !crate::design::motion::on() || self.laid.first().is_some_and(|c| (c.1[2] - col_w).abs() > 0.1 && c.1[0] == 0.);
        let old: FxHashMap<String, [f32; 4]> = std::mem::take(&mut self.laid).into_iter().collect();
        self.laid = cards.iter().zip(&placed.rects).map(|(e, r)| (e.id.clone(), *r)).collect();
        let (mut moving, mut want, mut els) = (false, vec![], vec![]);
        let mut seen: rustc_hash::FxHashSet<String> = Default::default();
        let mut boxes = vec![];
        for (i, (e, t)) in cards.iter().zip(&placed.rects).enumerate() {
            if !near(t) && !self.springs.get(&e.id).is_some_and(|s| near(&s.p)) { continue }
            let from = old.get(&e.id).filter(|o| (o[1] - t[1]).abs() < view_h * 1.5).copied().unwrap_or(*t);
            let s = self.springs.entry(e.id.clone()).or_insert_with(|| Spring::new(from));
            s.target = *t;
            if still { s.p = *t; s.v = [0.; 4]; }
            // what is being written grows with its text at once
            if editing.as_ref() == Some(&e.id) { s.p[3] = t[3]; s.v[3] = 0.; }
            moving |= s.step(dt);
            seen.insert(e.id.clone());
            boxes.push((i, s.p));
        }
        self.springs.retain(|k, _| seen.contains(k));
        for (i, p) in boxes {
            let e = &cards[i];
            if let Some(f) = self.faces.get_mut(&e.id) { f.used = self.tick; }
            let doc = is_card(e);
            if doc && self.faces.get(&e.id).is_none_or(|f| f.modified != e.meta.modified) && self.failed.get(&e.id) != Some(&e.meta.modified) { want.push((e.id.clone(), e.meta.modified)); }
            if editing.as_ref() == Some(&e.id) {
                let Some(sheet) = self.sheet(false, p[2], p[3], false, cx) else { continue };
                els.push(self.writing_box(false, p, sheet, window, cx));
                continue
            }
            let full = self.heights.get(&e.id).map_or(0., |k| k.h);
            let inside = self.inside(e, p[2]).unwrap_or_else(|| div().into_any_element());
            els.push(self.card(e, i, p, full, &env, inside, cx));
        }
        self.read(want, cx);
        if moving { window.request_animation_frame(); }
        let blank = (!self.big || self.edit.is_some()).then(|| self.sheet(true, col_w, if self.grid.is_some() { first - CELL_HINT } else { first }, false, cx)).flatten()
            .map(|s| self.writing_box(true, [0., 0., col_w, first], s, window, cx));
        let area = div().relative().w_full().h(px(placed.height)).flex_none().children(els).children(blank);
        let filter = self.filter.clone().map(|t| div().flex_none().px(px(SIDE)).pb(px(8.)).flex().child(
            div().id("wall-filter").h(px(26.)).px(px(10.)).rounded_full().bg(color::card()).shadow(shadow::frame()).flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(color::foreground()).cursor_pointer()
                .child(t).child(crate::ui::icon("x", 12., color::muted_foreground()))
                .on_click(cx.listener(|w, _, _, cx| { w.filter = None; cx.notify(); }))));
        div().size_full().flex().flex_col().children(filter).child(div().relative().flex_1().min_h_0()
            .child(div().id("card-wall").size_full().overflow_y_scroll().track_scroll(&self.scroll)
                .child(div().flex().flex_col().px(px(SIDE)).pt(px(TOP)).pb(px(48.)).child(area)))
            .child(self.bar.render(&self.scroll))).into_any_element()
    }

    /// The card being written, on the wall: the ring says where the keyboard is.
    fn writing_box(&self, first: bool, p: [f32; 4], sheet: AnyElement, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let on = self.writing_focused(first, window, cx);
        div().id(if first { "wall-blank" } else { "wall-writing" }).group("wall-writing").absolute().left(px(p[0])).top(px(p[1])).w(px(p[2])).h(px(p[3])).cursor(CursorStyle::IBeam)
            .child(self.spot(first))
            // the blank card has no file until there is something to put beside it: made as files are let go on it
            .when(first, |d| d
                .on_drag_move(cx.listener(|t, ev: &DragMoveEvent<ExternalPaths>, _, _| t.files_over = ev.bounds.contains(&ev.event.position)))
                .capture_any_mouse_up(cx.listener(|t, _, _, cx| if std::mem::take(&mut t.files_over) && cx.has_active_drag() { t.ensure_file(cx) })))
            .child(sheet_of("wall-writing", on.then(Theme::ring_sheet), sheet))
            // how it is saved (the maintainer, 2026-12-27: a hint, not a button)
            .when(first, |d| d.child(div().absolute().right(px(PAD_X)).bottom(px(12.)).text_size(px(12.)).line_height(px(16.)).text_color(color::muted_foreground())
                .child(format!("{} {}", if cfg!(target_os = "macos") { "⌘↩" } else { "Ctrl+Enter" }, tr("保存", "Save")))))
            .on_mouse_down(MouseButton::Left, cx.listener(move |t, _, _, cx| {
                cx.stop_propagation();
                if first && t.edit.is_some() { t.put_away(false, cx); }
                if !t.grab { t.cursor = None; }
                cx.notify();
            }))
            .into_any_element()
    }

    fn spot(&self, first: bool) -> impl IntoElement + use<> {
        let spots = self.spots.clone();
        canvas(move |b, _, _| { let mut s = spots.get(); s[if first { 0 } else { 1 }] = Some(b); spots.set(s); }, |_, _, _, _| {}).absolute().inset_0()
    }

    /// The card being written at `at` (the blank one: true): files let go there go into its text.
    pub(crate) fn writing_at(&self, at: Point<Pixels>) -> Option<bool> {
        if !self.scroll.bounds().contains(&at) { return None }
        let s = self.spots.get();
        [(true, s[0]), (false, s[1])].into_iter().find(|(_, b)| b.is_some_and(|b| b.contains(&at))).map(|c| c.0)
    }

    fn writing_focused(&self, first: bool, window: &Window, cx: &App) -> bool {
        let w = if first { &self.blank } else { &self.edit };
        w.as_ref().is_some_and(|w| w.editor.read(cx).focus.is_focused(window))
    }

    /// The one card, large, over a plain ground.
    fn large(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = self.edit.is_none();
        let room = window.viewport_size();
        let w = BIG_W.min(self.width - 48.);
        let h = self.writing(first)?.h.clamp(220., (f32::from(room.height) - 140.).max(220.));
        let sheet = self.sheet(first, w, h, true, cx)?;
        let card = div().id("wall-large").w(px(w)).h(px(h)).rounded(px(24.)).bg(paper()).shadow(shadow::popover()).overflow_hidden().child(sheet)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let hint = div().mt(px(14.)).text_size(px(12.)).line_height(px(18.)).text_color(alpha(color::muted_foreground(), 0.9)).child(tr("Esc 放回去", "Esc puts it back"));
        Some(div().id("wall-large-ground").absolute().inset_0().occlude().bg(ground()).flex().flex_col().items_center().justify_center().child(card).child(hint)
            .on_mouse_down(MouseButton::Left, cx.listener(|t, _, window, cx| { cx.stop_propagation(); t.escape(window, cx) }))
            .into_any_element())
    }
}

fn has_tag(e: &Entry, tag: &str) -> bool { let t = tag.trim_start_matches('#'); e.tags.iter().any(|x| { let x = x.trim_start_matches('#'); x == t || x.strip_prefix(t).is_some_and(|r| r.starts_with('/')) }) }

impl Render for CardWall {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = !self.folder.is_empty() && self.env.is_some();
        if !shown { return div().into_any_element() }
        if self.blank.is_none() && self.store.lock_of(&self.folder).is_none() { let b = self.new_blank(window, cx); self.blank = Some(b); }
        let (px_, py) = if self.big { (BIG_X, BIG_Y) } else { (PAD_X, PAD_Y) };
        let large_first = self.edit.is_none();
        for (first, w) in [(true, &self.blank), (false, &self.edit)] {
            let Some(w) = w else { continue };
            let (x, y) = if self.big && first == large_first { (px_, py) } else { (PAD_X, PAD_Y) };
            w.editor.update(cx, |e, _| e.become_card(x, y));
        }
        let width = self.columns().1.to_bits();
        if (self.size.0, self.size.1) != (self.big, width) { self.size = (self.big, width, 4); }
        if self.size.2 > 0 { self.size.2 -= 1; window.request_animation_frame(); }
        let at = self.edit.as_ref().or(self.blank.as_ref()).map(|w| w.editor.clone());
        if self.grab && let Some(ed) = &at {
            self.grab = false;
            let f = ed.read(cx).focus.clone();
            window.focus(&f, cx);
            // opened with a click, the caret is about to be where the pointer is: nothing to scroll to
            self.follow = self.click.is_none();
        }
        if let Some(p) = self.click && let Some(ed) = &at {
            // its text has been drawn once: the caret goes where the card was clicked
            if ed.update(cx, |e, cx| e.caret_at(p, cx)) { self.click = None; } else { window.request_animation_frame(); }
        }
        if self.follow { self.follow = false; self.keep_caret(window, cx); let weak = cx.weak_entity(); window.on_next_frame(move |window, cx| { let _ = weak.update(cx, |t, cx| { t.keep_caret(window, cx); cx.notify(); }); }); }
        self.spots.set([None; 2]);
        let wall = self.wall(window, cx);
        let large = self.big.then(|| self.large(window, cx)).flatten();
        div().key_context("CardWall").track_focus(&self.focus).size_full().relative()
            .on_key_down(cx.listener(Self::on_key))
            // a picture pasted on the blank card goes beside its file
            .capture_action(cx.listener(|t, _: &Paste, window, cx| {
                if t.writing_focused(true, window, cx) { t.ensure_file(cx); }
                cx.propagate();
            }))
            .capture_action(cx.listener(|t, _: &ToggleTodo, _, cx| { cx.stop_propagation(); t.next(cx) }))
            .capture_action(cx.listener(|t, _: &MoveDown, window, cx| {
                // from the blank card with nothing on it: among the cards
                if t.big || t.edit.is_some() || t.blank.as_ref().is_none_or(|b| b.id.is_some() || b.editor.read(cx).composing()) || t.laid.is_empty() || !t.writing_focused(true, window, cx) { return cx.propagate() }
                cx.stop_propagation();
                t.escape(window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|t, _, window, cx| t.blur(window, cx)))
            .child(wall)
            .children(large)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn arrows_go_to_the_card_beside() {
        let c = |id: &str, x: f32, y: f32, h: f32| (id.to_string(), [x, y, 100., h]);
        let laid = [c("a", 0., 100., 50.), c("b", 0., 160., 80.), c("c", 110., 0., 170.), c("d", 110., 180., 50.)];
        assert_eq!(step(&laid, None, "down").as_deref(), Some("c"));
        assert_eq!(step(&laid, Some("a"), "down").as_deref(), Some("b"));
        assert_eq!(step(&laid, Some("a"), "up"), None);
        assert_eq!(step(&laid, Some("a"), "right").as_deref(), Some("c"));
        assert_eq!(step(&laid, Some("b"), "right").as_deref(), Some("d"));
        assert_eq!(step(&laid, Some("d"), "left").as_deref(), Some("b"));
    }
}
