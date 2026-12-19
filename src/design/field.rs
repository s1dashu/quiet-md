//! Form fields (shadcn's `Input`, `SelectTrigger`, `Textarea`, `Label`): the box a text input or a
//! value sits in. The text editing itself stays with the caller's input (`crate::input`); these draw
//! its box.
//!
//! ```ignore
//! Field::new("title").focused(editing).child(input)
//! Field::select("type").sized(FieldSize::Sm).open(menu_open).child(value)
//! ```

use super::base::{element, icon, label, under};
use super::{Pointer, color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldSize {
    /// h-9: forms and dialogs.
    Default,
    /// h-8: a search box in a menu, a value in a panel line.
    Sm,
}

/// A one-line field: `input` hairline with shadow-xs, `rounded-md`, px-2.5 (white in the light look,
/// `input/30` in the dark). With the keyboard in it (`focused`), a `ring` edge and a 3pt `ring/50`
/// halo; `invalid`, a `destructive` edge and halo; disabled, Nova's `input/50` fill (`input/80` in
/// the dark) and the whole box at 50%. A select
/// (`SelectTrigger`, `Field::select`: pl-2.5 pr-2, gap-1.5) adds a 16pt `muted-foreground` chevron and,
/// in the dark, the pointer's fill (`input/50`); open, it looks as it does shut (the list takes the
/// keyboard, so the trigger has no ring).
#[derive(IntoElement)]
pub struct Field { base: Stateful<Div>, size: FieldSize, focused: bool, select: bool, disabled: bool, invalid: bool, handle: Option<FocusHandle>, children: Vec<AnyElement> }
element!(Field);
impl ParentElement for Field {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.children.extend(elements) }
}

impl Field {
    pub fn new(id: impl Into<ElementId>) -> Self { Field { base: div().id(id), size: FieldSize::Default, focused: false, select: false, disabled: false, invalid: false, handle: None, children: vec![] } }
    /// A select's trigger: the field's box with a chevron at the end.
    pub fn select(id: impl Into<ElementId>) -> Self { let mut f = Self::new(id); f.select = true; f }
    /// A select showing `value` (the small one, as in a panel line).
    pub fn select_value(id: impl Into<ElementId>, value: impl Into<SharedString>) -> Self {
        Self::select(id).sized(FieldSize::Sm).child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label(value.into())))
    }
    pub fn sized(mut self, s: FieldSize) -> Self { self.size = s; self }
    /// The keyboard is in it.
    pub fn focused(mut self, on: bool) -> Self { self.focused = on; self }
    /// A select whose list is open: as shadcn's trigger, no change to the box (kept so callers can say).
    pub fn open(self, _on: bool) -> Self { self }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// A select's trigger with the focus its owner keeps (`Select`, which gives it the keys when the
    /// pointer opens it), not one of its own.
    pub fn focus(mut self, h: FocusHandle) -> Self { self.handle = Some(h); self }
    /// The value is wrong (`aria-invalid`).
    pub fn invalid(mut self, on: bool) -> Self { self.invalid = on; self }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let g = geo();
        let h = match self.size { FieldSize::Default => g.field_h, FieldSize::Sm => g.field_sm_h };
        let r = match self.size { FieldSize::Default => g.field_r, FieldSize::Sm => g.field_sm_r };
        let (focused, select, off, bad, handle, children) = (self.focused, self.select, self.disabled, self.invalid, self.handle, self.children);
        let slot = Slot::default();
        Scoped(slot.clone(), under(self.base, |d| {
            let d = d.flex_none().h(px(h)).pl(px(g.field_px)).pr(px(if select { 8. } else { g.field_px })).flex().items_center().gap(px(6.)).rounded(px(r)).border_1()
                .text_size(px(g.text)).text_color(color::foreground()).bg(fill(off)).when(off, |d| d.opacity(0.5));
            let d = edge(d, r, focused, bad, &slot);
            let d = d.when(select && !off, |d| d.cursor_control().hover(|s| s.bg(color::field_hover())));
            // a text field takes the I-beam over its whole box, its padding too, not only over the text inside
            let d = d.when(!select && !off, |d| d.cursor(CursorStyle::IBeam));
            // a select's trigger is a control: Tab reaches it, ↩ / space open it, the ring round it
            let d = match handle { _ if !select || off => d, Some(h) => super::focus::control_with(d, h, r, true, false, window), None => super::focus::control(d, r, true, false, window, cx) };
            d.children(children)
                .when(select, |d| d.child(icon("chevron-down", 16., color::muted_foreground()).ml_auto()))
        }).into_any_element())
    }
}

/// A field's edge (corners `r`): `ring` and a 3pt `ring/50` halo with the keyboard in it; `destructive`
/// (`/50` in the dark) and a `destructive/20` (`/40`) halo when invalid; else `input` with shadow-xs.
/// The halo is the focus ring's hollow band, not a spread shadow: GPUI paints a shadow under the
/// whole box, and the dark field's `input/30` would let it through.
fn edge(mut d: Stateful<Div>, r: f32, focused: bool, bad: bool, slot: &Slot) -> Stateful<Div> {
    let dark = crate::theme::dark();
    let (line, halo) = if bad { (if dark { super::alpha(color::destructive(), 0.5) } else { color::destructive() }, super::alpha(color::destructive(), if dark { 0.4 } else { 0.2 })) }
        else if focused { (color::ring(), color::focus_ring()) } else { return held(d.border_color(color::input()).shadow(shadow::xs()), r, slot.clone()) };
    let positioned = d.style().position.is_some();
    d.border_color(line).when(!positioned, |d| d.relative()).child(super::focus::halo(r, true, halo, super::focus::RING_W))
}

/// A field its caller didn't mark `.focused`: the same edge and halo while the text input inside it
/// has the focus (shadcn puts `focus-visible:` on the input itself, so every field rings, its caller
/// tracking the focus or not). The input (`crate::input::TextField`) leaves its focus in the field's
/// `slot` as it renders inside it (`note_input`); the ring is painted over the field's own edge.
fn held(mut d: Stateful<Div>, r: f32, slot: Slot) -> Stateful<Div> {
    let positioned = d.style().position.is_some();
    d.when(!positioned, |d| d.relative()).child(canvas(|_, _, _| (), move |b, _, window, _| {
        if !slot.borrow().as_ref().and_then(|h| h.upgrade()).is_some_and(|h| h.is_focused(window)) { return }
        // `b` is inside the 1pt border
        let (w, edge) = (super::focus::RING_W, b.dilate(px(1.)));
        window.paint_quad(quad(edge, px(r), transparent_black(), px(1.), color::ring(), BorderStyle::Solid));
        window.paint_quad(quad(edge.dilate(px(w)), px(r + w), transparent_black(), px(w), color::focus_ring(), BorderStyle::Solid));
    }).absolute().inset_0())
}

/// Where a field's text input leaves its focus handle.
type Slot = std::rc::Rc<std::cell::RefCell<Option<WeakFocusHandle>>>;
thread_local! {
    /// The fields being laid out around the current element, innermost last.
    static FIELDS: std::cell::RefCell<Vec<Slot>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A text input rendering: the field it is laid out in (if any) rings while it has the focus.
pub fn note_input(focus: &FocusHandle) {
    FIELDS.with(|f| if let Some(s) = f.borrow().last() { *s.borrow_mut() = Some(focus.downgrade()) });
}

/// A field's box, laid out with its slot on top of `FIELDS` (the input inside renders then).
struct Scoped(Slot, AnyElement);
impl Element for Scoped {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        FIELDS.with(|f| f.borrow_mut().push(self.0.clone()));
        let id = self.1.request_layout(window, cx);
        FIELDS.with(|f| f.borrow_mut().pop());
        (id, ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) { self.1.prepaint(window, cx); }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) { self.1.paint(window, cx) }
}

/// A field's fill: disabled, Nova's `disabled:bg-input/50` (`dark:disabled:bg-input/80`); in the light
/// laid on the field's white, so the shadow-xs under it doesn't show through.
fn fill(off: bool) -> Hsla {
    if !off { return color::field() }
    if crate::theme::dark() { return super::alpha(color::input(), 0.8) }
    let (w, i): (Rgba, Rgba) = (color::field().into(), color::input().into());
    Rgba { r: (w.r + i.r) / 2., g: (w.g + i.g) / 2., b: (w.b + i.b) / 2., a: 1. }.into()
}

/// A box that holds more than a line (`Textarea`: `rounded-md`, px-2.5 py-2, at least 64 tall).
#[derive(IntoElement)]
pub struct Textarea { base: Stateful<Div>, focused: bool, disabled: bool, invalid: bool }
element!(Textarea, parent);
impl Textarea {
    pub fn new(id: impl Into<ElementId>) -> Self { Textarea { base: div().id(id), focused: false, disabled: false, invalid: false } }
    pub fn focused(mut self, on: bool) -> Self { self.focused = on; self }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    pub fn invalid(mut self, on: bool) -> Self { self.invalid = on; self }
}
impl RenderOnce for Textarea {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (g, focused, off, bad) = (geo(), self.focused, self.disabled, self.invalid);
        let slot = Slot::default();
        Scoped(slot.clone(), under(self.base, |d| {
            let d = d.min_h(px(64.)).px(px(g.area_px)).py(px(g.area_py)).rounded(px(g.area_r)).bg(fill(off)).border_1().text_size(px(g.text)).text_color(color::foreground())
                .when(off, |d| d.opacity(0.5));
            edge(d, g.area_r, focused, bad, &slot)
        }).into_any_element())
    }
}

/// A field's label (`Label`: text-sm `leading-none`, `foreground`), `label_gap` above its control;
/// disabled, at 50%; invalid, `destructive` (`data-[invalid=true]:text-destructive` on its `Field`).
#[derive(IntoElement)]
pub struct Label { text: SharedString, muted: bool, disabled: bool, invalid: bool }
impl Label {
    pub fn new(text: impl Into<SharedString>) -> Self { Label { text: text.into(), muted: false, disabled: false, invalid: false } }
    /// A caption rather than a label (`FieldDescription`: text-sm, `muted-foreground`, `leading-normal`).
    pub fn muted(mut self) -> Self { self.muted = true; self }
    pub fn disabled(mut self, on: bool) -> Self { self.disabled = on; self }
    /// Its field's value is wrong.
    pub fn invalid(mut self, on: bool) -> Self { self.invalid = on; self }
}
impl RenderOnce for Label {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let fg = if self.invalid { color::destructive() } else if self.muted { color::muted_foreground() } else { color::foreground() };
        div().flex_none().whitespace_nowrap().text_size(px(g.text)).when(self.disabled, |d| d.opacity(0.5)).text_color(fg)
            .line_height(px(if self.muted { g.text * 1.5 } else { g.text })).child(label(self.text))
    }
}

/// What is wrong with a field's value (`FieldError`: text-sm, `destructive`, `leading-normal`), under it.
#[derive(IntoElement)]
pub struct FieldError { text: SharedString }
impl FieldError { pub fn new(text: impl Into<SharedString>) -> Self { FieldError { text: text.into() } } }
impl RenderOnce for FieldError {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::destructive()).child(label(self.text))
    }
}

/// Fields one under another (`FieldGroup`: gap-7, 28; `nested`, one inside a popover or another
/// group, gap-4, 16). Each field is its `Label` `label_gap` over its control.
#[derive(IntoElement)]
pub struct FieldGroup { base: Div, nested: bool }
impl Styled for FieldGroup { fn style(&mut self) -> &mut StyleRefinement { self.base.style() } }
impl ParentElement for FieldGroup { fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.base.extend(elements) } }
impl Default for FieldGroup { fn default() -> Self { Self::new() } }
impl FieldGroup {
    pub fn new() -> Self { FieldGroup { base: div(), nested: false } }
    pub fn nested(mut self) -> Self { self.nested = true; self }
}
impl RenderOnce for FieldGroup {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let mut d = self.base;
        let caller = std::mem::take(d.style());
        let mut d = d.w_full().flex().flex_col().gap(px(if self.nested { g.popover_gap } else { g.field_group_gap }));
        d.style().refine(&caller);
        d
    }
}
