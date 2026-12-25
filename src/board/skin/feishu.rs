//! 飞书's skin (`skin`): its rules, its style for new elements, and its chrome, after the
//! 飞书 board as measured on 2026-12-25 (local-docs T64, `t64-feishu/`): the tools in a column on
//! the left (shapes and links fold out beside it), undo / redo, the hand and the zoom bottom
//! right, a bar under the selection with its style (shape, fill, border, text size and
//! alignment; a link's line, ends, colour and route), and on the one selected shape four points
//! a little off its sides: over one, the next node shows where it would go (the engine's pending
//! flowchart nodes); a click makes it and opens its text; a drag draws a link, to a shape it's
//! dropped on or, dropped on nothing, to a new one picked there. The looks are the design
//! system's (`crate::design`), the icons Nucleo's and upstream's style pictures, none of 飞书's.
//! The main menu stays top left (偏好设置 switches back).

use super::super::BoardView;
use super::super::action::{BoardAction, End, Layer, Tool};
use super::super::app_state::{AppState, ArrowType};
use super::super::chrome::{self, Pop, bar, eat, panel, picture, pop, set_pop, shortcut, style as cstyle};
use super::super::chrome::tip::ExTip;
use super::super::flowchart::{LinkDirection, link_node};
use super::super::history::CaptureUpdateAction;
use super::super::new_element::{ElementOpts, new_element};
use super::super::types::{Arrowhead, Element, ElementType, StrokeStyle, TextAlign, VerticalAlign};
use super::super::actions::ConvertibleType;
use super::super::bounds::get_common_bounds;
use super::super::Hooks;
use super::{Rules, StickyRules};
use crate::design::toolbar::{TOOLBAR_GAP, TOOLBAR_H, TOOLBAR_PAD};
use crate::design::{self, Button, ButtonSize, MenuItem, Toggle};
use crate::l10n::tr;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

pub static RULES: Rules = Rules { click_size: Some([120., 80.]), edit_on_create: true, quick_create: Some(120.), click_edits_selected: true, dbl_empty_picker: true,
    // 飞书's corner is a radius-6 arc at every size (measured at 4× on 120×80, 300×200 and 40×28,
    // tools/corner_diag.py); the engine's quadratic corner meets that arc on the diagonal at 7
    corner: Some(7.),
    // measured: 3 px before a drag, snaps within 4 px, ends pulled 10 px (手感表.md)
    drag_threshold: 3., snap: Some(4.), magnet: Some(10.),
    // the user's ask (12-25): a bigger first view than 飞书's 100%
    open_zoom: Some(1.5),
    // measured (覆盖表.md 便签, 12-25 resize round): 160×160, #feefc7, sharp, no edge line, label
    // centred at 24 shrinking for long text, the dragged box, corners free and Shift keeping the ratio
    sticky: Some(StickyRules { size: 160., square: true, free_ratio: true, font: 24., fill: "#feefc7", ink: "#1f2329" }) };

/// 飞书's sticky paper: no date (it shows the author, optionally, which we don't have), a soft
/// shadow under the bottom edge only.
pub const STICKY_LOOK: crate::board::look::StickyLook = crate::board::look::StickyLook { footer: false, soft_shadow: true };

/// 飞书's nine sticky fills, in its picker's order (shots/sticky-6bar1c.png): 米黄 (the default),
/// 橙, 薄荷, 绿, 青, 浅紫, 紫, 粉, 浅红.
pub const STICKY_FILLS: [&str; 9] = ["#feefc7", "#f3cb9d", "#daf3e1", "#c6f6c5", "#c2e5ed", "#d0d7f1", "#cdc5eb", "#efbde3", "#f5c1c1"];

/// The current item 飞书's tools start with (measured: a rectangle's fill, border, text size).
#[derive(Clone, Copy)]
pub struct Seed { pub stroke: &'static str, pub background: &'static str, pub font_size: f64 }

/// One 飞书 theme's colours: the seed, and what a type gets in place of it (`None`: the seed).
/// All of the skin's colours live here, so another theme is one more constant.
pub struct Palette { pub seed: Seed, diamond: Option<(&'static str, &'static str)>, link: &'static str, text: &'static str }

/// 飞书's 默认 theme (theme 5, measured 2026-12-25 on a new board): fill #eef2fc, a black 2 px
/// border, Noto Sans SC 14 #1f2329. A diamond takes the seed; links are drawn black (from the
/// screenshots, local-docs/t64-feishu/shots/sheet-connectors.png).
pub const DEFAULT: Palette = Palette { seed: Seed { stroke: "#000000", background: "#eef2fc", font_size: 14. }, diamond: None, link: "#000000", text: "#1f2329" };
/// The blue one (theme 0, measured on the first flowchart): fill #dde7ff, border #4578fd, an
/// orange diamond, grey links. Kept for the review's comparison; switch `PALETTE` to use it.
#[allow(dead_code)]
pub const BLUE: Palette = Palette { seed: Seed { stroke: "#4578fd", background: "#dde7ff", font_size: 14. }, diamond: Some(("#ff9b35", "#fee7cc")), link: "#b3b7bc", text: "#1f2329" };
/// The theme the skin uses (总控 2026-12-25: 默认, the one a new board picks).
pub const PALETTE: &Palette = &DEFAULT;
pub const SEED: Seed = PALETTE.seed;

/// The open arrowhead's length and half-angle: 7.5 long, 6 either side of the line at a 2 px
/// line (shots/flowpic-done.png, 8× enlarged), so about 39°.
pub const ARROW_LOOK: (f64, f64) = (8., 38.);

/// The selection blue (sampled from 飞书's selected shape, shots/flowpic-hover.png: #2d65ff; a
/// lighter one on the dark canvas, which 飞书 hasn't).
pub fn selection() -> Hsla { if crate::theme::dark() { Hsla::from(rgb(0x5b89ff)) } else { Hsla::from(rgb(0x2d65ff)) } }
/// The idle quick-create points (same shot: #b1c7fd).
fn point_idle() -> Hsla { if crate::theme::dark() { Hsla::from(rgb(0x3d5592)) } else { Hsla::from(rgb(0xb1c7fd)) } }

/// A new element of type `ty`: the colours 飞书 gives that type, while the current item still has
/// the seeded ones.
pub fn style(ty: ElementType, a: &AppState, o: &mut ElementOpts) {
    let (stroke, bg) = (a.current_item_stroke_color == SEED.stroke, a.current_item_background_color == SEED.background);
    match ty {
        ElementType::Diamond => if let Some((d_stroke, d_bg)) = PALETTE.diamond {
            if stroke { o.stroke_color = d_stroke.into() }
            if bg { o.background_color = d_bg.into() }
        },
        ElementType::Arrow | ElementType::Line if stroke => o.stroke_color = PALETTE.link.into(),
        ElementType::Text | ElementType::FreeDraw if stroke => o.stroke_color = PALETTE.text.into(),
        _ => {}
    }
}

thread_local! {
    /// Whether the open stroke shades are the 文字颜色 card's (else the border's).
    static TEXT_CARD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Per board: where a link dropped on nothing asks for its new shape (`Pop::FsPick`).
    static PICK: RefCell<HashMap<EntityId, Pick>> = RefCell::default();
    /// Per board: the quick-create point under the pointer.
    static OVER: RefCell<HashMap<EntityId, LinkDirection>> = RefCell::default();
}

fn arrow_type(e: &Element) -> ArrowType { if e.is_elbow_arrow() { ArrowType::Elbow } else if e.roundness.is_some() { ArrowType::Round } else { ArrowType::Sharp } }
fn heads(e: &Element) -> (Option<Arrowhead>, Option<Arrowhead>) { e.linear().map_or((None, None), |l| (l.start_arrowhead, l.end_arrowhead)) }

#[derive(Clone)]
/// `start`: the shape the new one links from (a connector dropped on empty canvas); none for a
/// double click on empty canvas, where the new shape is centred on `at`.
struct Pick { start: Option<String>, dir: LinkDirection, at: [f64; 2], screen: Point<Pixels> }

// ---------------------------------------------------------------------------
// the tool column
// ---------------------------------------------------------------------------

/// Its left edge and top: under the main menu.
fn column_top() -> f32 { cstyle::TOP_PADDING + TOOLBAR_H + design::geo().popover_gap }
const ITEM: f32 = 32.;
/// The column's width (a toolbar's height on its side).
const COL_W: f32 = TOOLBAR_H;

fn item_top(i: usize) -> f32 { column_top() + TOOLBAR_PAD + i as f32 * (ITEM + TOOLBAR_GAP) }

/// The column's rows: a tool, or a fold-out.
#[derive(Clone, Copy, PartialEq)]
enum Row { Tool(Tool), Shapes, Links, More }

const ROWS: [Row; 8] = [Row::Shapes, Row::Tool(Tool::Text), Row::Tool(Tool::StickyNote), Row::Links, Row::Tool(Tool::Frame), Row::Tool(Tool::FreeDraw), Row::Tool(Tool::Image), Row::More];
const SHAPES: [Tool; 3] = [Tool::Rectangle, Tool::Ellipse, Tool::Diamond];
/// 飞书 has no selection tool: nothing is pressed while selecting (V and Esc still go back to it).
const MORE: [Tool; 4] = [Tool::Hand, Tool::Eraser, Tool::Lasso, Tool::Laser];

fn shape_key(t: Tool) -> Option<&'static str> { match t { Tool::Rectangle => Some("R"), Tool::Ellipse => Some("O"), Tool::Diamond => Some("D"), Tool::Text => Some("T"), Tool::StickyNote => Some("N"), Tool::FreeDraw => Some("P"), Tool::Arrow => Some("A"), Tool::Line => Some("L"), _ => None } }

/// A fold-out row's last choice: a tool, and for an arrow its type.
type Grab = (Tool, Option<ArrowType>);
/// The links' choices, in the fold-out's order.
fn links() -> [(Grab, &'static str, &'static str); 4] {
    [((Tool::Arrow, Some(ArrowType::Elbow)), "excalidraw/arrow-elbow", tr("折线连接线", "Elbow connector")),
     ((Tool::Arrow, Some(ArrowType::Sharp)), "excalidraw/arrow-sharp", tr("箭头", "Arrow")),
     ((Tool::Arrow, Some(ArrowType::Round)), "excalidraw/arrow-round", tr("曲线", "Curve")),
     ((Tool::Line, None), chrome::toolbar_icon(Tool::Line), chrome::toolbar_label(Tool::Line))]
}
fn link_icon(p: Grab) -> &'static str { links().into_iter().find(|(k, ..)| *k == p).map_or("excalidraw/arrow-elbow", |(_, i, _)| i) }

thread_local! {
    /// The shape and link 飞书's buttons show and a click takes: the last used (first: the rounded
    /// rectangle, the elbow connector), every board.
    static LAST: std::cell::Cell<(Tool, Grab)> = const { std::cell::Cell::new((Tool::Rectangle, (Tool::Arrow, Some(ArrowType::Elbow)))) };
    /// Bumped by every hover in or out of a fold-out's button or panel: a pending open or close
    /// that sees another number was overtaken.
    static HOVER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The pointer resting this long on a fold-out's button opens it (measured: closed at 100 ms,
/// open by 200), so a sweep down the column opens nothing.
const OPEN_AFTER: u64 = 150;
/// It closes this long after the pointer leaves both the button and the panel (measured: open
/// at 150 ms, closed by 300), so the way across to the panel keeps it.
const CLOSE_AFTER: u64 = 220;

/// The column's fold-outs (not the selection bar's).
pub(crate) fn is_fold_pop(p: Option<Pop>) -> bool { matches!(p, Some(Pop::FsShapes | Pop::FsLinks | Pop::FsMore)) }

/// The pointer on (`on`) or off a fold-out's button or panel `p`: opens it after `OPEN_AFTER`,
/// closes it after `CLOSE_AFTER` (unless the pointer comes back first).
fn hover_fold(p: Pop, on: bool, cx: &mut Context<BoardView>) {
    let n = HOVER.with(|h| { h.set(h.get() + 1); h.get() });
    // already open and the pointer back on it: nothing to wait for
    if on && pop(cx) == Some(p) { return; }
    // off something that isn't open: nothing to close
    if !on && pop(cx) != Some(p) { return; }
    let wait = if on { OPEN_AFTER } else { CLOSE_AFTER };
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(wait)).await;
        let _ = this.update(cx, |_, cx| {
            if HOVER.with(|h| h.get()) != n { return; }
            if on { if pop(cx).is_none() || is_fold_pop(pop(cx)) { set_pop(Some(p), cx) } }
            else if pop(cx) == Some(p) { set_pop(None, cx) }
        });
    }).detach();
}

/// Picks `t` (an arrow's type first), as a fold-out's button or panel does.
fn take(me: &mut BoardView, (t, at): Grab, window: &mut Window, cx: &mut Context<BoardView>) {
    if let Some(a) = at { me.run(BoardAction::ArrowType(a), window, cx); }
    me.set_tool(t, window, cx);
}

pub(crate) fn tools(me: &BoardView, cx: &mut Context<BoardView>) -> AnyElement {
    let tool = me.tool();
    let p = pop(cx);
    // the last shape and link, whatever picked them (a button, its panel, a key)
    let (mut shape, mut link) = LAST.with(|l| l.get());
    if SHAPES.contains(&tool) { shape = tool; }
    if tool == Tool::Arrow { link = (Tool::Arrow, Some(me.app.current_item_arrow_type)); } else if tool == Tool::Line { link = (Tool::Line, None); }
    LAST.with(|l| l.set((shape, link)));
    let mut col = div().flex().flex_col().gap(px(TOOLBAR_GAP));
    for (i, r) in ROWS.iter().enumerate() {
        let t = match r {
            Row::Tool(t) => {
                let t = *t;
                Toggle::tool(("board-fs-tool", i)).icon(chrome::toolbar_icon(t)).pressed(tool == t)
                    .ex_tip(chrome::toolbar_label(t), shape_key(t))
                    .on_click(cx.listener(move |me, _, window, cx| me.set_tool(t, window, cx)))
            }
            Row::Shapes => fold(i, chrome::toolbar_icon(shape), SHAPES.contains(&tool), p, tr("图形", "Shapes"), Pop::FsShapes, Some((shape, None)), shape_key(shape), cx),
            Row::Links => fold(i, link_icon(link), matches!(tool, Tool::Arrow | Tool::Line), p, tr("连接线", "Connectors"), Pop::FsLinks, Some(link), shape_key(link.0), cx),
            // a set of different tools, none "last used": the click opens it too
            Row::More => fold(i, "ellipsis", MORE.contains(&tool), p, tr("更多", "More"), Pop::FsMore, None, None, cx),
        };
        col = col.child(t);
    }
    let column = panel("board-fs-tools").p(px(TOOLBAR_PAD)).child(col);
    let row = |r: Row| ROWS.iter().position(|x| *x == r).unwrap_or(0);
    let arrow = me.app.current_item_arrow_type;
    let out = match p {
        Some(Pop::FsShapes) => Some(flyout("board-fs-shapes", Pop::FsShapes, row(Row::Shapes), SHAPES.iter().map(|&t| ((t, None), chrome::toolbar_icon(t), chrome::toolbar_label(t))).collect(), tool, arrow, cx)),
        Some(Pop::FsLinks) => Some(flyout("board-fs-links", Pop::FsLinks, row(Row::Links), links().to_vec(), tool, arrow, cx)),
        Some(Pop::FsMore) => Some(flyout("board-fs-more", Pop::FsMore, row(Row::More), MORE.iter().map(|&t| ((t, None), chrome::toolbar_icon(t), chrome::toolbar_label(t))).collect(), tool, arrow, cx)),
        _ => None,
    };
    div().absolute().left(px(cstyle::PADDING)).top(px(column_top())).child(column).children(out).into_any_element()
}

/// A fold-out's button: hovering opens its panel (`hover_fold`); a click takes `last` at once
/// (飞书: the tool is on and the panel shows it picked), or with no `last` opens the panel. With
/// a touch screen there is no hover: a tap takes the tool, a tap on the button whose tool is
/// already on opens the panel.
fn fold(i: usize, icon: &str, on: bool, p: Option<Pop>, label: &str, fp: Pop, last: Option<Grab>, key: Option<&'static str>, cx: &mut Context<BoardView>) -> Toggle {
    let open = p == Some(fp);
    Toggle::tool(("board-fs-tool", i)).icon(icon.to_string()).pressed(on || open).when(!open, |d| d.ex_tip(label, key))
        .on_hover(cx.listener(move |_, h: &bool, _, cx| if !design::touch() { hover_fold(fp, *h, cx) }))
        .on_click(cx.listener(move |me, _, window, cx| {
            HOVER.with(|h| h.set(h.get() + 1));
            match last {
                Some(l) => {
                    let was_on = me.tool() == l.0;
                    take(me, l, window, cx);
                    // the mouse: the panel shows with it (it goes as the pointer leaves); touch: on the second tap
                    if !design::touch() || was_on { set_pop(Some(fp), cx) }
                }
                None => set_pop(if pop(cx) == Some(fp) { None } else { Some(fp) }, cx),
            }
        }))
}

/// A fold-out beside the column, level with its row: one toggle per choice. Its own hover keeps
/// it open; a pick takes the tool and closes it, a press anywhere else closes it (and goes on:
/// a press on the canvas with the panel open still draws).
fn flyout(id: &'static str, fp: Pop, row: usize, items: Vec<(Grab, &'static str, &'static str)>, tool: Tool, arrow: ArrowType, cx: &mut Context<BoardView>) -> AnyElement {
    let mut r = div().flex().gap(px(TOOLBAR_GAP));
    for (i, ((t, at), icon, label)) in items.into_iter().enumerate() {
        let on = tool == t && at.is_none_or(|x| x == arrow);
        r = r.child(Toggle::tool((id, i)).icon(icon).pressed(on).ex_tip(label, if at.is_some_and(|a| a != ArrowType::Elbow) { None } else { shape_key(t) })
            .on_click(cx.listener(move |me, _, window, cx| {
                take(me, (t, at), window, cx);
                set_pop(None, cx);
            })));
    }
    let top = item_top(row) - column_top() - TOOLBAR_PAD;
    div().absolute().left(px(COL_W + design::menu::SIDE_OFFSET)).top(px(top))
        .child(panel(id).p(px(TOOLBAR_PAD)).child(r)
            .on_hover(cx.listener(move |_, h: &bool, _, cx| if !design::touch() { hover_fold(fp, *h, cx) }))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| if is_fold_pop(pop(cx)) { set_pop(None, cx) })))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// the footer: bottom right
// ---------------------------------------------------------------------------

pub(crate) fn footer(me: &BoardView, bottom: Pixels, cx: &mut Context<BoardView>) -> AnyElement {
    let pct = format!("{}%", (me.viewport().zoom * 100.).round() as i64);
    let run = |a: BoardAction| cx.listener(move |me: &mut BoardView, _: &ClickEvent, window, cx| me.run(a.clone(), window, cx));
    let btn = |id: &'static str| Button::ghost(id).sized(ButtonSize::Sm);
    let (u, r) = (me.can_undo(), me.can_redo());
    let view = me.app.view_mode_enabled;
    let history = bar("board-fs-history")
        .child(btn("board-undo").icon("arrow-undo").disabled(!u).when(u, |d| d.ex_tip_up(tr("撤销", "Undo"), Some(&shortcut("CtrlOrCmd+Z"))).on_click(run(BoardAction::Undo))))
        .child(btn("board-redo").icon("arrow-redo").disabled(!r).when(r, |d| d.ex_tip_up(tr("重做", "Redo"), Some(&shortcut("CtrlOrCmd+Shift+Z"))).on_click(run(BoardAction::Redo))));
    let hand = me.tool() == Tool::Hand;
    let zoom = bar("board-fs-zoom")
        .child(Toggle::tool("board-fs-hand").icon("hand").pressed(hand).ex_tip_up(chrome::toolbar_label(Tool::Hand), Some("H"))
            .on_click(cx.listener(move |me, _, window, cx| me.set_tool(if hand { Tool::Selection } else { Tool::Hand }, window, cx))))
        .child(design::ButtonGroupSeparator::new().h(px(16.)).self_center())
        .child(btn("board-zoom-out").icon("minus").ex_tip_up(tr("缩小", "Zoom out"), Some(&shortcut("CtrlOrCmd+-"))).on_click(run(BoardAction::ZoomOut)))
        .child(btn("board-zoom-reset").label(pct).w(px(56.)).ex_tip_up(tr("重置缩放", "Reset zoom"), Some(&shortcut("CtrlOrCmd+0"))).on_click(run(BoardAction::ResetZoom)))
        .child(btn("board-zoom-in").icon("plus").ex_tip_up(tr("放大", "Zoom in"), Some(&shortcut("CtrlOrCmd++"))).on_click(run(BoardAction::ZoomIn)));
    let open = me.help_open();
    let help = bar("board-help-bar").child(btn("board-help").icon("circle-question").has_popup().selected(open)
        .when(!open, |d| d.ex_tip_up(tr("帮助", "Help"), Some("?")))
        .on_click(cx.listener(|me, _, _, cx| { let open = !me.help_open(); me.set_help_open(open, cx) })));
    div().absolute().right(px(cstyle::PADDING)).bottom(px(cstyle::PADDING) + bottom).flex().items_center().gap(px(8.))
        .when(!view, |d| d.child(history)).child(zoom).child(help).into_any_element()
}

// ---------------------------------------------------------------------------
// the bar under the selection
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Kind { Shape, Link, Text, Other }

fn kind_of(els: &[&Element]) -> Kind {
    if els.iter().all(|e| e.is_flowchart_node()) { Kind::Shape }
    else if els.iter().all(|e| e.is_arrow() || e.is_linear()) { Kind::Link }
    else if els.iter().all(|e| e.is_text()) { Kind::Text }
    else { Kind::Other }
}

/// The text a shape holds (its bound text), else the element itself if it is one.
fn text_of<'a>(me: &'a BoardView, e: &'a Element) -> Option<&'a Element> {
    if e.is_text() { return Some(e); }
    e.bound_elements.iter().flatten().filter_map(|b| me.scene.get_element(&b.id)).find(|x| !x.is_deleted && x.is_text())
}

pub(crate) fn selection_bar(me: &BoardView, window: &mut Window, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    if me.app.view_mode_enabled || me.app.zen_mode_enabled || me.text.is_some() || me.gesture.is_some() { return None; }
    if me.app.active_tool.ty != super::super::app_state::ToolType::Selection { return None; }
    // 插入图形 open: it is the one menu up, as in 飞书
    if pop(cx) == Some(Pop::FsPick) { return None; }
    let sel = me.selected_elements();
    if sel.is_empty() { return None; }
    let k = kind_of(&sel);
    let first = sel[0];
    let [x1, y1, x2, y2] = get_common_bounds(sel.iter().copied(), &me.scene);
    let (v, o) = (me.view(), me.bounds.get());
    let (a, b) = (v.to_screen([x1, y1]), v.to_screen([x2, y2]));
    let p = pop(cx);
    let trig = |id: &'static str, open: bool| Button::ghost(id).sized(ButtonSize::Sm).icon_end("chevron-down").selected(open).has_popup();
    let fg = design::color::foreground();
    let mut items: Vec<AnyElement> = vec![];
    let mut drop: Option<AnyElement> = None;
    let sep = |items: &mut Vec<AnyElement>| if !items.is_empty() { items.push(design::ButtonGroupSeparator::new().h(px(16.)).self_center().into_any_element()) };
    let swatch = |c: &str, ring: bool| {
        let col = crate::board::render::color(crate::board::color::color_or_black(c), 1.);
        div().size(px(16.)).rounded_full().flex_none().map(|d| if ring { d.border_3().border_color(col) } else { d.bg(col).border_1().border_color(design::color::border()) })
    };
    // the shape's type
    if k == Kind::Shape && sel.iter().all(|e| !e.is_sticky_note()) {
        let open = p == Some(Pop::FsShape);
        let icon = match first.ty() { ElementType::Diamond => "diamond", ElementType::Ellipse => "shape-circle", _ => "shape-square" };
        items.push(trig("board-fs-shape", open).icon(icon).ex_tip(tr("切换图形", "Change shape"), None).on_click(toggle(Pop::FsShape, cx)).into_any_element());
        if open {
            drop = Some(menu("board-fs-shape-menu", cx).children([(ConvertibleType::Rectangle, "shape-square", tr("矩形", "Rectangle")), (ConvertibleType::Ellipse, "shape-circle", tr("椭圆", "Ellipse")), (ConvertibleType::Diamond, "diamond", tr("菱形", "Diamond"))]
                .into_iter().enumerate().map(|(i, (t, ic, l))| MenuItem::new(("board-fs-shape-it", i)).icon(ic).label(l).on_click(close_then(BoardAction::SwitchShape(Some(t), false), cx)))).into_any_element());
        }
    }
    // fill
    if k == Kind::Shape {
        let open = matches!(p, Some(Pop::FsFill | Pop::Background));
        items.push(trig("board-fs-fill", open).child(swatch(&first.background_color, false)).ex_tip(tr("填充", "Fill"), None).on_click(toggle(Pop::FsFill, cx)).into_any_element());
        if open && sel.iter().all(|e| e.is_sticky_note()) {
            // a note's paper: 飞书's nine, one row, no shades
            let cur = first.background_color.clone();
            drop = Some(card("board-fs-fill-card", cx).child(div().id("board-fs-sticky-fills").flex().flex_col().child(chrome::legend(tr("填充", "Fill")))
                .child(div().flex().gap(px(6.)).children(STICKY_FILLS.iter().enumerate().map(|(i, &c)| chrome::color_picker::swatch(("board-fs-sticky-fill", i), c, 20., c.eq_ignore_ascii_case(&cur)).ex_tip(c, None)
                    .on_click(cx.listener(move |me: &mut BoardView, _: &ClickEvent, window, cx| me.run(BoardAction::BackgroundColor(c.into()), window, cx))))))).into_any_element());
        } else if open {
            let picks = if first.is_sticky_note() { chrome::colors::STICKY_BACKGROUND_PICKS } else { chrome::colors::BACKGROUND_PICKS };
            drop = Some(card("board-fs-fill-card", cx).child(chrome::color_picker::color_picker("board-bg", Some(tr("填充", "Fill")), Pop::Background, Some(first.background_color.clone()), picks, BoardAction::BackgroundColor, me.elements(), window, cx)).into_any_element());
        }
    }
    // the expanded shades take `Pop::Stroke` from either colour card: remember whose it is
    if p == Some(Pop::FsTextColor) { TEXT_CARD.set(true) } else if p == Some(Pop::FsBorder) { TEXT_CARD.set(false) }
    let text_card = TEXT_CARD.get();
    // border, or a link's colour, or a text's (a note has no border: its ink is 文字颜色)
    if !sel.iter().all(|e| e.is_sticky_note()) {
        let open = p == Some(Pop::FsBorder) || (p == Some(Pop::Stroke) && !(text_card && k == Kind::Shape));
        let (label, c) = match k { Kind::Shape => (tr("边框", "Border"), first.stroke_color.clone()), Kind::Text => (tr("文字颜色", "Text color"), first.stroke_color.clone()), _ => (tr("颜色", "Color"), first.stroke_color.clone()) };
        items.push(trig("board-fs-border", open).child(swatch(&c, k == Kind::Shape)).ex_tip(label, None).on_click(toggle(Pop::FsBorder, cx)).into_any_element());
        if open {
            let act = if k == Kind::Shape { BoardAction::BorderColor } else { BoardAction::StrokeColor };
            let mut card_ = card("board-fs-border-card", cx).child(chrome::color_picker::color_picker("board-stroke", Some(label), Pop::Stroke, Some(c), chrome::colors::STROKE_PICKS, act, me.elements(), window, cx));
            if k != Kind::Text {
                let w = first.stroke_width;
                card_ = card_.child(row_of("board-fs-width", tr("粗细", "Width"), [(1., "stroke-width-base", tr("细", "Thin")), (2., "stroke-width-bold", tr("粗", "Bold")), (4., "stroke-width-extra-bold", tr("特粗", "Extra bold"))]
                    .into_iter().enumerate().map(|(i, (n, ic, l))| opt(("board-fs-width", i), ic, (w - n).abs() < 0.6, l, BoardAction::StrokeWidth(n), cx)).collect()))
                    .child(row_of("board-fs-dash", tr("线型", "Style"), [(StrokeStyle::Solid, "stroke-width-base", tr("实线", "Solid")), (StrokeStyle::Dashed, "stroke-style-dashed", tr("虚线", "Dashed")), (StrokeStyle::Dotted, "stroke-style-dotted", tr("点虚线", "Dotted"))]
                    .into_iter().enumerate().map(|(i, (s, ic, l))| opt(("board-fs-dash", i), ic, first.stroke_style == s, l, BoardAction::StrokeStyle(s), cx)).collect()));
            }
            drop = Some(card_.into_any_element());
        }
    }
    // a shape's words (飞书's 文字颜色): its label's colour, or the colour new words would get
    if k == Kind::Shape {
        let open = p == Some(Pop::FsTextColor) || (p == Some(Pop::Stroke) && text_card);
        let c = first.bound_text_id().and_then(|id| me.scene.get_non_deleted_element(id)).map_or_else(|| PALETTE.text.to_string(), |t| t.stroke_color.clone());
        items.push(trig("board-fs-text-color", open).child(text_swatch(&c)).ex_tip(tr("文字颜色", "Text color"), None).on_click(toggle(Pop::FsTextColor, cx)).into_any_element());
        if open {
            drop = Some(card("board-fs-text-card", cx).child(chrome::color_picker::color_picker("board-text", Some(tr("文字颜色", "Text color")), Pop::Stroke, Some(c), chrome::colors::STROKE_PICKS, BoardAction::TextColor, me.elements(), window, cx)).into_any_element());
        }
    }
    // a link's ends and route
    if k == Kind::Link && first.is_arrow() {
        sep(&mut items);
        let open = p == Some(Pop::FsEnds);
        items.push(trig("board-fs-ends", open).child(picture("arrowhead-arrow", 16., fg)).ex_tip(tr("端点", "Arrowheads"), None).on_click(toggle(Pop::FsEnds, cx)).into_any_element());
        let open_r = p == Some(Pop::FsRoute);
        let route = match arrow_type(first) { ArrowType::Elbow => "excalidraw/arrow-elbow", ArrowType::Round => "excalidraw/arrow-round", ArrowType::Sharp => "excalidraw/arrow-sharp" };
        items.push(trig("board-fs-route", open_r).icon(route).ex_tip(tr("连线方式", "Route"), None).on_click(toggle(Pop::FsRoute, cx)).into_any_element());
        if open {
            let choices: [(Option<Arrowhead>, &str); 4] = [(None, "arrowhead-none"), (Some(Arrowhead::Arrow), "arrowhead-arrow"), (Some(Arrowhead::Triangle), "arrowhead-triangle"), (Some(Arrowhead::Circle), "arrowhead-circle")];
            let (s, e) = heads(first);
            drop = Some(card("board-fs-ends-card", cx)
                .child(row_of("board-fs-start", tr("起点", "Start"), choices.iter().enumerate().map(|(i, (h, ic))| opt(("board-fs-start", i), ic, s == *h, ic, BoardAction::Arrowhead(End::Start, *h), cx)).collect()))
                .child(row_of("board-fs-end", tr("终点", "End"), choices.iter().enumerate().map(|(i, (h, ic))| opt(("board-fs-end", i), ic, e == *h, ic, BoardAction::Arrowhead(End::End, *h), cx)).collect()))
                .into_any_element());
        }
        if open_r {
            drop = Some(menu("board-fs-route-menu", cx).children([(ArrowType::Elbow, "excalidraw/arrow-elbow", tr("折线", "Elbow")), (ArrowType::Sharp, "excalidraw/arrow-sharp", tr("直线", "Straight")), (ArrowType::Round, "excalidraw/arrow-round", tr("曲线", "Curve"))]
                .into_iter().enumerate().map(|(i, (t, ic, l))| MenuItem::new(("board-fs-route-it", i)).icon(ic).label(l).checked(arrow_type(first) == t).on_click(close_then(BoardAction::ArrowType(t), cx)))).into_any_element());
        }
    }
    // text: size and alignment
    if let Some(t) = text_of(me, first).filter(|_| matches!(k, Kind::Shape | Kind::Text)) {
        sep(&mut items);
        let size = t.text().map(|x| x.font_size).unwrap_or(SEED.font_size);
        let open = p == Some(Pop::FsSize);
        items.push(trig("board-fs-size", open).label(format!("{}", size.round() as i64)).ex_tip(tr("字号", "Font size"), None).on_click(toggle(Pop::FsSize, cx)).into_any_element());
        if open {
            drop = Some(menu("board-fs-size-menu", cx).children([12., 14., 16., 20., 24., 28., 36., 48.].into_iter().enumerate()
                .map(|(i, n)| MenuItem::new(("board-fs-size-it", i)).label(format!("{n}")).checked((size - n).abs() < 0.5).on_click(close_then(BoardAction::FontSize(n), cx)))).into_any_element());
        }
        let al = t.text().map(|x| x.text_align).unwrap_or(TextAlign::Center);
        let open = p == Some(Pop::FsAlign);
        let ic = match al { TextAlign::Left => "text-align-left", TextAlign::Right => "text-align-right", _ => "text-align-center" };
        items.push(trig("board-fs-align", open).child(picture(ic, 16., fg)).ex_tip(tr("对齐", "Align"), None).on_click(toggle(Pop::FsAlign, cx)).into_any_element());
        if open {
            let va = t.text().map(|x| x.vertical_align).unwrap_or(VerticalAlign::Middle);
            drop = Some(card("board-fs-align-card", cx)
                .child(row_of("board-fs-h", tr("水平", "Horizontal"), [(TextAlign::Left, "text-align-left"), (TextAlign::Center, "text-align-center"), (TextAlign::Right, "text-align-right")]
                    .into_iter().enumerate().map(|(i, (x, ic))| opt(("board-fs-h", i), ic, al == x, ic, BoardAction::TextAlign(x), cx)).collect()))
                .when(k == Kind::Shape, |d| d.child(row_of("board-fs-v", tr("垂直", "Vertical"), [(VerticalAlign::Top, "text-align-top"), (VerticalAlign::Middle, "text-align-middle"), (VerticalAlign::Bottom, "text-align-bottom")]
                    .into_iter().enumerate().map(|(i, (x, ic))| opt(("board-fs-v", i), ic, va == x, ic, BoardAction::VerticalAlign(x), cx)).collect())))
                .into_any_element());
        }
    }
    // more
    sep(&mut items);
    let open = p == Some(Pop::FsMoreActions);
    items.push(Button::ghost("board-fs-more-actions").sized(ButtonSize::Sm).icon("ellipsis").selected(open).has_popup().when(!open, |d| d.ex_tip(tr("更多", "More"), None)).on_click(toggle(Pop::FsMoreActions, cx)).into_any_element());
    if open {
        drop = Some(menu("board-fs-more-menu", cx)
            .child(MenuItem::new("board-fs-dup").icon("copy").label(tr("创建副本", "Duplicate")).shortcut(shortcut("CtrlOrCmd+D")).on_click(close_then(BoardAction::Duplicate, cx)))
            .child(MenuItem::new("board-fs-front").icon("move-top").label(tr("置于顶层", "Bring to front")).shortcut(shortcut("CtrlOrCmd+Shift+]")).on_click(close_then(BoardAction::Layer(Layer::Front), cx)))
            .child(MenuItem::new("board-fs-back").icon("move-bottom").label(tr("置于底层", "Send to back")).shortcut(shortcut("CtrlOrCmd+Shift+[")).on_click(close_then(BoardAction::Layer(Layer::Back), cx)))
            .child(MenuItem::new("board-fs-lock").icon("lock").label(tr("锁定", "Lock")).shortcut(shortcut("CtrlOrCmd+Shift+L")).on_click(close_then(BoardAction::ToggleLock, cx)))
            .child(design::MenuSeparator::new())
            .child(MenuItem::new("board-fs-del").icon("bin").label(tr("删除", "Delete")).destructive(true).on_click(close_then(BoardAction::Delete, cx)))
            .into_any_element());
    }
    // 飞书's rule (手感表.md, re-measured 12-25): over the selection when its top is in the lower
    // part of the canvas (from about 43% of its height down), under it above that; 28 off a
    // lone shape (clear of its quick-create points), 14 off anything else; centred on it. Its
    // menus open away from the selection.
    let gap = px(if k == Kind::Shape && sel.len() == 1 { 28. } else { 14. });
    let over_top = a.y - gap - px(TOOLBAR_H);
    let over = (a.y - o.top()) >= o.size.height * 0.43 && over_top > o.top() + px(8.);
    let top = if over { over_top } else { b.y + gap };
    let bar_ = bar("board-fs-selbar").children(items).overlays(drop.map(|d| {
        let at = div().absolute().left_0();
        if over { at.bottom(px(TOOLBAR_H + design::menu::SIDE_OFFSET)) } else { at.top(px(TOOLBAR_H + design::menu::SIDE_OFFSET)) }.child(d)
    }));
    Some(div().absolute().left(((a.x + b.x) / 2.) - o.origin.x).top(top - o.origin.y)
        .child(div().relative().left(px(-200.)).w(px(400.)).flex().justify_center().child(bar_)).into_any_element())
}

/// A dropdown hung from the bar (`DropdownMenuContent`).
fn menu(id: &'static str, cx: &Context<BoardView>) -> design::Popover {
    eat(design::Popover::new(id).menu().w(px(design::menu_w::SM))).on_mouse_down_out(cx.listener(|_, _, _, cx| shut_bar_pop(cx)))
}

/// A panel hung from the bar (a picker's card).
fn card(id: &'static str, cx: &Context<BoardView>) -> design::Popover {
    panel(id).padded().w(px(240.)).flex().flex_col().gap(px(12.)).on_mouse_down_out(cx.listener(|_, ev: &MouseDownEvent, _, cx| { let _ = ev; if !matches!(pop(cx), Some(Pop::Stroke | Pop::Background)) { shut_bar_pop(cx) } }))
}

fn toggle(q: Pop, cx: &Context<BoardView>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |_: &mut BoardView, _: &ClickEvent, _, cx| set_pop(if pop(cx) == Some(q) { None } else { Some(q) }, cx))
}

fn shut_bar_pop(cx: &mut Context<BoardView>) {
    if matches!(pop(cx), Some(Pop::FsShape | Pop::FsFill | Pop::FsBorder | Pop::FsEnds | Pop::FsRoute | Pop::FsSize | Pop::FsAlign | Pop::FsMoreActions)) { set_pop(None, cx) }
}

fn close_then(a: BoardAction, cx: &Context<BoardView>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |me: &mut BoardView, _: &ClickEvent, window, cx| { set_pop(None, cx); me.run(a.clone(), window, cx) })
}

fn row_of(id: &'static str, label: &'static str, opts: Vec<Toggle>) -> Stateful<Div> {
    div().id(id).flex().flex_col().child(chrome::legend(label)).child(div().flex().gap(px(4.)).children(opts))
}

fn opt(id: impl Into<ElementId>, pic: &str, on: bool, tip: &str, a: BoardAction, cx: &Context<BoardView>) -> Toggle {
    Toggle::tool(id).outline().pressed(on).child(picture(pic, 16., design::color::foreground())).ex_tip(tip, None)
        .on_click(cx.listener(move |me: &mut BoardView, _: &ClickEvent, window, cx| me.run(a.clone(), window, cx)))
}

// ---------------------------------------------------------------------------
// quick create
// ---------------------------------------------------------------------------

/// How far off a side the point sits (measured: 20).
const POINT_OFF: f32 = 20.;

fn sides() -> [(LinkDirection, &'static str); 4] { [(LinkDirection::Up, "up"), (LinkDirection::Right, "right"), (LinkDirection::Down, "down"), (LinkDirection::Left, "left")] }

/// The four points round the one selected shape (none while anything else goes on).
pub(crate) fn quick_points(me: &BoardView, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    RULES.quick_create?;
    if me.app.view_mode_enabled || me.text.is_some() || me.gesture.is_some() || me.app.active_tool.ty != super::super::app_state::ToolType::Selection { return None; }
    let sel = me.selected_elements();
    if sel.len() != 1 || !sel[0].is_flowchart_node() || sel[0].locked || sel[0].angle != 0. { return None; }
    let e = sel[0];
    let (v, o) = (me.view(), me.bounds.get().origin);
    let (a, b) = (v.to_screen([e.x, e.y]), v.to_screen([e.x + e.width, e.y + e.height]));
    let (cxp, cyp) = ((a.x + b.x) / 2. - o.x, (a.y + b.y) / 2. - o.y);
    let (a, b) = (a - o, b - o);
    let mut layer = div().absolute().inset_0();
    for (dir, name) in sides() {
        let c = match dir {
            LinkDirection::Up => point(cxp, a.y - px(POINT_OFF)),
            LinkDirection::Down => point(cxp, b.y + px(POINT_OFF)),
            LinkDirection::Left => point(a.x - px(POINT_OFF), cyp),
            LinkDirection::Right => point(b.x + px(POINT_OFF), cyp),
        };
        let id = e.id.clone();
        let hit = 20.;
        let accent = selection();
        let arrow = svg().path("icons/arrow-right.svg").size(px(12.)).text_color(gpui::white()).with_transformation(Transformation::rotate(gpui::radians(match dir {
            LinkDirection::Right => 0., LinkDirection::Down => std::f32::consts::FRAC_PI_2, LinkDirection::Left => std::f32::consts::PI, LinkDirection::Up => -std::f32::consts::FRAC_PI_2 })));
        let over = OVER.with(|m| m.borrow().get(&cx.entity_id()).copied()) == Some(dir);
        let dot = div().id(SharedString::from(format!("board-fs-quick-{name}"))).absolute().left(c.x - px(hit / 2.)).top(c.y - px(hit / 2.)).size(px(hit))
            .flex().items_center().justify_center().cursor_pointer()
            .map(|d| if over { d.child(div().size(px(hit)).rounded_full().bg(accent).flex().items_center().justify_center().child(arrow)) } else { d.child(div().size(px(10.)).rounded_full().bg(point_idle())) })
            .on_hover(cx.listener(move |me, on: &bool, _, cx| hover_point(me, dir, *on, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(move |me, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let from = me.scene_point(ev.position);
                me.gesture = Some(super::super::canvas::Gesture::Connect(Connect { start: id.clone(), dir, from, to: from, down: ev.position, target: None, moved: false }));
                cx.notify();
            }));
        layer = layer.child(dot);
    }
    Some(layer.into_any_element())
}

/// Over a point: the next node shows (pending); off it, it goes.
fn hover_point(me: &mut BoardView, dir: LinkDirection, on: bool, cx: &mut Context<BoardView>) {
    if me.gesture.is_some() { return; }
    let id = cx.entity_id();
    OVER.with(|m| { let mut m = m.borrow_mut(); if on { m.insert(id, dir); } else if m.get(&id) == Some(&dir) { m.remove(&id); } });
    me.flowchart.clear();
    if on {
        me.flowchart.gap = RULES.quick_create;
        let sel = me.selected_elements();
        if sel.len() != 1 { return; }
        if sel[0].is_sticky_note() {
            // 飞书: the next note beside it, its twin, no link
            let node = sticky_twin(sel[0], dir);
            me.flowchart.pending_nodes = Some(vec![node]);
            me.flowchart.is_creating_chart = true;
            cx.notify();
            return;
        }
        let id = sel[0].id.clone();
        let m = me.m.clone();
        let head = me.app.current_item_end_arrowhead;
        me.flowchart.create_nodes(&id, head, me.app.zoom, dir, &mut me.scene, &Hooks(&*m));
    }
    cx.notify();
}

/// How far a quick-created note sits from its neighbour (measured: about 20, no link).
const STICKY_GAP: f64 = 20.;

/// A new empty note like `e` (size, paper, ink, corners, frame), `STICKY_GAP` off its `dir` side.
fn sticky_twin(e: &Element, dir: LinkDirection) -> Element {
    let (dx, dy) = match dir { LinkDirection::Right => (e.width + STICKY_GAP, 0.), LinkDirection::Left => (-e.width - STICKY_GAP, 0.), LinkDirection::Down => (0., e.height + STICKY_GAP), LinkDirection::Up => (0., -e.height - STICKY_GAP) };
    let o = ElementOpts { width: e.width, height: e.height, stroke_color: e.stroke_color.clone(), background_color: e.background_color.clone(), fill_style: e.fill_style, roughness: e.roughness,
        opacity: e.opacity, roundness: e.roundness, frame_id: e.frame_id.clone(), ..ElementOpts::at(e.x + dx, e.y + dy) };
    super::super::new_element::new_sticky_note_element(o, Some(e.height))
}

/// A drag from a quick-create point.
pub struct Connect { pub start: String, pub dir: LinkDirection, pub from: [f64; 2], pub to: [f64; 2], down: Point<Pixels>, pub target: Option<String>, moved: bool }

pub fn connect_drag(me: &mut BoardView, mut c: Connect, p: [f64; 2]) -> Option<super::super::canvas::Gesture> {
    if !c.moved {
        // the hover's pending node goes once the pointer drags
        me.flowchart.clear();
        c.moved = true;
    }
    c.to = p;
    c.target = me.element_at(p, false, false).filter(|e| e.id != c.start && e.is_bindable(true)).map(|e| e.id.clone());
    Some(super::super::canvas::Gesture::Connect(c))
}

pub fn connect_up(me: &mut BoardView, c: Connect, p: [f64; 2], pos: Point<Pixels>, window: &mut Window, cx: &mut Context<BoardView>) {
    let far = { let d = pos - c.down; f32::from(d.x).hypot(f32::from(d.y)) > 4. };
    if !far {
        // a click: the pending next node is made and its text opens
        if !me.flowchart.is_creating_chart { hover_point(me, c.dir, true, cx); }
        super::super::tools::flowchart::commit_pending(me, cx);
        open_text(me, window, cx);
        return;
    }
    me.flowchart.clear();
    match c.target.clone() {
        Some(t) => {
            let Some(end) = me.scene.get_element(&t).cloned() else { return };
            let m = me.m.clone();
            let head = me.app.current_item_end_arrowhead;
            let (_, arrow) = link_node(&c.start, end, c.dir, head, me.app.zoom, &mut me.scene, &Hooks(&*m));
            let aid = arrow.id.clone();
            me.scene.insert_element(arrow);
            me.app.selected_element_ids = BTreeSet::from([aid]);
            me.app.selected_group_ids.clear();
            me.sync_linear();
            me.commit(Some(CaptureUpdateAction::Immediately), cx);
        }
        None => {
            PICK.with(|m| { m.borrow_mut().insert(cx.entity_id(), Pick { start: Some(c.start), dir: c.dir, at: p, screen: pos }); });
            set_pop(Some(Pop::FsPick), cx);
        }
    }
}

/// The new node's text opens (the first selected).
fn open_text(me: &mut BoardView, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(e) = me.selected_elements().first().map(|e| (e.id.clone(), e.x + e.width / 2., e.y + e.height / 2.)) else { return };
    super::super::tools::text::start_editing(me, [e.1, e.2], Some(e.0), true, None, window, cx);
}

/// The picker where a link was dropped on nothing: the new node's type.
pub(crate) fn pick_menu(_: &BoardView, cx: &mut Context<BoardView>) -> Option<AnyElement> {
    if pop(cx) != Some(Pop::FsPick) { return None; }
    let pk = PICK.with(|m| m.borrow().get(&cx.entity_id()).cloned())?;
    // what the engine can make of 飞书's 文本, 便签 and 23 shapes (local-docs/t64-feishu/覆盖表.md):
    // text (not from a link: it binds to nothing), the sticky note, the sharp and rounded
    // rectangle, the ellipse and the diamond; the rest (cylinder, step, tag, star, cloud,
    // brackets, block arrows…) have no element type, so no button
    let mut r = div().flex().gap(px(TOOLBAR_GAP));
    for (i, (c, ic, l)) in CHOICES.into_iter().enumerate() {
        if c == Choice::Text && pk.start.is_some() { continue }
        r = r.child(Toggle::tool(("board-fs-pick", i)).icon(ic).ex_tip(l(), None).on_click(cx.listener(move |me, _, window, cx| { set_pop(None, cx); place(me, c, window, cx) })));
    }
    let card = panel("board-fs-pick").p(px(TOOLBAR_PAD)).child(div().px(px(4.)).pb(px(4.)).text_size(px(design::geo().text_xs)).text_color(design::color::muted_foreground()).child(tr("插入图形", "Insert shape"))).child(r)
        .on_mouse_down_out(cx.listener(|_, _, _, cx| if pop(cx) == Some(Pop::FsPick) { set_pop(None, cx) }));
    Some(deferred(anchored().position(pk.screen + point(px(0.), px(8.))).snap_to_window_with_margin(design::menu::margin()).child(card)).with_priority(design::layer::DIALOG).into_any_element())
}

/// A 插入图形 button: free text, or a shape (`true`: sharp corners).
#[derive(Clone, Copy, PartialEq)]
enum Choice { Text, Shape(ElementType, bool) }

const CHOICES: [(Choice, &str, fn() -> &'static str); 6] = [
    (Choice::Text, "type", || tr("文本", "Text")),
    (Choice::Shape(ElementType::StickyNote, false), "sticky-note", || tr("便签", "Sticky note")),
    (Choice::Shape(ElementType::Rectangle, true), "excalidraw/rectangle", || tr("矩形", "Rectangle")),
    (Choice::Shape(ElementType::Rectangle, false), "shape-square", || tr("圆角矩形", "Rounded rectangle")),
    (Choice::Shape(ElementType::Ellipse, false), "shape-circle", || tr("圆", "Circle")),
    (Choice::Shape(ElementType::Diamond, false), "diamond", || tr("菱形", "Diamond")),
];

/// A node of type `t` where the link was dropped (its near side there, centered on it), linked
/// from the start; its text opens.
fn place(me: &mut BoardView, c: Choice, window: &mut Window, cx: &mut Context<BoardView>) {
    let Some(pk) = PICK.with(|m| m.borrow_mut().remove(&cx.entity_id())) else { return };
    let Choice::Shape(t, sharp) = c else {
        super::super::tools::text::start_editing(me, pk.at, None, true, None, window, cx);
        return;
    };
    let Some(sid) = pk.start.clone() else { return place_free(me, t, sharp, pk.at, window, cx) };
    let Some(start) = me.scene.get_element(&sid).cloned() else { return };
    let (w, h) = if t == ElementType::StickyNote { (super::super::tools::shape::sticky_size(), super::super::tools::shape::sticky_size()) } else { (start.width, start.height) };
    let [px_, py] = pk.at;
    let (x, y) = match pk.dir { LinkDirection::Right => (px_, py - h / 2.), LinkDirection::Left => (px_ - w, py - h / 2.), LinkDirection::Down => (px_ - w / 2., py), LinkDirection::Up => (px_ - w / 2., py - h) };
    let opts = ElementOpts { width: w, height: h, roundness: if sharp { None } else { me.current_roundness(t) }, frame_id: start.frame_id.clone(), ..me.current_opts(t, x, y) };
    let node = match t { ElementType::StickyNote => super::super::new_element::new_sticky_note_element(opts, None), _ => new_element(t, opts) };
    let m = me.m.clone();
    let head = me.app.current_item_end_arrowhead;
    let (node, arrow) = link_node(&sid, node, pk.dir, head, me.app.zoom, &mut me.scene, &Hooks(&*m));
    let nid = node.id.clone();
    me.scene.insert_elements_at_index(vec![node, arrow], None);
    me.app.selected_element_ids = BTreeSet::from([nid]);
    me.app.selected_group_ids.clear();
    me.sync_linear();
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
    open_text(me, window, cx);
}

/// A double click on empty canvas: the shape picker there.
pub(crate) fn open_picker(me: &BoardView, p: [f64; 2], cx: &mut Context<BoardView>) {
    PICK.with(|m| { m.borrow_mut().insert(cx.entity_id(), Pick { start: None, dir: LinkDirection::Right, at: p, screen: me.pointer }); });
    set_pop(Some(Pop::FsPick), cx);
}

/// A picked shape with nothing to link from: centred on `at`, its text open.
fn place_free(me: &mut BoardView, t: ElementType, sharp: bool, at: [f64; 2], window: &mut Window, cx: &mut Context<BoardView>) {
    let [w, h] = if t == ElementType::StickyNote { [super::super::tools::shape::sticky_size(); 2] } else { RULES.click_size.unwrap_or([120., 80.]) };
    let opts = ElementOpts { width: w, height: h, roundness: if sharp { None } else { me.current_roundness(t) }, ..me.current_opts(t, at[0] - w / 2., at[1] - h / 2.) };
    let node = match t { ElementType::StickyNote => super::super::new_element::new_sticky_note_element(opts, None), _ => new_element(t, opts) };
    let nid = node.id.clone();
    me.scene.insert_elements_at_index(vec![node], None);
    me.app.selected_element_ids = BTreeSet::from([nid]);
    me.app.selected_group_ids.clear();
    me.sync_linear();
    me.commit(Some(CaptureUpdateAction::Immediately), cx);
    open_text(me, window, cx);
}

/// 文字颜色's face: an A over a bar of the colour.
fn text_swatch(c: &str) -> Div {
    let col = crate::board::render::color(crate::board::color::color_or_black(c), 1.);
    div().flex().flex_col().items_center().w(px(16.)).child(div().text_size(px(12.)).line_height(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child("A")).child(div().mt(px(1.)).w(px(12.)).h(px(3.)).rounded(px(1.)).bg(col))
}

/// The skin's own popups shut with the selection gone (`chrome::render`).
pub(crate) fn is_bar_pop(p: Option<Pop>) -> bool { matches!(p, Some(Pop::FsShape | Pop::FsFill | Pop::FsBorder | Pop::FsEnds | Pop::FsRoute | Pop::FsSize | Pop::FsAlign | Pop::FsMoreActions | Pop::FsTextColor)) }
