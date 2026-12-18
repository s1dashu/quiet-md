//! shadcn's Select: a trigger showing the choice (`Field::select`, small) and, while open, its list
//! hanging off it (`hang`, its right edge on the trigger's), each row a `MenuItem` checked on the
//! choice. Controlled: the owner keeps whether it is open and which row is lit, and hears what the
//! pointer and the keys ask (`SelectEvent`).
//!
//! The keys are the trigger's (design/FOCUS.md): Tab reaches it, ↩ / space open it; open, the
//! focus stays on it, ↑ ↓ light the row before and after (the ends stay put), ↩ / space pick the
//! lit row and Esc closes, the focus still on the trigger, and the same key's release doesn't click
//! it open again (`focus::eat_key_up`). Opened by the pointer the list takes the keys (no ring
//! anywhere), and closed the focus goes back to where it was.
//!
//! Under the trigger is GPUI Kit's select root (`gpui_base::Select`): a combobox to a screen reader,
//! expanded or not, with its value, opened and closed by the reader's actions; it holds the
//! trigger's focus, the `Field` showing its ring. The keys stay these, under a context of our own.
//!
//! ```ignore
//! Select::new("browser", "Safari", on).items(rows).picked(Some(1)).open(w.menu.is_some()).lit(w.menu)
//! ```

use super::{Field, FieldSize, MenuItem, Popover, menu};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What the select asks of its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectEvent {
    /// The trigger clicked shut, or ↩ / space on it.
    Open,
    /// Esc, the trigger clicked open, a press outside the list.
    Close,
    /// ↑ ↓ or the pointer on a row.
    Highlight(usize),
    /// A row clicked, or ↩ / space on the lit one.
    Pick(usize),
}

/// A row of the list.
pub struct SelectItem { id: SharedString, label: SharedString, badge: Option<SharedString> }
impl SelectItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self { SelectItem { id: id.into(), label: label.into(), badge: None } }
    /// A secondary badge after the label (a theme's 内置).
    pub fn badge(mut self, b: Option<SharedString>) -> Self { self.badge = b; self }
}

/// How the list is drawn: a menu (`menu_w::SM`, modal, capped to the room below or above and
/// scrolling the rest), or a column `w` wide scrolling past `max_h` under the shared scrollbar
/// `key` (a long list, not modal).
#[derive(Clone, Copy)]
pub enum SelectList { Menu, Scroll { w: f32, max_h: f32, key: &'static str } }

type On = Rc<dyn Fn(SelectEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Select {
    id: SharedString, value: SharedString, items: Vec<SelectItem>, picked: Option<usize>, open: bool, lit: Option<usize>,
    list_id: SharedString, list: SelectList, sheet: bool, full: bool, on: On,
}

impl Select {
    /// The trigger `id` showing `value`; `on` hears the events.
    pub fn new(id: impl Into<SharedString>, value: impl Into<SharedString>, on: impl Fn(SelectEvent, &mut Window, &mut App) + 'static) -> Self {
        let id = id.into();
        Select { list_id: format!("{id}-list").into(), id, value: value.into(), items: vec![], picked: None, open: false, lit: None, list: SelectList::Menu, sheet: false, full: false, on: Rc::new(on) }
    }
    pub fn items(mut self, items: Vec<SelectItem>) -> Self { self.items = items; self }
    /// The row checked: the current choice.
    pub fn picked(mut self, i: Option<usize>) -> Self { self.picked = i; self }
    /// Its list is open.
    pub fn open(mut self, on: bool) -> Self { self.open = on; self }
    /// The row lit while open (the pointer's or the keys'; ↑ ↓ start from the first without one).
    pub fn lit(mut self, i: Option<usize>) -> Self { self.lit = i; self }
    /// The list's id (its popover's).
    pub fn list_id(mut self, id: impl Into<SharedString>) -> Self { self.list_id = id.into(); self }
    pub fn list(mut self, l: SelectList) -> Self { self.list = l; self }
    /// A phone's: the owner shows the rows (`rows`) in its sheet, the trigger draws no list.
    pub fn sheet(mut self, on: bool) -> Self { self.sheet = on; self }
    /// The trigger as wide as its row (a phone's settings, `rows::RowControl`).
    pub fn full(mut self) -> Self { self.full = true; self }

    /// The rows, lit and checked, each telling `on` when the pointer is on it and when it is clicked.
    pub fn rows(&self) -> Vec<AnyElement> {
        self.items.iter().enumerate().map(|(i, it)| {
            let (hover, click) = (self.on.clone(), self.on.clone());
            let lit = self.lit;
            MenuItem::new(it.id.clone()).label(it.label.clone()).selected(lit == Some(i))
                .children(it.badge.clone().map(|b| super::Badge::secondary(crate::l10n::label(&b))))
                .checked(self.picked == Some(i))
                .on_hover(move |on: &bool, window, cx| if *on && lit != Some(i) { hover(SelectEvent::Highlight(i), window, cx) })
                .on_click(move |_, window, cx| click(SelectEvent::Pick(i), window, cx))
                .into_any_element()
        }).collect()
    }

    /// What a key on the open trigger asks, for a list `n` long lit at `lit`.
    pub fn key(key: &str, lit: usize, n: usize) -> Option<SelectEvent> {
        match key {
            "escape" => Some(SelectEvent::Close),
            "up" => Some(SelectEvent::Highlight(lit.saturating_sub(1))),
            "down" => Some(SelectEvent::Highlight((lit + 1).min(n.saturating_sub(1)))),
            "enter" | "space" => Some(SelectEvent::Pick(lit)),
            _ => None,
        }
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let anchor = window.use_keyed_state((ElementId::from(self.id.clone()), "anchor"), cx, |_, _| Rc::new(Cell::new(None::<Bounds<Pixels>>))).read(cx).clone();
        let key = |k: &'static str| (ElementId::from(self.id.clone()), k);
        let focus = window.use_keyed_state(key("focus"), cx, |_, cx| cx.focus_handle().tab_stop(true)).read(cx).clone();
        let key_focus = focus.clone();
        // opened by the pointer: the list's keys, and where the focus was before
        let (list_focus, before) = (window.use_keyed_state(key("list-focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone(),
            window.use_keyed_state(key("before"), cx, |_, _| Rc::new(RefCell::new(None::<FocusHandle>))).read(cx).clone());
        if !self.open && list_focus.is_focused(window) {
            let back = before.borrow_mut().take();
            window.defer(cx, move |window, cx| match back { Some(h) => window.focus(&h, cx), None => window.blur(cx) });
        }
        let (open, lit, n) = (self.open, self.lit.unwrap_or(0), self.items.len());
        let keys = move |on: On| move |ev: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            if ev.keystroke.modifiers.modified() { return }
            let Some(e) = Select::key(&ev.keystroke.key, lit, n) else { return };
            // ↩ / space picked: their release doesn't click the trigger open again
            if matches!(e, SelectEvent::Pick(_)) { super::focus::eat_key_up(); }
            cx.stop_propagation();
            on(e, window, cx);
        };
        let list = (self.open && !self.sheet).then(|| self.list_el(anchor.clone(), &list_focus, keys(self.on.clone())));
        let (on, toggle, lf, opened) = (self.on.clone(), self.on.clone(), list_focus.clone(), self.on.clone());
        let a = anchor.clone();
        let full = self.full;
        let trigger = Field::select(self.id.clone()).sized(FieldSize::Sm).max_w(px(220.)).open(open).focus(focus.clone());
        // a phone's row: the trigger across it (`Field`'s own `RowControl::fill`)
        let trigger = if full { trigger.w_full().max_w_full() } else { trigger };
        let trigger = trigger
            .child(div().min_w_0().truncate().child(super::ui_text::ui_text(self.value.clone())))
            .child(canvas(move |b, _, _| a.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .relative()
            .on_click(move |_, window, cx| {
                // opened by the pointer, which leaves the focus where it was: the list takes the keys
                if !open && !focus.is_focused(window) {
                    *before.borrow_mut() = window.focused(cx);
                    window.focus(&lf, cx);
                }
                toggle(if open { SelectEvent::Close } else { SelectEvent::Open }, window, cx)
            })
            .children(list);
        // GPUI Kit's select root: the combobox to a screen reader (expanded, its value, opened and
        // closed by its actions), holding the trigger's focus. Its keys are ours, under a context of
        // our own: ↑ ↓ on a shut one don't open it, and the keyboard stays on the trigger while open
        let kit = gpui_base::Select::new(ElementId::from((ElementId::from(self.id.clone()), "kit")))
            .open(open).focus_handle(&key_focus).key_context("QuietSelect")
            .accessibility_value(self.value.clone())
            .on_open_change(move |b, window, cx| opened(if b { SelectEvent::Open } else { SelectEvent::Close }, window, cx))
            .flex().when(full, |k| k.w_full())
            .child(trigger);
        div().flex().when(full, |d| d.w_full())
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.modifiers.modified() { return }
                if open { return keys(on.clone())(ev, window, cx) }
                // shut: ↩ / space open it (no click comes on their release: the root has none)
                if matches!(ev.keystroke.key.as_str(), "enter" | "space") { cx.stop_propagation(); on(SelectEvent::Open, window, cx) }
            })
            .child(kit)
    }
}

impl Select {
    /// The open list, hanging off the trigger measured last frame.
    fn list_el(&self, anchor: Rc<Cell<Option<Bounds<Pixels>>>>, focus: &FocusHandle, keys: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static) -> AnyElement {
        let Some(b) = anchor.get() else { return Empty.into_any_element() };
        let rows = self.rows();
        let (close, out) = (self.on.clone(), self.on.clone());
        // a press on the trigger itself: its click closes the list
        let outside = move |ev: &MouseDownEvent, window: &mut Window, cx: &mut App| if !anchor.get().is_some_and(|b| b.contains(&ev.position)) { out(SelectEvent::Close, window, cx) };
        let (pos, corner) = super::hang(b, super::Align::End, None);
        let place = anchored().anchor(corner).position(pos).snap_to_window_with_margin(menu::margin());
        let list = match self.list {
            SelectList::Menu => Popover::new(self.list_id.clone()).menu().w(px(super::menu_w::SM))
                .modal(move |window, cx| close(SelectEvent::Close, window, cx))
                .on_mouse_down_out(outside).children(rows).fit(super::room(pos, corner)).into_any_element(),
            SelectList::Scroll { w, max_h, key } => {
                let h = super::scroll::handle(key);
                Popover::new(self.list_id.clone()).on_mouse_down_out(outside)
                    .child(super::scroll::make_room(div().id(key).w(px(w)).max_h(px(max_h)).overflow_y_scroll().track_scroll(&h).py(px(menu::PAD)).flex().flex_col(), key, menu::PAD)
                        .children(rows).child(super::scroll::bar(key, &h, super::geo().menu_r)))
                    .into_any_element()
            }
        };
        // `anchored` moves by whole points from where it is laid out, halves away from there: laid
        // out at the window's corner, as a list drawn at the window's root is, not at the trigger
        div().absolute().left(-b.origin.x).top(-b.origin.y)
            .child(deferred(place.child(div().track_focus(focus).on_key_down(keys).child(list))).with_priority(crate::design::layer::MENU)).into_any_element()
    }
}
