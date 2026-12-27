//! A one-line text input (shadcn's `Input`, the text inside a `Field`): GPUI Kit's `InputState`
//! (Base UI's field, unstyled) under Quiet's colours, with what Quiet's forms add to it. Kit edits,
//! composes, scrolls, undoes, selects by touch and tells a screen reader what the field holds; this
//! adds an email address's and a code's input (full-width `＠` `。` and digits as ASCII, a length
//! cap, the phone's email or number keyboard), and the events the forms go by (`TextFieldEvent`:
//! ↩ submits, Esc cancels, ↑ / ↓ and, with `tab_events`, Tab / ⇧Tab are the form's).
//!
//! ```ignore
//! let name = cx.new(|cx| Input::new("Folder name", window, cx));
//! Field::new("name").focused(name.read(cx).is_focused(window)).child(name.clone())
//! ```
//!
//! What is typed is `text` (kept in step with Kit's); a change from outside goes through `set_text`,
//! which takes hold when the input is next drawn. The board, the document's tables, multi-line text
//! and text with fonts of its own keep `crate::input::TextField`.

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_base::input::{Enter, Escape, IndentInline, InputEditorStyle, InputEvent, InputState, MoveDown, MoveUp, OutdentInline, Paste};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    Changed,
    Submit,
    /// Shift+Enter (查找: previous match).
    ShiftSubmit,
    /// ⌘Enter (Ctrl+Enter): 搜索 opens the result in a new tab.
    SecondarySubmit,
    Cancel,
    Up,
    Down,
    /// Backspace with nothing to delete (an image caption selects its block).
    BackspaceEmpty,
    /// Left with a caret at the start / Right with a caret at the end.
    LeftEdge,
    RightEdge,
    /// Tab / Shift+Tab when `tab_events` is set (moving between fields).
    Tab,
    ShiftTab,
}

pub struct Input {
    state: Entity<InputState>,
    focus: FocusHandle,
    /// What is typed: Kit's text, kept in step.
    pub text: String,
    pub size: f32,
    pub line_height: f32,
    pub mono: bool,
    pub color: Option<Hsla>,
    pub placeholder_color: Hsla,
    pub max_len: Option<usize>,
    /// Only digits get in, full-width ones as ASCII (a sign-in code); a phone shows its number keyboard.
    pub digits: bool,
    /// An email address: full-width letters, `＠` and `。．` as ASCII, no spaces; the phone's email keyboard.
    pub email: bool,
    /// Dots for a password or a token.
    pub masked: bool,
    /// Tab / ⇧Tab are events (moving between the form's fields) instead of the window's.
    pub tab_events: bool,
    /// `set_text` / `select_range` waiting for a window (`render`).
    pending: Pending,
    placeholder: SharedString,
    shown: (bool, Option<SharedString>),
    /// The input method's composition, in UTF-16, as the platform last left it.
    marked: Rc<RefCell<Option<Range<usize>>>>,
    /// Where it was last drawn, moved by Kit's scroll: where the platform's caret goes.
    at: Rc<Cell<Bounds<Pixels>>>,
    me: WeakEntity<Input>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct Pending { text: Option<String>, sel: Option<Range<usize>> }

impl EventEmitter<TextFieldEvent> for Input {}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() }
}

impl Input {
    pub fn new(placeholder: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = placeholder.into();
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(crate::l10n::label(&placeholder)));
        let focus = state.read(cx).focus_handle(cx);
        let sub = cx.subscribe(&state, |this, state, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                let now = state.read(cx).value();
                if this.text != now.as_ref() { this.text = now.to_string(); cx.emit(TextFieldEvent::Changed) }
            }
            InputEvent::PressEnter { secondary, shift } => cx.emit(match (secondary, shift) {
                (true, _) => TextFieldEvent::SecondarySubmit,
                (_, true) => TextFieldEvent::ShiftSubmit,
                _ => TextFieldEvent::Submit,
            }),
            _ => {}
        });
        Input {
            state, focus, text: String::new(),
            // macOS's control text: 13pt.
            size: 13., line_height: 20., mono: false,
            // the text field's look (`input::TextField`), kept as it was
            color: None, placeholder_color: crate::theme::Theme::text_placeholder(),
            max_len: None, digits: false, email: false, masked: false, tab_events: false,
            pending: Pending::default(), placeholder, shown: (false, None), marked: Rc::default(), at: Rc::default(), me: cx.entity().downgrade(), _subs: vec![sub],
        }
    }

    pub fn placeholder(&self) -> &SharedString { &self.placeholder }

    pub fn set_placeholder(&mut self, s: impl Into<SharedString>, cx: &mut Context<Self>) { self.placeholder = s.into(); cx.notify() }

    /// New text from outside (a form reset, a name to rename): the caret after it, nothing to undo.
    pub fn set_text(&mut self, s: &str, cx: &mut Context<Self>) {
        self.text = s.to_string();
        self.pending.text = Some(self.text.clone());
        self.pending.sel = Some(s.len()..s.len());
        cx.notify();
    }

    pub fn select_all_text(&mut self, cx: &mut Context<Self>) { self.select_range(0..self.text.len(), cx) }

    /// Selects `r` (byte offsets, clamped; a caret when empty).
    pub fn select_range(&mut self, r: Range<usize>, cx: &mut Context<Self>) {
        let n = self.text.len();
        let (a, b) = (self.text.floor_char_boundary(r.start.min(n)), self.text.floor_char_boundary(r.end.min(n)));
        self.pending.sel = Some(a.min(b)..a.max(b));
        cx.notify();
    }

    /// The selection (byte offsets; empty: the caret).
    pub fn selection(&self, cx: &App) -> Range<usize> { self.pending.sel.clone().unwrap_or_else(|| self.state.read(cx).selected_range()) }

    pub fn caret(&self, cx: &App) -> usize { self.selection(cx).end }

    /// What is typed, without what an input method is still composing (#563): what a list filters by.
    pub fn query(&self) -> std::borrow::Cow<'_, str> {
        match self.marked.borrow().clone() {
            Some(m) => { let (a, b) = (from16(&self.text, m.start), from16(&self.text, m.end)); format!("{}{}", &self.text[..a], &self.text[b..]).into() }
            None => self.text.as_str().into(),
        }
    }

    pub fn is_focused(&self, window: &Window) -> bool { self.focus.is_focused(window) }

    /// What the platform talks to: Kit's input handler and Quiet's rules.
    fn handler(&self) -> Handler {
        Handler { inner: ElementInputHandler::new(self.at.get(), self.state.clone()), state: self.state.clone(), rules: (self.digits, self.email, self.max_len), kind: self.keyboard(), marked: self.marked.clone(), owner: self.me.clone() }
    }

    /// The handler as the platform has it, for checks (`contract`).
    #[cfg(test)]
    pub(crate) fn platform<R>(this: &Entity<Self>, window: &mut Window, cx: &mut App, f: impl FnOnce(&mut dyn InputHandler, &mut Window, &mut App) -> R) -> R {
        let mut h = this.read(cx).handler();
        f(&mut h, window, cx)
    }

    /// The keyboard a phone shows for it.
    fn keyboard(&self) -> KeyboardKind { if self.digits { KeyboardKind::Number } else if self.email { KeyboardKind::Email } else { KeyboardKind::Text } }

    /// Kit draws the text and the placeholder; the selection and the caret are drawn here (`marks`),
    /// as the text field drew them, so Kit's are left clear: a colour with no alpha is "unset" to
    /// it (its theme's then), so nearly none.
    fn style(&self) -> InputEditorStyle {
        let clear = Hsla { a: 1e-6, ..field_ink(self.color) };
        InputEditorStyle { foreground: field_ink(self.color), muted_foreground: self.placeholder_color, selection: clear, caret: clear, ..Default::default() }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (pending, style, masked) = (std::mem::take(&mut self.pending), self.style(), self.masked);
        let mask = (self.shown.0 != masked).then(|| { self.shown.0 = masked; masked });
        // the placeholder in the interface's language, as it is now (it can change while open)
        let label: SharedString = crate::l10n::label(&self.placeholder).into();
        let label = (self.shown.1.as_ref() != Some(&label)).then(|| { self.shown.1 = Some(label.clone()); label });
        self.state.update(cx, |s, cx| {
            s.set_editor_style(style);
            if let Some(m) = mask { s.set_masked(m, window, cx) }
            if let Some(p) = label { s.set_placeholder(p, window, cx) }
            if let Some(t) = pending.text { s.set_value(t, window, cx) }
            if let Some(r) = pending.sel { s.set_selected_range(r, cx) }
        });
    }
}

/// A byte offset of `s` in UTF-16 (the platform's offsets).
pub(crate) fn to16(s: &str, o: usize) -> usize { s[..s.floor_char_boundary(o)].encode_utf16().count() }

/// A UTF-16 offset of `s` in bytes.
pub(crate) fn from16(s: &str, o16: usize) -> usize {
    let mut n = 0;
    for (i, ch) in s.char_indices() {
        if n >= o16 {
            return i;
        }
        n += ch.len_utf16();
    }
    s.len()
}

/// What an email address or a code lets in of `s`, going in for `range` (UTF-16) of `text`.
fn admit(s: &str, text: &str, range: Option<Range<usize>>, digits: bool, email: bool, max_len: Option<usize>) -> String {
    let mut s: String = s.replace(['\n', '\r'], " ");
    if digits {
        // full-width digits (a Chinese or Japanese input method) count as theirs
        s = s.chars().filter_map(|c| match c { '0'..='9' => Some(c), '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32), _ => None }).collect();
    }
    if email {
        s = s.chars().filter(|c| !c.is_whitespace()).map(|c| match c { '。' | '．' | '｡' => '.', '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c), _ => c }).collect();
    }
    if let Some(max) = max_len {
        let gone = range.map_or(0, |r| text[from16(text, r.start)..from16(text, r.end)].chars().count());
        let room = max.saturating_sub(text.chars().count() - gone);
        if let Some((cut, _)) = s.char_indices().nth(room) { s.truncate(cut) }
    }
    s
}

/// Kit's input handler with Quiet's: what gets in (`admit`), the keyboard, the composition kept.
struct Handler { inner: ElementInputHandler<InputState>, state: Entity<InputState>, rules: (bool, bool, Option<usize>), kind: KeyboardKind, marked: Rc<RefCell<Option<Range<usize>>>>, owner: WeakEntity<Input> }

impl Handler {
    fn admit(&mut self, s: &str, range: &Option<Range<usize>>, window: &mut Window, cx: &mut App) -> String {
        let (digits, email, max) = self.rules;
        if !digits && !email && max.is_none() { return s.to_string() }
        let text = self.state.read(cx).value().to_string();
        // what goes in replaces the composition, else the selection
        let r = range.clone().or_else(|| self.inner.marked_text_range(window, cx)).or_else(|| self.inner.selected_text_range(false, window, cx).map(|s| s.range));
        admit(s, &text, r, digits, email, max)
    }
    /// After the platform's edit: the composition, and `text` with it (Kit tells of a change only once it is committed).
    fn keep(&mut self, window: &mut Window, cx: &mut App) {
        let m = self.inner.marked_text_range(window, cx);
        self.marked.replace(m);
        let now = self.state.read(cx).value();
        let _ = self.owner.update(cx, |i, cx| if i.text != now.as_ref() { i.text = now.to_string(); cx.emit(TextFieldEvent::Changed) });
    }
}

impl InputHandler for Handler {
    fn selected_text_range(&mut self, ignore_disabled_input: bool, window: &mut Window, cx: &mut App) -> Option<UTF16Selection> { self.inner.selected_text_range(ignore_disabled_input, window, cx) }
    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> { self.inner.marked_text_range(window, cx) }
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, window: &mut Window, cx: &mut App) -> Option<String> { self.inner.text_for_range(range, adjusted, window, cx) }
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut App) {
        let s = self.admit(text, &range, window, cx);
        self.inner.replace_text_in_range(range, &s, window, cx);
        self.keep(window, cx);
    }
    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, new_selected_range: Option<Range<usize>>, window: &mut Window, cx: &mut App) {
        // a composition is the input method's until it commits (`replace_text_in_range`)
        self.inner.replace_and_mark_text_in_range(range, text, new_selected_range, window, cx);
        self.keep(window, cx);
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) { self.inner.unmark_text(window, cx); self.keep(window, cx) }
    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut App) { self.inner.paste(item, window, cx) }
    fn bounds_for_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> { self.inner.bounds_for_range(range_utf16, window, cx) }
    fn selection_bounds_for_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut App) -> Vec<Bounds<Pixels>> { self.inner.selection_bounds_for_range(range_utf16, window, cx) }
    fn character_index_for_point(&mut self, point: Point<Pixels>, window: &mut Window, cx: &mut App) -> Option<usize> { self.inner.character_index_for_point(point, window, cx) }
    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut App) { self.inner.set_selected_text_range(range_utf16, window, cx) }
    fn element_bounds(&mut self, window: &mut Window, cx: &mut App) -> Option<Bounds<Pixels>> { self.inner.element_bounds(window, cx) }
    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut App) -> Option<usize> { self.inner.text_length_utf16(window, cx) }
    fn accepts_text_input(&mut self, window: &mut Window, cx: &mut App) -> bool { self.inner.accepts_text_input(window, cx) }
    fn prefers_ime_for_printable_keys(&mut self, window: &mut Window, cx: &mut App) -> bool { self.inner.prefers_ime_for_printable_keys(window, cx) }
    fn text_input_configuration(&mut self, window: &mut Window, cx: &mut App) -> TextInputConfiguration { self.inner.text_input_configuration(window, cx) }
    fn apple_press_and_hold_enabled(&mut self) -> bool { self.inner.apple_press_and_hold_enabled() }
    fn keyboard_kind(&mut self, _: &mut Window, _: &mut App) -> KeyboardKind { self.kind }
    fn text_input_editable_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> { self.inner.text_input_editable_range(window, cx) }
}

// Settings fields can outlive the theme they were created in (#953).
fn field_ink(custom: Option<Hsla>) -> Hsla { custom.unwrap_or_else(crate::theme::Theme::text) }

impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        // the `Field` around it rings while it has the keys
        super::field::note_input(&self.focus);
        let (state, focus, at) = (self.state.clone(), self.focus.clone(), self.at.clone());
        let ruled = self.digits || self.email || self.max_len.is_some();
        let under = cx.entity().downgrade();
        let over = under.clone();
        // as tall as the text field was: a measured line, rounded up to a whole device pixel; Kit's
        // is set, so rounded down, and centred in a field its text sat a pixel lower (2.625×)
        let scale = window.scale_factor();
        div()
            .flex().flex_1().min_w_0().relative().h(px((self.line_height * scale).ceil() / scale))
            .text_size(px(self.size)).line_height(px(self.line_height)).text_color(field_ink(self.color))
            // the text field's face: the UI's (or mono), Chinese from PingFang SC (`rich_text::font_for`)
            .font(Font {
                family: if self.mono { crate::editor_theme::mono_font().into() } else { crate::editor_theme::ui_family().into() },
                features: FontFeatures::default(),
                fallbacks: Some(FontFallbacks::from_fonts(vec!["PingFang SC".into(), "Apple Color Emoji".into()])),
                weight: FontWeight::NORMAL, style: FontStyle::Normal,
            })
            // Kit lets ↩ and Esc go on (a form's submit); the form's, here, and no further
            .on_action(|_: &Enter, _, _| {})
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(TextFieldEvent::Cancel)))
            // a one-line Kit input leaves ↑ ↓ and Tab alone
            .on_action(cx.listener(|_, _: &MoveUp, _, cx| cx.emit(TextFieldEvent::Up)))
            .on_action(cx.listener(|_, _: &MoveDown, _, cx| cx.emit(TextFieldEvent::Down)))
            .on_action(cx.listener(|this, _: &IndentInline, _, cx| if this.tab_events { cx.emit(TextFieldEvent::Tab) } else { cx.propagate() }))
            .on_action(cx.listener(|this, _: &OutdentInline, _, cx| if this.tab_events { cx.emit(TextFieldEvent::ShiftTab) } else { cx.propagate() }))
            // a pasted address or code goes in as typed (`admit`)
            .when(ruled, |d| d.capture_action(cx.listener(|this, _: &Paste, window, cx| {
                let Some(s) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
                this.handler().replace_text_in_range(None, &s, window, cx);
                cx.stop_propagation();
            })))
            // the selection, under the text
            .child(canvas(|_, _, _| (), move |b, _, window, cx| if let Some(me) = under.upgrade() { marks(&me, b, false, window, cx) }).absolute().inset_0())
            // Kit's own height (its line, rounded down), at the top, where it would centre itself
            .child(div().flex_1().min_w_0().h(px((self.line_height * scale).floor() / scale)).child(gpui_base::input::Input::new(&self.state)))
            // drawn after Kit's: the handler the platform talks to is the last one given; the caret
            .child(canvas(|_, _, _| (), move |b, _, window, cx| {
                at.set(Bounds::new(b.origin + state.read(cx).scroll_offset(), b.size));
                if let Some(me) = over.upgrade() {
                    let h = me.read(cx).handler();
                    window.handle_input(&focus, h, cx);
                    marks(&me, b, true, window, cx);
                }
            }).absolute().inset_0())
    }
}

/// The text field's selection (`caret`: false; Quiet's blue at 24%, a line tall, under the glyphs) or
/// caret (Quiet's blue, 2pt, the font's height, round-ended), while it has the keys, in an active
/// window or not (as before: Kit's own wait for the window to be in front).
fn marks(me: &Entity<Input>, b: Bounds<Pixels>, caret: bool, window: &mut Window, cx: &mut App) {
    let i = me.read(cx);
    if !i.focus.is_focused(window) { return }
    let (sel, size, text) = (i.selection(cx), i.size, i.text.clone());
    if caret != sel.is_empty() { return }
    let mut h = i.handler();
    h.inner = ElementInputHandler::new(Bounds::new(b.origin + i.state.read(cx).scroll_offset(), b.size), i.state.clone());
    let (a, z) = (to16(&text, sel.start), to16(&text, sel.end));
    window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
        if caret {
            let Some(at) = h.bounds_for_range(a..a, window, cx) else { return };
            let font_h = px(size * 1.18);
            let top = at.top() + (at.size.height - font_h) / 2.;
            window.paint_quad(fill(Bounds::new(point(at.left(), top), gpui::size(px(2.), font_h)), crate::editor_theme::Theme::caret()).corner_radii(px(1.)));
        } else {
            // one line: from the start's caret spot to the end's, a line tall (Kit's handler has no selection boxes)
            let (Some(p), Some(q)) = (h.bounds_for_range(a..a, window, cx), h.bounds_for_range(z..z, window, cx)) else { return };
            window.paint_quad(fill(Bounds::from_corners(p.origin, point(q.left(), p.bottom())), crate::editor_theme::Theme::selection()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::admit;

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn field_ink_tracks_theme_unless_overridden() {
        use super::field_ink;
        let light = crate::theme::with_dark(false, || field_ink(None));
        crate::theme::with_dark(true, || {
            assert_ne!(light, field_ink(None));
            assert_eq!(field_ink(None), crate::theme::Theme::text());
            assert_eq!(field_ink(Some(light)), light);
        });
    }

    #[test]
    fn admits_an_address_and_a_code() {
        assert_eq!(admit("ａｂ＠ｃ。ｃｏｍ", "", None, false, true, None), "ab@c.com");
        assert_eq!(admit("１2a３", "", None, true, false, None), "123");
        assert_eq!(admit("123456", "12", Some(0..0), true, false, Some(6)), "1234");
        assert_eq!(admit("9", "123456", Some(5..6), true, false, Some(6)), "9");
    }
}
