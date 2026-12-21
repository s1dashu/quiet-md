//! Left pane: document list with search. Rows, sections and footer, sunken:
//! no panel, border or shadow, straight on the window surface (only the note
//! floats). 30pt rows 1pt apart (`ROW_GAP`), selection pill radius 9.

 
use crate::theme::{self, Theme};
use crate::ui::icon;
use gpui::{prelude::FluentBuilder, *};

/// Row "…" menu geometry (`design::menu`): rows, separators, padding.
pub(crate) const ROW_MENU_W: f32 = crate::design::menu_w::SM;
pub(crate) const ROW_ITEM: f32 = crate::design::menu::ROW_H;
pub(crate) const ROW_DIVIDER: f32 = crate::design::menu::SEP_H;
pub(crate) const ROW_ITEMS: usize = 11;
pub(crate) const ROW_DIVIDERS: usize = 2;

pub(crate) const fn row_menu_height(items: usize, dividers: usize) -> f32 {
    crate::design::menu::PAD * 2. + items as f32 * ROW_ITEM + dividers as f32 * ROW_DIVIDER
}

const _: () = assert!(row_menu_height(ROW_ITEMS, ROW_DIVIDERS) == 377.);

/// Sidebar geometry (measured from the window edge), shared by the
/// document sidebar and 设置's: selection pills start 14pt in, every row is
/// 30pt with radius 9, `ROW_GAP` (1) apart, glyphs (18pt) centre at 37pt and
/// labels start at 54pt; groups are 16pt apart, a section header is 34pt
/// (6 above its 28pt label).
pub(crate) const SB_X: f32 = 14.;

/// The sidebar button's glyph: a phone's drawer opens and closes on the
/// three bars, the desktop's panel on its show / hide pair.
pub(crate) fn toggle_glyph(_open: bool) -> &'static str {
    if crate::design::touch() { "menu" } else { "sidebar" }
}

/// Where the sidebar button starts on a touch screen: its glyph centred on
/// the nav's icon column (`SB_X` + a row's 6 + half its 20pt icon box).
pub(crate) const TOUCH_BUTTON_X: f32 = SB_X + 6. + 10. - crate::design::T.tool_h / 2.;
/// 44pt on touch (the HIG's smallest target).
pub(crate) const ROW_H: f32 = if crate::design::touch() { 44. } else { 30. };

/// How far each level of the tree steps in (rows, and dragging a row across levels): 14 (the
/// maintainer's pick, 2026-11-25, after trying 12, 14 and 18).
pub(crate) const INDENT: f32 = 14.;

pub(crate) const DOC_ROW_H: f32 = ROW_H;
pub(crate) const ROW_R: f32 = crate::design::radius::ROW;
pub(crate) const ROW_GAP: f32 = crate::design::G.sidebar_gap;
pub(crate) const ROW_ICON: f32 = if crate::design::touch() { 22. } else { 18. };
pub(crate) const GROUP_GAP: f32 = 16.;
/// Room above each top-level folder's heading after the first: the groups stand apart.
pub(crate) const TOP_GAP: f32 = 12.;
/// How far the list tucks up under the window's header, its first heading that much nearer the
/// traffic lights (a centre 35pt below theirs, as in macOS 26's Notes).
pub(crate) const LIST_LIFT: f32 = 4.;
pub(crate) const SECTION_H: f32 = 34.;
pub(crate) const SECTION_TOP: f32 = 6.;
/// 我的文档's heading is a row like the others: a `ROW_H` wash, `ROW_GAP` above the first row.
pub(crate) const LIBRARY_H: f32 = SECTION_TOP + ROW_H + ROW_GAP;

/// The footer row: like a row of the list (same pill, glyph and label columns) under
/// the footer line, so the bottom corner mirrors the top.
pub(crate) fn footer_row(id: &'static str, glyph: &'static str, label: &'static str) -> crate::design::focus::Focusable {
    crate::design::focus::focusable(div()
        .id(id)
        .h(px(ROW_H))
        .pl(px(6.))
        .pr(px(4.))
        .flex()
        .items_center()
        .rounded(px(ROW_R))
        .cursor_default()
        .text_size(px(theme::ui_font()))
        .line_height(px(20.))
        .text_color(Theme::sidebar_text())
        .hover(|s| s.bg(Theme::sidebar_hover()))
        .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().mr(px(9.)).child(icon(glyph, ROW_ICON, Theme::icon())))
        .child(label), ROW_R)
        .relative().children(crate::devtools::row_probe(label))
}

/// The account row's height (NavUser's size lg, h-12, held to the sidebar's scale) and avatar.
pub(crate) const ACCOUNT_H: f32 = 44.;
/// The account row's slot (`footer_slot`): the part of the sidebar's picture kept at the window's bottom.
#[cfg(target_family = "wasm")]
pub(crate) const SNAP_FOOT: f32 = 6. + ACCOUNT_H + 10.;
pub(crate) const ACCOUNT_AVATAR: f32 = 28.;
/// The account menu's label: a 32 avatar, py-1.5 round it.
pub(crate) const ACCOUNT_LABEL_H: f32 = 44.;
/// Where the avatar starts and the room after it. Touch: centred on the rows' icon column (16 in)
/// and the name on their label column (35 in), as 设置 sits right above it there.
pub(crate) const ACCOUNT_LEFT: f32 = if crate::design::touch() { 16. - ACCOUNT_AVATAR / 2. } else { 6. };
pub(crate) const ACCOUNT_GAP: f32 = if crate::design::touch() { 35. - ACCOUNT_LEFT - ACCOUNT_AVATAR } else { 8. };
pub(crate) const ACCOUNT_SLOT: &str = "account-row";

/// The avatar (the picture, else the initial), and the name over the email (one line when they're
/// the same, or no name): NavUser's `grid text-sm leading-tight`, the email in text-xs.
pub(crate) fn account_who(name: &str, email: &str, picture: Option<String>, avatar: f32, gap: f32) -> Div {
    let shown = if name.is_empty() { email } else { name };
    div().flex_1().min_w_0().flex().items_center().gap(px(gap))
        .child(crate::design::Avatar::new(shown).sized(avatar).picture(picture))
        .child(div().flex_1().min_w_0().flex().flex_col().line_height(px(18.))
            .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(Theme::text()).child(shown.to_string()))
            .when(!name.is_empty() && name != email, |d| d.child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(Theme::text_caption()).child(email.to_string()))))
}

/// The footer's divider and padding around `row`.
pub(crate) fn footer_slot(row: impl IntoElement) -> Div {
    div().pt(px(6.)).pb(px(10.)).px(px(SB_X)).child(row)
}

/// The room under the footer's last row. `inset`: what the system keeps at the bottom (a phone's
/// gesture bar), already under the sidebar; the row rests just above that, not 10 more.
pub(crate) fn footer_pad(inset: f32) -> f32 { if inset > 0. { (10. - inset).max(2.) } else { 10. } }

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Check {
    Off,
    Partial,
    On,
}

/// The batch checkbox: `design::Checkbox`, with 部分选中 as its indeterminate state.
pub(crate) fn checkbox(state: Check, disabled: bool) -> crate::design::Checkbox {
    crate::design::Checkbox::new(state == Check::On).partial(state == Check::Partial).disabled(disabled)
}

/// The drawer closes once another document or page opens from it. `from`:
/// what was shown when it opened (`None` while it is closed). True: it stays.
pub(crate) fn drawer_stays<K: Clone + PartialEq>(from: &mut Option<K>, open: bool, current: &K) -> bool {
    if !open { *from = None; return false }
    let stays = from.get_or_insert_with(|| current.clone()) == current;
    if !stays { *from = None; }
    stays
}

#[cfg(test)]
mod tests {
    use super::{drawer_stays, footer_pad};

    #[test]
    fn the_footer_rests_on_the_gesture_bar() {
        assert_eq!(footer_pad(0.), 10.);
        // a thin bar counts towards the 10, a tall one needs none of it
        assert_eq!((footer_pad(4.), footer_pad(24.), footer_pad(48.)), (6., 2., 2.));
    }

    #[test]
    fn the_drawer_closes_once_another_document_opens() {
        let (a, b) = (Some("a".to_string()), Some("b".to_string()));
        let mut from = None;
        assert!(!drawer_stays(&mut from, false, &a) && from.is_none());
        // Opened over a: stays while a is open, also after a frame or two.
        assert!(drawer_stays(&mut from, true, &a) && drawer_stays(&mut from, true, &a));
        // b chosen in it: closes, and forgets a.
        assert!(!drawer_stays(&mut from, true, &b) && from.is_none());
        // Opened again over b, or with nothing open, then a document chosen.
        assert!(drawer_stays(&mut from, true, &b));
        assert!(!drawer_stays(&mut from, false, &b) && from.is_none());
        assert!(drawer_stays(&mut from, true, &None) && !drawer_stays(&mut from, true, &a));
    }
}
