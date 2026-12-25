//! Choice controls (shadcn's `Checkbox`, `Switch`, `Tabs` as a segmented control). The checkbox and
//! the switch only draw; the caller's row or button takes the click.
//!
//! ```ignore
//! Checkbox::new(done)
//! Switch::new("wrap", on).disabled(!can)
//! Segmented::new("order").child(Segment::new("asc", "A → Z").selected(asc).on_click(…)).child(…)
//! ```

use super::base::{element, icon, label, under};
use super::{Pointer, color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// `aria-invalid` on a choice control (corners `r`): a `destructive` edge (`/50` in the dark) unless
/// it is on, and a 3pt `destructive/20` (`/40`) ring round its border.
fn invalid(d: Div, r: f32, on: bool) -> Div {
    let dark = crate::theme::dark();
    let ring = super::alpha(color::destructive(), if dark { 0.4 } else { 0.2 });
    d.relative().when(!on, |d| d.border_color(if dark { super::alpha(color::destructive(), 0.5) } else { color::destructive() }))
        .child(super::focus::halo(r, true, ring, super::focus::RING_W))
}

/// The checkbox: 16pt, corners 4, on an `input` hairline with shadow-xs; on, `primary` with a 14pt
/// `primary-foreground` tick (`[&>svg]:size-3.5`).
#[derive(IntoElement)]
pub struct Checkbox { base: Div, on: bool, partial: bool, disabled: bool, invalid: bool }
impl Styled for Checkbox { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Checkbox {
    pub fn new(on: bool) -> Self { Checkbox { base: div(), on, partial: false, disabled: false, invalid: false } }
    /// Some of a set checked (`data-state=indeterminate`): filled like on, a dash for the tick.
    pub fn partial(mut self, on: bool) -> Self { self.partial = on; self }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// `aria-invalid` (a required box left unticked).
    pub fn invalid(mut self, on: bool) -> Self { self.invalid = on; self }
}
impl RenderOnce for Checkbox {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let d = d.size(px(g.checkbox)).flex_none().flex().items_center().justify_center().rounded(px(g.checkbox_r)).when(self.disabled, |d| d.opacity(0.5));
        let d = if self.on { d.bg(color::primary()).child(icon("todo-check", 14., color::primary_foreground())) }
            else if self.partial { d.bg(color::primary()).child(div().w(px(8.)).h(px(2.)).rounded(px(1.)).bg(color::primary_foreground())) }
            else { d.border_1().border_color(color::input()).bg(color::field()).shadow(shadow::xs()) };
        let filled = self.on || self.partial;
        let mut d = if self.invalid { invalid(d, g.checkbox_r, filled) } else { d };
        d.style().refine(&caller);
        d
    }
}

/// A switch, 32×18.4 (a 1.2pt clear border round a 16pt thumb, in whole device pixels) with shadow-xs: `primary` on, `input`
/// off (`input/80` in the dark); the thumb `background`, in the dark `foreground` off and
/// `primary-foreground` on.
#[derive(IntoElement)]
pub struct Switch { base: Div, on: bool, disabled: bool, invalid: bool, key: ElementId }
impl Styled for Switch { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Switch {
    /// A switch that slides to a new state where it is (shadcn's `transition-all`) rather than
    /// jumping: it remembers its last state under `key` and eases the thumb and the track over
    /// `SLIDE` when it flips.
    pub fn new(key: impl Into<ElementId>, on: bool) -> Self { Switch { base: div(), on, disabled: false, invalid: false, key: key.into() } }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// `aria-invalid`.
    pub fn invalid(mut self, on: bool) -> Self { self.invalid = on; self }
}

/// How long a switch takes to slide (the thumb's `transition-transform`, about 150ms).
const SLIDE: std::time::Duration = std::time::Duration::from_millis(150);

fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (a.into(), b.into());
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: a.a + (b.a - a.a) * t }.into()
}
impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (g, dark, on) = (geo(), crate::theme::dark(), self.on);
        let thumb_of = |on: bool| if !dark { color::popover() } else if on { color::primary_foreground() } else { color::foreground() };
        let track_of = |on: bool| if on { color::primary() } else { color::switch_off() };
        // 0 off, 1 on; one that just flipped is part way there
        let t = {
            // when it last flipped; none: at rest (a browser's clock starts at 0, so no "SLIDE ago")
            let st = window.use_keyed_state((self.key, "switch"), cx, |_, _| (on, None::<web_time::Instant>));
            let (was, at) = *st.read(cx);
            let now = cx.background_executor().now();
            let at = if was != on { st.update(cx, |s, _| *s = (on, Some(now))); Some(now) } else { at };
            let k = at.map_or(1., |at| (now.duration_since(at).as_secs_f32() / SLIDE.as_secs_f32()).min(1.));
            if k < 1. { window.request_animation_frame(); }
            // ease-out, as Radix's default easing reads
            let e = 1. - (1. - k) * (1. - k);
            if on { e } else { 1. - e }
        };
        let travel = g.switch_w - 2. - g.thumb;
        let h = track_h(g.switch_h, g.thumb, window.scale_factor());
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        // Touch: the Taptic Engine ticks as it is thrown.
        let off = self.disabled;
        let d = d.on_mouse_down(MouseButton::Left, move |_, _, _| if !off { crate::platform::haptic(crate::platform::Haptic::Selection) }).flex_none().w(px(g.switch_w)).h(px(h)).px(px(1.)).rounded_full().flex().items_center()
            .bg(mix(track_of(false), track_of(true), t)).shadow(shadow::xs()).when(self.disabled, |d| d.opacity(0.5))
            .child(div().ml(px(travel * t)).size(px(g.thumb)).rounded_full().bg(mix(thumb_of(false), thumb_of(true), t)));
        // `border border-transparent` in place of the 1pt inset, so `aria-invalid` can colour it
        let mut d = if self.invalid { invalid(d.px_0().border_1(), h / 2., false) } else { d };
        d.style().refine(&caller);
        d
    }
}

/// A switch's track for a `thumb` thumb at scale `s`: `nominal` (18.4) is the thumb and 1.2 above
/// and below it. The layout snaps to device pixels, where 1.2 shares out unevenly (2x: a 37 track
/// round a 32 thumb, 2 above and 3 below), so the clearance is whole device pixels, the same both
/// sides (2x: 36, 2 and 2; 1x: 18, as before).
fn track_h(nominal: f32, thumb: f32, s: f32) -> f32 {
    let clear = ((nominal - thumb) / 2. * s).round().max(1.);
    ((thumb * s).round() + 2. * clear) / s
}

/// A segmented control's track (`TabsList`: `muted`, `rounded-lg`, p-[3px], h-9; `line`, clear with a
/// 2pt underline under the picked one); its segments are `Segment`s. One tab stop for the track
/// (Base UI's `Tabs`, `focus::Roving`): ← → move the focus, ↩ / space pick (`activateOnFocus` is
/// off). Its id must be unique among its siblings.
#[derive(IntoElement)]
pub struct Segmented { base: Div, id: ElementId, line: bool, small: bool }
impl Styled for Segmented { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl ParentElement for Segmented { fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.base.extend(elements) } }
impl Segmented {
    pub fn new(id: impl Into<ElementId>) -> Self { Segmented { base: div(), id: id.into(), line: false, small: false } }
    /// The small size (shadcn has none for Tabs; its `sm` steps, as `ToggleGroup size="sm"`): `seg_sm_h`
    /// tall, 2pt in, text-xs, corners a step smaller. Fits a 32pt menu row (`MenuItem::choices`).
    pub fn small(mut self) -> Self { self.small = true; self }
    /// `variant="line"`: no track; the picked segment underlined in `foreground`, gap-1.
    pub fn line(mut self) -> Self { self.line = true; self }
    /// A track of `opts` with `picked` raised, each segment `(id, i)`.
    pub fn of(id: &'static str, opts: &[&str], picked: usize) -> Self {
        let mut t = Self::new(id);
        for (i, o) in opts.iter().enumerate() { t = t.child(Segment::new((id, i), o.to_string()).selected(i == picked)); }
        t
    }
}
impl RenderOnce for Segmented {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let (h, pad, r) = if self.small { (g.seg_sm_h, SM_PAD, g.seg_r - 2.) } else { (g.seg_h, g.seg_pad, g.seg_r) };
        let mut d = d.flex_none().h(px(h)).p(px(pad)).flex().items_center()
            .when(!self.line, |d| d.rounded(px(r)).bg(color::muted())).when(self.line, |d| d.gap(px(4.)));
        d.style().refine(&caller);
        let d = super::focus::Roving::new(self.id, d).across().into_any_element();
        if self.line || self.small { Line(d, self.line, self.small).into_any_element() } else { d }
    }
}

/// A small track's inner padding.
const SM_PAD: f32 = 2.;

thread_local! {
    /// A `line` track being laid out: its segments draw the underline.
    static LINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A small track being laid out: its segments are small too.
    static SMALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// A `line` or small track's content: the segments inside know.
struct Line(AnyElement, bool, bool);
impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let was = (LINE.with(|l| l.replace(self.1)), SMALL.with(|l| l.replace(self.2)));
        let l = self.0.request_layout(window, cx);
        LINE.with(|l| l.set(was.0));
        SMALL.with(|l| l.set(was.1));
        (l, ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) { self.0.prepaint(window, cx); }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) { self.0.paint(window, cx) }
}

/// One segment (`TabsTrigger`: the track's height less 1, `rounded-md`, px-2 (pl-1.5 with a glyph
/// before a label), gap-1.5, a clear 1pt border; `foreground/60`, `muted-foreground` in the dark,
/// `foreground` under the pointer). Picked: `background` with shadow-sm and `foreground`; in the dark
/// `input/30` on an `input` border; in a `line` track, clear with a 2pt `foreground` underline. With
/// the keyboard on it, a `ring` border and the ring.
#[derive(IntoElement)]
pub struct Segment { base: Stateful<Div>, label: SharedString, icon: Option<SharedString>, selected: bool, disabled: bool, pick: Option<super::focus::Pick> }
element!(Segment);
impl Segment {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self { Segment { base: div().id(id), label: label.into(), icon: None, selected: false, disabled: false, pick: None } }
    /// Its click (a pointer's, or ↩ / space with the keyboard on it).
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.pick = Some(std::rc::Rc::new(f));
        self
    }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// A glyph before the label; with an empty label, an icon-only segment (a view switch).
    pub fn icon(mut self, name: impl Into<SharedString>) -> Self { self.icon = Some(name.into()); self }
    pub fn selected(mut self, on: bool) -> Self { self.selected = on; self }
}
impl RenderOnce for Segment {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (g, on, t, ic, off, dark, line, small) = (geo(), self.selected, self.label, self.icon, self.disabled, crate::theme::dark(), LINE.with(|l| l.get()), SMALL.with(|l| l.get()));
        let (h, r, text) = if small { (g.seg_sm_h - 2. * SM_PAD - 1., g.button_r - 2., g.text_xs) } else { (g.seg_h - 2. * g.seg_pad - 1., g.button_r, g.text) };
        let fg = if on { color::foreground() } else if dark { color::muted_foreground() } else { super::alpha(color::foreground(), 0.6) };
        let pick = self.pick;
        // GPUI Kit's tab takes the click (`focus::Kind`); a disabled segment keeps the caller's
        let kit = (!off).then(|| (super::focus::Kind::Tab(on), pick.clone().unwrap_or_else(|| std::rc::Rc::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {}))));
        let base = match (&pick, off) { (Some(f), true) => { let f = f.clone(); self.base.on_click(move |ev, window, cx| f(ev, window, cx)) } _ => self.base };
        // `has-data-[icon=inline-start]:pl-1.5`
        let pl = if ic.is_some() && !t.is_empty() { 6. } else { 8. };
        under(base, |d| {
            let d = d.flex_1().h(px(h)).pl(px(pl)).pr(px(8.)).flex().items_center().justify_center().gap(px(6.)).rounded(px(r)).border_1().border_color(gpui::transparent_black())
                .whitespace_nowrap().text_size(px(text)).text_color(fg).when(off, |d| d.opacity(0.5)).when(!off, |d| d.cursor_control())
                .when_some(ic, |d, n| d.child(icon(&n, 16., fg))).when(!t.is_empty(), |d| d.child(label(t)));
            let d = if !on { d.when(!off, |d| d.hover(|s| s.text_color(color::foreground()))) }
                else if line { d.relative().child(div().absolute().left_0().right_0().bottom(px(-5.)).h(px(2.)).bg(color::foreground())) }
                else if dark { d.bg(super::alpha(color::input(), 0.3)).border_color(color::input()) } else { d.bg(color::background()).shadow(if small { shadow::xs() } else { shadow::sm() }) };
            // after the picked border, so the keyboard's `ring` border wins
            super::focus::member_kit(d, r, true, on, off, pick, kit, window, cx)
        })
    }
}

/// A radio (`RadioGroupItem`: a 16pt disc on an `input` hairline, `input/30` in the dark; picked,
/// `primary` with an 8pt `primary-foreground` dot). The caller's row takes the click.
#[derive(IntoElement)]
pub struct Radio { base: Div, on: bool, disabled: bool, invalid: bool }
impl Styled for Radio { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl Radio {
    pub fn new(on: bool) -> Self { Radio { base: div(), on, disabled: false, invalid: false } }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// `aria-invalid`.
    pub fn invalid(mut self, on: bool) -> Self { self.invalid = on; self }
}
impl RenderOnce for Radio {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let d = d.size(px(g.checkbox)).flex_none().flex().items_center().justify_center().rounded_full().border_1()
            .bg(if self.on { color::primary() } else { color::field() }).border_color(if self.on { color::primary() } else { color::input() }).when(self.disabled, |d| d.opacity(0.5))
            .when(self.on, |d| d.child(div().size(px(8.)).rounded_full().bg(color::primary_foreground())));
        let mut d = if self.invalid { invalid(d, g.checkbox / 2., self.on) } else { d };
        d.style().refine(&caller);
        d
    }
}

/// Radios one under another (`RadioGroup`: grid gap-3): one tab stop, the picked one (else the
/// first); ← → ↑ ↓ move the focus and pick (Base UI's radio takes the focus by picking), space picks.
/// Its children are rows of a `Radio` and its label, each a `focus::focusable(..).picked(on).space_only()`.
#[derive(IntoElement)]
pub struct RadioGroup { base: Div, id: ElementId }
impl Styled for RadioGroup { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl ParentElement for RadioGroup { fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.base.extend(elements) } }
impl RadioGroup { pub fn new(id: impl Into<ElementId>) -> Self { RadioGroup { base: div(), id: id.into() } } }
impl RenderOnce for RadioGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let mut d = d.flex().flex_col().gap(px(12.));
        d.style().refine(&caller);
        super::focus::Roving::new(self.id, d).picks()
    }
}

/// A colour to pick (shadcn has none; ours: the 数据库's option colours and 填色, the board's
/// colours): `fill` on a square at `rounded-sm` with a 1pt `border` hairline; picked, a 2pt `ring`.
/// Borders, not a ring in the shadow: GPUI paints a shadow under the box too, and fills may be
/// translucent. Its children sit on the colour (a ✓, a key, the checker of no colour). A button: in
/// the tab order with its ring (`focus::control`), ↩ and space pick it; `focus` hands it a handle its
/// owner keeps (a picker whose arrows move between colours) and says whether it is a tab stop.
#[derive(IntoElement)]
pub struct Swatch { base: Stateful<Div>, fill: Hsla, size: f32, picked: bool, focus: Option<(FocusHandle, bool)> }
element!(Swatch, parent);
impl Swatch {
    pub fn new(id: impl Into<ElementId>, fill: Hsla) -> Self { Swatch { base: div().id(id), fill, size: 22., picked: false, focus: None } }
    pub fn sized(mut self, s: f32) -> Self { self.size = s; self }
    pub fn selected(mut self, on: bool) -> Self { self.picked = on; self }
    pub fn focus(mut self, handle: &FocusHandle, tab_stop: bool) -> Self { self.focus = Some((handle.clone(), tab_stop)); self }
}
impl RenderOnce for Swatch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (fill, size, picked, focus) = (self.fill, self.size, self.picked, self.focus);
        let r = geo().menu_row_r;
        under(self.base, |d| {
            // the edge drawn over the fill, not as the box's border: the focus ring is placed from the
            // box's padding edge, and a border under it would hide two thirds of it
            let edge = div().absolute().inset_0().rounded(px(r))
                .when(picked, |d| d.border_2().border_color(color::ring())).when(!picked, |d| d.border_1().border_color(color::border()));
            let d = d.flex_none().relative().size(px(size)).rounded(px(r)).bg(fill).cursor_control().child(edge);
            match focus {
                Some((h, stop)) => super::focus::control_with(d, h.tab_stop(stop), r, false, false, window),
                None => super::focus::control(d, r, false, false, window, cx),
            }
        })
    }
}

/// shadcn's `Slider`: a 6pt `muted` track, the part up to the value `primary`, a 16pt thumb
/// (`bg-white` in both looks on a `primary` hairline, shadow-sm) with a 4pt `ring/50` halo under the
/// pointer and while the keyboard has it (`ring-4`). `vertical`: upright, at least 160 tall, the value
/// rising from the foot. It draws `value` (0–1); the caller turns presses and drags on it
/// into a value. `mixed`: no value to show (a selection that differs), so no range. With `keys`
/// it is in the tab order and takes Radix's keys.
#[derive(IntoElement)]
pub struct Slider { base: Stateful<Div>, value: f32, mixed: bool, disabled: bool, vertical: bool, keys: Option<(f32, SliderChange)> }
/// What a slider's keys set it to (0–1).
pub type SliderChange = std::rc::Rc<dyn Fn(f32, &mut Window, &mut App)>;
element!(Slider);
impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f32) -> Self { Slider { base: div().id(id), value: value.clamp(0., 1.), mixed: false, disabled: false, vertical: false, keys: None } }
    /// `data-vertical`: min-h-40, a w-1.5 track; the caller turns a pointer's y into the value.
    pub fn vertical(mut self) -> Self { self.vertical = true; self }
    pub fn mixed(mut self, on: bool) -> Self { self.mixed = on; self }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// The keyboard (Radix's Slider): in the tab order, the ring round the thumb; ← ↓ and → ↑ move
    /// it by `step` (⇧ ten), Page Down / Up by ten steps, Home and End to the ends; `f` gets the new value.
    pub fn keys(mut self, step: f32, f: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self { self.keys = Some((step, std::rc::Rc::new(f))); self }
}

/// Where `key` moves a slider at `v` by `step` (0–1), or none for another key.
pub fn slider_step(v: f32, step: f32, key: &str) -> Option<f32> { slider_key(key, false, v, step) }

/// The value a key moves a slider to from `v` in steps of `step` (Radix's `Slider` keys, ⇧ with an
/// arrow ten steps), if it is one of the slider's keys; snapped to the steps, kept in 0–1.
pub(crate) fn slider_key(key: &str, shift: bool, v: f32, step: f32) -> Option<f32> {
    let big = 10. * step;
    let to = match key {
        "home" => 0.,
        "end" => 1.,
        "pageup" => v + big,
        "pagedown" => v - big,
        "right" | "up" => v + if shift { big } else { step },
        "left" | "down" => v - if shift { big } else { step },
        _ => return None,
    };
    // whole steps from 0, so a run of keys doesn't drift
    Some(((to / step).round() * step).clamp(0., 1.))
}
/// The thumb's size, for a caller turning a pointer's x into a value.
pub const SLIDER_THUMB: f32 = 16.;
impl RenderOnce for Slider {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (v, mixed, off, up) = (self.value, self.mixed, self.disabled, self.vertical);
        // the keys: GPUI Kit's slider root over the box takes the focus (a slider to a screen reader,
        // its value, and its keys: the arrows a step, Page Up and Down ten, Home and End), the thumb
        // shows the ring; ⇧ with an arrow, ten steps, is ours
        let mut ringed = false;
        let mut kit = None;
        if let (Some((step, f)), false) = (self.keys.take(), off) && let Some(id) = self.base.interactivity().element_id.clone() {
            let h = super::focus::handle(&id, window, cx);
            ringed = super::focus::showing(&id, window, cx);
            kit = Some(kit_slider(&id, &h, v, step, up, f.clone(), window, cx));
            self.base = self.base.key_context("Slider")
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    let m = &ev.keystroke.modifiers;
                    // Kit's take the keys without ⇧
                    if m.platform || m.control || m.alt || m.function || !m.shift { return }
                    let Some(to) = slider_key(ev.keystroke.key.as_str(), m.shift, v, step) else { return };
                    if (to - v).abs() > f32::EPSILON || mixed { f(to, window, cx); }
                    super::focus::show(window);
                    cx.stop_propagation();
                });
        }
        let t = SLIDER_THUMB;
        let halo = BoxShadow { color: color::focus_ring(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(4.), inset: false };
        let mut thumb_sh = shadow::sm_rest();
        let mut hover_sh = vec![halo];
        hover_sh.append(&mut thumb_sh.clone());
        let group = SharedString::from("design-slider");
        // `bg-white` in the dark look too, so its shadow-sm stays
        let thumb = div().absolute().size(px(t)).rounded_full().border_1().border_color(color::primary()).bg(super::hex(super::neutral::N0))
            .shadow(std::mem::take(&mut thumb_sh)).when(!off, |d| d.group_hover(group.clone(), move |s| s.shadow(hover_sh.clone())))
            .when(ringed, |d| d.child(super::focus::halo(t / 2., true, color::focus_ring(), 4.)));
        // the thumb's centre runs from half a thumb in to half a thumb short of the end
        let thumb = if up { thumb.left_0().top(relative(1. - v)).mt(px(-t * (1. - v))) } else { thumb.top_0().left(relative(v)).ml(px(-t * v)) };
        let track = div().rounded_full().bg(color::muted()).overflow_hidden().flex();
        let track = if up { track.relative().w(px(6.)).when(!mixed, |d| d.child(div().absolute().left_0().right_0().bottom_0().h(relative(v)).rounded_full().bg(color::primary()))) }
            else { track.w_full().h(px(6.)).when(!mixed, |d| d.child(div().h_full().w(relative(v)).rounded_full().bg(color::primary()))) };
        // upright, the track stretches the box's height
        under(self.base, |d| d.relative().flex().justify_center().when(!up, |d| d.items_center()).group(group).when(off, |d| d.opacity(0.5)).when(!off, |d| d.cursor_control())
            .when(up, |d| d.w(px(t)).min_h(px(160.))).when(!up, |d| d.w_full().h(px(t)))
            .child(track).child(thumb).children(kit))
    }
}

/// GPUI Kit's slider root (`gpui_base::Slider`, unstyled) over a slider with keys, the box's size:
/// it holds the focus (`h`), says the value, and its keys and a screen reader's increment, decrement
/// and set move it in `step`s, handed to `f`. Its state (`SliderState`, 0–1) follows `v`.
#[allow(clippy::too_many_arguments)]
fn kit_slider(id: &ElementId, h: &FocusHandle, v: f32, step: f32, up: bool, f: SliderChange, window: &mut Window, cx: &mut App) -> AnyElement {
    use gpui_base::slider::{SliderEvent, SliderState};
    let to: std::rc::Rc<std::cell::RefCell<SliderChange>> = window.use_keyed_state((id.clone(), "kit-to"), cx, |_, _| std::rc::Rc::new(std::cell::RefCell::new(f.clone()))).read(cx).clone();
    *to.borrow_mut() = f;
    let state = window.use_keyed_state((id.clone(), "kit-slider"), cx, |_, _| SliderState::new().min(0.).max(1.).step(step).default_value(v));
    // heard once, for as long as the slider is drawn
    let to2 = to.clone();
    let st = state.clone();
    window.use_keyed_state((id.clone(), "kit-heard"), cx, move |window, cx| cx.subscribe_in(&st, window, move |_, _, ev: &SliderEvent, window, cx| {
        if let SliderEvent::Change(x) = ev { let f = to2.borrow().clone(); f(x.end(), window, cx) }
    }));
    if (state.read(cx).value().end() - v).abs() > f32::EPSILON { state.update(cx, |s, cx| s.set_value(v, window, cx)); }
    let root = gpui_base::Slider::new(&state).track_focus(h).absolute().inset_0();
    if up { root.vertical().into_any_element() } else { root.into_any_element() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slider_keys_step() {
        use super::slider_step;
        assert_eq!(slider_step(0.4, 0.1, "right"), Some(0.5));
        assert_eq!(slider_step(0.0, 0.1, "left"), Some(0.0));
        assert_eq!(slider_step(0.95, 0.1, "pageup"), Some(1.0));
        assert_eq!(slider_step(0.4, 0.1, "end"), Some(1.0));
        assert_eq!(slider_step(0.4, 0.1, "x"), None);
    }

    #[test]
    fn slider_keys_step_as_radix() {
        let k = |key: &str, shift: bool, v: f32| super::slider_key(key, shift, v, 0.1).map(|x| (x * 100.).round() as i32);
        assert_eq!(k("right", false, 0.5), Some(60));
        assert_eq!(k("up", false, 0.5), Some(60));
        assert_eq!(k("left", false, 0.5), Some(40));
        assert_eq!(k("right", true, 0.2), Some(100), "⇧ ten steps, kept in range");
        assert_eq!(k("pagedown", false, 0.5), Some(0));
        assert_eq!(k("home", false, 0.7), Some(0));
        assert_eq!(k("end", false, 0.2), Some(100));
        assert_eq!(k("right", false, 0.43), Some(50), "snapped to the steps");
        assert_eq!(k("enter", false, 0.5), None);
    }

    #[test]
    fn switch_thumb_sits_level() {
        for s in [1., 1.25, 1.5, 1.75, 2., 2.5, 3.] {
            let (track, thumb) = (super::track_h(18.4, 16., s) * s, (16f32 * s).round());
            assert!((track - track.round()).abs() < 1e-3, "{s}x: the track is whole device pixels ({track})");
            assert!((track.round() - thumb) as i32 % 2 == 0 && track > thumb, "{s}x: {track} round {thumb} shares out evenly");
        }
        assert_eq!(super::track_h(18.4, 16., 1.), 18.);
        assert_eq!(super::track_h(18.4, 16., 2.), 18.);
    }
}
