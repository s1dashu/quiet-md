//! A phone's folder pages, laid out as an iOS list app lays them out (备忘录,
//! 文件): one 44pt bar (the drawer's button or 「‹」, then 显示 · 搜索 · … as a
//! folder page's header has them) over one scrolling column — a search field
//! that hides under the bar until the list is pulled down, a large title that
//! the bar takes over once it scrolls away, then the cards or rows. A row
//! swipes left for 置顶 / 删除, a long press lifts it over a menu with the
//! page's preview, and 新建 floats at the bottom right, under the thumb.
//!
//! Only `theme::compact` panes come here; every other window draws folder
//! pages as before (`folders.rs`, `folder_page.rs`).

 
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;
use crate::platform::{Haptic, haptic, system, text};
use crate::store::Entry;
use crate::design::color;
use crate::l10n::{display_title, tr};
use crate::theme::Theme;
use crate::ui::{icon, list_line, ui_text};
use gpui::prelude::FluentBuilder;

/// The bar's height (UINavigationBar's).
pub(crate) const BAR_H: f32 = 44.;
/// The search field's slot at the top of the column: 36pt and 8 under it.
pub(crate) const SEARCH_H: f32 = 44.;
/// The large title's slot: 34pt bold on a 41pt line, 8 under it.
pub(crate) const TITLE_H: f32 = 49.;
/// A list row: one line, as a single-line UITableView cell or Material list item (48pt at the default size).
const ROW_H: f32 = 48.;
/// A row at the reader's Dynamic Type size: its line grows, its padding does not.
pub(crate) fn row_h() -> f32 { ROW_H - 22. + text(22.) }
/// One swipe action's width: a glyph alone, as iOS Mail's (the row's icon and date stay in sight).
pub(crate) const ACTION_W: f32 = 60.;
/// The same in the drawer, whose rows are shorter.
pub(crate) const DRAWER_ACTION_W: f32 = 52.;
/// A row pulled past this share of its width deletes when let go.
pub(crate) const FULL: f32 = 0.6;
/// A settling swipe, the search field snapping, a menu fading in.
pub(crate) const SETTLE: Duration = Duration::from_millis(220);
pub(crate) const FAB: f32 = 56.;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action { Pin, Delete }

/// A row pulled left over its actions.
pub(crate) struct Swipe {
    pub(crate) id: String,
    /// How far the row is pulled, in points.
    pub(crate) x: f32,
    /// The finger is on it.
    pub(crate) drag: bool,
    /// After the finger lifts: (since, from, to).
    pub(crate) settle: Option<(Instant, f32, f32)>,
    /// The row is the drawer's (it goes with the drawer), and its width there.
    pub(crate) drawer: bool,
    pub(crate) width: f32,
    /// Let go past this, the row is deleted.
    pub(crate) full: f32,
    /// Points a second across, rightward positive, smoothed; and when it was last moved.
    pub(crate) vel: f32,
    pub(crate) last: Instant,
}

/// A long-pressed row, lifted over its menu.
pub(crate) struct Held {
    pub(crate) id: String,
    pub(crate) since: Instant,
    /// A drawer row's, a card's or a list row's press, the finger still down: moving it carries
    /// the drawer row (`sidebar_drag.rs`) or the card or row (`folder_card.rs`) instead.
    pub(crate) press: Option<Point<Pixels>>,
    pub(crate) card: bool,
}

#[derive(Default)]
pub struct Phone {
    pub(crate) scroll: ScrollHandle,
    /// The page the column last showed: a new one starts with its search field tucked away.
    pub(crate) shown: Option<String>,
    /// The search field snapping open or shut once the finger lifts: (since, from, to).
    pub(crate) snap: Option<(Instant, f32, f32)>,
    pub(crate) swipe: Option<Swipe>,
    pub(crate) held: Option<Held>,
    /// Each row's bounds, by entry, as last painted.
    pub(crate) rows: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// A phone's page was drawn in the last frame.
    pub(crate) paged: bool,
    /// The drawer following a finger, or settling after one let go or ☰ was tapped.
    pub(crate) drawer: Option<DrawerPull>,
}

/// The drawer part-way out: `x` of its width `w` showing (0 shut).
pub(crate) struct DrawerPull {
    pub(crate) x: f32,
    pub(crate) w: f32,
    pub(crate) drag: bool,
    /// Points a second across, rightward positive, smoothed; and when it was last moved.
    pub(crate) vel: f32,
    pub(crate) last: Instant,
    /// Let go: (since, from, to); at 0 it shuts.
    pub(crate) settle: Option<(Instant, f32, f32)>,
}

/// A let-go drawer faster than this (pt/s) goes the way it was flung, however far out.
pub(crate) const FLING: f32 = 400.;

/// A row let go at `x`, moving at `vel` (pt/s, rightward positive): whether it stays open over its
/// actions, `open` wide. A flick goes the way it was flung, however short (a quick one travels
/// 30 or 40 points and used to fall shut); else a third of the way is enough.
pub(crate) fn stays_open(x: f32, vel: f32, open: f32) -> bool {
    if open <= 0. { return false }
    if vel < -ROW_FLING { x > 0. } else if vel > ROW_FLING { false } else { x > open / 3. }
}
/// A let-go row faster than this (pt/s) was flung.
const ROW_FLING: f32 = 200.;

/// The swipe actions a row has, leftmost first (a folder pins as a page does). A top-level
/// folder's row and a file outside the library keep to their own menus.
pub(crate) fn actions(e: &Entry) -> &'static [Action] {
    if crate::shared_store::top_of_row(&e.id).is_some() || e.meta.local() { &[] }
    else { &[Action::Pin, Action::Delete] }
}

/// What a row's pan did: whether it was the row's, and a row pulled most of the way across and
/// let go, to be deleted (as a full swipe does on iOS).
#[derive(Default)]
pub(crate) struct Pan { pub taken: bool, pub delete: Option<String> }

impl Phone {
    /// Puts away the long-press card, a menu row on it having done its work.
    pub(crate) fn drop_held(&mut self) { self.held = None }

    /// The row under `at`, as last painted.
    pub(crate) fn row_at(&self, at: Point<Pixels>) -> Option<String> {
        self.rows.borrow().iter().find(|(_, b)| b.contains(&at)).map(|(id, _)| id.clone())
    }

    /// An open row settles shut. Returns whether to redraw.
    pub(crate) fn close_swipe(&mut self) -> bool {
        let Some(s) = self.swipe.as_mut().filter(|s| s.settle.is_none_or(|(_, _, to)| to != 0.)) else { return false };
        s.drag = false;
        s.settle = Some((Instant::now(), s.x, 0.));
        true
    }

    /// How far the drawer is out, of its width `w`: following a finger or settling, else all
    /// (`open`: the window's sidebar is) or nothing.
    pub(crate) fn drawer_out(&self, w: f32, open: bool) -> f32 {
        match &self.drawer { Some(d) => d.x.min(w), None => if open { w } else { 0. } }
    }

    /// ☰ and the scrim: the drawer slides out (`to_open`) or back from where it is rather than
    /// appearing. The window's sidebar is open while it moves (`tick` shuts it at the end).
    pub(crate) fn slide_drawer(&mut self, to_open: bool, w: f32, open: &mut bool) {
        let from = self.drawer_out(w, *open);
        *open = true;
        self.drawer = Some(DrawerPull { x: from, w, drag: false, vel: 0., last: Instant::now(), settle: Some((Instant::now(), from, if to_open { w } else { 0. })) });
    }

    /// A touch pan that pulls the drawer, `w` wide: out from a top-level folder's page (`page`: the
    /// pan started on its content, clear of the system's edge gestures), back over the open drawer
    /// (`open`: the window's sidebar). Only a pan clearly sideways, so the column's scroll and a
    /// row's press and carry keep theirs; none while the window has the list (`busy`: 批量管理, a
    /// rename). Returns whether the pan was the drawer's.
    pub(crate) fn drawer_pan(&mut self, ev: &ScrollEvent, page: bool, w: f32, open: &mut bool, busy: bool) -> bool {
        let d = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        match ev.touch_phase {
            TouchPhase::Started => {
                if self.drawer.as_ref().is_some_and(|d| d.settle.is_none()) || dx.abs() <= 2. * dy.abs() { return false }
                if self.swipe.is_some() || self.held.is_some() || busy { return false }
                let from = self.drawer_out(w, *open);
                let opening = page && !*open && dx > 0.;
                // over the open drawer only the drawer's listener, after its rows', takes a pan back
                let closing = !page && *open && dx < 0.;
                if !opening && !closing { return false }
                *open = true;
                self.drawer = Some(DrawerPull { x: (from + dx).clamp(0., w), w, drag: true, vel: 0., last: Instant::now(), settle: None });
                true
            }
            TouchPhase::Moved => {
                let Some(p) = self.drawer.as_mut().filter(|p| p.drag) else { return false };
                let dt = p.last.elapsed().as_secs_f32().max(0.004);
                p.vel = 0.6 * (dx / dt) + 0.4 * p.vel;
                p.last = Instant::now();
                p.x = (p.x + dx).clamp(0., p.w);
                true
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(p) = self.drawer.as_mut().filter(|p| p.drag) else { return false };
                p.drag = false;
                // a finger that stopped before lifting flung nothing
                let vel = if p.last.elapsed().as_secs_f32() > 0.1 { 0. } else { p.vel };
                let open = if vel > FLING { true } else if vel < -FLING { false } else { p.x > p.w / 2. };
                p.settle = Some((Instant::now(), p.x, if open { p.w } else { 0. }));
                true
            }
        }
    }

    /// A touch pan over the list, before the column scrolls: a sideways one pulls the row under it
    /// over its actions. `row`: the row the pan started on and its width (None: not on a row);
    /// `drawer`: the sidebar's rows; `busy`: the window has the list (批量管理, a rename);
    /// `actions`: a row's, by id (`actions`). Returns whether it was the row's, and redraws.
    pub(crate) fn pan(&mut self, ev: &ScrollEvent, row: Option<(String, f32)>, drawer: bool, busy: bool, actions: impl Fn(&str) -> &'static [Action]) -> Pan {
        let taken = |taken| Pan { taken, delete: None };
        if ev.source != ScrollSource::Touch { return taken(false) }
        let d = ev.delta.pixel_delta(px(20.));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        match ev.touch_phase {
            TouchPhase::Started => {
                self.snap = None;
                // A pan anywhere else puts an open row back.
                if self.swipe.as_ref().is_some_and(|s| Some(&s.id) != row.as_ref().map(|r| &r.0)) { self.close_swipe(); }
                if dx.abs() <= dy.abs() { return taken(false) }
                let Some((id, width)) = row else { return taken(false) };
                let n = actions(&id).len() as f32;
                if busy || n == 0. { return taken(false) }
                let from = self.swipe.as_ref().filter(|s| s.id == id).map_or(0., |s| s.x);
                // Opening only: a row at rest does not follow a finger going right.
                if from == 0. && dx > 0. { return taken(false) }
                // Let go past `full` it deletes: most of the way across, and clear of the open actions.
                let full = (width * FULL).max(n * if drawer { DRAWER_ACTION_W } else { ACTION_W } + 48.);
                // A quick flick may be this one step and the lifting: its speed is taken from it (about two frames).
                self.swipe = Some(Swipe { id, x: (from - dx).clamp(0., width), drag: true, settle: None, drawer, width, full, vel: dx / 0.03, last: Instant::now() });
                taken(true)
            }
            TouchPhase::Moved => {
                let Some(s) = self.swipe.as_mut().filter(|s| s.drag && s.drawer == drawer) else { return taken(self.swipe.as_ref().is_some_and(|s| s.drawer == drawer) && dx.abs() > dy.abs()) };
                let was = s.x;
                let dt = s.last.elapsed().as_secs_f32().max(0.004);
                s.vel = 0.6 * (dx / dt) + 0.4 * s.vel;
                s.last = Instant::now();
                s.x = (s.x - dx).clamp(0., s.width);
                // Past this the release deletes: a tick as the finger crosses it, either way.
                let full = s.full;
                if (was > full) != (s.x > full) { haptic(Haptic::Light); }
                taken(true)
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(s) = self.swipe.as_mut().filter(|s| s.drag && s.drawer == drawer) else { return taken(false) };
                s.drag = false;
                // The finger's last step comes with its lifting; one that stopped first flung nothing.
                s.x = (s.x - dx).clamp(0., s.width);
                let vel = if s.last.elapsed().as_secs_f32() > 0.1 { 0. } else { s.vel };
                let acts = actions(&s.id);
                let open = acts.len() as f32 * if drawer { DRAWER_ACTION_W } else { ACTION_W };
                // Pulled most of the way across: the last action (删除), as a full swipe does on iOS.
                if s.x > s.full && acts.last() == Some(&Action::Delete) {
                    s.settle = Some((Instant::now(), s.x, 0.));
                    let id = s.id.clone();
                    self.close_swipe();
                    return Pan { taken: true, delete: Some(id) }
                }
                s.settle = Some((Instant::now(), s.x, if stays_open(s.x, vel, open) { open } else { 0. }));
                taken(true)
            }
        }
    }

    /// A long press lifting row or card `id` over its menu; `at`: where the finger is, to carry
    /// it when it moves on (None: the menu only); `card`: a card's or a list row's, not the drawer's.
    pub(crate) fn hold(&mut self, id: &str, at: Option<Point<Pixels>>, card: bool) {
        self.held = Some(Held { id: id.to_string(), since: Instant::now(), press: at, card });
    }

    /// The rest of that long press. `Ok(id)`: the finger has moved off, the menu is gone and the
    /// row is to be picked up (redraw); otherwise whether the press is still the menu's.
    pub(crate) fn held_moved(&mut self, ev: &LongPressEvent) -> Result<String, bool> {
        let Some(h) = self.held.as_mut() else { return Err(false) };
        let Some(at) = h.press else { return Err(false) };
        match ev.phase {
            TouchPhase::Moved => {
                let d = ev.position - at;
                if f32::from(d.x).hypot(f32::from(d.y)) < 10. { return Err(true) }
                Ok(self.held.take().unwrap().id)
            }
            TouchPhase::Started => Err(true),
            // Let go where it was pressed: the menu stays.
            TouchPhase::Ended | TouchPhase::Cancelled => { h.press = None; Err(true) }
        }
    }

    /// How far a row is pulled over its actions.
    /// `drawer`: the drawer's row of `id`, else the list's (the two show the same page).
    pub(crate) fn swiped(&self, id: &str, drawer: bool) -> f32 { self.swipe.as_ref().filter(|s| s.id == id && s.drawer == drawer).map_or(0., |s| s.x) }

    /// Each frame: a let-go row settles; the drawer's goes with the drawer (`open`: the window's
    /// sidebar, shut once the drawer has settled shut).
    pub(crate) fn tick(&mut self, open: &mut bool, window: &mut Window) {
        sheet_tick();
        self.paged = false;
        if let Some(d) = self.drawer.as_mut() && let Some(a) = d.settle {
            let (x, moving) = settle(a);
            d.x = x;
            if moving { window.request_animation_frame(); } else {
                if a.2 == 0. { *open = false; }
                self.drawer = None;
            }
        }
        // The drawer's row goes with the drawer; a list's, when the drawer comes over it.
        if self.swipe.as_ref().is_some_and(|s| s.drawer != *open) { self.swipe = None; }
        let Some(s) = self.swipe.as_mut() else { return };
        if let Some(a) = s.settle {
            let (x, moving) = settle(a);
            s.x = x;
            if moving { window.request_animation_frame(); } else { s.settle = None; if x == 0. { self.swipe = None; } }
        }
    }

    /// A tap on the status bar: the column goes to its large title; from there, on to the search field.
    pub(crate) fn to_top(&mut self) {
        let y = -f32::from(self.scroll.offset().y);
        self.snap = Some((Instant::now(), y, if y > SEARCH_H { SEARCH_H } else { 0. }));
    }
}

/// The actions behind a pulled row: `x` wide at its right end; `full`: where a let-go deletes
/// (past it 删除 alone, across the row). `act`: an action's tap, for the row.
pub(crate) fn swipe_strip(e: &Entry, x: f32, full: f32, act: Rc<dyn Fn(&str, Action, &mut Window, &mut App)>) -> Div {
    let actions = actions(e);
    let full = x > full && actions.last() == Some(&Action::Delete);
    let mut strip = div().absolute().top_0().bottom_0().right_0().w(px(x)).flex().overflow_hidden();
    for a in actions {
        let (glyph, label, bg) = match a {
            Action::Pin => (if e.meta.pinned { "pin-off" } else { "pin" }, if e.meta.pinned { tr("取消置顶", "Unpin") } else { tr("置顶", "Pin") }, Theme::pinned()),
            Action::Delete => ("bin", tr("删除", "Delete"), Theme::danger()),
        };
        let (id, a, act) = (e.id.clone(), *a, act.clone());
        // A full swipe: 删除 alone, across the row.
        if full && a != Action::Delete { continue }
        strip = strip.child(div().id(SharedString::from(format!("phone-act-{label}-{}", e.id))).flex_1().min_w_0().h_full().overflow_hidden().bg(bg).occlude()
            .flex().flex_col().items_center().justify_center().gap(px(3.))
            // glyphs alone (the label names it for scripts)
            .child(icon(glyph, 22., white()).flex_none())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| { cx.stop_propagation(); act(&id, a, window, cx) }));
    }
    strip
}

/// Where a row was painted, for `Phone::row_at` and a carried card's aim.
fn record(rows: &Rc<RefCell<HashMap<String, Bounds<Pixels>>>>, id: &str) -> impl IntoElement {
    let (rec, key) = (rows.clone(), id.to_string());
    canvas(move |b, _, _| { rec.borrow_mut().insert(key.clone(), b); }, |_, _, _, _| {}).absolute().inset_0()
}

/// What a list row shows beside its title: a folder's count of `n`, a page's date.
pub(crate) fn row_aux(e: &Entry, n: usize) -> String {
    if e.meta.folder.is_some() && e.note.is_none() { crate::localized_count!(n, "{} 项", "{} item", "{} items", n) }
    else { crate::ui::format_visit(if e.meta.modified > 0 { e.meta.modified } else { e.meta.created }) }
}

/// Horizontal padding on a phone's list rows (`row`) and top bar (`bar`), kept equal on both sides.
pub(crate) const ROW_PAD_X: f32 = 16.;
pub(crate) const BAR_PAD_X: f32 = crate::sidebar::TOUCH_BUTTON_X;

impl Phone {
    /// A list row carried away: its place an empty row, as on a folder page's list. `aim`: what a
    /// carried card aims at (and flies back to).
    pub(crate) fn row_gap(&self, id: &str, aim: AnyElement) -> AnyElement {
        div().relative().h(px(row_h())).flex_none().bg(Theme::fill_hover()).child(aim).child(record(&self.rows, id)).into_any_element()
    }

    /// A list row: the title alone on the row's left; what tells rows apart (`aux`: a folder's
    /// count, a page's date) at its right end, small and faint, before a folder's › (#643; the
    /// group's 「列表辅助信息影响阅读」). `x`: pulled over `strip`; `over`: a carried card is over
    /// it; `aim`: what a carried card aims at; `tap`: its tap (an open row's closes it).
    pub(crate) fn row(&self, e: &Entry, aux: String, last: bool, over: bool, aim: AnyElement, strip: Option<Div>, tap: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
        let folder = e.meta.folder.is_some() && e.note.is_none();
        let x = self.swiped(&e.id, false);
        // Pulled, the row gives up its right end to the actions, its date or count moving left with it.
        let face = div().id(SharedString::from(format!("phone-row-{}", e.id))).relative().mr(px(x)).h(px(row_h())).pl(px(ROW_PAD_X)).flex().items_center()
            .bg(if over { Theme::sidebar_drop() } else { Theme::bg_body() }).active(|s| s.bg(Theme::fill_hover()))
            .child(crate::folder_page::entry_icon(e))
            .child(div().flex_1().min_w_0().h_full().pr(px(ROW_PAD_X)).flex().items_center().when(!last, |d| d.border_b_1().border_color(list_line()))
                .child(div().flex_1().min_w_0().text_size(px(text(17.))).line_height(px(text(22.))).text_color(Theme::text()).truncate().child(ui_text(display_title(&e.title))))
                .when(e.meta.pinned, |d| d.child(icon("pin-filled", 14., Theme::pinned()).ml(px(8.)).flex_none()))
                .child(div().ml(px(8.)).flex_none().text_size(px(text(13.))).line_height(px(text(18.))).text_color(Theme::text_placeholder()).child(aux))
                .when(folder, |d| d.child(icon("chevron-right", 16., color::muted_foreground()).ml(px(6.)).flex_none())))
            .on_click(tap);
        div().relative().h(px(row_h())).flex_none().overflow_hidden()
            .child(record(&self.rows, &e.id))
            // a carried card or row is aimed at this (and flies back here)
            .child(aim)
            .children(strip.filter(|_| x > 0.))
            .child(face).into_any_element()
    }

    /// A folder's page newly shown starts under its search field, as a pushed list does on iOS;
    /// the field's snap moves the column. Returns how far the column is scrolled and how much of
    /// the bar's title shows (it takes the title over as the large one's baseline passes under it).
    pub(crate) fn begin_page(&mut self, folder: &str, window: &mut Window) -> (f32, f32) {
        let scroll = self.scroll.clone();
        if self.shown.as_deref() != Some(folder) {
            self.shown = Some(folder.to_string());
            scroll.set_offset(point(px(0.), px(-SEARCH_H)));
            self.snap = None;
            self.swipe = None;
        }
        if let Some(a) = self.snap {
            let (y, moving) = settle(a);
            scroll.set_offset(point(px(0.), px(-y)));
            if moving { window.request_animation_frame(); } else { self.snap = None; }
        }
        self.rows.borrow_mut().clear();
        self.paged = true;
        let y = -f32::from(scroll.offset().y);
        (y, ((y - SEARCH_H - 28.) / 10.).clamp(0., 1.))
    }

    /// A finger lifted off the column: the search field, left half-open, settles open or shut.
    pub(crate) fn scrolled(&mut self, ev: &ScrollEvent) {
        if ev.source == ScrollSource::Touch && matches!(ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let y = -f32::from(self.scroll.offset().y);
            if y > 0. && y < SEARCH_H { self.snap = Some((Instant::now(), y, if y < SEARCH_H / 2. { 0. } else { SEARCH_H })); }
        }
    }
}

/// A phone's cards, two to a row, `vw` the window's width; `y` how far the column is scrolled
/// and `view_h` how much of it shows: only the rows in or beside it are built (`card`: an entry's,
/// at a width and height), the rest keep their room. Returns them and their height.
pub(crate) fn cards(entries: &[Entry], y: f32, view_h: f32, vw: f32, mut card: impl FnMut(&Entry, f32, f32) -> AnyElement) -> (Div, f32) {
    const COLS: usize = 2;
    let mixed = entries.iter().any(|e| e.meta.folder.is_some() && e.note.is_none());
    let gap = if mixed { 20. } else { 14. };
    let col_w = (vw - 32. - gap * (COLS - 1) as f32) / COLS as f32;
    // a folder's card is a document's size, its tab inside it (`folder_page.rs`)
    let card_h = (col_w * 1.2).round();
    let row_h = card_h + gap;
    let rows = entries.len().div_ceil(COLS);
    let first = (((y - SEARCH_H - TITLE_H - 8.) / row_h).floor() as isize - 1).max(0) as usize;
    let last = (first + (view_h / row_h).ceil() as usize + 2).min(rows);
    let mut grid = div().relative().flex_none().pt(px(8.)).px(px(16.)).child(div().h(px(first as f32 * row_h)));
    for row in first..last {
        let mut line = div().h(px(row_h)).pb(px(gap)).flex().gap(px(gap));
        for e in &entries[row * COLS..((row + 1) * COLS).min(entries.len())] {
            line = line.child(div().relative().w(px(col_w)).h(px(card_h)).flex_none().child(card(e, col_w, card_h)));
        }
        grid = grid.child(line);
    }
    (grid.child(div().h(px((rows - last) as f32 * row_h))), 8. + rows as f32 * row_h)
}

/// The bar: `lead` at the left, the title centred once the large one has scrolled
/// under it (`shown` 0 to 1), `trail` at the right.
pub(crate) fn bar(lead: AnyElement, title: String, shown: f32, trail: Vec<AnyElement>, vw: f32) -> Div {
    div().relative().h(px(BAR_H)).flex_none().flex().items_center().pl(px(BAR_PAD_X)).pr(px(BAR_PAD_X))
        .child(div().absolute().top_0().bottom_0().left(px(96.)).w(px(vw - 192.)).flex().items_center().justify_center().opacity(shown)
            .child(div().truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text()).child(ui_text(title))))
        .child(lead).child(div().flex_1()).children(trail)
        // The hairline under the bar once the list runs beneath it.
        .child(div().absolute().left_0().right_0().bottom_0().h(px(0.5)).bg(list_line()).opacity(shown))
}

/// The column's top: the search field (`search`: its tap), then the large title.
pub(crate) fn column_top(title: String, search: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> [Div; 2] {
    [div().h(px(SEARCH_H)).flex_none().px(px(16.))
        .child(div().id("phone-search").h(px(36.)).px(px(8.)).flex().items_center().gap(px(6.)).rounded(px(crate::design::R)).bg(color::muted()).active(|s| s.opacity(0.6))
            .child(icon("search", 17., color::muted_foreground()).flex_none())
            .child(div().text_size(px(17.)).text_color(color::muted_foreground()).child(tr("搜索", "Search")))
            .on_click(search)),
     div().h(px(TITLE_H)).flex_none().px(px(16.)).text_size(px(34.)).line_height(px(41.)).font_weight(FontWeight::BOLD).text_color(color::foreground()).truncate()
        .child(ui_text(title))]
}

/// 新建, floating under the thumb: one tap, what to make (`tap`); `track`: where scripts and the
/// menu find it.
pub(crate) fn new_button(bottom: f32, track: AnyElement, tap: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    div().id("phone-new").absolute().right(px(20.)).bottom(px(bottom.max(12.) + 12.)).size(px(FAB)).rounded_full()
        .bg(color::primary()).shadow(crate::design::shadow::popover()).flex().items_center().justify_center().active(|s| s.opacity(0.7))
        .child(icon("plus", 26., color::primary_foreground()))
        .child(track)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |ev, window, cx| { haptic(Haptic::Light); tap(ev, window, cx) })
}

/// The long-pressed row's preview: a folder's row (`n` in it), or a page's first screen in
/// miniature (`thumb`), as much as `room` leaves; `tap` opens it.
pub(crate) fn held_preview(e: &Entry, n: usize, vw: f32, room: f32, thumb: impl FnOnce(f32) -> AnyElement, tap: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
    if e.meta.folder.is_some() && e.note.is_none() {
        div().id("phone-held-preview").w(px(vw - 32.)).h(px(row_h() + 12.)).px(px(16.)).flex().items_center().rounded(px(14.)).bg(Theme::bg_body()).shadow(crate::design::shadow::popover())
            .child(crate::folder_page::entry_icon(e))
            .child(div().flex_1().min_w_0()
                .child(div().text_size(px(text(17.))).line_height(px(text(22.))).text_color(Theme::text()).truncate().child(ui_text(display_title(&e.title))))
                .child(div().text_size(px(text(13.))).line_height(px(text(18.))).text_color(Theme::text_caption()).child(crate::localized_count!(n, "{} 项", "{} item", "{} items", n))))
    } else {
        // up to a card 5:6 at most of the width
        let w = (vw - 96.).min(300.);
        let h = (w * 1.2).min(room).max(120.);
        div().id("phone-held-preview").w(px(w)).h(px(h)).rounded(px(18.)).overflow_hidden().bg(Theme::bg_body()).shadow(crate::design::shadow::popover())
            .child(thumb(18.))
    }.occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(tap)
}

impl Phone {
    /// The long-pressed row over a dimmed page: `preview` and its menu (`rows`) underneath, fading
    /// in; `follow`: the press's listener while the finger is down; `shut`: the scrim's tap.
    pub(crate) fn held_layer(&self, preview: impl IntoElement, rows: Vec<AnyElement>, follow: Option<AnyElement>, window: &mut Window, shut: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) -> Option<AnyElement> {
        let held = self.held.as_ref()?;
        let t = if system().reduce_motion { 1. } else { (held.since.elapsed().as_secs_f32() / SETTLE.as_secs_f32()).min(1.) };
        if t < 1. { window.request_animation_frame(); }
        let vp = window.viewport_size();
        let insets = window.insets();
        let (top, bottom) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom));
        let menu = div().id("phone-held-menu").w(px(250.)).py(px(6.)).px(px(6.)).rounded(px(14.)).bg(color::popover()).shadow(crate::design::shadow::popover()).occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(rows);
        Some(deferred(anchored().position(point(px(0.), px(0.))).child(
            div().id("phone-held").relative().w(vp.width).h(vp.height).pt(px(top + 16.)).pb(px(bottom + 16.)).px(px(16.)).flex().flex_col().justify_center().gap(px(12.)).opacity(ease(t))
                .child(div().id("phone-held-scrim").absolute().inset_0().bg(black().opacity(0.28)).occlude().on_mouse_down(MouseButton::Left, shut))
                .children(follow).child(preview).child(menu))).with_priority(crate::design::layer::MENU).into_any_element())
    }
}

/// The room the long-press layer leaves its preview: the window's height less the safe areas,
/// the menu of `rows` and their gaps.
pub(crate) fn held_room(rows: usize, window: &Window) -> f32 {
    let insets = window.insets();
    let menu_h = rows as f32 * crate::design::T.tool_h + 16.;
    f32::from(window.viewport_size().height) - f32::from(insets.safe_area.top) - f32::from(insets.safe_area.bottom) - menu_h - 12. - 32.
}

pub(crate) fn ease(t: f32) -> f32 { 1. - (1. - t).powi(3) }

/// `(value now, still moving)` of a `(since, from, to)` animation.
pub(crate) fn settle((t0, from, to): (Instant, f32, f32)) -> (f32, bool) {
    // Reduce Motion: there at once.
    if system().reduce_motion { return (to, false) }
    let t = (t0.elapsed().as_secs_f32() / SETTLE.as_secs_f32()).min(1.);
    (from + (to - from) * ease(t), t < 1.)
}

/// A phone's bottom sheet (`settings::phone_sheet`), as `UISheetPresentationController`
/// keeps one: it slides up, its grabber drags it between half the screen and all of
/// it (a sheet as tall as its rows has the one size), and pulled down it goes away.
/// One sheet shows at a time, so one state, on the UI thread.
#[derive(Default)]
struct Sheet {
    id: &'static str,
    /// A tall sheet at its full height rather than half.
    full: bool,
    /// How far the finger (or the slide in and out) has it below its resting place; negative: above.
    pull: f32,
    drag: bool,
    settle: Option<(Instant, f32, f32)>,
    /// Sliding out: closed once it has.
    leaving: bool,
    /// Drawn in the window's last frame (`sheet_tick`): a sheet closed by one of its rows is forgotten.
    drawn: bool,
}

thread_local! { static SHEET: RefCell<Sheet> = RefCell::new(Sheet::default()); }

/// What `phone_sheet` draws this frame.
pub(crate) struct SheetFrame { pub full: bool, pub pull: f32, pub gone: bool }

/// Advances sheet `id` by a frame. `keyboard`: up, which takes a tall sheet to its full height.
pub(crate) fn sheet_frame(id: &'static str, keyboard: bool, window: &Window) -> SheetFrame {
    SHEET.with_borrow_mut(|s| {
        // Newly shown: it slides up from the bottom edge.
        if s.id != id { *s = Sheet { id, pull: 360., settle: Some((Instant::now(), 360., 0.)), ..Default::default() }; }
        s.drawn = true;
        if keyboard && !s.full { s.full = true; }
        let mut gone = false;
        if let Some(a) = s.settle {
            let (v, moving) = settle(a);
            s.pull = v;
            if moving { window.request_animation_frame(); } else { s.settle = None; gone = s.leaving; }
        }
        if gone { *s = Sheet::default(); }
        SheetFrame { full: s.full, pull: s.pull, gone }
    })
}

/// Each frame of the window, before its sheets are drawn: one not drawn last frame is gone.
pub(crate) fn sheet_tick() { SHEET.with_borrow_mut(|s| if !std::mem::take(&mut s.drawn) && !s.id.is_empty() { *s = Sheet::default(); }) }

/// No sheet shows any more (closed some other way): the next one slides in afresh.
pub(crate) fn sheet_closed(id: &'static str) { SHEET.with_borrow_mut(|s| if s.id == id { *s = Sheet::default(); }) }

/// A finger panning the sheet's grabber and title. `tall`: it has the two sizes;
/// `half`: how far below the full height the half one rests; `height`: the sheet's own.
/// Returns whether to redraw.
pub(crate) fn sheet_pan(id: &'static str, ev: &ScrollEvent, tall: bool, half: f32, height: f32) -> bool {
    if ev.source != ScrollSource::Touch { return false }
    let dy = f32::from(ev.delta.pixel_delta(px(20.)).y);
    SHEET.with_borrow_mut(|s| {
        if s.id != id || s.leaving { return false }
        match ev.touch_phase {
            TouchPhase::Started => { s.drag = true; s.settle = None; s.pull += dy; }
            TouchPhase::Moved if s.drag => s.pull += dy,
            TouchPhase::Moved => return false,
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if !std::mem::take(&mut s.drag) { return false }
                let now = Instant::now();
                // Where it rests from here: its other size, away, or back.
                if tall && s.full && s.pull > 60. && s.pull < half + 80. {
                    (s.full, s.pull) = (false, s.pull - half);
                    haptic(Haptic::Selection);
                } else if tall && !s.full && s.pull < -40. {
                    (s.full, s.pull) = (true, s.pull + half);
                    haptic(Haptic::Selection);
                } else if s.pull > 80. {
                    s.leaving = true;
                    s.settle = Some((now, s.pull, height));
                    return true;
                }
                s.settle = Some((now, s.pull, 0.));
            }
        }
        // It stretches a little past its top, no more.
        let floor = if tall && !s.full { -half } else { 0. };
        if s.pull < floor { s.pull = floor - (floor - s.pull).min(24.) * 0.5; }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::{stays_open, ACTION_W};

    #[test]
    fn a_row_stays_open_after_a_flick_or_a_third_of_the_way() {
        let open = 2. * ACTION_W;
        // dragged slowly and let go
        assert!(stays_open(45., 0., open) && !stays_open(30., 0., open));
        // flicked left: open however short; flicked back: shut however far out
        assert!(stays_open(20., -600., open) && !stays_open(110., 600., open));
        assert!(!stays_open(0., -600., open), "not pulled at all");
        assert!(!stays_open(80., -600., 0.), "a row with no actions");
    }
}
