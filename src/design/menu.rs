//! Menus and popovers (shadcn's `DropdownMenu` / `Popover`): the floating surface, its rows, labels
//! and separators.
//!
//! ```ignore
//! Popover::new("row-menu").menu().min_w(px(180.))
//!     .child(MenuItem::new("rename").icon("pen-line").label("重命名").on_click(…))
//!     .child(MenuSeparator::new())
//!     .child(MenuItem::new("delete").icon("bin").label("删除").destructive(true))
//! ```
//!
//! A menu's rows sit `PAD` in from every side; code that places a submenu beside a row adds up
//! `PAD`, `ROW_H` and `SEP_H` rather than measuring.

use super::base::{element, icon, label, under};
use super::{G, color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A menu's padding (p-1), all round.
/// shadcn's `sideOffset`: a button's menu hangs this far below the button.
pub const SIDE_OFFSET: f32 = 4.;
/// The window margin a menu keeps (`snap_to_window_with_margin`): Base UI's `collisionPadding`,
/// 5 on every positioner (`MenuPositioner`, `PopoverPositioner`, `TooltipPositioner`).
pub const EDGE: f32 = 5.;
/// Where a row's submenu goes off its menu's edge (`beside`'s `gap`): shadcn's
/// `DropdownMenuSubContent` hangs off the row (`sideOffset=0`), which is `PAD` in from the edge, so
/// the submenu covers that much of its menu.
pub const SUB_GAP: f32 = -PAD;
/// How far a submenu's top sits above its row's (`alignOffset=-3`): its first row 1 below the row
/// that opened it.
pub const SUB_RISE: f32 = 3.;
/// Where a context menu hangs off the pointer that opened it (`ContextMenuContent` `side="right"
/// align="start" alignOffset=4`): its top-left 4 below the pointer.
pub fn at_pointer(p: Point<Pixels>) -> Point<Pixels> { p + point(px(0.), px(4.)) }

/// How a button's menu lines up with it: its left edge on the button's, its right edge, or its
/// middle (a `Popover`'s default, `align="center"`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align { Start, End, Center }

/// Where the menu of the button measured at `b` goes, as GPUI Kit's `Popup` and shadcn's DropdownMenu
/// place it: `SIDE_OFFSET` under the button, lined up by `align`; the point, and the corner of the menu
/// `anchored` puts on it. Only the button's bounds count, never the pointer, so a click anywhere on the
/// button opens the menu in one place and the menu never covers it. Below unless it doesn't fit there:
/// a menu `menu_h` tall goes above when it fits there, else to the side with more room; without its
/// height, above only when below is short (under 160) and above is longer. Whichever side, `room` caps
/// the menu to what is there and `Popover::fit` scrolls the rest.
pub fn hang(b: Bounds<Pixels>, align: Align, menu_h: Option<f32>) -> (Point<Pixels>, Anchor) {
    let vh = viewport();
    let x = match align { Align::Start => b.left(), Align::End => b.right(), Align::Center => b.center().x };
    let below = f32::from(vh - b.bottom()) - SIDE_OFFSET - EDGE;
    let above = f32::from(b.top()) - INSETS.with(|i| i.get()).0 - SIDE_OFFSET - EDGE;
    let up = match menu_h { Some(h) => h > below && (h <= above || above > below), None => below < 160. && above > below };
    let corner = match (up, align) {
        (false, Align::Start) => Anchor::TopLeft, (false, Align::End) => Anchor::TopRight, (false, Align::Center) => Anchor::TopCenter,
        (true, Align::Start) => Anchor::BottomLeft, (true, Align::End) => Anchor::BottomRight, (true, Align::Center) => Anchor::BottomCenter,
    };
    (point(x, if up { b.top() - px(SIDE_OFFSET) } else { b.bottom() + px(SIDE_OFFSET) }), corner)
}

/// Where a row's submenu goes (Radix's `DropdownMenuSubContent`: side right, align start, and its
/// collision handling): its top-left `gap` off the top-right of `menu`, the menu's span across with
/// the submenu's top as its top (height 0); when it overflows the window there and fits better on
/// the other side, `gap` off the menu's left edge instead (`left` starts on the left, flipping
/// right). Up and down, and across when neither side fits, it is kept `EDGE` inside the window.
/// The caller sets the position mode and the child (`beside_in` does both for a submenu drawn in
/// its menu's parent).
pub fn beside(menu: Bounds<Pixels>, gap: f32, left: bool) -> Anchored {
    let (corner, anchor, dx) = if left { (Anchor::TopLeft, Anchor::TopRight, -gap) } else { (Anchor::TopRight, Anchor::TopLeft, gap) };
    anchored().attach(menu, corner).anchor(anchor).offset(point(px(dx), px(0.))).snap_to_window_with_margin(margin())
}

/// `beside` for the submenu of the row painted at `row` (`record_row`), as Base UI's
/// `Menu.SubmenuTrigger` places shadcn's `DropdownMenuSubContent` (`sideOffset=0`, `alignOffset=-3`):
/// off the edge of the row's menu (`SUB_GAP`), its top `SUB_RISE` above the row's, so its first row
/// levels with it; on the left when `left` (or when the right has no room), flipping when that side has none.
pub fn beside_row(row: Bounds<Pixels>, left: bool) -> Anchored {
    let span = Bounds::new(point(row.left() - px(PAD), row.top() - px(SUB_RISE)), size(row.size.width + px(2. * PAD), px(0.)));
    beside(span, SUB_GAP, left)
}

thread_local! {
    /// Where the rows that open a submenu were last painted (`record_row`), so the submenu levels with
    /// its row wherever the row is: no counting the rows and separators above it, and right after
    /// the menu scrolls.
    static SUB_ROWS: RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>> = Default::default();
}
/// A row's child that records where the row `key` is painted, for `painted_row` (a submenu's row).
pub fn record_row(key: &'static str) -> impl IntoElement {
    canvas(move |b, _, _| SUB_ROWS.with(|m| { m.borrow_mut().insert(key, b); }), |_, _, _, _| {}).absolute().inset_0()
}
/// Where the row `key` was last painted (`record_row`).
pub fn painted_row(key: &'static str) -> Option<Bounds<Pixels>> { SUB_ROWS.with(|m| m.borrow().get(key).copied()) }

/// `beside` for a submenu `el` drawn in its menu's `relative()` parent, the menu `menu_w` wide at the
/// parent's left: the submenu's top `top` below the parent's, on the right unless that overflows.
pub fn beside_in(menu_w: f32, top: f32, gap: f32, el: impl IntoElement) -> AnyElement {
    // `anchored` moves by whole points: a top between them (a 0.5pt rule above the row) is padded
    let (whole, part) = (top.floor(), top - top.floor());
    let menu = Bounds::new(point(px(0.), px(whole)), size(px(menu_w), px(0.)));
    div().absolute().top_0().left_0().child(beside(menu, gap, false).position_mode(AnchoredPositionMode::Local).child(div().pt(px(part)).child(el))).into_any_element()
}

/// The most a menu `anchored` at `pos` by `corner` may be tall in the window, `EDGE` short of
/// the window's edge (for `Popover::fit`).
pub fn room(pos: Point<Pixels>, corner: Anchor) -> f32 {
    let (vh, top) = (viewport(), px(INSETS.with(|i| i.get()).0));
    match corner {
        Anchor::BottomLeft | Anchor::BottomRight | Anchor::BottomCenter => f32::from(pos.y - top) - EDGE,
        _ => f32::from(vh - pos.y) - EDGE,
    }.max(ROW_H_MIN)
}

/// The margin a menu keeps inside the window (`snap_to_window_with_margin`): `EDGE`, plus a phone's
/// status bar above and home indicator below (`set_viewport`), so no row lies under either.
pub fn margin() -> Edges<Pixels> {
    let (top, bottom) = INSETS.with(|i| i.get());
    Edges { top: px(EDGE + top), right: px(EDGE), bottom: px(EDGE + bottom), left: px(EDGE) }
}
thread_local! {
    /// The window's height, as last laid out (`set_viewport`): `hang` and `room` are asked where no
    /// window is at hand (a click handler, a state change).
    static VIEWPORT: Cell<f32> = const { Cell::new(f32::MAX) };
    /// The safe area's top and bottom insets (zero on a desktop).
    static INSETS: Cell<(f32, f32)> = const { Cell::new((0., 0.)) };
}
/// Notes the window's height for `hang` and `room`: the window's root calls it as it renders.
/// `VIEWPORT` stops at the safe area's bottom (a phone's home indicator), so a menu measured against it ends above it.
pub fn set_viewport(window: &Window) {
    let safe = window.insets().safe_area;
    INSETS.with(|i| i.set((f32::from(safe.top), f32::from(safe.bottom))));
    VIEWPORT.with(|v| v.set(f32::from(window.viewport_size().height - safe.bottom)));
}
pub(crate) fn window_room() -> f32 { (f32::from(viewport()) - INSETS.with(|i| i.get()).0 - 2. * EDGE).max(ROW_H_MIN) }
fn viewport() -> Pixels { px(VIEWPORT.with(|v| v.get())) }
/// A capped menu still shows a row or two.
const ROW_H_MIN: f32 = 64.;

pub const PAD: f32 = G.menu_pad;
/// A row's height.
pub const ROW_H: f32 = G.menu_row_h;
/// A separator with its margin (my-1).
pub const SEP_H: f32 = SEP_W + 2. * SEP_MY;
const SEP_MY: f32 = 4.;
/// The rule's thickness: a 0.5pt hairline (maintainer 2026-11-24; shadcn's is 1px).
const SEP_W: f32 = 0.5;
/// A label row's height (py-1.5 over text-xs).
pub const LABEL_H: f32 = 28.;
/// A menu's least width (`min-w-32`).
pub const MIN_W: f32 = 128.;

/// The floating surface: `popover` on affectUI's edge (`shadow::popover`), `rounded-md`, 14pt text.
/// It has an opaque ground, which the shadow-drawn edge needs. `menu()` makes it a column of rows
/// (`DropdownMenuContent`: p-1, at least 128 wide).
#[derive(IntoElement)]
pub struct Popover { id: ElementId, base: Stateful<Div>, menu: bool, padded: bool, fit: Option<f32>, handle: Option<ScrollHandle>, inset: Option<f32>, sub: bool, keys: Option<Rc<dyn Fn(&mut Window, &mut App)>>, still: bool, modal: Option<Rc<dyn Fn(&mut Window, &mut App)>> }
element!(Popover, parent);

impl Popover {
    pub fn new(id: impl Into<ElementId>) -> Self { let id = id.into(); Popover { base: div().id(id.clone()), id, menu: false, padded: false, fit: None, handle: None, inset: None, sub: false, keys: None, still: false, modal: None } }
    /// A column of menu rows, `PAD` above and below them (rows keep `PAD` from the sides), `min-w-32`.
    pub fn menu(mut self) -> Self { self.menu = true; self }
    /// A popover holding a form: padded 16 (p-4), a column with 16 between its fields (gap-4).
    pub fn padded(mut self) -> Self { self.padded = true; self }
    /// At most `max_h` tall (`room`), the rest scrolling under the shared scrollbar (`scroll::ScrollBar`).
    pub fn fit(mut self, max_h: f32) -> Self { self.fit = Some(max_h); self }
    /// `fit` with the caller's handle, for a caller that needs how far it scrolled (a submenu levelled
    /// with its row).
    pub fn scroll(mut self, handle: &ScrollHandle) -> Self { self.handle = Some(handle.clone()); self }
    /// How far in from the right edge a `fit` popover's content keeps of itself, for the room it
    /// makes the scrollbar (`scroll::ScrollBar::room`): a padded one's padding, else a row's `PAD`.
    pub fn inset(mut self, inset: f32) -> Self { self.inset = Some(inset); self }
    /// The open submenu of a row (`DropdownMenuSubContent`): where it is is the far end of the
    /// pointer's grace area (`submenu_area`).
    pub fn submenu(mut self) -> Self { self.sub = true; self }
    /// The keyboard's menu (Radix's DropdownMenu): opened from the keyboard the focus goes to its
    /// first row, from the pointer to the menu (unless a page or a field has the caret); ↑ ↓ Home End
    /// move it through the rows that aren't disabled, a letter to the next row starting with it, ↩
    /// and space click the row, → opens a row's submenu (`MenuItem::opens`) with the focus on its
    /// first row, ← and Esc on a submenu shut it (`close`) back to its row, Esc on a menu runs
    /// `close`; Tab stays put. Once it is gone the focus goes back where it was (`focus::restore`).
    /// A menu (not a submenu) with the keys is `modal` with the same `close`.
    pub fn keyboard(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self { self.keys = Some(Rc::new(close)); self }
    /// Base UI's modal menu (`Menu.Root` `modal`, on by default; a `ContextMenu` too): while it is
    /// open the rest of the window doesn't answer the pointer. A press outside it only runs `close`
    /// (with the caller's own `on_mouse_down_out`, which still sees it): the row, button or page
    /// under the pointer neither lights up nor takes the press, the wheel doesn't scroll what is
    /// under it. A submenu is part of its menu's and never modal itself; nor is a popover that isn't
    /// a menu (Base UI's `Popover` `modal` is off by default).
    pub fn modal(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self { self.modal = Some(Rc::new(close)); self }
    /// It doesn't come in (`motion::Enter`): a popover's face on something that isn't a layer
    /// opening (a floating toolbar following the selection).
    pub fn still(mut self) -> Self { self.still = true; self }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (g, menu, padded) = (geo(), self.menu, self.padded);
        set_viewport(window);
        let fit = self.fit.map(|h| {
            let id = self.id.clone();
            let st = window.use_keyed_state((self.id.clone(), "fit"), cx, move |_, _| (ScrollHandle::new(), Rc::new(super::scroll::ScrollBar::rounded(g.menu_r).remembered(&id))));
            let (own, bar) = st.read(cx).clone();
            (h, (self.handle.clone().unwrap_or(own), bar))
        });
        let inset = self.inset.unwrap_or(if padded { g.popover_pad } else { PAD });
        let (keys, rows) = match self.keys.clone() {
            Some(close) => {
                let k = window.use_keyed_state((self.id.clone(), "keys"), cx, |_, cx| Keys { handle: cx.focus_handle(), rows: Shared::default(), opened: false, back: None }).clone();
                let first = !k.read(cx).opened;
                if first { k.update(cx, |k, _| k.opened = true); }
                let (handle, rows) = { let k = k.read(cx); (k.handle.clone(), k.rows.clone()) };
                rows.borrow_mut().keys = true;
                if first { open_keys(&k, self.sub, window, cx); }
                // → on its row asked for it: the submenu takes the focus, though it was open already
                if self.sub && FOCUS_SUB.with(|f| f.take()) { focus_first_later(&rows, &handle, window); }
                (Some((handle, close, k)), Some(rows))
            }
            None => (None, None),
        };
        // the scrollbar's lane goes on the outside: a width the caller set grows by it, the content keeps its own
        let room = fit.as_ref().map_or(0., |(_, (_, bar))| bar.room(inset));
        let mut base = self.base;
        let own_right = super::scroll::widen(base.style(), room);
        let d = under(base, |d| {
            d.occlude().bg(color::popover()).rounded(px(g.menu_r)).shadow(shadow::popover()).font_family(crate::theme::ui_family())
                .text_size(px(g.text)).line_height(px(super::text::SM_LINE)).text_color(color::foreground())
                .when(menu, |d| d.min_w(px(MIN_W)).py(px(PAD)).flex().flex_col())
                .when(padded, |d| d.p(px(g.popover_pad)).flex().flex_col().gap(px(g.popover_gap)))
                .when(own_right, |d| d.pr(px(if padded { g.popover_pad } else { 0. } + room)))
                .when_some(fit, |d, (h, (handle, bar))| d.max_h(px(h)).overflow_y_scroll().track_scroll(&handle).child(bar.render(&handle)))
                .when(self.sub, |d| d.child(submenu_area()))
                // a menu (not a submenu) painted: the submenus painted after it are its own
                // (a point among the rows, as the scrollbar's: a child the box's size would be counted as its
                // content, its padding again on top, and every menu that fits would scroll by that, #810)
                .when(menu && !self.sub, |d| d.child(canvas(|_, _, _| SUB.with(|s| s.borrow_mut().clear()), |_, _, _, _| {}).absolute().top(relative(0.5)).left(relative(0.5)).size_0()))
        });
        let sub = self.sub;
        let d = match (keys, rows.clone()) {
            (Some((handle, close, k)), Some(rows)) => d.track_focus(&handle).key_context("Menu")
                .on_key_down(move |ev, window, cx| menu_key(ev, &rows, &handle, sub, &close, &k, window, cx)),
            _ => d,
        };
        let modal = if self.sub || !menu { None } else { self.modal.clone().or(self.keys.clone()) };
        let scope = MenuScope { id: self.id.clone(), child: d.into_any_element(), rows, modal };
        // `data-open:animate-in`, from the side the pointer that opened it is on
        if self.still { scope.into_any_element() } else { super::motion::Enter::new((self.id, "enter"), scope, super::motion::MENU).into_any_element() }
    }
}

// ---- the keyboard in a menu ----
//
// Radix's DropdownMenu moves the DOM focus through the rows: the focused row is the lit one. Here a
// keyboard menu's rows (`Popover::keyboard`) each hold a focus handle, out of the tab order; the
// menu's own handle has the focus when no row does (opened by the pointer). The rows' order, their
// handles and what → does come from the last frame's check-in (`Rows::now`).

/// Base UI's `TYPEAHEAD_RESET_MS`.
pub const TYPEAHEAD_MS: u128 = 500;

thread_local! {
    /// → asked a row for its submenu: the next submenu drawn takes the focus.
    static FOCUS_SUB: Cell<bool> = const { Cell::new(false) };
    /// ↑ on its trigger opened the menu: its last row takes the focus, not its first.
    static FOCUS_END: Cell<bool> = const { Cell::new(false) };
    /// What was typed for a row's first letters, and when (Base UI's typeahead: `MenuRoot` passes
    /// `TYPEAHEAD_RESET_MS`, 500, to floating-ui's `useTypeahead`).
    static TYPED: RefCell<(String, Option<web_time::Instant>)> = const { RefCell::new((String::new(), None)) };
}

/// A keyboard menu's state, kept while it is drawn.
struct Keys { handle: FocusHandle, rows: Shared, opened: bool, back: Option<FocusHandle> }

/// The menu just opened: it takes the focus (a submenu only for the keyboard; a menu from the pointer
/// leaves it in a page or a field that has the caret), and gives it back once gone (`focus::restore`).
fn open_keys(k: &Entity<Keys>, sub: bool, window: &mut Window, cx: &mut App) {
    let keyboard = super::focus::visible() || FOCUS_SUB.with(|f| f.get());
    let typing = window.context_stack().iter().any(|c| c.contains("Editor") || c.contains("TextField"));
    if !sub { FOCUS_SUB.with(|f| f.set(false)); }
    if sub && !keyboard || !keyboard && typing { return }
    let (handle, rows) = { let k = k.read(cx); (k.handle.clone(), k.rows.clone()) };
    let back = window.focused(cx);
    k.update(cx, |k, _| k.back = back.clone());
    super::focus::took(&handle, back, window);
    window.focus(&handle, cx);
    if keyboard { FOCUS_SUB.with(|f| f.set(false)); focus_first_later(&rows, &handle, window); }
}

/// A key-down handler for a menu's trigger (Base UI's `Menu.Trigger`, floating-ui's
/// `openOnArrowKeyDown`): with the keys on the trigger, ↓ runs `open` and the menu's first row
/// takes the focus, ↑ its last; ↩ and space stay the trigger's click (`focus::keyboard_click`).
pub fn arrows_open(open: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static {
    move |ev, window, cx| {
        if ev.keystroke.modifiers.modified() { return }
        match ev.keystroke.key.as_str() { "down" => {} "up" => FOCUS_END.with(|e| e.set(true)), _ => return }
        cx.stop_propagation();
        super::focus::show(window);
        open(ev, window, cx);
    }
}

/// Whether a menu with the keys (`Popover::keyboard`) has the focus: its own Esc shuts it and gives
/// the focus back, so the window's Esc leaves it alone.
pub fn menu_has_focus(window: &Window) -> bool { window.context_stack().iter().any(|c| c.contains("Menu")) }

/// Once the menu is drawn (its rows checked in), the focus goes to its first row that isn't disabled.
fn focus_first_later(rows: &Shared, handle: &FocusHandle, window: &mut Window) {
    let (rows, handle) = (rows.clone(), handle.clone());
    window.on_next_frame(move |window, cx| {
        if !handle.contains_focused(window, cx) && !FOCUS_SUB.with(|f| f.get()) && window.focused(cx).is_some_and(|f| f.is_rendered(window)) { return }
        let end = FOCUS_END.with(|e| e.replace(false));
        let mut ok = rows.borrow().now.iter().filter_map(|r| r.focus.clone().filter(|_| !r.off)).collect::<Vec<_>>();
        let first = if end { ok.pop() } else { ok.into_iter().next() };
        if let Some(f) = first { window.focus(&f, cx); window.refresh(); }
    });
}

/// The row a key moves to from `at` among the rows `on` says may take the focus: with `step` 1 the
/// next, with -1 the previous (round the end), with `i32::MIN` the first, with `i32::MAX` the last;
/// from nowhere ↓ goes to the first and ↑ to the last.
pub(crate) fn next_row(on: &[bool], at: Option<usize>, step: i32) -> Option<usize> {
    let ok: Vec<usize> = on.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect();
    if ok.is_empty() { return None }
    let pos = at.and_then(|a| ok.iter().position(|&i| i == a));
    Some(match (step, pos) {
        (i32::MIN, _) | (1, None) => ok[0],
        (i32::MAX, _) => ok[ok.len() - 1],
        (_, None) => ok[ok.len() - 1],
        (1, Some(p)) => ok[(p + 1) % ok.len()],
        (_, Some(p)) => ok[(p + ok.len() - 1) % ok.len()],
    })
}

/// The next row after `at` whose label starts with `typed` (any case), round the end; a repeated
/// single letter cycles through the rows starting with it.
pub(crate) fn typed_row(labels: &[Option<&str>], at: Option<usize>, typed: &str) -> Option<usize> {
    let n = labels.len();
    if n == 0 || typed.is_empty() { return None }
    let t = typed.to_lowercase();
    // one letter pressed again: the next one; a longer prefix may stay where it is
    let start = at.map_or(0, |a| if t.chars().count() == 1 { a + 1 } else { a });
    (0..n).map(|k| (start + k) % n).find(|&i| labels[i].is_some_and(|l| l.to_lowercase().starts_with(&t)))
}

#[allow(clippy::too_many_arguments)]
fn menu_key(ev: &KeyDownEvent, rows: &Shared, handle: &FocusHandle, sub: bool, close: &Rc<dyn Fn(&mut Window, &mut App)>, k: &Entity<Keys>, window: &mut Window, cx: &mut App) {
    let (key, m) = (ev.keystroke.key.as_str(), &ev.keystroke.modifiers);
    if m.platform || m.control || m.alt { return }
    let (on, at, opens, labels): (Vec<bool>, Option<usize>, Option<Rc<dyn Fn(&mut Window, &mut App)>>, Vec<Option<SharedString>>) = {
        let r = rows.borrow();
        let focused = r.now.iter().position(|x| x.focus.as_ref().is_some_and(|f| f.is_focused(window)));
        // the lit row (the pointer's, or the keyboard's), else the focused one
        let at = r.lit.as_ref().and_then(|l| r.now.iter().position(|x| &x.id == l)).or(focused);
        (r.now.iter().map(|x| x.focus.is_some() && !x.off).collect(), at, at.and_then(|i| r.now[i].opens.clone()), r.now.iter().map(|x| x.label.clone()).collect())
    };
    let go = |i: Option<usize>, window: &mut Window, cx: &mut App| {
        let f = i.and_then(|i| rows.borrow().now.get(i).and_then(|r| r.focus.clone()));
        if let Some(f) = f { rows.borrow_mut().pointer = false; window.focus(&f, cx); window.refresh(); }
    };
    let back = |window: &mut Window, cx: &mut App| if let Some(b) = k.read(cx).back.clone() { window.focus(&b, cx); };
    match key {
        "down" => go(next_row(&on, at, 1), window, cx),
        "up" => go(next_row(&on, at, -1), window, cx),
        // no PageUp / PageDown: Base UI's menus leave them be
        "home" => go(next_row(&on, at, i32::MIN), window, cx),
        "end" => go(next_row(&on, at, i32::MAX), window, cx),
        "right" => match opens {
            Some(f) => { if let Some(i) = at { go(Some(i), window, cx); } FOCUS_SUB.with(|s| s.set(true)); f(window, cx); window.refresh(); }
            None => return,
        },
        "left" if sub => { back(window, cx); close(window, cx); }
        "escape" => { if sub { back(window, cx); } close(window, cx); }
        // a row focused clicks on the key's release (GPUI); the key goes no further
        "enter" | "space" => if !rows.borrow().now.iter().any(|x| x.focus.as_ref().is_some_and(|f| f.is_focused(window))) && !handle.is_focused(window) { return },
        "tab" => {}
        _ => {
            let Some(ch) = ev.keystroke.key_char.as_deref().filter(|c| c.chars().count() == 1 && !c.trim().is_empty()) else { return };
            // the executor's clock: a test's simulated time, the wall's in the app
            let now = cx.background_executor().now();
            let typed = TYPED.with(|t| {
                let mut t = t.borrow_mut();
                if t.1.is_none_or(|at| now.duration_since(at).as_millis() > TYPEAHEAD_MS) { t.0.clear(); }
                t.0.push_str(ch);
                t.1 = Some(now);
                t.0.clone()
            });
            let labels: Vec<Option<&str>> = labels.iter().zip(&on).map(|(l, ok)| l.as_deref().filter(|_| *ok)).collect();
            match typed_row(&labels, at, &typed) { Some(i) => go(Some(i), window, cx), None => return }
        }
    }
    cx.stop_propagation();
}

// ---- one lit row per menu ----
//
// Radix's rule: a menu highlights at most one row, the pointer's or the keyboard's, whichever moved
// last; when the pointer leaves the rows, none (the keyboard's row comes back only when the keyboard
// moves). A row whose submenu is open (`MenuItem::open`, shadcn's `data-open:bg-accent`) is lit
// whatever the pointer does; Radix closes the submenu when the pointer reaches a sibling, and the
// callers do too. A popover is one menu (`MenuScope`): its rows (those not inside a nearer popover)
// check in while it prepaints, it picks the lit one before it paints, and each row paints its fill
// only if it is that one. A lit row's text is `accent-foreground`: the rows read the last pick while
// they lay out, and a changed pick draws one more frame. A submenu is a popover of its own. A row
// outside any popover (a list in a dialog) keeps the plain `hover` fill.

/// A menu's rows this frame and what was lit, kept across frames under the popover's id.
#[derive(Default)]
struct Rows {
    /// Each row, in order.
    now: Vec<Row>,
    /// A keyboard menu (`Popover::keyboard`): its rows take the focus.
    keys: bool,
    lit: Option<ElementId>,
    /// The pointer has the say (else the keyboard: the `selected` row).
    pointer: bool,
    /// The pick has changed since the rows laid out (their text colour is a frame behind).
    stale: bool,
    /// The pointer moved over a row while the keyboard had the say.
    moved: bool,
    last_hover: Option<ElementId>,
    last_sel: Option<ElementId>,
}
type Shared = Rc<RefCell<Rows>>;

/// One row as it checked in: its hitbox, whether it is `selected` (or focused), and for a keyboard
/// menu its focus, what → does on it and its label (for a letter typed).
struct Row { id: ElementId, hit: Hitbox, selected: bool, off: bool, focus: Option<FocusHandle>, opens: Option<Rc<dyn Fn(&mut Window, &mut App)>>, label: Option<SharedString> }

thread_local! {
    /// Popovers being laid out around the current element (rows inside one leave `hover` to it).
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// The menu whose rows are prepainting or painting.
    static SCOPE: RefCell<Option<Shared>> = const { RefCell::new(None) };
    /// The menu whose rows are laying out.
    static LAYOUT: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn in_scope<R>(rows: Shared, f: impl FnOnce() -> R) -> R {
    let prev = SCOPE.with(|s| s.replace(Some(rows)));
    let r = f();
    SCOPE.with(|s| *s.borrow_mut() = prev);
    r
}
fn scope() -> Option<Shared> { SCOPE.with(|s| s.borrow().clone()) }

struct MenuScope { id: ElementId, child: AnyElement, rows: Option<Shared>, modal: Option<Rc<dyn Fn(&mut Window, &mut App)>> }
impl MenuScope {
    /// The rows: a keyboard menu's own (its key handler reads them too), else kept under its id.
    fn rows(&self, id: Option<&GlobalElementId>, window: &mut Window) -> Shared {
        if let Some(r) = &self.rows { return r.clone() }
        window.with_element_state(id.unwrap(), |s: Option<Shared>, _| { let s = s.unwrap_or_default(); (s.clone(), s) })
    }
}
impl Element for MenuScope {
    type RequestLayoutState = ();
    type PrepaintState = (bool, Option<Hitbox>);
    fn id(&self) -> Option<ElementId> { Some(self.id.clone()) }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let rows = self.rows(id, window);
        rows.borrow_mut().stale = false;
        DEPTH.with(|d| d.set(d.get() + 1));
        let prev = LAYOUT.with(|s| s.replace(Some(rows)));
        let l = super::base::in_raised(|| self.child.request_layout(window, cx));
        LAYOUT.with(|s| *s.borrow_mut() = prev);
        DEPTH.with(|d| d.set(d.get() - 1));
        (l, ())
    }
    /// Whether a scrollbar inside found its room a frame behind (`scroll::unsettled`): this frame
    /// isn't painted. A modal menu first lays a sheet over the whole window, under itself and
    /// whatever it hangs off later (its submenus): what is under the sheet isn't hovered.
    fn prepaint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> (bool, Option<Hitbox>) {
        let sheet = self.modal.as_ref().map(|_| window.insert_hitbox(Bounds::new(Point::default(), window.viewport_size()), HitboxBehavior::BlockMouse));
        let rows = self.rows(id, window);
        rows.borrow_mut().now.clear();
        MENUS.with(|m| { let mut m = m.borrow_mut(); if !m.iter().any(|w| w.as_ptr() == Rc::as_ptr(&rows)) { m.push(Rc::downgrade(&rows)); } });
        (super::scroll::unsettled(|| { in_scope(rows, || self.child.prepaint(window, cx)); }), sheet)
    }
    fn paint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), (unsettled, sheet): &mut (bool, Option<Hitbox>), window: &mut Window, cx: &mut App) {
        if *unsettled { return; }
        // a press on the sheet (outside the menu and its submenus) closes it and goes no further
        if let (Some(sheet), Some(close)) = (sheet.clone(), self.modal.clone()) {
            window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !sheet.is_hovered(window) { return }
                cx.stop_propagation();
                close(window, cx);
            });
        }
        let rows = self.rows(id, window);
        {
            let r = &mut *rows.borrow_mut();
            // on the way to an open submenu the rows it crosses don't light (Radix's pointer grace)
            let hover = if holding() { None } else { r.now.iter().find(|x| x.hit.is_hovered(window)).map(|x| x.id.clone()) };
            let sel = r.now.iter().find(|x| x.selected).map(|x| x.id.clone());
            // the pointer took a row, left them all, or moved on one: it has the say
            if hover != r.last_hover || r.moved { r.pointer = true; }
            // the keyboard moved the selection: it has
            if sel != r.last_sel && sel.is_some() { r.pointer = false; }
            let lit = if r.pointer { hover.clone() } else { sel.clone() };
            // the rows' text took the old pick: once more
            if lit != r.lit && !r.stale { r.stale = true; window.request_animation_frame(); }
            r.lit = lit;
            (r.last_hover, r.last_sel, r.moved) = (hover, sel, false);
        }
        in_scope(rows, || self.child.paint(window, cx));
    }
}

// ---- the pointer's way to a submenu ----
//
// Base UI's `Menu.SubmenuTrigger` (floating-ui's `useHover` with `delay` 100, `closeDelay` 0 and
// `safePolygon({ blockPointerEvents: true })`, Base UI 1.9): the pointer resting `SUB_DELAY_MS` on a
// row opens its submenu (`sub_hover`, `sub_move`). Leaving the open submenu's row towards it, the
// pointer may cross safePolygon's area: a thin triangle from where it left to the submenu's near
// edge, and the trough between the row and the submenu (`on_the_way`). While it moves on in there the
// rows it crosses neither light nor take over: the submenu stays. Back on the row or in the submenu,
// the way is over; leaving the area, slowing under `SLOW`, or resting `REST_MS` outside the trough,
// the row it is on has its way. Leaving the row by its far side gives no way at all. A click or a
// key ends it at once, so the keyboard never waits. The rows' handlers that open or shut a submenu
// go through `sub_hover` / `sub_move`; the submenu marks where it is with `Popover::submenu` (or
// `submenu_area`); `MenuItem`'s `submenu` and `open` mark its row.

/// `delay`: how long the pointer rests on a row before its submenu opens.
pub const SUB_DELAY_MS: u64 = 100;
/// safePolygon's `CURSOR_SPEED_THRESHOLD`, in points a millisecond: slower, the way is given up.
const SLOW: f32 = 0.1;
/// safePolygon's timeout: resting this long short of the submenu gives the way up.
const REST_MS: u64 = 40;
/// safePolygon's `POLYGON_BUFFER`.
const BUFFER: f32 = 0.5;

struct Grace {
    exit: Point<Pixels>,
    row: Bounds<Pixels>,
    /// Where the pointer last was, and when (the speed).
    last: (Point<Pixels>, web_time::Instant),
    turn: u64,
    /// What the row the pointer reached would have done, kept for when the way ends.
    pending: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

thread_local! {
    static GRACE: RefCell<Option<Grace>> = const { RefCell::new(None) };
    static GEN: Cell<u64> = const { Cell::new(0) };
    /// The open submenus as last painted, outermost first: a submenu's row may open one of its own.
    static SUB: RefCell<Vec<Bounds<Pixels>>> = const { RefCell::new(vec![]) };
    /// The pointer's last point.
    static LAST: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    /// The menus drawn, for the row under the pointer (`hovered_row`).
    static MENUS: RefCell<Vec<std::rc::Weak<RefCell<Rows>>>> = const { RefCell::new(vec![]) };
    /// The row whose submenu waits out `SUB_DELAY_MS`.
    static RESTING: RefCell<Option<ElementId>> = const { RefCell::new(None) };
}

/// Whether `p` is in safePolygon's trough between `row` and the submenu at `sub` (as tall as the
/// shorter of the two): there the submenu waits however slowly the pointer goes.
fn trough(p: Point<Pixels>, row: Bounds<Pixels>, sub: Bounds<Pixels>) -> bool {
    let (top, bottom) = if sub.size.height > row.size.height { (row.top(), row.bottom()) } else { (sub.top(), sub.bottom()) };
    let (a, b) = if sub.center().x > row.center().x { (row.right() - px(1.), sub.left() + px(1.)) } else { (sub.right() - px(1.), row.left() + px(1.)) };
    p.x >= a.min(b) && p.x <= a.max(b) && p.y >= top && p.y <= bottom
}

/// Whether `p` is on the pointer's way from `exit`, where it left `row`, to the submenu at `sub`:
/// the trough, or safePolygon's quadrilateral from just behind `exit` to the submenu's near edge (a
/// triangle when the submenu is the taller).
pub fn on_the_way(p: Point<Pixels>, exit: Point<Pixels>, row: Bounds<Pixels>, sub: Bounds<Pixels>) -> bool {
    if trough(p, row, sub) { return true }
    let f = |v: Pixels| f32::from(v);
    let (x, y) = (f(exit.x), f(exit.y));
    let right = sub.center().x > row.center().x;
    let taller = sub.size.height > row.size.height;
    let from_bottom = y > f(sub.bottom()) - f(sub.size.height) / 2.;
    let off = if taller { BUFFER / 2. } else { BUFFER * 4. };
    let (one, two) = if taller { (y + off, y - off) } else if from_bottom { (y + off, y + off) } else { (y - off, y - off) };
    let (near, far) = if right { (f(sub.left()) + BUFFER, f(sub.right())) } else { (f(sub.right()) - BUFFER, f(sub.left())) };
    let (top_x, bottom_x) = if from_bottom { (near, if taller { near } else { far }) } else { (if taller { near } else { far }, near) };
    let cx = if right { x - BUFFER } else { x + BUFFER + 1. };
    in_quad((f(p.x), f(p.y)), &[(cx, one), (cx, two), (top_x, f(sub.top())), (bottom_x, f(sub.bottom()))])
}

/// safePolygon's `isPointInQuadrilateral` (ray casting, edges in order).
fn in_quad(p: (f32, f32), q: &[(f32, f32); 4]) -> bool {
    let mut inside = false;
    for i in 0..4 {
        let ((xi, yi), (xj, yj)) = (q[i], q[(i + 1) % 4]);
        if (yi >= p.1) != (yj >= p.1) && p.0 <= (xj - xi) * (p.1 - yi) / (yj - yi) + xi { inside = !inside; }
    }
    inside
}

/// The pointer is on its way to a submenu: the rows it crosses wait.
fn holding() -> bool { GRACE.with(|g| g.borrow().is_some()) }

/// Ends the way; with `run`, the row the pointer reached has its way now.
fn end_grace(run: bool, window: &mut Window, cx: &mut App) {
    let Some(g) = GRACE.with(|g| g.borrow_mut().take()) else { return };
    if let Some(f) = g.pending.filter(|_| run) { f(window, cx); }
    window.refresh();
}

/// Marks where the open submenu is, for its row's way (`Popover::submenu` adds it).
pub fn submenu_area() -> impl IntoElement {
    // a few at most: under a popover that isn't a menu nothing clears them. It spans the rows, not the
    // padding round them (a child the box's height would be counted as its content, the padding again
    // on top, and a submenu that fits would scroll, #810): the box is `PAD` more above and below.
    let mark = |b: Bounds<Pixels>| Bounds::new(point(b.origin.x, b.origin.y - px(PAD)), size(b.size.width, b.size.height + px(2. * PAD)));
    canvas(move |b, _, _| SUB.with(|s| { let mut s = s.borrow_mut(); if s.len() >= 4 { s.remove(0); } s.push(mark(b)) }), |_, _, _, _| {}).absolute().top(px(PAD)).bottom(px(PAD)).left_0().right_0()
}

/// The open submenu `row` opens: the one beside it, nearest across (a submenu holding the row is
/// the one the row is in, not its own); of two as near, the one painted last.
fn row_sub(row: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    let gap = |s: &Bounds<Pixels>| f32::from(if s.center().x > row.center().x { s.left() - row.right() } else { row.left() - s.right() });
    SUB.with(|s| s.borrow().iter().rev().filter(|s| !s.contains(&row.center())).copied().min_by(|a, b| gap(a).abs().total_cmp(&gap(b).abs())))
}

/// Follows the pointer for the open submenu's row painted at `row`.
fn watch_grace(row: Bounds<Pixels>, window: &mut Window) {
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture { return }
        let (p, last) = (ev.position, LAST.with(|l| l.replace(Some(ev.position))));
        let sub = row_sub(row);
        // back on the row, or there: no way to go
        if row.contains(&p) || sub.is_some_and(|s| s.contains(&p)) { end_grace(false, window, cx); return }
        let Some(sub) = sub else { return };
        // the executor's clock, as the way's timer: a slow machine's test isn't a slow pointer
        let now = cx.background_executor().now();
        let mine = GRACE.with(|g| g.borrow().as_ref().map(|g| (g.row == row, g.exit, g.last)));
        match mine {
            Some((true, exit, (lp, lt))) => {
                let ms = now.duration_since(lt).as_secs_f32() * 1e3;
                let (dx, dy) = (f32::from(p.x - lp.x), f32::from(p.y - lp.y));
                let slow = ms > 0. && (dx * dx + dy * dy).sqrt() < ms * SLOW;
                GRACE.with(|g| if let Some(g) = g.borrow_mut().as_mut() { g.last = (p, now); });
                // in the trough: no clock, however slow
                if trough(p, row, sub) { GRACE.with(|g| if let Some(g) = g.borrow_mut().as_mut() { g.turn = GEN.with(|n| { n.set(n.get() + 1); n.get() }) }) }
                else if slow || !on_the_way(p, exit, row, sub) { end_grace(true, window, cx) }
                else { let turn = grace_clock(window, cx); GRACE.with(|g| if let Some(g) = g.borrow_mut().as_mut() { g.turn = turn }) }
            }
            Some((false, ..)) => {}
            // just off the row, not by its far side, and on the way: the submenu waits
            None if last.is_some_and(|l| row.contains(&l)) => {
                let right = sub.center().x > row.center().x;
                let far = if right { p.x <= row.left() + px(1.) } else { p.x >= row.right() - px(1.) };
                if far || !on_the_way(p, p, row, sub) { return }
                let turn = grace_clock(window, cx);
                GRACE.with(|g| *g.borrow_mut() = Some(Grace { exit: p, row, last: (p, now), turn, pending: None }));
            }
            None => {}
        }
    });
    // a click or a key: no waiting
    window.on_mouse_event(|_: &MouseDownEvent, phase, _, _| if phase == DispatchPhase::Capture { GRACE.with(|g| g.borrow_mut().take()); });
    window.on_key_event(|_: &KeyDownEvent, phase, _, _| if phase == DispatchPhase::Capture { GRACE.with(|g| g.borrow_mut().take()); });
}

/// A new turn of the way's clock: unless the pointer moves on (a newer turn), the way ends
/// `REST_MS` from now.
fn grace_clock(window: &mut Window, cx: &mut App) -> u64 {
    let turn = GEN.with(|g| { g.set(g.get() + 1); g.get() });
    let w = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(REST_MS)).await;
        let _ = w.update(cx, |_, window, cx| if GRACE.with(|g| g.borrow().as_ref().is_some_and(|g| g.turn == turn)) { end_grace(true, window, cx) });
    }).detach();
    turn
}

/// Keeps `f` for when the way ends if the pointer is on its way to a submenu; false if it isn't.
fn hold(f: Rc<dyn Fn(&mut Window, &mut App)>) -> bool {
    GRACE.with(|g| g.borrow_mut().as_mut().map(|g| g.pending = Some(f)).is_some())
}

/// The menu row under the pointer, among the menus drawn.
fn hovered_row(window: &Window) -> Option<ElementId> {
    MENUS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|w| w.strong_count() > 0);
        m.iter().filter_map(|w| w.upgrade()).find_map(|r| r.borrow().now.iter().find(|x| x.hit.is_hovered(window)).map(|x| x.id.clone()))
    })
}

/// `f` once the pointer has rested `SUB_DELAY_MS` on the row it is on now (Base UI's `delay`; at
/// once off a menu's rows); then, if it is on its way to a submenu, when that way ends.
fn after_rest(f: Rc<dyn Fn(&mut Window, &mut App)>, window: &mut Window, cx: &mut App) {
    let Some(row) = hovered_row(window) else { return f(window, cx) };
    if RESTING.with(|r| r.borrow().as_ref() == Some(&row)) { return }
    RESTING.with(|r| *r.borrow_mut() = Some(row.clone()));
    let w = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(SUB_DELAY_MS)).await;
        let _ = w.update(cx, |_, window, cx| {
            if RESTING.with(|r| r.borrow().as_ref() != Some(&row)) { return }
            RESTING.with(|r| r.borrow_mut().take());
            if hovered_row(window).as_ref() != Some(&row) { return }
            if !hold(f.clone()) { f(window, cx) }
        });
    }).detach();
}

/// An `on_hover` handler of a menu's row that opens or shuts a submenu: the pointer resting on the
/// row `SUB_DELAY_MS` runs it, and on the way to an open submenu it waits for the way to end.
pub fn sub_hover(f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let f = Rc::new(f);
    move |on, window, cx| {
        if !*on { return f(on, window, cx) }
        let g = f.clone();
        let run: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| g(&true, window, cx));
        if hold(run.clone()) { return }
        after_rest(run, window, cx)
    }
}

/// `sub_hover` for an `on_mouse_move` handler.
pub fn sub_move(f: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
    let f = Rc::new(f);
    move |ev, window, cx| {
        let (g, e) = (f.clone(), ev.clone());
        let run: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| g(&e, window, cx));
        if hold(run.clone()) { return }
        after_rest(run, window, cx)
    }
}

/// A row's fill under a menu's rule: checks in while prepainting (a disabled row too: the pointer on it
/// lights none), paints `fill` if lit, and redraws
/// when the pointer comes or goes (or moves on it while the keyboard has the say).
/// What a keyboard menu's row adds to its check-in.
type RowKeys = (Option<FocusHandle>, Option<Rc<dyn Fn(&mut Window, &mut App)>>, Option<SharedString>);
fn lit_fill(id: ElementId, selected: bool, open: bool, sub: bool, off: bool, fill: Hsla, r: f32, keys: RowKeys) -> impl IntoElement {
    canvas(move |bounds, window, _| {
        let rows = scope()?;
        let hit = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let (focus, opens, label) = keys;
        rows.borrow_mut().now.push(Row { id: id.clone(), hit: hit.clone(), selected, off, focus, opens, label });
        Some((rows, hit, id))
    }, move |bounds, state, window, _| {
        let Some((rows, hit, id)) = state else { return };
        if !off && (open || rows.borrow().lit.as_ref() == Some(&id)) { window.paint_quad(gpui::fill(bounds, fill).corner_radii(px(r))); }
        if open && sub { watch_grace(bounds, window); }
        let was = hit.is_hovered(window);
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
            if phase != DispatchPhase::Capture { return }
            let now = hit.is_hovered(window);
            if now != was { window.refresh(); }
            else if now && !rows.borrow().pointer { rows.borrow_mut().moved = true; window.refresh(); }
        });
    }).absolute().inset_0()
}

/// One value of a `MenuItem::choices` row: its label, whether it is the current one, and what picking it does.
pub type Choice = (SharedString, bool, Rc<dyn Fn(&mut Window, &mut App)>);

/// A menu row (`DropdownMenuItem`: px-2 py-1.5, gap-2, `rounded-sm`; lit, `accent` under
/// `accent-foreground`): an optional glyph in the text's colour, the label, then whatever the caller
/// adds, then the trailing mark (a shortcut, a check, a submenu's chevron). Disabled, the whole row
/// at 50%.
#[derive(IntoElement)]
pub struct MenuItem {
    base: Stateful<Div>,
    icon: Option<SharedString>,
    editor_icon: bool,
    leading: Option<AnyElement>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    extra: Vec<AnyElement>,
    shortcut: Option<SharedString>,
    checked: Option<bool>,
    switch: Option<bool>,
    choices: Vec<Choice>,
    submenu: bool,
    inset: bool,
    selected: bool,
    open: bool,
    destructive: bool,
    disabled: bool,
    opens: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}
element!(MenuItem);
impl ParentElement for MenuItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.extra.extend(elements) }
}

impl MenuItem {
    pub fn new(id: impl Into<ElementId>) -> Self {
        MenuItem { base: div().id(id), icon: None, editor_icon: false, leading: None, label: None, description: None, extra: vec![], shortcut: None, checked: None, switch: None, choices: vec![],
            submenu: false, inset: false, selected: false, open: false, destructive: false, disabled: false, opens: None }
    }
    pub fn label(mut self, s: impl Into<SharedString>) -> Self { self.label = Some(s.into()); self }
    /// A 16pt glyph before the label, in the text's colour.
    pub fn icon(mut self, name: impl Into<SharedString>) -> Self { let n = name.into(); if !n.is_empty() { self.icon = Some(n) } self }
    /// The editor's glyph of that name (its set draws the same name otherwise), in the text's colour.
    pub fn editor_icon(mut self, name: impl Into<SharedString>) -> Self { self.editor_icon = true; self.icon(name) }
    /// Anything else before the label (an illustration, a swatch).
    pub fn leading(mut self, el: impl IntoElement) -> Self { self.leading = Some(el.into_any_element()); self }
    /// A second, smaller line under the label (`muted-foreground`, text-xs); the row grows to fit.
    pub fn description(mut self, s: impl Into<SharedString>) -> Self { self.description = Some(s.into()); self }
    /// A key hint at the end (`DropdownMenuShortcut`).
    pub fn shortcut(mut self, s: impl Into<SharedString>) -> Self { self.shortcut = Some(s.into()); self }
    /// One of a set of choices: a check at the end when on; when off, its room kept.
    pub fn checked(mut self, on: bool) -> Self { self.checked = Some(on); self }
    /// A setting the row turns on and off: a `Switch` at the end, sliding when it flips. A switch row
    /// keeps its menu open (Radix's CheckboxItem with `onSelect` prevented): its click toggles and
    /// nothing else, so callers must not close the menu from it; Esc and a click outside still do.
    pub fn switch(mut self, on: bool) -> Self { self.switch = Some(on); self }
    /// A setting with a few named values: a small `Segmented` at the end, one segment per
    /// `(label, picked, pick)`. With the keyboard on the row, ← → pick the one before or after.
    /// The menu stays open, as for `switch`.
    pub fn choices(mut self, choices: impl IntoIterator<Item = (SharedString, bool, Rc<dyn Fn(&mut Window, &mut App)>)>) -> Self {
        self.choices = choices.into_iter().collect();
        self
    }
    /// Opens a submenu: a chevron at the end.
    pub fn submenu(mut self, on: bool) -> Self { self.submenu = on; self }
    /// Keeps a glyph's room before the label though there is none (`data-inset`).
    pub fn inset(mut self) -> Self { self.inset = true; self }
    /// The keyboard's row: lit until the pointer moves onto the rows or leaves them.
    pub fn selected(mut self, on: bool) -> Self { self.selected = on; self }
    /// Its submenu is open (`DropdownMenuSubTrigger`'s `data-open`): lit whatever the pointer does.
    pub fn open(mut self, on: bool) -> Self { self.open = on; self }
    pub fn destructive(mut self, on: bool) -> Self { self.destructive = on; self }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// What → does on this row in a keyboard menu (`Popover::keyboard`): opens its submenu, as the
    /// pointer resting on it does. The submenu then takes the focus.
    pub fn opens(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self { self.opens = Some(Rc::new(f)); self }
}

impl RenderOnce for MenuItem {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let g = geo();
        let (danger, off, open) = (self.destructive, self.disabled, self.open);
        // inside a popover the menu decides which one row is lit; elsewhere the pointer and `selected`
        let scoped = DEPTH.with(|d| d.get()) > 0;
        let id = self.base.interactivity().element_id.clone();
        // a keyboard menu's row takes the focus (out of the tab order: the arrows move it); focused, it is the keyboard's row
        let keyed = scoped && LAYOUT.with(|s| s.borrow().as_ref().is_some_and(|r| r.borrow().keys));
        let focus = id.clone().filter(|_| keyed && !off).map(|id| window.use_keyed_state((id, "focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone());
        let sel = self.selected || focus.as_ref().is_some_and(|f| f.is_focused(window));
        if let Some(f) = &focus { self.base = self.base.track_focus(f); }
        let row_keys: RowKeys = (focus, self.opens.take(), self.label.clone());
        let lit = !off && (open || scoped && id.as_ref().is_some_and(|id| LAYOUT.with(|s| s.borrow().as_ref().is_some_and(|r| r.borrow().lit.as_ref() == Some(id)))));
        // `focus:**:text-accent-foreground`: the label, its glyph, the shortcut, the caption
        let fg = if danger { color::destructive() } else if lit { color::accent_foreground() } else { color::foreground() };
        let caption = if lit && !danger { fg } else { color::muted_foreground() };
        let fill = if danger { color::destructive_soft() } else { color::accent() };
        let two_lines = self.description.is_some();
        let MenuItem { base, icon: ic, editor_icon, leading, label: lab, description, extra, shortcut, checked, switch, choices, submenu, inset, .. } = self;
        // ← → on a choices row: the neighbour of the picked one
        let base = if choices.is_empty() { base } else {
            let picks: Vec<(bool, Rc<dyn Fn(&mut Window, &mut App)>)> = choices.iter().map(|(_, on, f)| (*on, f.clone())).collect();
            base.on_key_down(move |ev: &KeyDownEvent, window, cx| {
                let step: isize = match ev.keystroke.key.as_str() { "left" => -1, "right" => 1, _ => return };
                let at = picks.iter().position(|(on, _)| *on).unwrap_or(0) as isize;
                let to = (at + step).clamp(0, picks.len() as isize - 1) as usize;
                if to as isize != at { (picks[to].1)(window, cx); }
                cx.stop_propagation();
            })
        };
        let seg = (!choices.is_empty()).then(|| {
            let sid = id.clone().unwrap_or_else(|| "menu-choices".into());
            super::Segmented::new((sid.clone(), "choices")).small().flex_none().children(choices.into_iter().enumerate().map(|(i, (l, on, f))| {
                super::Segment::new(ElementId::NamedChild(std::sync::Arc::new(sid.clone()), SharedString::from(format!("{i}"))), l).selected(on).on_click(move |_, window, cx| f(window, cx))
            }))
        });
        let key = id.clone();
        let probe = lab.clone().and_then(crate::devtools::row_probe);
        under(base, |d| {
            d.relative().children(probe).flex_none().when(!two_lines, |d| d.h(px(g.menu_row_h))).when(two_lines, |d| d.min_h(px(g.menu_row_h)).py(px(6.)))
                .mx(px(g.menu_pad)).px(px(g.menu_row_px)).flex().items_center().gap(px(g.menu_gap)).rounded(px(g.menu_row_r))
                .text_size(px(g.text)).line_height(px(super::text::SM_LINE)).text_color(fg)
                .when(off, |d| d.opacity(0.5)).when(!off, |d| d.cursor_default())
                .when_some(id.filter(|_| scoped), |d, id| d.child(lit_fill(id, sel, open, submenu, off, fill, g.menu_row_r, row_keys)))
                .when(!scoped && !off, |d| d.hover(move |s| s.bg(fill)).when(sel || open, |d| d.bg(fill)))
                .when_some(ic, |d, n| d.child(if editor_icon { crate::design::base::editor_icon(&n, 16., fg) } else { icon(&n, 16., fg) }))
                .when_some(leading, |d, el| d.child(el))
                .when(inset, |d| d.child(div().flex_none().w(px(16.))))
                .when_some(lab, |d, s| {
                    let text = div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label(s));
                    match description {
                        Some(desc) => d.child(div().flex_1().min_w_0().flex().flex_col().child(text)
                            .child(div().text_size(px(g.text_xs)).line_height(px(super::text::XS_LINE)).text_color(caption).line_clamp(2).child(desc))),
                        None => d.child(text),
                    }
                })
                .children(extra)
                .when_some(shortcut, |d, s| d.child(shortcut_text(s, caption)))
                .when_some(checked, |d, on| d.child(div().flex_none().w(px(16.)).flex().justify_center().when(on, |d| d.child(icon("check", 16., fg)))))
                .when(submenu, |d| d.child(icon("chevron-right", 16., fg)))
                .when_some(switch, |d, on| d.child(super::Switch::new(key.unwrap_or_else(|| "menu-switch".into()), on)))
                .children(seg)
                // `data-disabled:pointer-events-none`: a sheet over it takes the pointer, so its click never fires;
                // the wheel goes through to the menu, which scrolls under it as under any row (#803)
                .when(off, |d| d.child(div().absolute().inset_0().block_mouse_except_scroll()))
        })
    }
}

/// `DropdownMenuShortcut`: text-xs, `tracking-widest` (0.1em after each glyph; GPUI has no letter
/// spacing, so the glyphs sit apart by it).
fn shortcut_text(s: SharedString, c: Hsla) -> Div {
    let xs = geo().text_xs;
    div().flex_none().ml_auto().flex().gap(px(xs * 0.1)).pr(px(xs * 0.1)).text_size(px(xs)).line_height(px(super::text::XS_LINE)).text_color(c)
        .children(s.chars().map(|ch| div().child(SharedString::from(ch.to_string()))))
}

/// A small heading over a group of rows (`DropdownMenuLabel`: px-2 py-1.5, text-xs, `muted-foreground`;
/// font-medium wants a 500 weight, see DESIGN_SYSTEM.md).
#[derive(IntoElement)]
pub struct MenuLabel { base: Stateful<Div>, text: SharedString, inset: bool }
element!(MenuLabel);
impl MenuLabel {
    pub fn new(text: impl Into<SharedString>) -> Self { let text = text.into(); MenuLabel { base: div().id(ElementId::Name(text.clone())), text, inset: false } }
    /// In line with the rows' text past their icons (`data-inset:pl-8`).
    pub fn inset(mut self) -> Self { self.inset = true; self }
}
impl RenderOnce for MenuLabel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let t = self.text;
        let inset = self.inset;
        under(self.base, |d| d.flex_none().h(px(LABEL_H)).px(px(g.menu_pad + g.menu_row_px)).when(inset, |d| d.pl(px(g.menu_pad + 32.))).flex().items_center()
            .text_size(px(g.text_xs)).text_color(color::muted_foreground()).whitespace_nowrap().child(label(t)))
    }
}

/// A rule between groups of rows (`DropdownMenuSeparator`'s `border`, my-1). Maintainer's change
/// 2026-11-24: a 0.5pt hairline held in to the rows' content (their icon's and label's edge)
/// rather than shadcn's 1px edge to edge.
#[derive(IntoElement, Default)]
pub struct MenuSeparator;
impl MenuSeparator { pub fn new() -> Self { MenuSeparator } }
impl RenderOnce for MenuSeparator {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex_none().h(px(SEP_W)).my(px(SEP_MY)).mx(px(geo().rule_inset)).bg(color::border())
    }
}

#[cfg(test)]
mod tests {
    use super::{on_the_way, next_row, typed_row};

    #[test]
    fn arrows_skip_disabled_rows_and_wrap() {
        let on = [true, false, true, true];
        assert_eq!(next_row(&on, None, 1), Some(0), "↓ from the menu itself: the first row");
        assert_eq!(next_row(&on, None, -1), Some(3), "↑ from the menu itself: the last row");
        assert_eq!(next_row(&on, Some(0), 1), Some(2), "past the disabled one");
        assert_eq!(next_row(&on, Some(3), 1), Some(0), "round the end");
        assert_eq!(next_row(&on, Some(0), -1), Some(3));
        assert_eq!(next_row(&on, Some(1), 1), Some(0), "from a disabled row the pointer lit: as from nowhere");
        assert_eq!(next_row(&on, Some(2), i32::MIN), Some(0));
        assert_eq!(next_row(&on, Some(0), i32::MAX), Some(3));
        assert_eq!(next_row(&[false, false], None, 1), None);
    }

    #[test]
    fn letters_find_rows() {
        let l = [Some("Rename"), Some("Copy"), Some("Refresh"), None, Some("Delete")];
        assert_eq!(typed_row(&l, None, "r"), Some(0));
        assert_eq!(typed_row(&l, Some(0), "r"), Some(2), "the same letter again: the next");
        assert_eq!(typed_row(&l, Some(2), "r"), Some(0), "round the end");
        assert_eq!(typed_row(&l, Some(0), "ref"), Some(2), "a longer prefix");
        assert_eq!(typed_row(&l, Some(2), "d"), Some(4));
        assert_eq!(typed_row(&l, None, "x"), None);
    }
    use gpui::{Bounds, Pixels, point, px, size};

    fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> { Bounds::new(point(px(x), px(y)), size(px(w), px(h))) }
    fn way(exit: (f32, f32), row: Bounds<Pixels>, sub: Bounds<Pixels>, p: (f32, f32)) -> bool {
        on_the_way(point(px(p.0), px(p.1)), point(px(exit.0), px(exit.1)), row, sub)
    }

    #[test]
    fn the_way_to_a_submenu_on_the_right() {
        // a row 204..396 at y 100..132, left by its right edge at y 116; the submenu (sideOffset 0 off the row) at 396..596, 97..297
        let (row, sub) = (b(204., 100., 192., 32.), b(396., 97., 200., 200.));
        assert!(way((396., 116.), row, sub, (396.5, 116.)), "the trough between them");
        assert!(way((390., 116.), row, sub, (393., 140.)), "down towards the submenu's bottom corner");
        assert!(way((390., 116.), row, sub, (395., 105.)), "up towards its top corner");
        assert!(!way((390., 116.), row, sub, (380., 160.)), "back under the row");
        assert!(!way((390., 116.), row, sub, (395., 60.)), "above the submenu");
        assert!(!way((390., 116.), row, sub, (391., 200.)), "straight down: off the triangle");
    }

    #[test]
    fn the_way_to_a_submenu_on_the_left() {
        // the 页宽 case: a row 604..796 at y 50..82, left by its left edge; the submenu at 404..604, 47..171
        let (row, sub) = (b(604., 50., 192., 32.), b(404., 47., 200., 124.));
        assert!(way((604., 52.), row, sub, (604., 52.)), "the trough");
        assert!(way((610., 60.), row, sub, (605., 100.)), "down-left towards the submenu's bottom corner");
        assert!(!way((610., 60.), row, sub, (620., 60.)), "back over the row");
        assert!(!way((700., 82.), row, sub, (700., 110.)), "straight down to 阅读模式");
        assert!(!way((610., 60.), row, sub, (605., 20.)), "above the submenu");
    }
}
