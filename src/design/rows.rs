//! A settings page's pieces (设置, and pages laid out like it: 同步, 账号): titled groups of rows in
//! one card, a row's words with its control at the right, or under them on a phone.

use crate::design::{Card, Field, Pointer, Segmented, Separator, Switch};
use crate::theme::{self, Theme};
use gpui::*;

pub const COLUMN_W: f32 = 640.;

/// A titled group: the caption above, then the rows in one card, split by
/// `Separator`s.
pub fn group(id: impl Into<ElementId>, title: Option<&'static str>, rows: Vec<AnyElement>) -> Div {
    let n = rows.len();
    let mut card = Card::new(id).w_full().overflow_hidden();
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(div().w_full().flex().flex_col().child(r));
        if i + 1 < n { card = card.child(Separator::new()); }
    }
    // the caption hangs over its own card (`label_gap`), sections stand `section_gap` apart
    div().w_full().flex().flex_col().gap(px(crate::design::geo().label_gap)).children(title.map(caption)).child(card)
}

/// A pressable row of a `group` card rounds its outer corners as the card does, so its hover
/// fill stays inside the card (a clip here is square: the card's own corners don't trim it).
pub fn card_edges<E: Styled>(e: E, first: bool, last: bool) -> E {
    let r = px(crate::design::geo().card_r);
    let e = if first { e.rounded_t(r) } else { e };
    if last { e.rounded_b(r) } else { e }
}

pub fn caption(t: &'static str) -> Div {
    div().px(px(4.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 5.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(t)
}

thread_local! {
    /// The settings page being drawn is a phone's (`render_settings`): a field's or a choice's row stacks.
    pub static NARROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A setting's control, as `row` lays it out on a phone: a field, a dropdown or a segmented choice
/// goes under the words, the card's width; a switch or a button stays at the right.
pub trait RowControl: IntoElement + Sized {
    fn stacks(&self) -> bool { false }
    fn fill(self) -> AnyElement { self.into_any_element() }
}
impl RowControl for Field {
    fn stacks(&self) -> bool { true }
    fn fill(self) -> AnyElement { self.w_full().max_w_full().into_any_element() }
}
impl RowControl for crate::design::Select {
    fn stacks(&self) -> bool { true }
    fn fill(self) -> AnyElement { self.full().into_any_element() }
}
impl RowControl for Segmented { fn stacks(&self) -> bool { true } }
impl RowControl for crate::design::focus::Focusable {}
impl RowControl for crate::design::Button {}
impl RowControl for Div {}
impl RowControl for Stateful<Div> {}
impl RowControl for AnyElement {}

/// A control of a few parts holding a field (a field and its 添加): stacks as a field does, `0` laid
/// out to the card's width (`narrow`).
#[derive(IntoElement)]
pub struct Wide(pub Div);
impl RenderOnce for Wide { fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement { self.0 } }
impl RowControl for Wide {
    fn stacks(&self) -> bool { true }
    fn fill(self) -> AnyElement { self.0.w_full().into_any_element() }
}

/// The settings page being drawn is a phone's: what stacks goes under the words.
pub fn narrow() -> bool { NARROW.get() }

/// One setting: `design::Item`, its control on the right; on a phone a field's, a dropdown's or a
/// segmented choice's under the words instead, the card's width, so the words keep the width to read
/// in (in 0.2.5 a 200pt field beside them left four characters to a line).
pub fn row(title: impl Into<SharedString>, desc: Option<SharedString>, control: impl RowControl) -> Div {
    let stack = NARROW.get() && control.stacks();
    let control = if stack { control.fill() } else { control.into_any_element() };
    div().w_full().child(crate::design::Item::new(title).description(desc).stacked(stack).child(control))
}

pub fn desc(s: &'static str) -> Option<SharedString> { Some(s.into()) }

/// A `Switch` that takes the click (the switch itself only draws).
pub fn switch(id: impl Into<ElementId>, on: bool) -> crate::design::focus::Focusable {
    let id = id.into();
    crate::design::focus::focusable(div().id(id.clone()).flex_none().flex().items_center().cursor_control().child(Switch::new(id, on)), 10.).kind(crate::design::focus::Kind::Switch(on))
}
