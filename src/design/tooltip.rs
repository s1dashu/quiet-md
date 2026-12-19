//! The tooltip (shadcn's, with an arrow): what a control says when hovered, and its keys.

use crate::theme::self;
use super::ui_text::ui_text;
use gpui::*;
use std::rc::Rc;

/// Tooltip bubble: shadcn's tooltip (`tip_bg`) with an arrow.
pub struct Tooltip {
    /// One or more lines.
    label: SharedString,
    /// Window bounds of the trigger, when it was registered through [`TipExt::tip`].
    anchor: Option<Bounds<Pixels>>,
    /// Where GPUI anchors the tooltip root (mouse + 1 at show time).
    origin: Point<Pixels>,
    side: TipSide,
}

#[cfg(test)]
thread_local! {
    /// Where the last bubble was painted (the behaviour contracts' tooltip driver, `design::contract`).
    pub(crate) static TIP_AT: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
}

thread_local! {
    /// The trigger last pressed (its bounds), whose tooltip stays hidden until the pointer leaves it.
    static TIP_PRESSED: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
}

/// Preferred side: chrome shows tooltips below, document controls above,
/// menu items to the right. Flipped when there is no room.
#[derive(Clone, Copy, PartialEq)]
pub enum TipSide {
    Below,
    Above,
    Right,
}

/// shadcn's `TooltipContent` `sideOffset=4` (Base UI measures it to the bubble; the 10pt arrow,
/// `size-2.5` turned 45°, sticks out about as far, its tip at the trigger).
pub(crate) const TIP_GAP: f32 = 4.;
/// Base UI's `collisionPadding`: the bubble keeps this far inside the window.
pub(crate) const TIP_EDGE: f32 = 5.;
/// Between a line's text and its key caps (`gap-1.5`), and a key cap's height (`Kbd` h-5).
pub(crate) const TIP_KBD_GAP: f32 = 6.;
pub(crate) const TIP_KBD_H: f32 = 20.;
/// Splits a tooltip's text from its shortcut (`TipExt::tip`, `doc_tip`): the shortcut shows as key
/// caps after the text (shadcn's tooltip with a `Kbd`).
pub const TIP_KEYS: char = '\u{1f}';
pub(crate) const TIP_ARROW: f32 = 5.;
pub(crate) const TIP_PAD: f32 = 2. * crate::design::G.tip_py;
pub(crate) const TIP_LINE: f32 = 16.;
/// shadcn's tooltip: `foreground` under `background` text (inverted in the dark), `rounded-md`,
/// px-3 py-1.5, text-xs.
pub(crate) fn tip_bg() -> Hsla { crate::design::color::foreground() }

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.label.is_empty() || self.anchor.is_some() && TIP_PRESSED.get() == self.anchor { return div().into_any_element(); }
        let lines: Vec<SharedString> = self.label.split('\n').map(|l| SharedString::from(l.to_string())).collect();
        let g = crate::design::geo();
        // a line's text, and its shortcut's keys ("⌘ + B": ⌘, B)
        let split = |l: &SharedString| -> (SharedString, Vec<SharedString>) {
            match l.split_once(TIP_KEYS) {
                Some((t, k)) => (t.to_string().into(), k.split(" + ").map(|k| SharedString::from(k.trim().to_string())).filter(|k| !k.is_empty()).collect()),
                None => (l.clone(), vec![]),
            }
        };
        let keyed = lines.iter().any(|l| l.contains(TIP_KEYS));
        // `Kbd` in a tooltip: `bg-background/20 text-background` (`/10` in the dark), `rounded-sm`, px-1, text-xs medium
        let cap = |k: SharedString| div().flex_none().h(px(TIP_KBD_H)).min_w(px(TIP_KBD_H)).px(px(4.)).rounded(px(g.menu_row_r)).flex().items_center().justify_center()
            .bg(crate::design::color::background().opacity(if theme::dark() { 0.1 } else { 0.2 })).font_weight(FontWeight::MEDIUM).child(k);
        let row = |l: &SharedString| {
            let (t, keys) = split(l);
            if keys.is_empty() { return div().child(ui_text(t)) }
            div().flex().items_center().gap(px(TIP_KBD_GAP)).child(ui_text(t)).child(div().flex().gap(px(4.)).children(keys.into_iter().map(cap)))
        };
        let bubble = div()
            .pl(px(g.tip_px))
            // `has-data-[slot=kbd]:pr-1.5`
            .pr(px(if keyed { TIP_KBD_GAP } else { g.tip_px }))
            .py(px(g.tip_py))
            .rounded(px(g.tip_r))
            .bg(tip_bg())
            .text_color(crate::design::color::background())
            .text_size(px(g.text_xs))
            .line_height(px(TIP_LINE))
            .font_family(theme::ui_family())
            .whitespace_nowrap()
            .flex()
            .flex_col()
            .children(lines.iter().map(row));
        #[cfg(test)]
        let bubble = bubble.relative().child(canvas(|b, _, _| TIP_AT.set(Some(b)), |_, _, _, _| {}).absolute().inset_0());
        // `.cn-tooltip-content`: fades in over 150ms, 8 in from the trigger's side (`design::motion`)
        let enter = |el: Div, side| crate::design::motion::Enter::new("tip-enter", el, crate::design::motion::TIP).side(side).into_any_element();
        let Some(anchor) = self.anchor else {
            return enter(div().pl(px(8.)).pt(px(10.)).child(bubble), None);
        };
        // 10px from the trigger with an arrow pointing at it, on the preferred
        // side unless it doesn't fit, and kept inside the window.
        let mut style = window.text_style();
        style.font_family = theme::ui_family().into();
        let measure = |t: &SharedString, weight: FontWeight| {
            let mut st = style.clone();
            st.font_weight = weight;
            let runs = ui_text(t.clone()).runs(&st);
            window.text_system().shape_line(t.clone(), px(12.), &runs, None).width
        };
        let text_w = lines
            .iter()
            .map(|l| {
                let (t, keys) = split(l);
                if keys.is_empty() { return measure(&t, FontWeight::NORMAL) }
                let caps = keys.iter().map(|k| (measure(k, FontWeight::MEDIUM) + px(8.)).max(px(TIP_KBD_H))).fold(px(0.), |a, b| a + b);
                measure(&t, FontWeight::NORMAL) + px(TIP_KBD_GAP) + caps + px(4. * (keys.len() - 1) as f32)
            })
            .fold(px(0.), |a, b| a.max(b));
        let w = text_w + px(g.tip_px + if keyed { TIP_KBD_GAP } else { g.tip_px });
        let h = px(TIP_PAD + lines.iter().map(|l| if l.contains(TIP_KEYS) { TIP_KBD_H } else { TIP_LINE }).sum::<f32>());
        let vp = window.viewport_size();
        let (gap, edge) = (px(TIP_GAP), px(TIP_EDGE));
        let s = px(TIP_ARROW);
        // (bubble origin, arrow base centre, arrow direction)
        use crate::design::motion::Side;
        let (x, y, at, arrow): (Pixels, Pixels, Side, Box<dyn Fn(&mut PathBuilder)>) = if self.side == TipSide::Right
            && (anchor.right() + gap + w <= vp.width - edge || anchor.left() - gap - w < edge)
        {
            let x = anchor.right() + gap;
            let cy = anchor.center().y;
            let y = (cy - h / 2.).min(vp.height - h - edge).max(edge);
            let tip_y = cy.max(y + px(10.)).min(y + h - px(10.));
            (x, y, Side::Right, Box::new(move |p: &mut PathBuilder| {
                p.move_to(point(x, tip_y - s));
                p.line_to(point(x - s * 0.88, tip_y - px(0.8)));
                p.line_to(point(x - s * 0.88, tip_y + px(0.8)));
                p.line_to(point(x, tip_y + s));
            }))
        } else if self.side == TipSide::Right {
            let x = anchor.left() - gap - w;
            let cy = anchor.center().y;
            let y = (cy - h / 2.).min(vp.height - h - edge).max(edge);
            let tip_y = cy.max(y + px(10.)).min(y + h - px(10.));
            let bx = x + w;
            (x, y, Side::Left, Box::new(move |p: &mut PathBuilder| {
                p.move_to(point(bx, tip_y - s));
                p.line_to(point(bx + s * 0.88, tip_y - px(0.8)));
                p.line_to(point(bx + s * 0.88, tip_y + px(0.8)));
                p.line_to(point(bx, tip_y + s));
            }))
        } else {
            let cx = anchor.center().x;
            let x = (cx - w / 2.).min(vp.width - w - edge).max(edge);
            let fits_below = anchor.bottom() + gap + h <= vp.height - edge;
            let fits_above = anchor.top() - gap - h >= edge;
            let below = if self.side == TipSide::Above { !fits_above } else { fits_below };
            let y = if below { anchor.bottom() + gap } else { anchor.top() - gap - h };
            let tip_x = cx.max(x + px(10.)).min(x + w - px(10.));
            let (base, apex) = if below { (y, y - s) } else { (y + h, y + h + s) };
            (x, y, if below { Side::Bottom } else { Side::Top }, Box::new(move |p: &mut PathBuilder| {
                p.move_to(point(tip_x - s, base));
                p.line_to(point(tip_x - px(0.8), apex + (base - apex) * 0.12));
                p.line_to(point(tip_x + px(0.8), apex + (base - apex) * 0.12));
                p.line_to(point(tip_x + s, base));
            }))
        };
        let o = self.origin;
        let arrow = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let mut p = PathBuilder::fill();
                arrow(&mut p);
                p.close();
                if let Ok(path) = p.build() {
                    window.paint_path(path, tip_bg());
                }
            },
        )
        .absolute()
        .size(px(1.));
        enter(div().size(px(1.)).child(div().absolute().left(x - o.x).top(y - o.y).child(bubble)).child(arrow), Some(at))
    }
}

/// Tooltip anchored on the element rather than the mouse.
pub trait TipExt: Sized {
    /// Window chrome: below, the shortcut's keys as key caps after the text ("展开面板 ⌘ ⌥ B",
    /// shadcn's tooltip with a `Kbd`).
    fn tip(self, text: &str, keys: Option<&str>) -> Self {
        let text = crate::l10n::label(text);
        let label = match keys { Some(k) => format!("{text}{TIP_KEYS}{k}"), None => text.to_string() };
        self.tip_label(label, TipSide::Below)
    }
    /// Document controls: above, in the editor's shortcut format
    /// ("粗体 (⌘ + B)"), optionally with a "Markdown: …" second line.
    fn tip_above(self, text: &str, keys: Option<&str>) -> Self {
        self.tip_label(doc_tip(text, keys, None), TipSide::Above)
    }
    fn tip_md(self, text: &str, keys: Option<&str>, md: Option<&str>) -> Self {
        self.tip_label(doc_tip(text, keys, md), TipSide::Above)
    }
    fn tip_label(self, label: String, side: TipSide) -> Self;
}

/// "名称" with its keys as key caps (`TIP_KEYS`), plus an optional "Markdown: …" line.
pub fn doc_tip(text: &str, keys: Option<&str>, md: Option<&str>) -> String {
    let text = crate::l10n::text(text);
    let mut s = match keys {
        Some(k) => format!("{text}{TIP_KEYS}{k}"),
        None => text.to_string(),
    };
    if let Some(m) = md {
        s.push_str("\nMarkdown: ");
        s.push_str(crate::l10n::text(m));
    }
    s
}

impl TipExt for Stateful<Div> {
    fn tip_label(self, label: String, side: TipSide) -> Self {
        let label = SharedString::from(label);
        tip_with(self, side, move |_| Some(label.clone()))
    }
}

/// The whole of a text cut short with an ellipsis (a table cell's that doesn't wrap), below `el`
/// while the pointer is on it: only when `cut` says it was cut (`UiText::cut`), broken into lines
/// at most `CUT_TIP_W` wide, at most `CUT_TIP_LINES` of them.
pub fn tip_cut_text(el: Stateful<Div>, text: SharedString, cut: impl Fn() -> bool + 'static) -> Stateful<Div> {
    tip_with(el, TipSide::Below, move |window| {
        if !cut() { return None; }
        let mut wrap = window.text_system().line_wrapper(font(theme::ui_family()), px(crate::design::geo().text_xs));
        let mut lines = vec![];
        for para in text.split('\n') {
            let mut at = 0;
            for b in wrap.wrap_line(&[LineFragment::text(para)], px(CUT_TIP_W), IndentAdjustment::NoIndent) {
                lines.push(para[at..b.ix].trim_end().to_string());
                at = b.ix;
            }
            lines.push(para[at..].to_string());
        }
        if lines.len() > CUT_TIP_LINES { lines.truncate(CUT_TIP_LINES); lines.last_mut().unwrap().push('…'); }
        Some(lines.join("\n").into())
    })
}
pub(crate) const CUT_TIP_W: f32 = 320.;
pub(crate) const CUT_TIP_LINES: usize = 12;

/// A tooltip anchored on `el`, with the label `label` gives when it is about to show (none: no tooltip).
pub(crate) fn tip_with(el: Stateful<Div>, side: TipSide, label: impl Fn(&mut Window) -> Option<SharedString> + 'static) -> Stateful<Div> {
    {
        let bounds = Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>));
        let record = bounds.clone();
        // Radix closes a trigger's tooltip on pointerdown and keeps it closed until the pointer
        // leaves, so a menu opened by the press isn't covered by it. GPUI only drops it on the
        // press and shows it again on the next move: `TIP_PRESSED` holds it back until the pointer
        // is out. The element is rebuilt every frame, so the press is kept by the trigger's bounds.
        let press = bounds.clone();
        let label = Rc::new(label);
        let keyed = label.clone();
        el.child(canvas(move |b, window, cx| {
            record.set(Some(b));
            if TIP_PRESSED.get() == Some(b) && !b.contains(&window.mouse_position()) { TIP_PRESSED.set(None); }
            // the keyboard's ring on the trigger (Tab): its tooltip shows too, unless the pointer's does
            if crate::design::focus::ringed(window) == Some(b) && !b.contains(&window.mouse_position())
                && let Some(text) = keyed(window).filter(|t| !t.is_empty())
            {
                let tip = window.use_keyed_state("focus-tip", cx, |_, _| Tooltip { label: text.clone(), anchor: Some(b), origin: Point::default(), side });
                tip.update(cx, |t, _| { t.label = text; t.anchor = Some(b); });
                // laid out before it is handed over: `defer_draw` only prepaints and paints (as
                // `deferred` lays its child out first); one never laid out panics there
                let mut el = tip.into_any_element();
                el.layout_as_root(AvailableSpace::min_size(), window, cx);
                window.defer_draw(el, Point::default(), 30, None);
            }
        }, |_, _, _, _| {}).absolute().inset_0())
            .capture_any_mouse_down(move |_, _, _| TIP_PRESSED.set(press.get()))
            // shadcn's TooltipProvider: `delayDuration = 0`
            .tooltip_show_delay(std::time::Duration::ZERO).tooltip(move |window, cx| {
            let origin = window.mouse_position() + point(px(1.), px(1.));
            let anchor = bounds.get();
            // nothing to say: an empty bubble-less view
            let label = label(window).unwrap_or_default();
            cx.new(|_| Tooltip { label, anchor, origin, side }).into()
        })
    }
}
