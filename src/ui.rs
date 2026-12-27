//! Small shared UI pieces: icons, tooltips, popover shells.

use crate::theme::{self, Theme, craft};
use crate::time::civil;
use gpui::{prelude::FluentBuilder, *};

pub use crate::design::shell_icon as icon;
pub use crate::design::tooltip::*;
pub use crate::design::ui_text::*;

/// A toast's tone (`design::toast`).
pub use crate::design::ToastTone as ToastKind;

/// A toast of `kind` in front of `window`'s stack: what a feature says without the window's help.
pub fn toast(window: &Window, kind: ToastKind, msg: &str, cx: &mut App) {
    crate::design::toast::show(window.window_handle(), crate::design::Toast::new(kind, msg.to_string()), cx);
}

/// Column headers of the page lists: tertiary text (measured #88898B on
/// the name / last-viewed / created columns).
pub fn list_header_text() -> Hsla {
    theme::c(0x88898b)
}

/// Hairline under a list header and between rows (black 4.5%).
pub fn list_line() -> Hsla {
    theme::ca(craft::N1000, 0.045)
}

/// The quiet list hover: a rounded fill that hides the row's own hairline
/// at once (the one below follows `FolderPage::list_hover`, see [`row_line`]).
pub fn row_hover(s: StyleRefinement) -> StyleRefinement {
    s.bg(Theme::fill_hover()).border_color(transparent_black()).rounded(px(ROW_RADIUS))
}

/// A list hairline (the header's foot, or the line above a row), hidden
/// when a row it touches is lit (hovered, or holding its menu): a lit
/// row's rounded fill would otherwise leave the line's ends at its corners.
pub fn row_line(touches_lit: bool) -> Hsla {
    if touches_lit { transparent_black() } else { list_line() }
}

/// A busy mark for a button: three short bars rising and falling in turn,
/// for `t` seconds since it started. The caller asks for frames while it shows.
pub fn spinner(t: f32, color: Hsla) -> Div {
    let mut bars = div().h(px(14.)).flex().items_center().gap(px(3.));
    for i in 0..3 {
        let w = 0.5 + 0.5 * (std::f32::consts::TAU * (t * 1.25 - i as f32 * 0.18)).sin();
        bars = bars.child(div().w(px(3.)).h(px(5. + 9. * w)).rounded(px(1.5)).bg(color.opacity(0.55 + 0.45 * w)));
    }
    bars
}

/// A list row's corners under the pointer (a folder's page, 回收站).
pub const ROW_RADIUS: f32 = 6.;

/// Window chrome above the page's top line works like a native title bar: a
/// press drags the window, a double press zooms it (per the system setting).
/// Controls on it opt out with `no_drag`, so double-clicking them doesn't zoom.
pub trait TitleBarExt: InteractiveElement + Sized {
    fn title_bar(self) -> Self {
        // Keep the workspace's focus handler from preventing the native caption action.
        if cfg!(target_os = "windows") { return self.occlude().window_control_area(WindowControlArea::Drag); }
        self.on_mouse_down(MouseButton::Left, |ev, window, _| match ev.click_count {
            1 => window.start_window_move(),
            2 => window.titlebar_double_click(),
            _ => {}
        })
    }
    fn no_drag(self) -> Self {
        let element = if cfg!(target_os = "windows") { self.occlude() } else { self };
        element.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}

impl<E: InteractiveElement> TitleBarExt for E {}

pub(crate) const WINDOW_CONTROLS_W: f32 = if cfg!(any(target_os = "windows", target_os = "linux")) { 163. } else { 0. };
pub(crate) fn header_right_inset() -> f32 {
    if cfg!(any(target_os = "windows", target_os = "linux")) { WINDOW_CONTROLS_W } else { (crate::design::HEADER_H - crate::design::HEADER_ACTIONS_H) / 2. }
}

fn caption_corner(windows: bool, maximized: bool) -> bool { windows && maximized }

pub(crate) fn window_controls(window: &Window) -> Option<Div> {
    if !cfg!(any(target_os = "windows", target_os = "linux")) { return None; }
    // The header's ghost buttons' ink and fills (`ui::header_icon`), so the caption buttons match
    // the search / new / more beside them in either look.
    let (hover, pressed) = crate::design::toolbar::ghost_fills(false);
    let ink = crate::design::color::foreground();
    // Windows must receive mouse-down to arm its native caption buttons.
    let button = |id: &'static str, area: WindowControlArea, label: &'static str| {
        div().id(id).size(px(crate::design::HEADER_ACTIONS_H)).mx(px(7.)).rounded(px(8.)).flex_none().flex().items_center().justify_center().cursor_default()
            .occlude()
            .when(cfg!(target_os = "linux"), |d| d.no_drag())
            .when(cfg!(target_os = "windows"), |d| d.window_control_area(area))
            .when(cfg!(target_os = "linux"), |d| d.on_click(move |_, window, cx| match area {
                WindowControlArea::Min => window.minimize_window(),
                WindowControlArea::Max => window.zoom_window(),
                WindowControlArea::Close => window.dispatch_action(Box::new(crate::shell::CloseWindow), cx),
                WindowControlArea::Drag => {},
            })).hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)).tip(label, None)
    };
    let maximized = window.is_maximized();
    // Extend only the native hit target to the screen corner, leaving the ink and fills alone.
    let close = button("window-close", WindowControlArea::Close, crate::l10n::tr("关闭", "Close")).child(icon("x", 18., ink));
    let close = if caption_corner(cfg!(target_os = "windows"), maximized) {
        div().h_full().flex_none().flex().items_center().occlude().window_control_area(WindowControlArea::Close).child(close).into_any_element()
    } else { close.into_any_element() };
    // Native hit-test areas preserve Snap Layouts and the normal WM_CLOSE save guard.
    Some(div().absolute().top_0().right_0().h(px(crate::design::HEADER_H)).flex().items_center().title_bar()
        .child(div().mx(px(12.)).w(px(1.)).h(px(18.)).bg(Theme::line_divider()))
        .child(button("window-minimize", WindowControlArea::Min, crate::l10n::tr("最小化", "Minimize"))
            .child(icon("minus", 18., ink)))
        .child(button("window-maximize", WindowControlArea::Max, if maximized { crate::l10n::tr("还原", "Restore") } else { crate::l10n::tr("最大化", "Maximize") }).child(icon(if maximized { "copy" } else { "expand" }, 18., ink)))
        .child(close))
}

/// How far in from a window's edge a press resizes it, and how far along from its corner both ways.
const RESIZE_EDGE: f32 = 6.;
const RESIZE_CORNER: f32 = 14.;
/// The right and bottom edges, along which the scrollbars run flush (`scroll::BAR`, the thumb `PAD`
/// to `LANE` in): only their outer points resize, the rest of the bar is the page's (#841; Windows
/// 10's frameless window keeps the same, vendor patch 0092).
const RESIZE_THIN: f32 = 3.;

/// Linux: Quiet draws its own window frame (`WindowDecorations::Client`), so nothing round the window
/// resized it (#704, GNOME on Wayland). Its edges do, unseen, over all the page has; not where the
/// window is held by the screen's edge, nor maximized, nor framed by the system.
pub(crate) fn resize_edges(window: &Window) -> Vec<Deferred> {
    if !cfg!(target_os = "linux") || window.is_maximized() || window.is_fullscreen() || !window.is_resizable() { return vec![]; }
    let Decorations::Client { tiling } = window.window_decorations() else { return vec![] };
    resize_zones(window.viewport_size(), tiling).into_iter().enumerate().map(|(i, (edge, b))| {
        let cursor = match edge {
            ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
            ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
            ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
        };
        deferred(div().id(("window-resize", i)).absolute().left(b.left()).top(b.top()).w(b.size.width).h(b.size.height).occlude().cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); window.start_window_resize(edge); })).with_priority(crate::design::layer::EDGE)
    }).collect()
}

/// The strips along a window's free edges, the corners' over the sides'.
fn resize_zones(s: Size<Pixels>, held: Tiling) -> Vec<(ResizeEdge, Bounds<Pixels>)> {
    let (e, t, c, w, h) = (px(RESIZE_EDGE), px(RESIZE_THIN), px(RESIZE_CORNER), s.width, s.height);
    let at = |x, y, w, h| Bounds::new(point(x, y), size(w, h));
    let (top, left, right, bottom) = (!held.top, !held.left, !held.right, !held.bottom);
    let mut v = vec![];
    if top { v.push((ResizeEdge::Top, at(px(0.), px(0.), w, e))); }
    if bottom { v.push((ResizeEdge::Bottom, at(px(0.), h - t, w, t))); }
    if left { v.push((ResizeEdge::Left, at(px(0.), px(0.), e, h))); }
    if right { v.push((ResizeEdge::Right, at(w - t, px(0.), t, h))); }
    // A corner is an L along both its sides: a square would take the presses of what is in the corner.
    for (on, edge, right, bottom) in [(top && left, ResizeEdge::TopLeft, false, false), (top && right, ResizeEdge::TopRight, true, false),
        (bottom && left, ResizeEdge::BottomLeft, false, true), (bottom && right, ResizeEdge::BottomRight, true, true)] {
        if !on { continue }
        let x = |len: Pixels| if right { w - len } else { px(0.) };
        let y = |len: Pixels| if bottom { h - len } else { px(0.) };
        let (ex, ey) = (if right { t } else { e }, if bottom { t } else { e });
        v.push((edge, at(x(c), y(ey), c, ey)));
        v.push((edge, at(x(ex), y(c), ex, c)));
    }
    v
}

/// Human-friendly modification time ("今天 14:03", "昨天", "10月3日").
pub fn format_time(secs: u64) -> String {
    let now = crate::time::now();
    let (y, mo, d, h, mi) = civil(secs);
    let (ny, nmo, nd, _, _) = civil(now);
    let (yy, ymo, yd, _, _) = civil(now.saturating_sub(86_400));
    if (y, mo, d) == (ny, nmo, nd) {
        crate::localized_format!("今天 {h:02}:{mi:02}", "Today {h:02}:{mi:02}")
    } else if (y, mo, d) == (yy, ymo, yd) {
        crate::localized_format!("昨天 {h:02}:{mi:02}", "Yesterday {h:02}:{mi:02}")
    } else if y == ny {
        crate::localized_format!("{mo}月{d}日", "{mo:02}-{d:02}")
    } else {
        crate::localized_format!("{y}年{mo}月{d}日", "{y}-{mo:02}-{d:02}")
    }
}

/// Full date ("2025年12月2日"), as in 文档信息.
pub fn format_date(secs: u64) -> String {
    let (y, mo, d, _, _) = civil(secs);
    crate::localized_format!("{y}年{mo}月{d}日", "{y}-{mo:02}-{d:02}")
}

/// Relative time for 文档信息 ("几秒前", "3 分钟前", "2 小时前", then the date).
pub fn format_relative(secs: u64) -> String {
    let ago = crate::time::now().saturating_sub(secs);
    match ago {
        0..60 => crate::l10n::text("几秒前").into(),
        60..3600 => crate::localized_format!("{} 分钟前", "{} min ago", ago / 60),
        3600..86_400 => crate::localized_count!(ago / 3600, "{} 小时前", "{} hour ago", "{} hours ago", ago / 3600),
        _ => format_date(secs),
    }
}

/// Search result times (`space.date_format.*`): "刚刚", "N 分钟前",
/// "今天 / 昨天 / 前天 HH:mm", "M月D日 HH:mm", across years "YYYY年M月D日".
pub fn format_visit(secs: u64) -> String {
    let now = crate::time::now();
    let ago = now.saturating_sub(secs);
    if ago < 60 {
        return crate::l10n::tr("刚刚", "just now").into();
    }
    if ago < 3600 {
        return crate::localized_format!("{} 分钟前", "{} min ago", ago / 60);
    }
    let (y, mo, d, h, mi) = civil(secs);
    let day = |back: u64| {
        let (y, mo, d, _, _) = civil(now.saturating_sub(back * 86_400));
        (y, mo, d)
    };
    let names = [crate::l10n::tr("今天", "Today"), crate::l10n::tr("昨天", "Yesterday"), crate::l10n::tr("前天", "Two days ago")];
    if let Some(name) = (0..3).find(|&b| day(b) == (y, mo, d)).map(|b| names[b as usize]) {
        format!("{name} {h:02}:{mi:02}")
    } else if y == civil(now).0 {
        crate::localized_format!("{mo}月{d}日 {h:02}:{mi:02}", "{mo:02}-{d:02} {h:02}:{mi:02}")
    } else {
        crate::localized_format!("{y}年{mo}月{d}日", "{y}-{mo:02}-{d:02}")
    }
}

/// CSS `corner-shape: squircle` (superellipse |x|⁴ + |y|⁴ = 1 in each `r`
/// box): the outline of `b` inset by `i`, clockwise from the top edge.
fn squircle_points(b: Bounds<Pixels>, radius: f32, i: f32) -> Vec<Point<Pixels>> {
    let (x, y) = (f32::from(b.left()) + i, f32::from(b.top()) + i);
    let (w, h) = (f32::from(b.size.width) - 2. * i, f32::from(b.size.height) - 2. * i);
    let r = (radius - i).max(0.).min(w / 2.).min(h / 2.);
    const N: usize = 24;
    let mut out = Vec::with_capacity(4 * (N + 1));
    // Anchor centres with the directions to the corner's start and end edges.
    for (cx, cy, ax, ay, bx, by) in [(x + w - r, y + r, 0., -1., 1., 0.), (x + w - r, y + h - r, 1., 0., 0., 1.), (x + r, y + h - r, 0., 1., -1., 0.), (x + r, y + r, -1., 0., 0., -1.)] {
        for k in 0..=N {
            let t = std::f32::consts::FRAC_PI_2 * k as f32 / N as f32;
            let (u, v) = (t.cos().max(0.).sqrt() * r, t.sin().max(0.).sqrt() * r);
            out.push(point(px(cx + u * ax + v * bx), px(cy + u * ay + v * by)));
        }
    }
    out
}

pub(crate) fn squircle_path(b: Bounds<Pixels>, radius: f32, i: f32, mut pb: PathBuilder) -> Option<Path> {
    // lyon panics on a collapsed outline (a box not laid out yet).
    if f32::from(b.size.width) <= 2. * i + 1. || f32::from(b.size.height) <= 2. * i + 1. || radius <= i { return None }
    let pts = squircle_points(b, radius, i);
    pb.move_to(pts[0]);
    for p in &pts[1..] { pb.line_to(*p); }
    pb.close();
    pb.build().ok()
}

/// A squircle-cornered fill (see `squircle_points`).
pub fn squircle_surface(radius: f32, color: Hsla) -> Div {
    div().relative().child(canvas(|b, _, _| b, move |_, b, window, _| {
        if let Some(p) = squircle_path(b, radius, 0., PathBuilder::fill()) { window.paint_path(p, color); }
    }).absolute().inset_0())
}

/// A `width` line along the inside of the squircle edge.
pub fn squircle_outline(radius: f32, width: f32, color: Hsla) -> impl IntoElement {
    canvas(|b, _, _| b, move |_, b, window, _| {
        if let Some(p) = squircle_path(b, radius, width / 2., PathBuilder::stroke(px(width))) { window.paint_path(p, color); }
    }).absolute().inset_0()
}

/// `path` as someone finds it on the phone: 「文件」 › Quiet › … for the app's own storage,
/// 内部存储 › Documents › Quiet › … for the shared folder; None for a path elsewhere.
#[cfg(target_os = "android")]
fn shown(path: &std::path::Path) -> Option<String> {
    use crate::l10n::tr;
    let docs = crate::platform::documents()?;
    let rest = path.strip_prefix(&docs).ok()?;
    let start = if docs.starts_with("/storage/") || docs.starts_with("/sdcard") { tr("内部存储 › Documents › Quiet", "Internal storage › Documents › Quiet") } else { tr("「文件」› Quiet", "Files › Quiet") };
    Some(rest.components().fold(start.to_string(), |s, c| format!("{s} › {}", c.as_os_str().to_string_lossy())))
}

/// A path as people read it: the home folder as "~".
pub(crate) fn tilde(p: &std::path::Path) -> String {
    // never the app's own /data/user/0/… on Android, which nobody can open: where the Files app shows it
    #[cfg(target_os = "android")]
    if let Some(s) = shown(p) { return s }
    match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(|r| r.to_path_buf())) {
        Some(r) => format!("~/{}", r.display()),
        None => p.display().to_string(),
    }
}

/// The breadcrumbs' size in every page header (a document's, a folder's): shadcn's
/// Breadcrumb, text-sm.
pub const CRUMB_SIZE: f32 = 14.;

pub(crate) fn document_crumb(id: &'static str, title: String) -> crate::design::focus::Focusable {
    use crate::design::Pointer;
    crate::design::focus::focusable(div().id(id).no_drag().min_w(px(28.)).max_w(px(200.)).px(px(4.)).flex().items_center().rounded(px(4.)).cursor_control()
        .text_color(crumb_ink()).hover(|s| s.text_color(crumb_page()))
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title).optical())), 4.)
}

/// shadcn's Breadcrumb (the user's call, 2026-11-25): the crumbs before the page, their separators
/// and the "…" in `muted-foreground` (BreadcrumbLink), `foreground` under the pointer; the current
/// page in `foreground` (BreadcrumbPage), the same weight.
pub fn crumb_ink() -> Hsla { crate::design::color::muted_foreground() }
pub fn crumb_page() -> Hsla { crate::design::color::foreground() }

/// A page header's icon button (search, new, more): `Button::ghost`, header-tall and at least as wide.
pub fn header_icon(id: &'static str, name: &'static str) -> crate::design::Button {
    crate::design::Button::ghost(id).icon(name).h(px(crate::design::HEADER_ACTIONS_H)).min_w(px(crate::design::HEADER_ACTIONS_H)).no_drag()
}

/// 展开侧栏 in a page's header, with the sidebar hidden. Without traffic lights it takes the place
/// of the sidebar's 收起侧栏 (`sidebar_header`) at its size, so the icon stays put as the sidebar opens
/// and closes; by the traffic lights, the plain button.
pub fn sidebar_opener(id: &'static str) -> crate::design::Button {
    if theme::traffic_lights() { crate::design::Button::ghost(id).icon("sidebar").no_drag() } else { header_icon(id, "sidebar") }
}

#[cfg(test)]
mod cap_tests {
    use super::pick_cap;
    use gpui::{px, size};

    /// The three answers `typographic_bounds('H')` gives at 14 px (the breadcrumbs, 2026-12-04).
    #[test]
    fn the_cap_height_comes_from_an_outline_only() {
        // CoreText (SF): the outline, side bearings and all
        assert_eq!(pick_cap(Some(size(px(7.875), px(9.864))), px(10.4), px(9.864), px(13.535)), Some(px(9.864)));
        // DirectWrite (Microsoft YaHei UI): the outline
        assert_eq!(pick_cap(Some(size(px(8.094), px(10.589))), px(10.8), px(10.6), px(14.219)), Some(px(10.589)));
        // cosmic-text (Arial): the advance box, ascent + descent tall; the font's cap height instead
        assert_eq!(pick_cap(Some(size(px(10.11), px(15.64))), px(10.11), px(10.03), px(12.67)), Some(px(10.03)));
        // ... and a font without one (DejaVu Sans: 0): no lift, the font's box centred as it is
        assert_eq!(pick_cap(Some(size(px(10.53), px(16.30))), px(10.53), px(0.), px(13.0)), None);
        assert_eq!(pick_cap(None, px(10.), px(10.03), px(12.67)), Some(px(10.03)));
    }
}

#[cfg(test)]
mod resize_tests {
    use super::resize_zones;
    use gpui::{ResizeEdge::{self, *}, Tiling, point, px, size};

    /// The zone a press at `p` lands in: the last drawn there.
    fn edge_at(p: (f32, f32), held: Tiling) -> Option<ResizeEdge> {
        resize_zones(size(px(1000.), px(700.)), held).into_iter().rev().find(|z| z.1.contains(&point(px(p.0), px(p.1)))).map(|z| z.0)
    }

    #[test]
    fn only_a_maximized_windows_caption_closes_at_the_corner() {
        assert!(super::caption_corner(true, true));
        assert!(!super::caption_corner(true, false));
        assert!(!super::caption_corner(false, true));
    }

    #[test]
    fn a_windows_edges_resize_it() {
        let free = Tiling::default();
        for (p, e) in [((500., 2.), Top), ((500., 697.), Bottom), ((2., 300.), Left), ((997., 300.), Right),
            ((1., 1.), TopLeft), ((12., 3.), TopLeft), ((3., 12.), TopLeft), ((998., 1.), TopRight), ((1., 698.), BottomLeft), ((998., 690.), BottomRight)] {
            assert_eq!(edge_at(p, free), Some(e), "{p:?}");
        }
        // the page, and what is in its corners, keeps its presses
        for p in [(500., 350.), (7., 300.), (500., 7.), (10., 10.), (988., 10.)] { assert_eq!(edge_at(p, free), None, "{p:?}"); }
        // snapped to the screen's left half: only its right edge is free
        let half = Tiling { top: true, left: true, bottom: true, right: false };
        assert_eq!(edge_at((998., 1.), half), Some(Right));
        for p in [(1., 1.), (500., 2.), (2., 300.), (500., 697.)] { assert_eq!(edge_at(p, half), None, "{p:?}"); }
        assert!(resize_zones(size(px(1000.), px(700.)), Tiling::tiled()).is_empty());
    }
}

#[cfg(test)]
mod truncate_tests {
    use super::truncate_prefix_len;

    #[test]
    fn truncate_prefix_finds_longest_arabic_prefix() {
        let s = "العربية طويلة";
        // Each Arabic char is 2 bytes; space is 1 byte.
        let cut = truncate_prefix_len(s, |n| s[..n].chars().count() <= 5);
        assert_eq!(&s[..cut], "العرب");
        assert_eq!(truncate_prefix_len(s, |_| false), 0);
        assert_eq!(truncate_prefix_len(s, |_| true), s.len());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn rtl_title_truncation_keeps_leading_words() {
        use gpui::{FontRun, PlatformTextSystem, px};
        let fonts = gpui_platform_apple::AppleTextSystem::new();
        let font_id = fonts.font_id(&gpui::font(".SystemUIFont")).unwrap();
        let text = "ملاحظات طويلة باللغة العربية في الشريط الجانبي";
        let full = fonts.layout_line(text, px(14.), &[FontRun { font_id, len: text.len() }]);
        let target = full.width / 2.;
        let cut = truncate_prefix_len(text, |end| {
            let s = format!("{}…", &text[..end]);
            fonts.layout_line(&s, px(14.), &[FontRun { font_id, len: s.len() }]).width <= target
        });
        assert!(cut > 0 && cut < text.len(), "cut={cut} of {}", text.len());
        let out = format!("{}…", &text[..cut]);
        let shaped = fonts.layout_line(&out, px(14.), &[FontRun { font_id, len: out.len() }]);
        assert!(shaped.width <= target, "{:?} > {:?}", shaped.width, target);
        assert!(out.starts_with("ملاحظات"), "{out:?}");
    }
}
