//! Quiet's design system (settled 2026-11-22, docs/design/DESIGN_SYSTEM.md): shadcn/ui (MIT),
//! **Nova's colours** — the Neutral theme, fields on a hairline, `accent` under the pointer, `muted`
//! for what is selected — on **Vega's geometry**: 36pt controls at `rounded-md`, `rounded-md` menus
//! over `rounded-sm` rows of 32, popovers padded 16, a 40pt table head over 8pt cell padding; all
//! corners hang off one base radius, `R` (12: controls 10, rows 8, cards 16). Popovers and cards take **affectUI's edge** (MIT, github.com/flohoeller/affectui;
//! `shadow::popover`, `shadow::frame`): one 0.5pt ring and a soft drop, not shadcn's 1px ring over a
//! shadow.
//!
//! Tokens live here; the components built from them in the submodules (docs/design/COMPONENTS.md),
//! all of them live in the 组件库 panel (`crate::gallery`, `quiet_md --components`). Every token reads `theme::dark()` when called.
//! shadcn's colours are OKLCH; the hex here is their sRGB.

// A token set: the whole of it is kept, ahead of the components that will use each token.
#![allow(dead_code)]

mod base;
pub mod tooltip;
pub mod ui_text;
pub mod badge;
pub mod button;
pub mod calendar;
pub mod card;
pub mod control;
#[cfg(test)]
mod contract;
pub mod dialog;
pub mod field;
pub mod focus;
pub mod input;
pub mod kit;
pub mod layer;
pub mod menu;
pub mod motion;
pub mod rows;
pub mod scroll;
pub mod select;
pub mod status;
pub mod toast;
pub mod toolbar;

// The library's surface, whether or not every piece has a caller yet.
#[allow(unused_imports)]
pub use base::{editor_icon, icon, shell_icon};
#[allow(unused_imports)]
pub use badge::{Badge, Kbd, KbdGroup};
#[allow(unused_imports)]
pub use button::{Button, ButtonSize, ButtonVariant};
pub use calendar::Calendar;
#[allow(unused_imports)]
pub use card::{Card, CardContent, CardFooter, CardHeader, Item, Separator};
#[allow(unused_imports)]
pub use toast::{Toast, ToastTone};
#[allow(unused_imports)]
pub use control::{Checkbox, Radio, RadioGroup, Segment, Segmented, Slider, Swatch, Switch};
#[allow(unused_imports)]
pub use dialog::{Dialog, DialogFocus, scrim, set_keyboard};
#[allow(unused_imports)]
pub use field::{Field, FieldError, FieldGroup, FieldSize, Label, Textarea};
pub use input::Input;
#[allow(unused_imports)]
pub use scroll::ScrollBar;
pub use select::{Select, SelectEvent, SelectItem, SelectList};
#[allow(unused_imports)]
pub use status::{Avatar, Notice, Progress, Spinner, StatusDot};
pub use menu::{Align, MenuItem, MenuLabel, MenuSeparator, Popover, beside, beside_row, record_row, painted_row, menu_has_focus, beside_in, hang, room, sub_hover, sub_move, submenu_area};
pub use toolbar::{ButtonGroup, ButtonGroupSeparator, Toggle, ToggleGroup, Toolbar};
#[cfg(not(target_family = "wasm"))]
pub use toolbar::ToggleSize;

/// The pointer over a control (docs/design/DESIGN_SYSTEM.md「指针」): a button, a select's trigger, a
/// switch, a checkbox, a tab, a swatch, a card takes the pointing hand (maintainer 2026-12-05, after
/// #538 had them all on the arrow). Rows in a menu or a list keep the arrow (Radix's items are
/// `cursor-default`), as does anything disabled; text takes the I-beam, what drags `OpenHand`.
pub const CONTROL_CURSOR: gpui::CursorStyle = gpui::CursorStyle::PointingHand;
/// `cursor_control()` on anything styled: the pointer of a control (`CONTROL_CURSOR`).
pub trait Pointer: gpui::Styled + Sized {
    fn cursor_control(self) -> Self { self.cursor(CONTROL_CURSOR) }
}
impl<T: gpui::Styled> Pointer for T {}

use crate::theme::{dark, rgbaf};
use gpui::{BoxShadow, Bounds, Corners, Hsla, Pixels, Window, point, px, rgb};

pub use crate::theme::neutral;

fn hex(v: u32) -> Hsla { rgb(v).into() }
/// `light` in the light look, `dark` in the dark one.
fn pick(light: u32, dark_v: u32) -> Hsla { hex(if dark() { dark_v } else { light }) }
/// `c / a` in Tailwind: the colour at an opacity.
pub fn alpha(mut h: Hsla, a: f32) -> Hsla { h.a *= a; h }

/// Semantic colours: shadcn's theme variables (Neutral).
///
/// One change for shadcn's dark look: its page is 0.145 and its popovers 0.205, but Quiet's dark
/// page is lighter (#1c1c1c), so popovers and cards go one step up (0.269) and `accent`, drawn on
/// them, with them (0.371, shadcn's own dark accent on its site).
pub mod color {
    use super::{alpha, hex, neutral::*, pick};
    use crate::theme::dark;
    use gpui::Hsla;

    /// Body text, labels, header names.
    pub fn foreground() -> Hsla { pick(N950, N50) }
    /// The page under everything: the note's own ground.
    pub fn background() -> Hsla { crate::theme::Theme::bg_body() }
    pub fn popover() -> Hsla { pick(N0, N800) }
    /// Section cards and grouped panels: semi-transparent when the window uses external blur.
    pub fn card() -> Hsla {
        if crate::theme::transparent_window() { alpha(popover(), if dark() { 0.45 } else { 0.55 }) } else { popover() }
    }
    pub fn primary() -> Hsla { pick(N900, N200) }
    pub fn primary_foreground() -> Hsla { pick(N50, N900) }
    pub fn secondary() -> Hsla { pick(N100, N800) }
    pub fn secondary_foreground() -> Hsla { pick(N900, N50) }
    /// What is selected.
    pub fn muted() -> Hsla {
        if crate::theme::transparent_window() { alpha(pick(N950, N0), if dark() { 0.08 } else { 0.05 }) } else { pick(N100, N800) }
    }
    /// Captions, icons, row numbers.
    pub fn muted_foreground() -> Hsla { pick(N500, N400) }
    /// Selected text in a field: Quiet's blue at 24%, as in the document (`Theme::selection`).
    pub fn selection() -> Hsla { crate::theme::Theme::selection() }
    /// Placeholders: shadcn's `muted-foreground`.
    pub fn placeholder() -> Hsla { muted_foreground() }
    /// Under the pointer; a ghost button that is on.
    pub fn accent() -> Hsla { pick(N100, N700) }
    /// A ghost button under the pointer on a raised surface in the dark (white 6%, ours: there
    /// shadcn's `muted/50` would be the surface itself, and `accent`, #404040, is its "on"); `accent`
    /// in the light.
    pub fn accent_hover() -> Hsla { if dark() { alpha(hex(N0), 0.06) } else { accent() } }
    pub fn accent_foreground() -> Hsla { pick(N900, N50) }
    /// oklch(0.577 0.245 27.325) / oklch(0.704 0.191 22.216).
    pub fn destructive() -> Hsla { pick(0xe7000b, 0xff6467) }
    /// A destructive row or button: `destructive/10`, `/20` in the dark.
    pub fn destructive_soft() -> Hsla { alpha(destructive(), if dark() { 0.2 } else { 0.1 }) }
    /// A destructive button under the pointer: `destructive/20`, `/30` in the dark.
    pub fn destructive_hover() -> Hsla { alpha(destructive(), if dark() { 0.3 } else { 0.2 }) }
    /// Needs the person (a folder's sync waiting on them): Tailwind's amber-500, amber-400 in the
    /// dark (shadcn has no warning colour; its charts and docs reach for amber).
    pub fn warning() -> Hsla { pick(0xfe9a00, 0xffb900) }
    /// Text on `warning_soft`: amber-700 / amber-300.
    pub fn warning_foreground() -> Hsla { pick(0xbb4d00, 0xffd230) }
    /// A notice that needs the person: `warning/10`, `/15` in the dark.
    pub fn warning_soft() -> Hsla { alpha(warning(), if dark() { 0.15 } else { 0.1 }) }
    /// Done, good to go (the header's Restart to update button): Tailwind's green-600, green-500 in
    /// the dark (shadcn has no success colour; like `warning`, its charts and docs reach for Tailwind's).
    pub fn success() -> Hsla { pick(0x00a63e, 0x00c950) }
    /// Marks on `success`: white in both looks.
    pub fn success_foreground() -> Hsla { hex(N0) }
    pub fn border() -> Hsla { if dark() { alpha(hex(N0), 0.10) } else { hex(N200) } }
    pub fn input() -> Hsla { if dark() { alpha(hex(N0), 0.15) } else { hex(N200) } }
    /// The keyboard's and the selection's mark.
    pub fn ring() -> Hsla { pick(N400, N500) }

    /// A field's fill: `input/30` in the dark; in the light shadcn's is transparent over a white
    /// ground, drawn here as that white (GPUI paints a shadow under the box as well as round it,
    /// so a transparent field with shadow-xs would show it through).
    pub fn field() -> Hsla { if dark() { alpha(input(), 0.30) } else { hex(N0) } }
    /// A field under the pointer: `input/50` in the dark, nothing otherwise.
    pub fn field_hover() -> Hsla { if dark() { alpha(input(), 0.50) } else { field() } }
    /// `muted/50`: a table row under the pointer.
    pub fn muted_half() -> Hsla { alpha(muted(), 0.5) }
    /// `primary/80`: the primary button under the pointer.
    pub fn primary_hover() -> Hsla { alpha(primary(), 0.8) }
    /// The secondary button under the pointer: `color-mix(in oklch, var(--secondary), var(--foreground)
    /// 5%)` (style-vega.css), both grey, so OKLCH L 0.95 × 0.97 + 0.05 × 0.145 = 0.92875 / dark 0.95 ×
    /// 0.269 + 0.05 × 0.985 = 0.30485, to sRGB by CSS Color 4 (OKLab, gamma-encoded).
    pub fn secondary_hover() -> Hsla { pick(0xe7e7e7, 0x2f2f2f) }
    /// `ring/50`: the focus halo round a field with the keyboard in it.
    pub fn focus_ring() -> Hsla { alpha(ring(), 0.5) }
    /// An off switch's track: `input`, `input/80` in the dark.
    pub fn switch_off() -> Hsla { if dark() { alpha(input(), 0.8) } else { input() } }
    /// What a disabled control's text comes to: shadcn has no colour for it, the control goes
    /// `opacity-50`, so `foreground` at 50%.
    pub fn disabled() -> Hsla { alpha(foreground(), 0.5) }
    /// shadcn's overlay under a dialog: `black/10`.
    pub fn overlay() -> Hsla { crate::theme::rgbaf(0, 0, 0, 0.1) }

    // shadcn's sidebar names (themes.ts `sidebar-*`), over what Quiet's sidebar does draw: it sits
    // on the window's own ground (`theme.rs`, CLAUDE.md), so these are `Theme`'s, not shadcn's values.
    /// `sidebar`: the window's ground the sidebar sits on.
    pub fn sidebar() -> Hsla { crate::theme::Theme::window() }
    /// `sidebar-foreground`: a row's label.
    pub fn sidebar_foreground() -> Hsla { crate::theme::Theme::sidebar_text() }
    /// `sidebar-primary`: the sidebar has none of its own, so the app's `primary`.
    pub fn sidebar_primary() -> Hsla { primary() }
    pub fn sidebar_primary_foreground() -> Hsla { primary_foreground() }
    /// `sidebar-accent`: the selected row (`data-active`); a row under the pointer is fainter
    /// (`Theme::sidebar_hover`), where shadcn takes `sidebar-accent` for both.
    pub fn sidebar_accent() -> Hsla { crate::theme::Theme::sidebar_selected() }
    /// `sidebar-accent-foreground`: the selected row's label.
    pub fn sidebar_accent_foreground() -> Hsla { crate::theme::Theme::sidebar_text_on() }
    /// `sidebar-border`: the sidebar draws none (no panel, border or shadow); the app's `border`.
    pub fn sidebar_border() -> Hsla { border() }
    /// `sidebar-ring`: the edge of a row being renamed, the sidebar's one focus mark.
    pub fn sidebar_ring() -> Hsla { crate::theme::Theme::sidebar_field_edge() }

    // shadcn's chart colours, Neutral (themes.ts `chart-1` … `chart-5`, the same in both looks):
    // oklch(0.87 0 0), (0.556 0 0), (0.439 0 0), (0.371 0 0), (0.269 0 0), in sRGB by CSS Color 4.
    pub fn chart_1() -> Hsla { hex(N300) }
    pub fn chart_2() -> Hsla { hex(N500) }
    pub fn chart_3() -> Hsla { hex(N600) }
    pub fn chart_4() -> Hsla { hex(N700) }
    pub fn chart_5() -> Hsla { hex(N800) }
}

/// The option colours of 单选 / 多选 (shadcn has none; ours), the twenty slots files store by number:
/// - 0–9, the design system's chips: Tailwind's 200 fill under its 800 text; in the dark its 950 at
///   60% under the 400 / 500.
/// - 10–19, 飞书多维表格's deeper row (4cf23b9): its own fills and texts in the light; in the dark, as
///   Notion and 飞书 do, a low, muted fill (Tailwind's 800 at 55%) under the 200 of the same hue. They
///   went through the page's mirror (`theme::adapt`) before, which keeps a vivid colour's lightness:
///   a mid purple under a mid purple, unreadable (group report, 2026-12-11).
///
/// Every slot reads at least 4.5:1 (WCAG AA) in both looks, on the page and on a menu
/// (`chips_read_in_both_looks`).
pub mod chip {
    use super::{alpha, dark, hex};
    use gpui::Hsla;

    /// (light fill, light text, dark fill, dark fill opacity, dark text)
    pub struct Chip(pub u32, pub u32, pub u32, pub f32, pub u32);
    pub const BLUE: Chip = Chip(0xbedbff, 0x193cb8, 0x162456, 0.6, 0x8ec5ff);
    pub const LIME: Chip = Chip(0xd8f999, 0x3c6300, 0x192e03, 0.6, 0x7ccf00);
    pub const YELLOW: Chip = Chip(0xfff085, 0x894b00, 0x432004, 0.6, 0xf0b100);
    pub const ORANGE: Chip = Chip(0xffd6a7, 0x9f2d00, 0x441306, 0.6, 0xff6900);
    // rose-400 in the dark, not the 500 (#ff2056 read 4.4:1 on its fill), the same hue
    pub const ROSE: Chip = Chip(0xffccd3, 0xa50036, 0x4d0218, 0.6, 0xff637e);
    pub const PINK: Chip = Chip(0xfccee8, 0xa3004c, 0x510424, 0.6, 0xfb64b6);
    pub const PURPLE: Chip = Chip(0xe9d4ff, 0x6e11b0, 0x3c0366, 0.6, 0xc27aff);
    pub const CYAN: Chip = Chip(0xa2f4fd, 0x005f78, 0x053345, 0.6, 0x00d3f2);
    pub const SKY: Chip = Chip(0xb8e6fe, 0x00598a, 0x052f4a, 0.6, 0x00bcff);
    pub const ALL: [&Chip; 9] = [&BLUE, &LIME, &YELLOW, &ORANGE, &ROSE, &PINK, &PURPLE, &CYAN, &SKY];
    /// Slots 10–19: 飞书's fills and texts (light); Tailwind 800 at 55% under its 200 (dark).
    pub const DEEPER: [Chip; 10] = [
        Chip(0xbacefd, 0x0c296e, 0x193cb8, 0.55, 0xbedbff), // blue
        Chip(0xb7edb1, 0x124b0c, 0x016630, 0.55, 0xb9f8cf), // green
        Chip(0xf8e6ab, 0x5c3a00, 0x894b00, 0.55, 0xfff085), // yellow
        Chip(0xfed4a4, 0x6f3604, 0x9f2d00, 0.55, 0xffd6a7), // orange
        Chip(0xfbbfbc, 0x7a1512, 0x9f0712, 0.55, 0xffc9c9), // red
        Chip(0xf9aed9, 0x6c0d47, 0xa3004c, 0.55, 0xfccee8), // pink
        Chip(0xcdb2fa, 0x3a1b85, 0x5d0ec0, 0.55, 0xddd6ff), // violet
        Chip(0xa9efe6, 0x06443c, 0x005f5a, 0.55, 0x96f7e4), // teal
        Chip(0xb1e8fc, 0x0a4563, 0x00598a, 0.55, 0xb8e6fe), // sky
        Chip(0xdee0e3, 0x1f2329, 0x404040, 0.8, 0xe5e5e5),  // grey
    ];
    /// How many option colours there are.
    pub const SLOTS: usize = 20;

    fn of(c: &Chip) -> (Hsla, Hsla) { if dark() { (alpha(hex(c.2), c.3), hex(c.4)) } else { (hex(c.0), hex(c.1)) } }
    /// The `i`th colour (0–8), (fill, text).
    pub fn colors(i: usize) -> (Hsla, Hsla) { of(ALL[i]) }
    /// The grey option: `secondary` under `muted-foreground`.
    /// In the light its text a step darker than `muted-foreground` (#737373 read 4.35:1 on `secondary`).
    pub fn neutral() -> (Hsla, Hsla) { (super::color::secondary(), if dark() { super::color::muted_foreground() } else { hex(0x6b6b6b) }) }
    /// An option slot as files store it (any number, taken modulo `SLOTS`), (fill, text), in the look drawn.
    pub fn slot(slot: usize) -> (Hsla, Hsla) {
        match slot % SLOTS { s @ 0..9 => colors(s), 9 => neutral(), s => of(&DEEPER[s - 10]) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use gpui::Rgba;
        fn lum(c: Rgba) -> f32 {
            let ch = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
        }
        fn over(c: Hsla, under: Hsla) -> Rgba {
            let (c, u) = (Rgba::from(c), Rgba::from(under));
            let m = |v: f32, w: f32| w + (v - w) * c.a;
            Rgba { r: m(c.r, u.r), g: m(c.g, u.g), b: m(c.b, u.b), a: 1. }
        }

        #[test]
        fn chips_read_in_both_looks() {
            let mut bad = vec![];
            for dark in [false, true] {
                crate::theme::with_dark(dark, || {
                    for (where_, under) in [("page", super::super::color::background()), ("menu", super::super::color::popover())] {
                        for s in 0..SLOTS {
                            let (bg, fg) = slot(s);
                            let fill = over(bg, under);
                            let (a, b) = (lum(over(fg, fill.into())), lum(fill));
                            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                            if ratio < 4.5 { bad.push(format!("slot {s} {} on the {where_}: {ratio:.2}", if dark { "dark" } else { "light" })) }
                        }
                    }
                });
            }
            assert!(bad.is_empty(), "option colours under 4.5:1: {bad:?}");
        }
    }
}

/// How round the window's own corners are, in points: what a highlight drawn up to the window's
/// edge takes at a corner it shares with the window (`window_corners`), its outer edge on the
/// system's and its line, inside, as wide there as along the sides (a smaller radius has the
/// system's corner cut it thin and crooked: group report, 2026-12-10). 0 where the window has
/// none: full screen; on Windows also maximized.
/// - macOS: what AppKit rounds this window by, read from the window itself (`-[NSWindow
///   _cornerRadius]`, there from macOS 11 to 27): 16 on macOS 27.2 for Quiet's window, with or
///   without a toolbar (read and measured from a `winshot`, 2026-12-10). Where AppKit doesn't
///   answer: 16 from macOS 26 (the same reading on 27; 26's titled windows without a toolbar),
///   10 before (macOS 11–15's titled windows, the long-standing value; not read here).
/// - Windows: 8 on Windows 11 (build 22000 on), DWM's `DWMWCP_ROUND`, the default for a window
///   with a frame (Microsoft Learn, "Apply rounded corners in desktop apps for Windows 11"; 4 is
///   `DWMWCP_ROUNDSMALL`, which Quiet doesn't ask for); 0 on Windows 10, whose windows are square.
/// - Linux: 0, Quiet draws its own frame square (`WindowDecorations::Client`).
pub fn window_radius(window: &Window) -> f32 {
    if window.is_fullscreen() { return 0. }
    #[cfg(target_os = "macos")]
    {
        use objc::{msg_send, sel, sel_impl, runtime::{Object, Sel, BOOL, YES}};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let read = || -> Option<f32> {
            let RawWindowHandle::AppKit(h) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
            unsafe {
                let win: *mut Object = msg_send![h.ns_view.as_ptr() as *mut Object, window];
                if win.is_null() { return None }
                let sel = Sel::register("_cornerRadius");
                let can: BOOL = msg_send![win, respondsToSelector: sel];
                if can != YES { return None }
                let r: f64 = msg_send![win, _cornerRadius];
                (r.is_finite() && (0. ..=64.).contains(&r)).then_some(r as f32)
            }
        };
        // macOS 26 on: the system's glass is there (`NSGlassEffectView`, new in 26)
        return read().unwrap_or_else(|| if crate::platform::glass() { 16. } else { 10. });
    }
    #[cfg(target_os = "windows")]
    {
        if window.is_maximized() { return 0. }
        static WIN11: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        return if *WIN11.get_or_init(|| crate::theme::windows_build().is_some_and(|b| b >= 22000)) { 8. } else { 0. };
    }
    #[allow(unreachable_code)]
    0.
}

/// Corner radii for a box `b` (window coordinates) that runs up to the window's edges: a corner it
/// shares with the window's takes `window_radius`, concentric with the window's own; the rest `r`.
pub fn window_corners(b: Bounds<Pixels>, r: f32, window: &Window) -> Corners<Pixels> {
    let (wr, v) = (window_radius(window), window.viewport_size());
    let near = |a: Pixels, e: Pixels| (a - e).abs() <= px(0.5);
    let (l, t, rt, bt) = (near(b.left(), px(0.)), near(b.top(), px(0.)), near(b.right(), v.width), near(b.bottom(), v.height));
    let pick = |x: bool, y: bool| px(if x && y && wr > 0. { wr } else { r });
    Corners { top_left: pick(l, t), top_right: pick(rt, t), bottom_right: pick(rt, bt), bottom_left: pick(l, bt) }
}

/// A menu's width: one of three, as shadcn sets each DropdownMenuContent by hand (`w-56`, `w-64`,
/// `w-72`), never its content's, so a menu is as wide in every language. A label too long is cut
/// with an ellipsis; a description wraps to two lines.
pub mod menu_w {
    /// Row and context menus, submenus, short pickers.
    pub const SM: f32 = 224.;
    /// Menus whose rows carry a description or a shortcut, and the editor's block menus.
    pub const MD: f32 = 256.;
    /// The roomiest menus.
    pub const LG: f32 = 288.;
}

/// Corner radii past the `R` steps.
pub mod radius {
    /// Badges and switches (`rounded-4xl` / `rounded-full`).
    pub const PILL: f32 = 999.;
    /// A sidebar row, and what is dragged as one (a block picked up in a note).
    pub const ROW: f32 = 9.;
}

/// Type sizes (Tailwind's text-sm / text-xs).
pub mod text {
    pub const SM: f32 = 14.;
    pub const SM_LINE: f32 = 20.;
    pub const XS: f32 = 12.;
    pub const XS_LINE: f32 = 16.;
}

/// The geometry every component sizes itself by.
pub struct Geo {
    /// Body text and its small size.
    pub text: f32,
    pub text_xs: f32,
    /// Buttons: height, corners, side padding; the small (h-8) one.
    pub button_h: f32,
    pub button_r: f32,
    pub button_px: f32,
    pub button_sm_h: f32,
    /// Form fields and select triggers; the small ones (search boxes, panel values).
    pub field_h: f32,
    pub field_r: f32,
    pub field_sm_h: f32,
    pub field_sm_r: f32,
    pub field_px: f32,
    /// Multi-line boxes: corners, side and top / bottom padding (`.cn-textarea` px-2.5 py-2).
    pub area_r: f32,
    pub area_px: f32,
    pub area_py: f32,
    /// Menus: corners, padding; rows: height, corners, side padding, icon gap; a rule's inset.
    pub menu_r: f32,
    pub menu_pad: f32,
    pub menu_row_h: f32,
    pub menu_row_r: f32,
    pub menu_row_px: f32,
    pub menu_gap: f32,
    pub rule_inset: f32,
    /// Sidebar rows: the gap between them (the tree's, and the nav's above it), so a selected row
    /// and a hovered one beside it never touch.
    pub sidebar_gap: f32,
    /// Popovers holding a form: padding, gap between fields (a nested `FieldGroup`'s gap-4).
    pub popover_pad: f32,
    pub popover_gap: f32,
    /// Between the lines of a filter / sort panel.
    pub panel_gap: f32,
    /// A label over its control (`Field`'s gap-3; `FieldLegend`'s mb-3).
    pub label_gap: f32,
    /// Between the fields of a form on a page or in a dialog (`FieldGroup`'s gap-7).
    pub field_group_gap: f32,
    /// Between a settings page's sections (a caption and its card): shadcn's settings forms, `gap-8`.
    pub section_gap: f32,
    /// Dialogs: corners, padding, the gap between header, body and footer.
    pub dialog_r: f32,
    pub dialog_pad: f32,
    pub dialog_gap: f32,
    /// Badges (option tags).
    pub badge_h: f32,
    pub badge_r: f32,
    pub badge_px: f32,
    pub checkbox: f32,
    pub checkbox_r: f32,
    pub switch_w: f32,
    pub switch_h: f32,
    pub thumb: f32,
    /// Toolbar buttons and icon buttons; their corners.
    pub tool_h: f32,
    pub tool_r: f32,
    /// A segmented control: height, inner padding, corners.
    pub seg_h: f32,
    pub seg_pad: f32,
    pub seg_r: f32,
    /// The grid: head, the two short row heights, cell padding, a table-in-a-page's corners.
    pub table_head: f32,
    pub row_short: f32,
    pub row_medium: f32,
    pub cell_px: f32,
    pub frame_r: f32,
    /// Cards in a page; a line in one (`Item`): padding.
    pub card_r: f32,
    pub item_px: f32,
    pub item_py: f32,
    /// Toasts: corners and padding; tooltips: corners and padding.
    pub toast_r: f32,
    pub toast_px: f32,
    pub toast_py: f32,
    pub tip_r: f32,
    pub tip_px: f32,
    pub tip_py: f32,
    /// The add-record line, the 统计 bar, a 分组 header.
    pub add_row_h: f32,
    pub footer_h: f32,
    pub group_h: f32,
}

/// The base radius (`--radius`, 0.625rem). Our corners all hang off it by steps of 2 — `rounded-sm`
/// R−4, `rounded-md` R−2, `rounded-lg` R, `rounded-xl` R+4, `rounded-2xl` R+8 — where shadcn's
/// globals.css now multiplies (×0.6 / 0.8 / 1 / 1.4 / 1.8: the same at its R of 10, not at 12; kept
/// for the maintainer: docs/design/DESIGN_SYSTEM.md, 圆角). To round the look (wanted in time), move a
/// component up a step, as Maia does (`R - 2.` → `R + 2.`), and what nests in it with it (a menu
/// `rounded-md` round `rounded-sm` rows, 4 apart: shadcn steps them, it doesn't take off the
/// padding); raising `R` only scales every corner alike.
// Experiment 2026-11-23 (maintainer): R 12 with continuous corners (GPUI patch 0047); 14 tried first.
pub const R: f32 = 12.;

/// Vega's sizes (style-vega.css, measured on ui.shadcn.com/create): 36pt controls at `rounded-md`,
/// px-2.5; menus `rounded-md` p-1 over `rounded-sm` rows of px-2 py-1.5; popovers p-4 gap-4; dialogs
/// `rounded-xl` p-6 gap-6; tables h-10 heads over p-2 cells; cards `rounded-xl`.
pub const G: Geo = Geo {
    text: text::SM, text_xs: text::XS,
    button_h: 36., button_r: R - 2., button_px: 10., button_sm_h: 32.,
    field_h: 36., field_r: R - 2., field_sm_h: 32., field_sm_r: R - 2., field_px: 10.,
    area_r: R - 2., area_px: 10., area_py: 8.,
    menu_r: R - 2., menu_pad: 4., menu_row_h: 32., menu_row_r: R - 4., menu_row_px: 8., menu_gap: 8., rule_inset: 12., sidebar_gap: 1.,
    popover_pad: 16., popover_gap: 16., panel_gap: 8., label_gap: 12., field_group_gap: 28., section_gap: 32.,
    dialog_r: R + 4., dialog_pad: 24., dialog_gap: 24.,
    badge_h: 20., badge_r: radius::PILL, badge_px: 8.,
    checkbox: 16., checkbox_r: 4., switch_w: 32., switch_h: 18.4, thumb: 16.,
    tool_h: 28., tool_r: R - 2.,
    seg_h: 36., seg_pad: 3., seg_r: R,
    table_head: 40., row_short: 36., row_medium: 44., cell_px: 8., frame_r: R + 4., card_r: R + 4., item_px: 16., item_py: 14.,
    toast_r: R + 8., toast_px: 16., toast_py: 16., tip_r: R - 2., tip_px: 12., tip_py: 6.,
    add_row_h: 36., footer_h: 40., group_h: 36.,
};

/// Touch (iPhone and iPad): the HIG's 44pt targets and 17pt body text.
pub const fn touch() -> bool { cfg!(mobile) }

/// `G` for touch: controls, fields, menu rows and tools 44pt tall, text 17pt.
pub const T: Geo = Geo {
    text: 17., text_xs: 13.,
    button_h: 44., button_sm_h: 44., field_h: 44., field_sm_h: 40., menu_row_h: 44., tool_h: 44., seg_h: 40.,
    ..G
};

/// How far a page's own surface sits in from the pane under the header, on the sides and at the
/// foot: the header's margin round its buttons, so the surface lines up with them. At the top it
/// starts at the header's foot (that margin is already above it). The 数据库's sheet and the board's
/// floating controls (menu, tool bar, styles panel, zoom, help) both keep to it.
pub const PAGE_INSET: f32 = (crate::design::HEADER_H - crate::design::HEADER_ACTIONS_H) / 2.;

/// The geometry (a function, so a later density or step-up can choose): `T` on touch.
pub fn geo() -> &'static Geo { if touch() { &T } else { &G } }

/// Shadows (Tailwind's, and affectUI's for floating things), each heavier in the dark look so it
/// still reads. One ladder of elevation (docs/design/DESIGN_SYSTEM.md, 阴影层级): 0 flat (`plane`'s
/// edge only), 1 resting (`xs`, `sm`, `rest`, `frame`, `sheet`), 2 lifted for a moment (`toast`),
/// 3 floating (`popover`), 4 modal (`dialog`); `sticky` apart.
pub mod shadow {
    use super::*;

    fn drop(a: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
        let a = if dark() { (a * 3.).min(0.6) } else { a };
        BoxShadow { color: rgbaf(0, 0, 0, a), offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(spread), inset: false }
    }
    fn s(c: Hsla, y: f32, blur: f32, spread: f32) -> BoxShadow { BoxShadow { color: c, offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(spread), inset: false } }
    /// affectUI's edge: a ring of `c`, `w` wide, drawn by the shadow.
    pub fn ring(c: Hsla, w: f32) -> BoxShadow { s(c, 0., 0., w) }
    /// shadow-xs: fields and outline buttons. None in the dark look, where those are translucent
    /// (`input/30`) and GPUI would paint the shadow through them.
    pub fn xs() -> Vec<BoxShadow> { if dark() { vec![] } else { rest() } }
    /// Level 1 on an opaque face, so kept in the dark look: shadow-xs (file cards, the inline
    /// button at rest, the app's icon).
    pub fn rest() -> Vec<BoxShadow> { vec![drop(0.05, 1., 2., 0.)] }
    /// Level 1, a loose sheet on a page (a folder page's document cards, a table's full pane): the
    /// faintest lift, cast from a box inset as the folder card's shadow is; the sheet draws its own
    /// squircle hairline, so no ring.
    pub fn sheet() -> Vec<BoxShadow> { vec![drop(0.035, 8., 22., -2.)] }
    /// Level 0: the note plane's left edge over the sidebar, a faint shade cast leftward so the two
    /// read as layers (the plane meets the window's other edges, where nothing shows).
    pub fn plane() -> Vec<BoxShadow> {
        if crate::theme::transparent_window() { return vec![] }
        let mut v = vec![drop(0.012, 0., 1., 0.), drop(0.014, 0., 6., 0.)];
        v[1].offset.x = px(-1.);
        v
    }
    /// shadow-sm: the picked segment of a segmented control.
    pub fn sm() -> Vec<BoxShadow> { if dark() { vec![] } else { vec![drop(0.1, 1., 3., 0.), drop(0.1, 1., 2., -1.)] } }
    /// shadow-sm on an opaque face, so kept in the dark look (×3): a slider's white thumb.
    pub fn sm_rest() -> Vec<BoxShadow> { vec![drop(0.1, 1., 3., 0.), drop(0.1, 1., 2., -1.)] }
    /// A card's edge (a table in a page): a 10% hairline 0.5pt wide (Vega's card ring,
    /// `ring-foreground/10`, drawn like affectUI's) and a 1–2pt drop. GPUI paints the shadow under the
    /// card, so the card needs its own opaque ground.
    pub fn frame() -> Vec<BoxShadow> {
        if crate::theme::transparent_window() {
            return vec![ring(if dark() { rgbaf(255, 255, 255, 0.14) } else { rgbaf(0, 0, 0, 0.12) }, 0.5)];
        }
        if dark() { return vec![ring(rgbaf(255, 255, 255, 0.12), 0.5), s(rgbaf(0, 0, 0, 0.4), 1., 2., 0.)]; }
        vec![ring(rgbaf(0, 0, 0, 0.10), 0.5), s(rgbaf(0, 0, 0, 0.1), 1., 1., -1.), s(rgbaf(0, 0, 0, 0.05), 1., 2., 0.)]
    }
    /// Level 1, a card picked among cards edged at rest (the 评论 column's): the card's 0.5pt ring
    /// over a tight drop, 2pt down and 6 soft (maintainer 2026-12-10: refined, not a menu's spread),
    /// so it stands a step above its neighbours without casting past them.
    pub fn picked() -> Vec<BoxShadow> {
        if dark() { return vec![ring(rgbaf(255, 255, 255, 0.14), 0.5), s(rgbaf(0, 0, 0, 0.45), 2., 6., -1.), s(rgbaf(0, 0, 0, 0.3), 1., 2., 0.)]; }
        vec![ring(rgbaf(0, 0, 0, 0.10), 0.5), s(rgbaf(0, 0, 0, 0.08), 2., 6., -1.), s(rgbaf(0, 0, 0, 0.05), 1., 2., 0.)]
    }
    /// Level 2, lifted for a moment (a toast, a card or row being dragged, the inline button under
    /// the pointer): the popover's ring over a drop about half as deep and wide.
    pub fn toast() -> Vec<BoxShadow> {
        if dark() { return vec![ring(rgbaf(255, 255, 255, 0.14), 0.5), s(rgbaf(0, 0, 0, 0.42), 4., 12., -2.), s(rgbaf(0, 0, 0, 0.25), 1., 3., 0.)]; }
        vec![ring(rgbaf(0, 0, 0, 0.08), 0.5), s(rgbaf(0, 0, 0, 0.10), 4., 12., -2.), s(rgbaf(0, 0, 0, 0.06), 1., 3., 0.)]
    }
    /// Level 3, affectUI's `--aui-shadow-popover` (menus, popovers, floating panels): a 0.5pt ring and a soft drop
    /// read as one crisp edge, where Nova's `ring-foreground/10` border over shadow-md read as two.
    pub fn popover() -> Vec<BoxShadow> {
        if dark() { return vec![ring(rgbaf(255, 255, 255, 0.14), 0.5), s(rgbaf(0, 0, 0, 0.6), 12., 32., -8.)]; }
        vec![ring(rgbaf(0, 0, 0, 0.08), 0.5), s(rgbaf(0, 0, 0, 0.14), 8., 24., -6.), s(rgbaf(0, 0, 0, 0.06), 2., 6., -2.)]
    }
    /// A frozen column's edge over the columns scrolled under it (飞书's): shadow-sm turned to the
    /// right (`0 1px 3px / 0 1px 2px -1px`, black 10%), on an element at that edge.
    pub fn sticky() -> Vec<BoxShadow> {
        let side = |a: f32, x: f32, blur: f32, spread: f32| { let mut d = drop(a, 0., blur, spread); d.offset.x = px(x); d };
        vec![side(0.1, 1., 3., 0.), side(0.1, 1., 2., -1.)]
    }
    /// Level 4, a dialog: the popover's edge over a deeper drop (it sits over a dimmed window).
    pub fn dialog() -> Vec<BoxShadow> {
        if dark() { return vec![ring(rgbaf(255, 255, 255, 0.14), 0.5), s(rgbaf(0, 0, 0, 0.6), 24., 48., -12.)]; }
        vec![ring(rgbaf(0, 0, 0, 0.08), 0.5), s(rgbaf(0, 0, 0, 0.18), 24., 48., -12.), s(rgbaf(0, 0, 0, 0.06), 4., 12., -4.)]
    }
}

// ---- the window header (app.rs draws it; the features line up with it)

/// Header and action group share an 8px top/right inset.
pub const HEADER_H: f32 = 48.;
/// The narrowest the main pane (document, folder page, settings) gets and the
/// window's minimum width: a narrower window hides the sidebar.
pub const DOC_MIN_W: f32 = 480.;
/// 44pt on touch (the HIG's smallest target).
pub(crate) const HEADER_ACTIONS_H: f32 = if touch() { 44. } else { 32. };
/// The header's left inset beside the sidebar: where the breadcrumbs start, and the board's chrome under them (#526).
pub(crate) const HEADER_INSET_L: f32 = 18.;
/// Between the icon buttons of a header row: a folder page's (搜索 … "+") and the sidebar's
/// (添加文件夹, the toggle). 2, the folder header's spacing since #421.
pub(crate) const HEADER_ACTIONS_GAP: f32 = 2.;
