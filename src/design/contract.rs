//! Behaviour contracts: every fix made in our components (`design`, `input::TextField`, the
//! tooltip in `ui`, the scrollbars) as a check of what a person does to the component and what they
//! then see. A check is written once against a driver and run against each implementation: before
//! a component is swapped for another (GPUI Kit's), the replacement gets a driver of its own here
//! (`field_contract!(field_kit, KitField)`) and must pass every check before the old one goes. The
//! checks only type, press keys, compose through the platform's input handler
//! (`EntityInputHandler`, which every GPUI text input implements), point, click, rest and turn the
//! wheel, then read back the text, the selection, the rows drawn and where, and what was clicked:
//! no field of the implementation. Each one fails with its fix taken out. Run them headless:
//! `cargo test --profile quick -p quiet_md contract`.
//!
//! Checked elsewhere: the menus' keys (`menu::tests`), the safe triangle's geometry
//! (`the_way_to_a_submenu_*`), the scrollbar's fade (`scroll::tests::fade_holds_at_full`), the
//! switch's thumb (`control::tests`), right-to-left ellipsis (`ui::tests`); in a real window
//! (tools/harness, on the remote Mac): a dialog's long title (`dialog_long_title.py`), toasts and
//! Esc (`toast_stack.py`, `toast_pause.py`), pointers (`pointer_cursors.py`), the page thumb
//! (`scrollbar-drag.txt`); on a phone: the system edit menu, the number pad and email keyboards.
//!
//! ## The fixes, one row each
//!
//! Every fix commit to `src/design`, `src/input.rs`, `src/ui.rs` and `src/editor/scrollbar.rs` (64,
//! plus the two focus commits whose keys menus and dialogs keep), and what holds it. `test:` a check
//! here or a unit test; `harness:` a tools/harness script, run on the remote Mac with
//! `scripts/remote-ui.sh`; `shot:` no test can see it (colour, geometry): the state to photograph
//! before and after a swap with `scripts/remote-ui.sh compare`, light and dark; `device:` only a
//! phone or that system shows it; `stays:` not swapped (window chrome, text helpers, the editor's
//! own scrollbar); `not ours:` the commit only touched these files for work elsewhere.
//!
//! Text field (`input::TextField`)
//! - cd2e7a56 #175 ⌥←/⌥→ by word, ⌘←/⌘→ to the ends ........ test: field_ours::moves_by_word
//! - f7e8ce93 #802 ⌥⌫/⌥⌦ delete a word; a selection first .. test: field_ours::deletes_a_word
//! - 79dbdc79 ⌘⌫ deletes to the start of the line ........... test: field_ours::deletes_to_the_start
//! - 9102e714 composing after the text was emptied .......... test: field_ours::composes_after_emptied
//! - b4d64b1d #563 lists filter by the text, not the 拼音 ..... test: field_ours::query_skips_composition
//! - 9bda46b2 fields undo their typing and a composition .... test: field_ours::undoes_typing (its menu keys: menu::tests)
//! - 366d03b8 email field: 。＠ full-width to ASCII ........... test: field_ours::email_is_ascii, asks_for_its_keyboard; device: the keyboard shown (Android, iOS)
//! - 8bebfaf8 #143 a long line scrolls with the caret ....... test: field_ours::scrolls_with_the_caret
//! - (forms) ↩ / Esc reach the form once, ↑↓ too, Tab goes on  test: field_ours::keys_are_the_forms
//! - f26d249e #620 a tap brings Android's keyboard back ..... device: Android (the test platform has no software keyboard)
//! - 189476ea iOS paste through the system edit menu ....... device: iOS (UIEditMenuInteraction)
//! - fe3ea79e touch edit menu on long-press, double tap .... device: a touch screen; its other restores: control::tests, focus::tests
//! - 736723c2 06755614 1d6f910f a5c6e21a 4a776c2d 24ec027c 7f4e196e  not ours: TextSpec fields for the board, outline, Vim, code blocks, smooth caret, scripts
//!
//! Menus (`design::menu`, `Popover::menu`)
//! - 23949f7d a submenu stays on the way to it (safePolygon; its speed on the executor's clock)  test: menu_ours::submenu_survives_the_way_to_it, menu::tests::the_way_to_a_submenu_on_the_right/_left; harness: submenu_grace.py, ctx_submenu.py, slash_grace.py
//! - 04660204 a submenu flips at the window's edge .......... test: menu_ours::submenu_flips
//! - da34b831 #804 a submenu levels with its row as drawn ... test: menu_ours::submenu_opens_beside_its_row
//! - 87e5b456 #803 the wheel over a disabled row scrolls .... test: menu_ours::wheel_over_disabled_row
//! - 80c51ea9 a disabled row or button: no click, hover, tip  test: menu_ours::disabled_row_is_inert, button_ours::disabled_is_inert
//! - 92d3e5ff three fixed widths, not the content's ......... test: menu_ours::keeps_its_width; shot: a row with a long description (two lines, then …), 组件库 › 菜单
//! - 9fb68633 keyboard menus: ↑↓ skip disabled and wrap, letters  test: menu::tests::arrows_skip_disabled_rows_and_wrap, letters_find_rows; Tab order and dialog traps: focus::tests::tab_wraps_round, from_outside_the_first_or_last
//! - 4446a173 a focused hover-only button shows; Esc closes a keyboard menu first  shot: Tab onto a sidebar row's …, then Esc
//! - (modal: a click outside only closes) .................. test: menu_ours::is_modal
//! - (selects: ↩ / space / ↑↓ open and the keys go into the list, ↑↓ stop at the ends, ↩'s release doesn't reopen; opened by the pointer the list takes the keys)  test: select_ours::keys, select_ours::pointer; shot: 设置's dropdowns, light and dark
//!
//! Dialogs, toasts, tooltips
//! - cbbcf627 #472 a dialog's scrim takes the pointer ....... test: dialog_ours::scrim_takes_the_pointer
//! - 0951f874 a long title wraps inside the dialog ......... harness: dialog_long_title.py
//! - 3175b9df Esc closes a toast only while it holds the keys  harness: toast_stack.py, toast_pause.py
//! - 101194e8 toasts on touch: shorter, a tap closes them ... device: a touch screen
//! - 8cff2224 toasts sit below the header, clear of the crumbs  shot: a toast over a page with breadcrumbs
//! - 6df22320 a pressed trigger's tooltip stays hidden ...... test: tooltip_ours::hides_after_a_press
//! - (shadcn: no delay, below its trigger 4pt off, flipped) test: tooltip_ours::comes_and_goes_with_the_pointer, sits_below_and_flips
//! - 0d84cd58 (Base UI: the keyboard's ring shows a trigger's tooltip) test: tooltip_ours::follows_the_ring
//! - d39df8c2 tooltips stay dark in both looks ............. shot: a tooltip, light and dark
//!
//! Scrollbars (`design::scroll`)
//! - 6ca9e962 a press on the track jumps there, then follows  test: scroll_ours::track_press_jumps, track_press_then_follows
//! - (the thumb held follows from where it was taken; the wheel over the bar scrolls)  test: scroll_ours::thumb_follows, wheel_over_the_bar
//! - 7d300222 a shown bar stays shown under a resting pointer  test: scroll::tests::fade_holds_at_full
//! - 03469597 a cached view's thumb redraws; solid over pictures  harness: scroll.txt; shot: the first-run page's thumb
//! - 86f6c1bf horizontal thumbs are capsules; hover and held tones  shot: a wide data table's thumb idle, hovered, held
//! - beb341fe the thumb keeps off what takes the pointer and the corners  shot: a scrolled list in a rounded card
//! - 076ec1a9 the fade and the switch run in a browser ...... the web build (check.sh --full, CI)
//! - 67d6145d the page thumb reaches the end with the page .. stays (editor::scrollbar): its tests, harness: scrollbar-drag.txt
//! - fc9c072f #148 wide tables get a sideways bar .......... stays (editor::scrollbar); shot: a wide table
//!
//! Buttons, controls, cards
//! - c18cc3cb a9ab1e53 #538 hands on controls, arrows on rows, I-beam on fields  harness: pointer_cursors.py
//! - cd3a2a8d the switch's thumb sits level at every scale ... test: control::tests::switch_thumb_sits_level
//! - (choices: a press clicks without taking the keys; a switch takes space and ↩, a checkbox only space; segments one tab stop, the arrows moving the focus; a slider's arrows, ⇧, Home, End)  test: choice_ours::pointer, keys
//! - fe3ea79e ⇧ arrows move a slider ten steps ............. test: control::tests::slider_keys_step, slider_keys_step_as_radix
//! - dfdf6da3 a row's buttons light white over its wash ..... shot: a sidebar row hovered, its + hovered
//! - 4df3c6a9 a header button with a count grows to fit ..... shot: the header's 评论 with a count
//! - 500b06e0 ea298be7 #624 a settings row's control drops under its text when narrow  shot: Settings at phone width
//! - a80dcaec a block handle in a narrow column gap ......... harness: column_handle.py
//! - 1caccfbb option chips read in the dark (20 slots) ...... test: tests::chips_read_in_both_looks
//! - 66010a12 the picked comment card's shadow .............. shot: a picked comment card
//! - 9eff2573 sidebar rows 1pt apart ....................... shot: 主页 selected, 添加文件夹 hovered
//! - 949a89f1 a box at a window corner takes its radius ..... harness: window_corners.py
//! - 70471e36 not ours: the table menu's icons
//!
//! Text and window (`ui`): stays, GPUI Kit has no counterpart
//! - 152cb4f4 right-to-left ellipsis ....................... test: ui::tests::rtl_title_truncation_keeps_leading_words, truncate_prefix_finds_longest_arabic_prefix
//! - 8b43c93a optical text level with icons on Linux ....... test: ui::tests::the_cap_height_comes_from_an_outline_only
//! - 2add46b2 7ca235a5 249f5d4c Chinese punctuation's face per system and font  device: Windows, Linux (the faces installed there)
//! - 7472286c Linux window edges resize ..................... test: ui::tests::a_windows_edges_resize_it
//! - 22d951fa f8c210e6 a24f6722 9ff92efa window controls on Windows and Linux  device: Windows, Linux
//! - 97a51e2f 66acbc91 plural and translated times ......... stays: text helpers
//! - f7bf7661 7edc8cdb e0575545 8c22199c not ours: search hits, the drop zone, a corner mask's speed, a test's path

use gpui::*;
use std::prelude::v1::test;
use std::ops::Range;

/// A single-line text field in a headless window of its own, focused.
pub(crate) trait FieldDriver: Sized {
    /// The field holding `text`, its caret at the end; `email` for an email address field.
    fn open(cx: &mut TestAppContext, text: &str, email: bool) -> Self;
    fn keys(&mut self, keys: &str);
    /// Typed as a keyboard types it, without an input method.
    fn typed(&mut self, text: &str);
    /// The input method's composition (`setMarkedText`), replacing the one before.
    fn mark(&mut self, text: &str);
    /// The input method commits `text` in place of its composition (`insertText`).
    fn commit(&mut self, text: &str);
    fn text(&mut self) -> String;
    /// The selection in bytes of `text` (the caret when empty).
    fn selection(&mut self) -> Range<usize>;
    /// The text a list filtered by the field goes by.
    fn query(&mut self) -> String;
    /// Where the field is drawn, and where it tells the platform its caret is (`bounds_for_range`,
    /// which places an input method's candidates).
    fn field_bounds(&mut self) -> Bounds<Pixels>;
    fn caret_bounds(&mut self) -> Option<Bounds<Pixels>>;
    /// The software keyboard the field asks for, as its input handler reports it to GPUI.
    fn keyboard(&mut self) -> KeyboardKind;
    /// The events the field sent its form since last asked.
    fn events(&mut self) -> Vec<crate::input::TextFieldEvent> { FIELD_SAID.with(|e| e.take()) }
    /// The keys that went on past the field to what is around it, since last asked.
    fn passed(&mut self) -> Vec<String> { FIELD_PASSED.with(|e| e.take()) }
}

thread_local! {
    static FIELD_SAID: std::cell::RefCell<Vec<crate::input::TextFieldEvent>> = const { std::cell::RefCell::new(Vec::new()) };
    static FIELD_PASSED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What hears a field (`events`, `passed`): its form, and the element around it.
fn field_heard<T: EventEmitter<crate::input::TextFieldEvent>>(cx: &mut VisualTestContext, field: &Entity<T>) {
    cx.update(|_, cx| cx.subscribe(field, |_, ev: &crate::input::TextFieldEvent, _| FIELD_SAID.with(|e| e.borrow_mut().push(*ev))).detach());
}
/// (taking Tab, as the window's root does: `focus::root`)
fn around() -> Div {
    div().size_full().on_key_down(|e: &KeyDownEvent, _, cx| {
        FIELD_PASSED.with(|p| p.borrow_mut().push(e.keystroke.key.clone()));
        if e.keystroke.key == "tab" { cx.stop_propagation() }
    })
}

/// The contract's keys, written as the Mac's, as this platform's are: on a PC what `shortcuts`
/// maps them to (⌥← Ctrl+←, ⌥⌫ Ctrl+⌫, ⌘Z Ctrl+Z, ⌘↩ Ctrl+↩: `shortcuts::pc_key`).
fn os(keys: &str) -> String {
    if cfg!(target_os = "macos") { keys.into() } else { keys.split(' ').map(crate::shortcuts::pc_key).collect::<Vec<_>>().join(" ") }
}

/// The bound keys as the app has them on this platform (`shortcuts::init`): on a PC Quiet's mapped,
/// GPUI Kit's as Kit bound them. Once a test.
fn keys_as_the_app(cx: &mut VisualTestContext) {
    struct Mapped;
    impl Global for Mapped {}
    if cfg!(target_os = "macos") { return }
    cx.update(|_, cx| if !cx.has_global::<Mapped>() {
        let bound = crate::shortcuts::for_pc(cx.key_bindings().borrow().bindings().cloned().collect());
        cx.clear_key_bindings(); cx.bind_keys(bound); cx.set_global(Mapped);
    });
}

// ---- the contract ----

/// #175: ⌥← / ⌥→ move a word, with ⇧ they select it.
fn field_moves_by_word<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "hello brave world", false);
    f.keys(&os("alt-left"));
    assert_eq!(f.selection(), 12..12, "⌥← from the end: before the last word");
    f.keys(&os("alt-left"));
    assert_eq!(f.selection(), 6..6);
    f.keys(&os("alt-shift-right"));
    assert_eq!(f.selection(), 6..11, "⌥⇧→ selects the word");
    f.keys(&os("home alt-right"));
    assert_eq!(f.selection(), 5..5, "⌥→ from the start: after the first word");
}

/// #802: ⌥⌫ / ⌥⌦ delete a word back / forward; with a selection, the selection.
fn field_deletes_a_word<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "hello brave world", false);
    f.keys(&os("alt-backspace"));
    assert_eq!(f.text(), "hello brave ");
    f.keys(&os("home alt-delete"));
    assert_eq!(f.text(), " brave ");
    f.keys(&os("right shift-right shift-right alt-backspace"));
    assert_eq!(f.text(), " ave ", "with a selection, ⌥⌫ deletes only the selection");
}

/// 79dbdc79 (macOS): ⌘⌫ deletes from the caret to the start of the line; with a selection, the selection.
fn field_deletes_to_the_start<F: FieldDriver>(cx: &mut TestAppContext) {
    // a PC has no such key (Ctrl+⌫ is a word, `shortcuts::pc_binding`), in either field
    if !cfg!(target_os = "macos") { return }
    let mut f = F::open(cx, "hello brave world", false);
    f.keys(&os("home alt-right alt-right cmd-backspace"));
    assert_eq!(f.text(), " world");
    assert_eq!(f.selection(), 0..0);
    f.keys(&os("end shift-left shift-left cmd-backspace"));
    assert_eq!(f.text(), " wor", "with a selection, ⌘⌫ deletes only the selection");
}

/// 366d03b8: an email field asks a phone for its email keyboard (vendor patch 0065), a plain one
/// for the text keyboard: a library's field must pass the kind on, not only its own fields.
fn field_asks_for_its_keyboard<F: FieldDriver>(cx: &mut TestAppContext) {
    assert_eq!(F::open(cx, "", true).keyboard(), KeyboardKind::Email);
    assert_eq!(F::open(cx, "", false).keyboard(), KeyboardKind::Text);
}

/// 9102e714: a composition deleted by a key leaves nothing behind for the next one to replace.
fn field_composes_after_emptied<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "", false);
    f.mark("nihao");
    f.keys(&os("cmd-a backspace"));
    assert_eq!(f.text(), "");
    f.mark("ni");
    assert_eq!(f.text(), "ni", "the next composition stands alone");
    f.commit("你");
    assert_eq!(f.text(), "你");
    f.mark("h");
    f.keys(&os("backspace"));
    f.mark("hao");
    f.commit("好");
    assert_eq!(f.text(), "你好");
}

/// #563: what a list filters by leaves out the composition still being typed.
fn field_query_skips_composition<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "ab", false);
    f.mark("pin");
    assert_eq!(f.text(), "abpin");
    assert_eq!(f.query(), "ab");
    f.commit("拼");
    assert_eq!(f.query(), "ab拼");
}

/// 9bda46b2: a run of typing is one undo step, and so is a composition.
fn field_undoes_typing<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "", false);
    f.typed("hello");
    f.keys(&os("cmd-z"));
    assert_eq!(f.text(), "", "the run of typing goes in one step");
    f.keys(&os("cmd-shift-z"));
    assert_eq!(f.text(), "hello");
    f.mark("n");
    f.mark("ni");
    f.commit("你");
    assert_eq!(f.text(), "hello你");
    f.keys(&os("cmd-z"));
    assert_eq!(f.text(), "hello", "a composition is one step");
}

/// Patch 0120: an email field turns the full-width forms an input method types into ASCII.
fn field_email_is_ascii<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "", true);
    f.typed("ａｂ＠ｃ。ｃｏｍ");
    assert_eq!(f.text(), "ab@c.com");
    // a word back from the end of Latin then Chinese: one Chinese character, as the text field did
    let mut f = F::open(cx, "", true);
    for c in "sida@quiet 周报".chars() { f.typed(&c.to_string()) }
    assert_eq!(f.text(), "sida@quiet周报", "no space in an address");
    f.keys(&os("alt-shift-left"));
    assert_eq!(f.selection(), "sida@quiet周".len().."sida@quiet周报".len());
}

/// #143: a single-line text longer than the field scrolls with the caret, at either end.
fn field_scrolls_with_the_caret<F: FieldDriver>(cx: &mut TestAppContext) {
    let mut f = F::open(cx, "", false);
    f.typed(&"https://example.com/a/very/long/path".repeat(8));
    let (field, caret) = (f.field_bounds(), f.caret_bounds().expect("the caret is placed"));
    assert!(caret.left() >= field.left() && caret.left() <= field.right(), "the caret at the end is in view: {caret:?} in {field:?}");
    f.keys(&os("home"));
    let caret = f.caret_bounds().expect("the caret is placed");
    assert!(caret.left() >= field.left() && caret.left() <= field.right(), "back at the start, in view again: {caret:?} in {field:?}");
}

/// ↩ submits and Esc cancels the form, once, and the key goes no further (a dialog's own ↩ doesn't
/// run its action as well); ⇧↩ and ⌘↩ are submits of their own (查找's previous match, 搜索's new
/// tab); ↑ ↓ are the form's (a list under a search field); Tab goes on, to the window's next control.
fn field_keys_are_the_forms<F: FieldDriver>(cx: &mut TestAppContext) {
    use crate::input::TextFieldEvent::*;
    let mut f = F::open(cx, "name", false);
    f.events(); f.passed();
    f.keys(&os("enter"));
    assert_eq!(f.events(), [Submit]);
    f.keys(&os("shift-enter cmd-enter"));
    assert_eq!(f.events(), [ShiftSubmit, SecondarySubmit]);
    f.keys(&os("escape"));
    assert_eq!(f.events(), [Cancel]);
    f.keys(&os("up down"));
    assert_eq!(f.events(), [Up, Down]);
    assert_eq!(f.passed(), Vec::<String>::new(), "the form's keys stop at the field");
    f.keys(&os("tab"));
    assert_eq!((f.events(), f.passed()), (vec![], vec!["tab".to_string()]), "Tab goes on to the window");
    assert_eq!(f.text(), "name");
}

/// Every field check, as tests named `<implementation>::<check>`.
macro_rules! field_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::{TestAppContext, field_moves_by_word, field_deletes_a_word, field_composes_after_emptied, field_query_skips_composition, field_undoes_typing, field_email_is_ascii};
            #[gpui::test] fn moves_by_word(cx: &mut TestAppContext) { field_moves_by_word::<$driver>(cx) }
            #[gpui::test] fn deletes_a_word(cx: &mut TestAppContext) { field_deletes_a_word::<$driver>(cx) }
            #[gpui::test] fn deletes_to_the_start(cx: &mut TestAppContext) { super::field_deletes_to_the_start::<$driver>(cx) }
            #[gpui::test] fn composes_after_emptied(cx: &mut TestAppContext) { field_composes_after_emptied::<$driver>(cx) }
            #[gpui::test] fn query_skips_composition(cx: &mut TestAppContext) { field_query_skips_composition::<$driver>(cx) }
            #[gpui::test] fn undoes_typing(cx: &mut TestAppContext) { field_undoes_typing::<$driver>(cx) }
            #[gpui::test] fn asks_for_its_keyboard(cx: &mut TestAppContext) { super::field_asks_for_its_keyboard::<$driver>(cx) }
            #[gpui::test] fn email_is_ascii(cx: &mut TestAppContext) { field_email_is_ascii::<$driver>(cx) }
            #[gpui::test] fn scrolls_with_the_caret(cx: &mut TestAppContext) { super::field_scrolls_with_the_caret::<$driver>(cx) }
            #[gpui::test] fn keys_are_the_forms(cx: &mut TestAppContext) { super::field_keys_are_the_forms::<$driver>(cx) }
        }
    };
}

// ---- our own field (`input::TextField`) ----

struct Host(Entity<crate::input::TextField>, std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>);
impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = self.1.clone();
        around().child(div().relative().w(px(240.)).h(px(32.)).child(self.0.clone())
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()))
    }
}

pub(crate) struct OurField { cx: VisualTestContext, field: Entity<crate::input::TextField>, at: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> }

impl OurField {
    fn handler<R>(&mut self, f: impl FnOnce(&mut crate::input::TextField, &mut Window, &mut Context<crate::input::TextField>) -> R) -> R {
        let field = self.field.clone();
        let r = self.cx.update(|window, cx| field.update(cx, |t, cx| f(t, window, cx)));
        self.cx.run_until_parked();
        r
    }
}

impl FieldDriver for OurField {
    fn open(cx: &mut TestAppContext, text: &str, email: bool) -> Self {
        struct Bound;
        impl Global for Bound {}
        cx.update(|cx| if !cx.has_global::<Bound>() { crate::input::bind_keys(cx); cx.set_global(Bound) });
        let at = std::rc::Rc::new(std::cell::Cell::new(None));
        let (host, vcx) = { let at = at.clone(); window_view(cx, move |_, cx| Host(cx.new(|cx| crate::input::TextField::new("", cx)), at)) };
        let mut vcx = vcx.clone();
        let field = vcx.update(|_, cx| host.read(cx).0.clone());
        vcx.update(|window, cx| field.update(cx, |t, cx| {
            t.email = email;
            t.set_text(text, cx);
            window.focus(&t.focus_handle(cx), cx);
        }));
        field_heard(&mut vcx, &field);
        keys_as_the_app(&mut vcx);
        vcx.run_until_parked();
        OurField { cx: vcx, field, at }
    }
    fn keys(&mut self, keys: &str) { self.cx.simulate_keystrokes(keys); self.cx.run_until_parked(); }
    fn typed(&mut self, text: &str) { self.cx.simulate_input(text); self.cx.run_until_parked(); }
    fn mark(&mut self, text: &str) {
        let n = text.encode_utf16().count();
        self.handler(|t, window, cx| t.replace_and_mark_text_in_range(None, text, Some(n..n), window, cx));
    }
    fn commit(&mut self, text: &str) { self.handler(|t, window, cx| t.replace_text_in_range(None, text, window, cx)); }
    fn text(&mut self) -> String { self.handler(|t, _, _| t.text.clone()) }
    fn selection(&mut self) -> Range<usize> { self.handler(|t, _, _| t.selection()) }
    fn query(&mut self) -> String { self.handler(|t, _, _| t.query().into_owned()) }
    fn field_bounds(&mut self) -> Bounds<Pixels> { self.cx.update(|window, _| window.refresh()); self.cx.run_until_parked(); self.at.get().expect("the field is drawn") }
    fn keyboard(&mut self) -> KeyboardKind { self.handler(|t, window, cx| t.keyboard_kind(window, cx)) }
    fn caret_bounds(&mut self) -> Option<Bounds<Pixels>> {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        let field = self.field_bounds();
        self.handler(move |t, window, cx| { let c = crate::input::to16(&t.text, t.caret()); t.bounds_for_range(c..c, field, window, cx) })
    }
}

field_contract!(field_ours, super::OurField);

// ---- Quiet's input on GPUI Kit's (`design::Input`) ----

struct KitHost(Entity<super::Input>, std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>);
impl Render for KitHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = self.1.clone();
        around().child(div().relative().flex().w(px(240.)).h(px(32.)).child(self.0.clone())
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()))
    }
}

pub(crate) struct KitField { cx: VisualTestContext, field: Entity<super::Input>, at: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> }
impl KitField {
    /// The platform's side: the input handler the field gave the window this frame.
    fn platform<R>(&mut self, f: impl FnOnce(&mut dyn InputHandler, &mut Window, &mut App) -> R) -> R {
        let field = self.field.clone();
        let r = self.cx.update(|window, cx| super::Input::platform(&field, window, cx, f));
        self.cx.run_until_parked();
        r
    }
}
impl FieldDriver for KitField {
    fn open(cx: &mut TestAppContext, text: &str, email: bool) -> Self {
        let at = std::rc::Rc::new(std::cell::Cell::new(None));
        let (host, vcx) = { let at = at.clone(); window_view(cx, move |window, cx| KitHost(cx.new(|cx| { let mut f = super::Input::new("", window, cx); f.email = email; f }), at)) };
        let mut vcx = vcx.clone();
        let field = vcx.update(|_, cx| host.read(cx).0.clone());
        let text = text.to_string();
        vcx.update(|window, cx| field.update(cx, |t, cx| { t.set_text(&text, cx); window.focus(&t.focus_handle(cx), cx); }));
        field_heard(&mut vcx, &field);
        keys_as_the_app(&mut vcx);
        vcx.run_until_parked();
        KitField { cx: vcx, field, at }
    }
    fn keys(&mut self, keys: &str) { self.cx.simulate_keystrokes(keys); self.cx.run_until_parked(); }
    fn typed(&mut self, text: &str) { self.cx.simulate_input(text); self.cx.run_until_parked(); }
    fn mark(&mut self, text: &str) { let n = text.encode_utf16().count(); self.platform(|h, w, cx| h.replace_and_mark_text_in_range(None, text, Some(n..n), w, cx)) }
    fn commit(&mut self, text: &str) { self.platform(|h, w, cx| h.replace_text_in_range(None, text, w, cx)) }
    fn text(&mut self) -> String { self.cx.update(|_, cx| self.field.read(cx).text.clone()) }
    fn selection(&mut self) -> Range<usize> { self.cx.update(|_, cx| self.field.read(cx).selection(cx)) }
    fn query(&mut self) -> String { self.cx.update(|_, cx| self.field.read(cx).query().into_owned()) }
    fn field_bounds(&mut self) -> Bounds<Pixels> { self.cx.update(|window, _| window.refresh()); self.cx.run_until_parked(); self.at.get().expect("the field is drawn") }
    fn keyboard(&mut self) -> KeyboardKind { self.platform(|h, w, cx| h.keyboard_kind(w, cx)) }
    fn caret_bounds(&mut self) -> Option<Bounds<Pixels>> {
        self.field_bounds();
        let c = { let t = self.text(); let e = self.selection().end; crate::input::to16(&t, e) };
        self.platform(|h, w, cx| h.bounds_for_range(c..c, w, cx))
    }
}

field_contract!(field_kit, super::KitField);

// ---- selects ----

/// A select of `alpha`, `bravo`, `charlie`, `bravo` picked, shut, in a headless window of its own
/// with a button before it in the tab order, which has the keyboard.
pub(crate) trait SelectDriver: Sized {
    fn open(cx: &mut TestAppContext) -> Self;
    fn key(&mut self, key: &'static str);
    fn click(&mut self, p: Point<Pixels>);
    fn trigger(&mut self) -> Bounds<Pixels>;
    /// Where the row `label` is drawn, while the list is open.
    fn row(&mut self, label: &str) -> Option<Bounds<Pixels>>;
    fn is_open(&mut self) -> bool;
    /// The row lit (the keys' or the pointer's), while open.
    fn lit(&mut self) -> Option<&'static str>;
    fn picked(&mut self) -> &'static str;
    /// The keyboard is on the trigger.
    fn on_trigger(&mut self) -> bool;
    /// The keyboard is on the button before it.
    fn before(&mut self) -> bool;
}

/// design/FOCUS.md, Base UI's: Tab reaches the trigger, ↩ opens it on the choice and the keyboard
/// moves into the list; ↑ ↓ light the rows (the ends stay put); ↩ picks and closes, the keyboard
/// back on the trigger, and its release doesn't click the trigger open again; Esc closes without
/// picking; ↓ on a shut one opens it too.
fn select_keys<S: SelectDriver>(cx: &mut TestAppContext) {
    let mut s = S::open(cx);
    assert!(!s.on_trigger());
    s.key("tab");
    assert!(s.on_trigger(), "Tab reaches the trigger");
    s.key("enter");
    assert!(s.is_open(), "↩ opens it");
    assert_eq!(s.lit(), Some("bravo"), "on the choice");
    s.key("down");
    s.key("down");
    assert_eq!(s.lit(), Some("charlie"), "↓ stops at the last");
    s.key("up");
    s.key("up");
    s.key("up");
    assert_eq!(s.lit(), Some("alpha"), "↑ stops at the first");
    assert!(!s.on_trigger(), "the keyboard is in the list");
    s.key("enter");
    assert_eq!((s.is_open(), s.picked()), (false, "alpha"), "↩ picks and closes, and stays closed");
    assert!(s.on_trigger(), "the keyboard back on the trigger");
    s.key("space");
    assert!(s.is_open(), "space opens it");
    s.key("down");
    s.key("escape");
    assert_eq!((s.is_open(), s.picked()), (false, "alpha"), "Esc closes without picking");
    assert!(s.on_trigger(), "the keyboard still on the trigger");
    s.key("space");
    s.key("down");
    s.key("space");
    assert_eq!((s.is_open(), s.picked()), (false, "bravo"), "space picks too");
    assert!(s.on_trigger());
    s.key("down");
    assert_eq!((s.is_open(), s.lit()), (true, Some("bravo")), "↓ opens a shut one on the choice");
    assert!(!s.on_trigger(), "the keyboard in the list");
    s.key("escape");
    assert!(!s.is_open() && s.on_trigger());
}

/// The pointer: a click on the trigger opens it and another closes it; a row clicked is picked;
/// opened by the pointer the list takes the keys (the trigger shows no ring) and gives the
/// keyboard back where it was.
fn select_pointer<S: SelectDriver>(cx: &mut TestAppContext) {
    let mut s = S::open(cx);
    let t = s.trigger();
    s.click(t.center());
    assert!(s.is_open(), "a click opens it");
    s.click(t.center());
    assert!(!s.is_open(), "a click on the trigger closes it");
    s.click(t.center());
    let charlie = s.row("charlie").expect("charlie is drawn");
    s.click(charlie.center());
    assert_eq!((s.is_open(), s.picked()), (false, "charlie"), "a click picks the row");
    s.click(t.center());
    assert!(!s.on_trigger(), "opened by the pointer the trigger doesn't take the keyboard");
    s.key("up");
    s.key("enter");
    assert_eq!((s.is_open(), s.picked()), (false, "bravo"), "the keys work");
    assert!(s.before(), "the keyboard back where it was");
    s.click(t.center());
    s.key("escape");
    assert!(!s.is_open() && s.before(), "Esc too");
}

macro_rules! select_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::{TestAppContext, select_keys, select_pointer};
            #[gpui::test] fn keys(cx: &mut TestAppContext) { select_keys::<$driver>(cx) }
            #[gpui::test] fn pointer(cx: &mut TestAppContext) { select_pointer::<$driver>(cx) }
        }
    };
}

// ---- our select (`design::Select`) ----

const SELECT: [&str; 3] = ["alpha", "bravo", "charlie"];

struct SelectHost { before: FocusHandle, open: bool, lit: Option<usize>, picked: usize, at: Option<Bounds<Pixels>> }
impl Render for SelectHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        let at = cx.entity().downgrade();
        let items = SELECT.iter().map(|l| super::SelectItem::new(format!("opt-{l}"), *l)).collect();
        let select = super::Select::new("contract-select", SELECT[self.picked], move |e, _, cx| { let _ = me.update(cx, |h, cx| {
            match e {
                super::SelectEvent::Open => { h.open = true; h.lit = Some(h.picked) }
                super::SelectEvent::Close => { h.open = false; h.lit = None }
                super::SelectEvent::Highlight(i) => h.lit = Some(i),
                super::SelectEvent::Pick(i) => { h.picked = i; h.open = false; h.lit = None }
            }
            cx.notify();
        }); }).items(items).picked(Some(self.picked)).open(self.open).lit(self.lit);
        super::focus::root(div().id("select-host").size_full().p(px(40.)).flex().gap(px(12.)).items_start()
            .child(div().id("before").track_focus(&self.before).w(px(60.)).h(px(32.)))
            .child(div().relative().child(select).child(canvas(move |b, _, cx| { let _ = at.update(cx, |h, _| h.at = Some(b)); }, |_, _, _, _| {}).absolute().inset_0()))
            )
    }
}

pub(crate) struct OurSelect { cx: VisualTestContext, host: Entity<SelectHost> }
impl OurSelect {
    fn settle(&mut self) { self.cx.run_until_parked(); frames(&mut self.cx, 50); }
    fn read<R>(&mut self, f: impl FnOnce(&SelectHost) -> R) -> R { let host = self.host.clone(); self.cx.update(|_, cx| f(host.read(cx))) }
}
impl SelectDriver for OurSelect {
    fn open(cx: &mut TestAppContext) -> Self {
        cx.update(super::kit::init);
        let (host, vcx) = cx.add_window_view(|_, cx| SelectHost { before: cx.focus_handle().tab_stop(true), open: false, lit: None, picked: 1, at: None });
        let vcx = vcx.clone();
        vcx.simulate_window_resize(vcx.window_handle(), size(px(800.), px(600.)));
        let mut s = OurSelect { cx: vcx, host };
        s.settle();
        let before = s.read(|h| h.before.clone());
        s.cx.update(|window, cx| window.focus(&before, cx));
        s.settle();
        s
    }
    /// Pressed and let go: GPUI clicks a focused control as the key comes up.
    fn key(&mut self, k: &'static str) {
        self.cx.simulate_keystrokes(k);
        self.cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse(k).expect("a key") });
        self.settle();
    }
    fn click(&mut self, p: Point<Pixels>) { self.cx.simulate_click(p, Modifiers::default()); self.settle(); }
    fn trigger(&mut self) -> Bounds<Pixels> { self.read(|h| h.at).expect("the trigger is drawn") }
    fn row(&mut self, label: &str) -> Option<Bounds<Pixels>> {
        // the list hangs `SIDE_OFFSET` under the trigger, its right edge on the trigger's, rows `PAD` in
        if !self.is_open() { return None }
        let (t, i) = (self.trigger(), SELECT.iter().position(|l| *l == label)?);
        let (w, top) = (px(super::menu_w::SM), t.bottom() + px(super::menu::SIDE_OFFSET + super::menu::PAD + i as f32 * super::menu::ROW_H));
        Some(Bounds::new(point(t.right() - w + px(super::menu::PAD), top), size(w - px(2. * super::menu::PAD), px(super::menu::ROW_H))))
    }
    fn is_open(&mut self) -> bool { self.read(|h| h.open) }
    fn lit(&mut self) -> Option<&'static str> { self.read(|h| h.open.then_some(h.lit).flatten().map(|i| SELECT[i])) }
    fn picked(&mut self) -> &'static str { self.read(|h| SELECT[h.picked]) }
    // the window's only tab stops: the button before it and the trigger
    fn on_trigger(&mut self) -> bool {
        let host = self.host.clone();
        self.cx.update(|window, cx| window.focused(cx).is_some_and(|f| f != host.read(cx).before && f.tab_stop))
    }
    fn before(&mut self) -> bool { let host = self.host.clone(); self.cx.update(|window, cx| host.read(cx).before.is_focused(window)) }
}

select_contract!(select_ours, super::OurSelect);

// ---- menus ----

/// The menu every menu check opens: `alpha`, `bravo` (disabled), `charlie` (opens a submenu of
/// `xray` and `yankee`), `delta`, its left edge `left` points into a window `MENU_WINDOW` wide.
pub(crate) trait MenuDriver: Sized {
    fn open(cx: &mut TestAppContext, left: f32) -> Self;
    /// Where the row labelled `label` is drawn, if it is.
    fn row(&mut self, label: &str) -> Option<Bounds<Pixels>>;
    fn move_to(&mut self, p: Point<Pixels>);
    fn click(&mut self, p: Point<Pixels>);
    /// Lets `ms` go by with the pointer where it is.
    fn rest(&mut self, ms: u64);
    /// The rows clicked so far, by label.
    fn clicked(&mut self) -> Vec<String>;
    /// One wheel step of `dy` points at `p`.
    fn wheel(&mut self, p: Point<Pixels>, dy: f32);
    /// A long menu instead (`long_0` … `long_11`, `long_1` disabled) in a window too short for it, so
    /// it scrolls: `open_long`, then `row`, `wheel`.
    fn open_long(cx: &mut TestAppContext) -> Self;
    /// The menu over a button (`under`, at 20,20, 120×32 — the menu hangs further right): whether
    /// the button was clicked or lit, and whether the menu is still open.
    fn under(&mut self) -> (bool, bool, bool);
}
const MENU_WINDOW: f32 = 800.;
/// How far a submenu may cover its menu: the menu's padding (`p-1`), and a point of rounding.
const OVERLAP: f32 = 5.;

/// Longer than any menu's entrance (`design::motion`).
const MENU_SETTLE: u64 = 300;

fn mid(b: Bounds<Pixels>) -> Point<Pixels> { b.center() }

/// 80c51ea9: a disabled row takes no click.
fn menu_disabled_row_is_inert<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open(cx, 40.);
    let bravo = m.row("bravo").expect("bravo is drawn");
    m.move_to(mid(bravo));
    m.click(mid(bravo));
    assert!(m.clicked().is_empty(), "a disabled row's click does nothing");
    let alpha = m.row("alpha").expect("alpha is drawn");
    m.move_to(mid(alpha));
    m.click(mid(alpha));
    assert_eq!(m.clicked(), ["alpha"]);
}

/// Base UI's hover intent: resting on a row opens its submenu, beside the menu, its first row level
/// with the row (#804: wherever the row is painted), on the right where there is room.
fn menu_submenu_opens_beside_its_row<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open(cx, 40.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    let xray = m.row("xray").expect("resting on charlie opens its submenu");
    assert!((f32::from(xray.top() - charlie.top())).abs() <= 1.5, "the submenu's first row levels with charlie: {xray:?} {charlie:?}");
    // shadcn's `sideOffset=0` off a row `p-1` inside its menu: the submenu overlaps the menu by that
    assert!(xray.left() >= charlie.right() - px(OVERLAP), "on the right of the menu: {xray:?} {charlie:?}");
}

/// 04660204: a submenu that would leave the window opens on the menu's other side.
fn menu_submenu_flips<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open(cx, MENU_WINDOW - 240.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    let xray = m.row("xray").expect("resting on charlie opens its submenu");
    assert!(xray.right() <= charlie.left() + px(OVERLAP), "no room on the right: on the left: {xray:?} {charlie:?}");
    assert!(xray.left() >= px(0.), "inside the window");
}

/// 23949f7d (safePolygon): on the way to the open submenu the pointer may cross `delta`, which
/// neither takes over nor shuts it; resting on `delta` short of the submenu does.
fn menu_submenu_survives_the_way_to_it<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open(cx, 40.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    let xray = m.row("xray").expect("the submenu opened");
    let delta = m.row("delta").expect("delta is drawn");
    // from charlie's right half, down and right inside safePolygon's triangle (from where the pointer
    // leaves charlie to the submenu's near edge) to the submenu's lower part: most of the way over
    // delta, 20ms a step (under safePolygon's 40ms rest), about 300ms on it (past the 100ms hover delay)
    let a = point(charlie.left() + charlie.size.width * 0.72, charlie.center().y + px(9.));
    let b = point(xray.left() + px(2.), delta.center().y + px(10.));
    let mut over_delta = 0;
    for i in 1..=20 {
        let t = i as f32 / 20.;
        let p = point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        if delta.contains(&p) && !xray.union(&m.row("yankee").unwrap_or(xray)).contains(&p) { over_delta += 1; }
        // a slow machine (CI's Linux) takes real time between moves: only the test's clock counts
        std::thread::sleep(std::time::Duration::from_millis(45));
        m.move_to(p);
        m.rest(20);
    }
    assert!(over_delta * 20 > 150, "the way spends long enough over delta to matter: {over_delta} steps");
    assert!(m.row("xray").is_some(), "crossing the way keeps the submenu: {xray:?}");
    let yankee = m.row("yankee").expect("still there");
    m.click(mid(yankee));
    assert_eq!(m.clicked(), ["yankee"]);
    // open again, then go straight down onto delta and rest there: delta takes over
    let mut m = M::open(cx, 40.);
    let charlie = m.row("charlie").expect("charlie is drawn");
    m.move_to(mid(charlie));
    m.rest(300);
    assert!(m.row("xray").is_some());
    let delta = m.row("delta").expect("delta is drawn");
    m.move_to(point(delta.left() + px(8.), delta.center().y));
    m.rest(1000);
    assert!(m.row("xray").is_none(), "resting on a sibling away from the submenu shuts it");
}

/// #803: the wheel scrolls a menu with the pointer over a disabled row.
fn menu_wheel_over_disabled_row<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open_long(cx);
    let off = m.row("long_1").expect("the disabled row is drawn");
    let before = m.row("long_0").expect("the first row is drawn").top();
    m.move_to(mid(off));
    m.wheel(mid(off), -60.);
    let after = m.row("long_0").map_or(px(-1e6), |b| b.top());
    assert!(after < before - px(20.), "the menu scrolled under the wheel: {before:?} → {after:?}");
}

/// 46a2d45c (Base UI's modal menu): a press outside the menu closes it and goes no further; what
/// is under the pointer neither lights up nor takes the press.
fn menu_is_modal<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open(cx, 300.);
    let at = point(px(80.), px(36.));
    m.move_to(at);
    assert_eq!(m.under(), (false, false, true), "under an open menu nothing lights up");
    m.click(at);
    // the menu gone, the button under the resting pointer may light: only the press must not reach it
    let (clicked, _, open) = m.under();
    assert_eq!((clicked, open), (false, false), "a press outside only closes the menu");
}

/// 92d3e5ff (shadcn's w-56): a menu keeps the fixed width it is given (`menu_w`: 224 / 256 / 288),
/// not its longest label's, nor a width of the library's own: rows of short labels span all of it.
fn menu_keeps_its_width<M: MenuDriver>(cx: &mut TestAppContext) {
    let mut m = M::open(cx, 100.);
    let (a, d) = (m.row("alpha").expect("alpha is drawn"), m.row("delta").expect("delta is drawn"));
    assert_eq!(a.size.width, d.size.width, "every row spans the menu");
    let w = f32::from(a.size.width);
    assert!((224. - 2. * 4. - 2.0..=224.).contains(&w), "a menu of short labels is still 224 wide (row {w})");
}

macro_rules! menu_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::{TestAppContext, menu_disabled_row_is_inert, menu_submenu_opens_beside_its_row, menu_submenu_flips, menu_submenu_survives_the_way_to_it, menu_wheel_over_disabled_row};
            #[gpui::test] fn is_modal(cx: &mut TestAppContext) { super::menu_is_modal::<$driver>(cx) }
            #[gpui::test] fn keeps_its_width(cx: &mut TestAppContext) { super::menu_keeps_its_width::<$driver>(cx) }
            #[gpui::test] fn wheel_over_disabled_row(cx: &mut TestAppContext) { menu_wheel_over_disabled_row::<$driver>(cx) }
            #[gpui::test] fn disabled_row_is_inert(cx: &mut TestAppContext) { menu_disabled_row_is_inert::<$driver>(cx) }
            #[gpui::test] fn submenu_opens_beside_its_row(cx: &mut TestAppContext) { menu_submenu_opens_beside_its_row::<$driver>(cx) }
            #[gpui::test] fn submenu_flips(cx: &mut TestAppContext) { menu_submenu_flips::<$driver>(cx) }
            #[gpui::test] fn submenu_survives_the_way_to_it(cx: &mut TestAppContext) { menu_submenu_survives_the_way_to_it::<$driver>(cx) }
        }
    };
}

// ---- our own menu (`design::menu`) ----

struct MenuHost { left: f32, sub: bool, clicked: Vec<String>, long: Option<ScrollHandle>, shut: bool, under: (bool, bool) }
const LONG: [&str; 12] = ["long_0", "long_1", "long_2", "long_3", "long_4", "long_5", "long_6", "long_7", "long_8", "long_9", "long_10", "long_11"];
impl Render for MenuHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use super::{MenuItem, Popover, beside_row, painted_row, record_row, sub_hover};
        fn row(label: &'static str, cx: &mut Context<MenuHost>) -> MenuItem { MenuItem::new(label).label(label).child(record_row(label))
            .on_click(cx.listener(move |h, _, _, cx| { h.clicked.push(label.into()); cx.notify(); })) }
        fn shut(cx: &mut Context<MenuHost>) -> impl Fn(&bool, &mut Window, &mut App) + 'static { sub_hover(cx.listener(|h: &mut MenuHost, on: &bool, _, cx| if *on && h.sub { h.sub = false; cx.notify(); })) }
        if let Some(h) = self.long.clone() {
            let menu = LONG.iter().enumerate().fold(Popover::new("contract-long").menu().w(px(super::menu_w::SM)).fit(200.).scroll(&h),
                |m, (i, l)| m.child(row(l, cx).disabled(i == 1)));
            return div().size_full().child(div().absolute().top(px(20.)).left(px(40.)).child(menu));
        }
        let button = div().id("under").absolute().top(px(20.)).left(px(20.)).w(px(120.)).h(px(32.))
            .on_hover(cx.listener(|h, on: &bool, _, cx| { if *on { h.under.1 = true; cx.notify(); } }))
            .on_click(cx.listener(|h, _, _, cx| { h.under.0 = true; cx.notify(); }));
        if self.shut { return div().size_full().child(button) }
        let me = cx.entity().downgrade();
        let menu = Popover::new("contract-menu").menu().w(px(super::menu_w::SM))
            .modal(move |_, cx| { let _ = me.update(cx, |h, cx| { h.shut = true; cx.notify(); }); })
            .child(row("alpha", cx).on_hover(shut(cx)))
            .child(row("bravo", cx).disabled(true).on_hover(shut(cx)))
            .child(MenuItem::new("charlie").label("charlie").child(record_row("charlie")).submenu(true).open(self.sub)
                .on_hover(sub_hover(cx.listener(|h: &mut Self, on: &bool, _, cx| if *on && !h.sub { h.sub = true; cx.notify(); }))))
            .child(row("delta", cx).on_hover(shut(cx)));
        let sub = self.sub.then(|| painted_row("charlie")).flatten().map(|r| deferred(beside_row(r, false).child(
            Popover::new("contract-sub").menu().submenu().w(px(super::menu_w::SM)).child(row("xray", cx)).child(row("yankee", cx)),
        )).with_priority(crate::design::layer::MENU));
        div().size_full().child(button).child(div().absolute().top(px(60.)).left(px(self.left)).child(menu)).children(sub)
    }
}

pub(crate) struct OurMenu { cx: VisualTestContext, host: Entity<MenuHost> }

impl MenuDriver for OurMenu {
    fn open(cx: &mut TestAppContext, left: f32) -> Self {
        let (host, vcx) = window_view(cx, move |_, _| MenuHost { left, sub: false, clicked: vec![], long: None, shut: false, under: (false, false) });
        let mut vcx = vcx.clone();
        vcx.simulate_window_resize(vcx.window_handle(), size(px(MENU_WINDOW), px(600.)));
        vcx.update(|window, cx| { super::menu::set_viewport(window); window.refresh(); let _ = cx; });
        vcx.run_until_parked();
        let mut m = OurMenu { cx: vcx, host };
        // past the menu's entrance (it slides in 8pt): rows are read where they settle
        m.rest(MENU_SETTLE);
        m
    }
    fn row(&mut self, label: &str) -> Option<Bounds<Pixels>> {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        let key: &'static str = match label { "alpha" => "alpha", "bravo" => "bravo", "charlie" => "charlie", "delta" => "delta", "xray" => "xray", "yankee" => "yankee",
            l => LONG.iter().find(|x| **x == l)? };
        let host = self.host.clone();
        let drawn = match key { "xray" | "yankee" => self.cx.update(|_, cx| host.read(cx).sub), _ => true };
        drawn.then(|| super::painted_row(key)).flatten()
    }
    fn move_to(&mut self, p: Point<Pixels>) { self.cx.simulate_mouse_move(p, None, Modifiers::default()); self.cx.run_until_parked(); }
    fn click(&mut self, p: Point<Pixels>) { self.cx.simulate_click(p, Modifiers::default()); self.cx.run_until_parked(); }
    fn rest(&mut self, ms: u64) { frames(&mut self.cx, ms) }
    fn wheel(&mut self, p: Point<Pixels>, dy: f32) {
        self.cx.simulate_event(ScrollEvent { position: p, delta: ScrollDelta::Pixels(point(px(0.), px(dy))), ..Default::default() });
        self.cx.run_until_parked();
    }
    fn under(&mut self) -> (bool, bool, bool) { let host = self.host.clone(); self.cx.update(|_, cx| { let h = host.read(cx); (h.under.0, h.under.1, !h.shut) }) }
    fn open_long(cx: &mut TestAppContext) -> Self {
        let mut m = Self::open(cx, 40.);
        let host = m.host.clone();
        m.cx.update(|_, cx| host.update(cx, |h, cx| { h.long = Some(ScrollHandle::new()); cx.notify(); }));
        m.rest(16);
        m
    }
    fn clicked(&mut self) -> Vec<String> { let host = self.host.clone(); self.cx.update(|_, cx| host.read(cx).clicked.clone()) }
}

menu_contract!(menu_ours, super::OurMenu);

// ---- dialogs ----

/// A button, and over it (`open`) a dialog on its scrim.
pub(crate) trait DialogDriver: Sized {
    fn open(cx: &mut TestAppContext) -> Self;
    /// Where the button under the dialog is.
    fn button(&mut self) -> Bounds<Pixels>;
    fn move_to(&mut self, p: Point<Pixels>);
    fn click(&mut self, p: Point<Pixels>);
    /// Whether the button under the dialog was clicked, and whether it is lit (hovered).
    fn button_state(&mut self) -> (bool, bool);
    /// The dialog closed, the keyboard on the button under it (as on what opened it); `open_again`
    /// opens it from there.
    fn close_from_keyboard(&mut self);
    fn open_again(&mut self);
    fn key(&mut self, k: &'static str);
    /// Whether the dialog is open, what has the keyboard (`Focus`), and which of its buttons ran.
    fn is_open(&mut self) -> bool;
    fn focused(&mut self) -> Focus;
    fn answer(&mut self) -> Option<&'static str>;
}

/// Where a dialog's driver finds the keyboard: the button under it, the dialog's cancel or action
/// button, the dialog itself, nothing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Focus { Under, Cancel, Action, Dialog, None }

/// shadcn (Radix / Base UI's focus scope): opening, the keyboard goes to the dialog's marked
/// button; Tab and ⇧Tab go round its buttons and never out; Esc closes it and the keyboard goes back
/// to where it was.
fn dialog_keeps_the_keyboard<D: DialogDriver>(cx: &mut TestAppContext) {
    let mut d = D::open(cx);
    d.close_from_keyboard();
    assert!(!d.is_open());
    assert_eq!(d.focused(), Focus::Under);
    d.open_again();
    assert_eq!(d.focused(), Focus::Action, "opening: on the marked button");
    for _ in 0..3 { d.key("tab"); assert!(matches!(d.focused(), Focus::Cancel | Focus::Action), "Tab stays inside: {:?}", d.focused()); }
    for _ in 0..3 { d.key("shift-tab"); assert!(matches!(d.focused(), Focus::Cancel | Focus::Action), "⇧Tab stays inside: {:?}", d.focused()); }
    d.key("escape");
    assert!(!d.is_open(), "Esc closes it");
    assert_eq!(d.answer(), Some("cancel"), "Esc is cancel");
    assert_eq!(d.focused(), Focus::Under, "the keyboard goes back");
}

/// `Dialog::keys`: ↩ runs the dialog's action, unless the keyboard is on another button, which it
/// clicks.
fn dialog_enter_runs_the_focused_button<D: DialogDriver>(cx: &mut TestAppContext) {
    let mut d = D::open(cx);
    d.close_from_keyboard();
    d.open_again();
    d.key("enter");
    assert_eq!((d.is_open(), d.answer()), (false, Some("action")), "↩ on the marked button: the action");
    d.open_again();
    while d.focused() != Focus::Cancel { d.key("tab"); }
    d.key("enter");
    assert_eq!((d.is_open(), d.answer()), (false, Some("cancel")), "↩ on cancel: cancel");
}

/// #472: the scrim takes the pointer: nothing behind a dialog lights up or takes a click.
fn dialog_scrim_takes_the_pointer<D: DialogDriver>(cx: &mut TestAppContext) {
    let mut d = D::open(cx);
    let b = d.button();
    d.move_to(b.center());
    d.click(b.center());
    assert_eq!(d.button_state(), (false, false), "behind the scrim: neither clicked nor lit");
}

macro_rules! dialog_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::{TestAppContext, dialog_scrim_takes_the_pointer, dialog_keeps_the_keyboard, dialog_enter_runs_the_focused_button};
            #[gpui::test] fn scrim_takes_the_pointer(cx: &mut TestAppContext) { dialog_scrim_takes_the_pointer::<$driver>(cx) }
            #[gpui::test] fn keeps_the_keyboard(cx: &mut TestAppContext) { dialog_keeps_the_keyboard::<$driver>(cx) }
            #[gpui::test] fn enter_runs_the_focused_button(cx: &mut TestAppContext) { dialog_enter_runs_the_focused_button::<$driver>(cx) }
        }
    };
}

// ---- our own dialog (`design::dialog`) ----

/// The dialog's two buttons are plain tab stops in a `Button` key context (as `Button`'s), so the
/// driver knows which has the keyboard.
struct DialogHost { clicked: bool, hovered: bool, at: Option<Bounds<Pixels>>, open: bool, answer: Option<&'static str>, under: FocusHandle, scope: super::dialog::DialogFocus, cancel: FocusHandle, action: FocusHandle }
impl DialogHost {
    fn close(&mut self, answer: &'static str, cx: &mut Context<Self>) { self.open = false; self.answer = Some(answer); cx.notify(); }
}
impl Render for DialogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        self.scope.sync(self.open, window, cx);
        let button = div().id("under").track_focus(&self.under).absolute().top(px(20.)).left(px(20.)).w(px(120.)).h(px(32.))
            .on_hover(cx.listener(|h, on: &bool, _, cx| { if *on { h.hovered = true; cx.notify(); } }))
            .on_click(cx.listener(|h, _, _, cx| { h.clicked = true; cx.notify(); }))
            .child(canvas(move |b, _, cx| { let _ = me.update(cx, |h, _| h.at = Some(b)); }, |_, _, _, _| {}).absolute().inset_0());
        let (esc, ent) = (cx.entity().downgrade(), cx.entity().downgrade());
        let dialog = self.open.then(|| super::dialog::scrim().child(super::dialog::Dialog::alert("contract-dialog").title("Delete?")
            .keys(&self.scope, move |_, cx| { let _ = esc.update(cx, |h, cx| h.close("cancel", cx)); }, Some(move |_: &mut Window, cx: &mut App| { let _ = ent.update(cx, |h, cx| h.close("action", cx)); }))
            .footer(div().flex().gap(px(8.))
                .child(div().id("cancel").key_context("Button").track_focus(&self.cancel).w(px(80.)).h(px(32.)).on_click(cx.listener(|h, _, _, cx| h.close("cancel", cx))))
                .child(div().id("action").key_context("Button").track_focus(&self.action).w(px(80.)).h(px(32.)).on_click(cx.listener(|h, _, _, cx| h.close("action", cx)))))));
        if self.open { super::focus::autofocus(&self.action); }
        super::focus::root(div().id("dialog-host").size_full().child(button).children(dialog))
    }
}

pub(crate) struct OurDialog { cx: VisualTestContext, host: Entity<DialogHost> }
impl OurDialog {
    fn settle(&mut self) { self.cx.run_until_parked(); frames(&mut self.cx, 50); }
}
impl DialogDriver for OurDialog {
    fn open(cx: &mut TestAppContext) -> Self {
        let (host, vcx) = window_view(cx, |_, cx| DialogHost { clicked: false, hovered: false, at: None, open: true, answer: None, under: cx.focus_handle().tab_stop(true), scope: super::dialog::DialogFocus::new(cx), cancel: cx.focus_handle().tab_stop(true), action: cx.focus_handle().tab_stop(true) });
        let mut vcx = vcx.clone();
        vcx.simulate_window_resize(vcx.window_handle(), size(px(800.), px(600.)));
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        OurDialog { cx: vcx, host }
    }
    fn button(&mut self) -> Bounds<Pixels> { let host = self.host.clone(); self.cx.update(|_, cx| host.read(cx).at).expect("the button is drawn") }
    fn move_to(&mut self, p: Point<Pixels>) { self.cx.simulate_mouse_move(p, None, Modifiers::default()); self.cx.run_until_parked(); }
    fn click(&mut self, p: Point<Pixels>) { self.cx.simulate_click(p, Modifiers::default()); self.cx.run_until_parked(); }
    fn button_state(&mut self) -> (bool, bool) { let host = self.host.clone(); self.cx.update(|_, cx| { let h = host.read(cx); (h.clicked, h.hovered) }) }
    fn close_from_keyboard(&mut self) {
        let host = self.host.clone();
        self.cx.update(|window, cx| host.update(cx, |h, cx| { h.open = false; h.answer = None; window.focus(&h.under, cx); cx.notify(); }));
        self.settle();
    }
    fn open_again(&mut self) {
        let host = self.host.clone();
        self.cx.update(|_, cx| host.update(cx, |h, cx| { h.open = true; h.answer = None; cx.notify(); }));
        self.settle();
    }
    /// Pressed and let go: GPUI clicks a focused control as the key comes up.
    fn key(&mut self, k: &'static str) {
        self.cx.simulate_keystrokes(k);
        let keystroke = Keystroke::parse(k).expect("a key");
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }
    fn is_open(&mut self) -> bool { let host = self.host.clone(); self.cx.update(|_, cx| host.read(cx).open) }
    fn answer(&mut self) -> Option<&'static str> { let host = self.host.clone(); self.cx.update(|_, cx| host.read(cx).answer) }
    fn focused(&mut self) -> Focus {
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            let h = host.read(cx);
            if h.under.is_focused(window) { return Focus::Under }
            if h.action.is_focused(window) { return Focus::Action }
            if h.cancel.is_focused(window) { return Focus::Cancel }
            if window.focused(cx).is_none() { Focus::None } else { Focus::Dialog }
        })
    }
}

dialog_contract!(dialog_ours, super::OurDialog);

/// A window showing the view `build` makes, under GPUI Kit's root as every window of the app is
/// (`design::kit::open`).
fn window_view<V: Render + 'static>(cx: &mut TestAppContext, build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> (Entity<V>, VisualTestContext) {
    super::kit::test_window(cx, move |window, cx| cx.new(|cx| build(window, cx)))
}

/// `ms` of the test's clock a frame (16ms) at a time, each frame drawn: what opens on the way (a
/// submenu, a tooltip) is born on time and its entrance runs as on screen.
fn frames(cx: &mut VisualTestContext, ms: u64) {
    let mut left = ms;
    loop {
        let step = left.min(16);
        cx.executor().advance_clock(std::time::Duration::from_millis(step));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        if left <= 16 { break }
        left -= 16;
    }
}

// ---- tooltips ----

/// A button with a tooltip, in a window of its own (600 × 400), its top left at `at`.
pub(crate) trait TooltipDriver: Sized {
    fn open(cx: &mut TestAppContext, at: Point<Pixels>) -> Self;
    fn trigger(&mut self) -> Bounds<Pixels>;
    fn move_to(&mut self, p: Point<Pixels>);
    fn press(&mut self, p: Point<Pixels>);
    fn rest(&mut self, ms: u64);
    /// Tab (⇧Tab with `back`) from the keyboard: the focus to the next stop (the trigger, then a
    /// plain stop after it).
    fn tab(&mut self, back: bool);
    /// The bubble on screen, where it is painted.
    fn bubble(&mut self) -> Option<Bounds<Pixels>>;
    fn shown(&mut self) -> bool { self.bubble().is_some() }
}

const TIP_WINDOW: (f32, f32) = (600., 400.);

/// 6df22320 (Radix, Base UI): a pressed trigger's tooltip stays hidden until the pointer leaves
/// it — no label over the menu the press opened — and shows again on the next visit.
fn tooltip_hides_after_a_press<T: TooltipDriver>(cx: &mut TestAppContext) {
    let mut t = T::open(cx, point(px(40.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(1500);
    assert!(t.shown(), "resting on the trigger shows its tooltip");
    t.press(b.center());
    t.rest(1500);
    assert!(!t.shown(), "after a press, with the pointer still on it, it stays hidden");
    t.move_to(b.center() + point(px(1.), px(0.)));
    t.rest(1500);
    assert!(!t.shown(), "moving on the trigger doesn't bring it back");
    t.move_to(point(b.right() + px(60.), b.center().y));
    t.rest(300);
    t.move_to(b.center());
    t.rest(1500);
    assert!(t.shown(), "left and come back: it shows again");
}

/// shadcn's `TooltipProvider` `delayDuration = 0`: the bubble is there as soon as the pointer is;
/// it goes when the pointer does.
fn tooltip_comes_and_goes_with_the_pointer<T: TooltipDriver>(cx: &mut TestAppContext) {
    let mut t = T::open(cx, point(px(40.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(50);
    assert!(t.shown(), "no delay before it shows");
    t.move_to(point(b.right() + px(200.), b.bottom() + px(200.)));
    t.rest(500);
    assert!(!t.shown(), "away from the trigger it goes");
}

/// 0d84cd58 (Base UI): a trigger the keyboard's ring reaches (Tab) shows its tooltip, the pointer elsewhere;
/// the ring going on takes it away.
fn tooltip_follows_the_ring<T: TooltipDriver>(cx: &mut TestAppContext) {
    let mut t = T::open(cx, point(px(200.), px(40.)));
    let b = t.trigger();
    t.move_to(point(px(10.), px(TIP_WINDOW.1 - 10.)));
    t.rest(100);
    assert!(!t.shown(), "nothing hovered, nothing focused: no tooltip");
    t.tab(false);
    t.rest(300);
    let tip = t.bubble().expect("Tab onto the trigger shows its tooltip");
    assert!(tip.top() >= b.bottom(), "below its trigger: {tip:?} {b:?}");
    t.tab(false);
    t.rest(300);
    assert!(!t.shown(), "Tab on past it: gone");
    t.tab(true);
    t.rest(300);
    assert!(t.shown(), "⇧Tab back: shown again");
}

/// The chrome's tooltip (`TipExt::tip`): below its trigger, centred on it, `sideOffset` 4 off it
/// (the arrow in between); where there is no room below, above.
fn tooltip_sits_below_and_flips<T: TooltipDriver>(cx: &mut TestAppContext) {
    let mut t = T::open(cx, point(px(200.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(300);
    let tip = t.bubble().expect("shown");
    let gap = f32::from(tip.top() - b.bottom());
    assert!((2. ..=8.).contains(&gap), "below the trigger, about 4pt off: {gap} ({tip:?} {b:?})");
    assert!(f32::from(tip.center().x - b.center().x).abs() <= 1.5, "centred on it: {tip:?} {b:?}");
    let mut t = T::open(cx, point(px(200.), px(TIP_WINDOW.1 - 40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(300);
    let tip = t.bubble().expect("shown");
    let gap = f32::from(b.top() - tip.bottom());
    assert!((2. ..=8.).contains(&gap), "no room below: above, about 4pt off: {gap} ({tip:?} {b:?})");
    assert!(tip.bottom() <= px(TIP_WINDOW.1) && tip.top() >= px(0.), "inside the window");
}

macro_rules! tooltip_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::TestAppContext;
            #[gpui::test] fn hides_after_a_press(cx: &mut TestAppContext) { super::tooltip_hides_after_a_press::<$driver>(cx) }
            #[gpui::test] fn comes_and_goes_with_the_pointer(cx: &mut TestAppContext) { super::tooltip_comes_and_goes_with_the_pointer::<$driver>(cx) }
            #[gpui::test] fn sits_below_and_flips(cx: &mut TestAppContext) { super::tooltip_sits_below_and_flips::<$driver>(cx) }
            #[gpui::test] fn follows_the_ring(cx: &mut TestAppContext) { super::tooltip_follows_the_ring::<$driver>(cx) }
        }
    };
}

// ---- our own tooltip (`ui::TipExt`) ----

/// A trigger at `.0` and a plain stop after it, under the window's focus root (`.2`, focused first).
struct TipHost(Point<Pixels>, std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>, FocusHandle);
impl Render for TipHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::design::tooltip::TipExt;
        let at = self.1.clone();
        let trigger = div().id("trigger").absolute().left(self.0.x).top(self.0.y).w(px(32.)).h(px(32.)).on_click(|_, _, _| {})
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0());
        let trigger = crate::design::focus::control(trigger, 4., false, false, window, cx).tip("Rename", None);
        let next = crate::design::focus::control(div().id("next").absolute().left(px(10.)).top(px(180.)).w(px(32.)).h(px(32.)).on_click(|_, _, _| {}), 4., false, false, window, cx);
        crate::design::focus::root(div().id("tip-host").track_focus(&self.2).size_full().child(trigger).child(next))
    }
}

pub(crate) struct OurTooltip { host: Entity<TipHost>, cx: VisualTestContext, at: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> }
impl TooltipDriver for OurTooltip {
    fn open(cx: &mut TestAppContext, p: Point<Pixels>) -> Self {
        let at = std::rc::Rc::new(std::cell::Cell::new(None));
        let (v, vcx) = { let at = at.clone(); window_view(cx, move |_, cx| TipHost(p, at, cx.focus_handle())) };
        let mut vcx = vcx.clone();
        vcx.simulate_window_resize(vcx.window_handle(), size(px(TIP_WINDOW.0), px(TIP_WINDOW.1)));
        let host = v.read_with(&vcx, |h, _| h.2.clone());
        vcx.update(|window, cx| window.focus(&host, cx));
        vcx.run_until_parked();
        let mut t = OurTooltip { host: v, cx: vcx, at };
        t.rest(16);
        t
    }
    fn trigger(&mut self) -> Bounds<Pixels> { self.at.get().expect("the trigger is drawn") }
    fn move_to(&mut self, p: Point<Pixels>) { self.cx.simulate_mouse_move(p, None, Modifiers::default()); self.cx.run_until_parked(); }
    fn press(&mut self, p: Point<Pixels>) { self.cx.simulate_click(p, Modifiers::default()); self.cx.run_until_parked(); }
    fn rest(&mut self, ms: u64) { frames(&mut self.cx, ms) }
    fn tab(&mut self, back: bool) { self.cx.simulate_keystrokes(if back { "shift-tab" } else { "tab" }); self.cx.run_until_parked(); }
    fn bubble(&mut self) -> Option<Bounds<Pixels>> {
        crate::design::tooltip::TIP_AT.set(None);
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        crate::design::tooltip::TIP_AT.get()
    }
}

tooltip_contract!(tooltip_ours, super::OurTooltip);

/// A trigger that listens for the pointer itself: its tooltip shows and its own listener hears.
/// (One listener an element: two stopped a debug build, and a release build lost the first.)
struct TipAndHover(bool);
impl Render for TipAndHover {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::design::tooltip::TipExt;
        div().size_full().child(div().id("both").absolute().left(px(100.)).top(px(100.)).size(px(30.)).tip("Both", None)
            .on_hover(cx.listener(|t, on: &bool, _, _| t.0 = *on)))
    }
}

#[gpui::test]
fn a_tooltip_leaves_the_triggers_own_hover_listener(cx: &mut TestAppContext) {
    let (host, vcx) = window_view(cx, |_, _| TipAndHover(false));
    let mut vcx = vcx.clone();
    vcx.simulate_window_resize(vcx.window_handle(), size(px(600.), px(400.)));
    vcx.run_until_parked();
    frames(&mut vcx, 16);
    let at = |p, vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_move(p, None, Modifiers::default());
        vcx.run_until_parked();
        frames(vcx, 1500);
        crate::design::tooltip::TIP_AT.set(None);
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        (vcx.update(|_, cx| host.read(cx).0), crate::design::tooltip::TIP_AT.get().is_some())
    };
    assert_eq!(at(point(px(115.), px(115.)), &mut vcx), (true, true));
    assert_eq!(at(point(px(400.), px(300.)), &mut vcx), (false, false));
}

/// Folder cards lift their buttons while the pointer is still over them.
#[gpui::test]
fn tooltip_leaves_a_moving_trigger(cx: &mut TestAppContext) {
    let mut t = OurTooltip::open(cx, point(px(40.), px(40.)));
    let b = t.trigger();
    t.move_to(b.center());
    t.rest(50);
    assert!(t.shown());
    t.host.update(&mut t.cx, |h, cx| { h.0.y -= px(5.); cx.notify(); });
    t.rest(50);
    assert_eq!(t.trigger().top(), b.top() - px(5.));
    assert!(t.shown());
    t.move_to(b.bottom_right() + point(px(50.), px(50.)));
    t.rest(16);
    assert!(!t.shown(), "leaving the lifted button dismisses its tooltip");
}

// ---- buttons ----

/// A button with a tooltip, enabled or disabled, in a window of its own.
pub(crate) trait ButtonDriver: Sized {
    fn open(cx: &mut TestAppContext, disabled: bool) -> Self;
    fn bounds(&mut self) -> Bounds<Pixels>;
    fn move_to(&mut self, p: Point<Pixels>);
    fn click(&mut self, p: Point<Pixels>);
    fn rest(&mut self, ms: u64);
    fn clicks(&mut self) -> usize;
    /// Whether a tooltip is on screen.
    fn shown(&mut self) -> bool;
}

/// 80c51ea9 (`disabled:pointer-events-none`): a disabled button takes no click and shows no
/// tooltip; the same button enabled does both.
fn button_disabled_is_inert<B: ButtonDriver>(cx: &mut TestAppContext) {
    for disabled in [true, false] {
        let mut b = B::open(cx, disabled);
        let at = b.bounds().center();
        b.move_to(at);
        b.rest(1500);
        assert_eq!(b.shown(), !disabled, "disabled: {disabled}: a tooltip after resting on it");
        b.click(at);
        assert_eq!(b.clicks(), usize::from(!disabled), "disabled: {disabled}: clicks taken");
    }
}

macro_rules! button_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::TestAppContext;
            #[gpui::test] fn disabled_is_inert(cx: &mut TestAppContext) { super::button_disabled_is_inert::<$driver>(cx) }
        }
    };
}

// ---- our own button (`design::Button`) ----

struct ButtonHost { disabled: bool, clicks: usize, at: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> }
impl Render for ButtonHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::design::tooltip::TipExt;
        let at = self.at.clone();
        let button = super::Button::ghost("contract-button").icon("undo").disabled(self.disabled)
            .on_click(cx.listener(|h: &mut Self, _, _, cx| { h.clicks += 1; cx.notify(); })).tip("Undo", None);
        div().size_full().child(div().absolute().top(px(40.)).left(px(40.)).child(button)
            .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0()))
    }
}

pub(crate) struct OurButton { cx: VisualTestContext, host: Entity<ButtonHost> }
impl ButtonDriver for OurButton {
    fn open(cx: &mut TestAppContext, disabled: bool) -> Self {
        let (host, vcx) = window_view(cx, move |_, _| ButtonHost { disabled, clicks: 0, at: Default::default() });
        let vcx = vcx.clone();
        vcx.simulate_window_resize(vcx.window_handle(), size(px(600.), px(400.)));
        vcx.run_until_parked();
        let mut b = OurButton { cx: vcx, host };
        b.rest(16);
        b
    }
    fn bounds(&mut self) -> Bounds<Pixels> { let host = self.host.clone(); self.cx.update(|_, cx| host.read(cx).at.get()).expect("the button is drawn") }
    fn move_to(&mut self, p: Point<Pixels>) { self.cx.simulate_mouse_move(p, None, Modifiers::default()); self.cx.run_until_parked(); }
    fn click(&mut self, p: Point<Pixels>) { self.cx.simulate_click(p, Modifiers::default()); self.cx.run_until_parked(); }
    fn rest(&mut self, ms: u64) { frames(&mut self.cx, ms) }
    fn clicks(&mut self) -> usize { let host = self.host.clone(); self.cx.update(|_, cx| host.read(cx).clicks) }
    fn shown(&mut self) -> bool {
        crate::design::tooltip::TIP_AT.set(None);
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
        crate::design::tooltip::TIP_AT.get().is_some()
    }
}

button_contract!(button_ours, super::OurButton);

// ---- scrollbars ----

/// A box 220×160 of 30 rows 24 tall, under its scrollbar, the pointer over it.
pub(crate) trait ScrollDriver: Sized {
    fn open(cx: &mut TestAppContext) -> Self;
    fn area(&mut self) -> Bounds<Pixels>;
    fn move_to(&mut self, p: Point<Pixels>);
    /// The button down at `p`, not moved, not let go.
    fn down(&mut self, p: Point<Pixels>);
    /// Moved to `p` with the button held.
    fn drag_to(&mut self, p: Point<Pixels>);
    /// The button up at `p`.
    fn up(&mut self, p: Point<Pixels>);
    /// The wheel turned `dy` down over `p`.
    fn wheel(&mut self, p: Point<Pixels>, dy: f32);
    /// How far the box is scrolled (0 at the top, growing down).
    fn scrolled(&mut self) -> f32;
}

/// 6ca9e962: a press on the track, below the thumb, scrolls there at once — before the pointer moves.
fn scrollbar_track_press_jumps<S: ScrollDriver>(cx: &mut TestAppContext) {
    let mut s = S::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.bottom() - px(12.));
    s.move_to(p);
    assert_eq!(s.scrolled(), 0.);
    s.down(p);
    assert!(s.scrolled() > 200., "the press itself scrolls towards the end: {}", s.scrolled());
}

/// The thumb follows the pointer that holds it, from where it was taken (30 rows of 24 in a box 160
/// tall: the thumb about 35 of its 158), back to the top and no further; let go, the pointer moves alone.
fn scrollbar_thumb_follows<S: ScrollDriver>(cx: &mut TestAppContext) {
    let mut s = S::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.top() + px(10.));
    s.move_to(p);
    s.down(p);
    assert_eq!(s.scrolled(), 0., "a press on the thumb doesn't move it");
    s.drag_to(p + point(px(0.), px(40.)));
    let down = s.scrolled();
    // the content moves as far beyond the thumb as the content is longer than the track
    assert!(down > 150. && down < 220., "held, the thumb follows: {down}");
    s.drag_to(p - point(px(0.), px(30.)));
    assert_eq!(s.scrolled(), 0., "back past the top: at the top");
    s.drag_to(p + point(px(0.), px(20.)));
    s.up(p + point(px(0.), px(20.)));
    let at = s.scrolled();
    s.move_to(p + point(px(0.), px(80.)));
    assert_eq!(s.scrolled(), at, "let go, the pointer moves alone");
}

/// After a press on the track the thumb, centred under the pointer, follows it until the button
/// goes up (6ca9e962: the press, then the pointer, as one gesture).
fn scrollbar_track_press_then_follows<S: ScrollDriver>(cx: &mut TestAppContext) {
    let mut s = S::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.bottom() - px(12.));
    s.move_to(p);
    s.down(p);
    let end = s.scrolled();
    s.drag_to(point(p.x, a.top() + px(80.)));
    let mid = s.scrolled();
    assert!(mid < end - 100. && mid > 100., "it follows the pointer up: {end} → {mid}");
    s.up(point(p.x, a.top() + px(80.)));
}

/// The wheel over the bar scrolls the box: the bar takes presses, not the wheel.
fn scrollbar_wheel_over_the_bar<S: ScrollDriver>(cx: &mut TestAppContext) {
    let mut s = S::open(cx);
    let a = s.area();
    let p = point(a.right() - px(5.), a.top() + px(80.));
    s.move_to(p);
    s.wheel(p, 60.);
    assert!(s.scrolled() > 30., "the wheel over the bar scrolls: {}", s.scrolled());
}

macro_rules! scroll_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::TestAppContext;
            #[gpui::test] fn track_press_jumps(cx: &mut TestAppContext) { super::scrollbar_track_press_jumps::<$driver>(cx) }
            #[gpui::test] fn thumb_follows(cx: &mut TestAppContext) { super::scrollbar_thumb_follows::<$driver>(cx) }
            #[gpui::test] fn track_press_then_follows(cx: &mut TestAppContext) { super::scrollbar_track_press_then_follows::<$driver>(cx) }
            #[gpui::test] fn wheel_over_the_bar(cx: &mut TestAppContext) { super::scrollbar_wheel_over_the_bar::<$driver>(cx) }
        }
    };
}

// ---- our own scrollbar (`design::scroll`) ----

struct ScrollHost(ScrollHandle, std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>);
impl Render for ScrollHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let at = self.1.clone();
        div().size_full().child(div().absolute().top(px(40.)).left(px(40.)).child(
            div().id("contract-scroll").relative().w(px(220.)).h(px(160.)).overflow_y_scroll().track_scroll(&self.0).flex().flex_col()
                .children((0..30usize).map(|i| div().flex_none().h(px(24.)).child(format!("row {i}"))))
                .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().w(px(220.)).h(px(160.)))
                .child(super::scroll::bar("contract-scroll", &self.0, 0.)),
        ))
    }
}

pub(crate) struct OurScroll { cx: VisualTestContext, handle: ScrollHandle, at: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> }
impl OurScroll {
    fn frame(&mut self) {
        self.cx.executor().advance_clock(std::time::Duration::from_millis(16));
        self.cx.run_until_parked();
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }
}
impl ScrollDriver for OurScroll {
    fn open(cx: &mut TestAppContext) -> Self {
        let (handle, at) = (ScrollHandle::new(), std::rc::Rc::new(std::cell::Cell::new(None)));
        let (_, vcx) = { let (h, a) = (handle.clone(), at.clone()); window_view(cx, move |_, _| ScrollHost(h, a)) };
        let mut s = OurScroll { cx: vcx.clone(), handle, at };
        s.frame();
        s.frame();
        s
    }
    fn area(&mut self) -> Bounds<Pixels> { self.at.get().expect("the box is drawn") }
    fn move_to(&mut self, p: Point<Pixels>) { self.cx.simulate_mouse_move(p, None, Modifiers::default()); self.frame(); self.frame(); }
    fn down(&mut self, p: Point<Pixels>) {
        self.cx.simulate_event(MouseDownEvent { position: p, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: 1, first_mouse: false });
        self.frame();
    }
    fn drag_to(&mut self, p: Point<Pixels>) { self.cx.simulate_mouse_move(p, Some(MouseButton::Left), Modifiers::default()); self.frame(); }
    fn up(&mut self, p: Point<Pixels>) {
        self.cx.simulate_event(MouseUpEvent { position: p, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: 1 });
        self.frame();
    }
    fn wheel(&mut self, p: Point<Pixels>, dy: f32) {
        self.cx.simulate_event(ScrollEvent { position: p, delta: ScrollDelta::Pixels(point(px(0.), px(-dy))), ..Default::default() });
        self.frame();
    }
    fn scrolled(&mut self) -> f32 { -f32::from(self.handle.offset().y) }
}

scroll_contract!(scroll_ours, super::OurScroll);

// ---- choice controls: a switch, a checkbox, a segmented choice, a slider ----

/// A window of a button (`before`, focused), then a settings switch (`rows::switch`), a checkbox
/// (`focusable(..).space_only()`), a segmented choice of three and a slider with keys (step 0.1),
/// one under another, under a form whose ↩ the checkbox leaves to it.
pub(crate) trait ChoiceDriver: Sized {
    fn open(cx: &mut TestAppContext) -> Self;
    /// Pressed and let go.
    fn key(&mut self, k: &'static str);
    fn click(&mut self, p: Point<Pixels>);
    /// Where the switch, the checkbox, the segments and the slider are drawn.
    fn switch(&mut self) -> Bounds<Pixels>;
    fn checkbox(&mut self) -> Bounds<Pixels>;
    fn segment(&mut self, i: usize) -> Bounds<Pixels>;
    /// The switch, the checkbox, the segment picked, the slider's value, the form's ↩ heard.
    fn state(&mut self) -> (bool, bool, usize, f32, usize);
    fn before(&mut self) -> bool;
}

/// A press clicks a switch, a checkbox and a segment without taking the keys (no ring after it).
fn choice_pointer<C: ChoiceDriver>(cx: &mut TestAppContext) {
    let mut c = C::open(cx);
    let at = c.switch().center();
    c.click(at);
    assert!(c.state().0, "a click turns the switch on");
    let at = c.checkbox().center();
    c.click(at);
    assert!(c.state().1, "a click ticks the checkbox");
    let at = c.segment(2).center();
    c.click(at);
    assert_eq!(c.state().2, 2, "a click picks the segment");
    assert!(c.before(), "a press takes no focus: the keys stay where they were");
}

/// The keys (Base UI): a switch takes space and ↩; a checkbox only space, its ↩ the form's; a
/// segmented choice is one tab stop on the picked segment, ← → move the focus, space / ↩ pick; a
/// slider's arrows move a step, ⇧ ten, Home and End to the ends.
fn choice_keys<C: ChoiceDriver>(cx: &mut TestAppContext) {
    let mut c = C::open(cx);
    c.key("tab");
    assert!(!c.before(), "Tab leaves the button");
    c.key("space");
    assert!(c.state().0, "space flips the switch");
    c.key("enter");
    assert!(!c.state().0, "↩ flips it back");
    assert_eq!(c.state().4, 0, "a switch's ↩ is its own");
    c.key("tab");
    c.key("enter");
    assert_eq!((c.state().1, c.state().4), (false, 1), "a checkbox leaves ↩ to the form");
    c.key("space");
    assert!(c.state().1, "space ticks the checkbox");
    c.key("tab");
    c.key("right");
    assert_eq!(c.state().2, 1, "the arrows move the focus, not the pick");
    c.key("space");
    assert_eq!(c.state().2, 2, "Tab landed on the picked segment; space picks the one with the focus");
    c.key("right");
    c.key("enter");
    assert_eq!(c.state().2, 0, "→ wraps round; ↩ picks");
    assert_eq!(c.state().4, 1, "a segment's ↩ is its own");
    c.key("tab");
    let v = |c: &mut C| (c.state().3 * 100.).round() as i32;
    c.key("right");
    assert_eq!(v(&mut c), 60, "→ a step");
    c.key("left");
    c.key("left");
    assert_eq!(v(&mut c), 40, "← a step");
    c.key("shift-right");
    assert_eq!(v(&mut c), 100, "⇧→ ten steps, kept in range");
    c.key("home");
    assert_eq!(v(&mut c), 0, "Home to the start");
    c.key("end");
    assert_eq!(v(&mut c), 100, "End to the end");
}

macro_rules! choice_contract {
    ($imp:ident, $driver:ty) => {
        mod $imp {
            use super::TestAppContext;
            #[gpui::test] fn pointer(cx: &mut TestAppContext) { super::choice_pointer::<$driver>(cx) }
            #[gpui::test] fn keys(cx: &mut TestAppContext) { super::choice_keys::<$driver>(cx) }
        }
    };
}

// ---- ours (`design::{Switch, Checkbox, Segmented, Slider}`, `rows::switch`, `focus::focusable`) ----

type At = std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>;
struct ChoiceHost { before: FocusHandle, sw: bool, ck: bool, seg: usize, sl: f32, enters: usize, at: [At; 3] }
impl Render for ChoiceHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spy = |at: &At| { let at = at.clone(); canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0() };
        let switch = super::rows::switch("contract-switch", self.sw).on_click(cx.listener(|h: &mut Self, _, _, cx| { h.sw = !h.sw; cx.notify() }));
        let check = super::focus::focusable(div().id("contract-check").relative().child(super::Checkbox::new(self.ck)).child(spy(&self.at[1])), 6.)
            .space_only().kind(super::focus::Kind::Check { on: self.ck, partial: false }).on_click(cx.listener(|h: &mut Self, _, _, cx| { h.ck = !h.ck; cx.notify() }));
        let mut seg = super::Segmented::new("contract-seg");
        for (i, l) in ["aa", "bb", "cc"].iter().enumerate() {
            seg = seg.child(super::Segment::new(("contract-seg", i), *l).selected(self.seg == i).on_click(cx.listener(move |h: &mut Self, _, _, cx| { h.seg = i; cx.notify() })));
        }
        let me = cx.entity().downgrade();
        let slider = super::Slider::new("contract-slider", self.sl).keys(0.1, move |v, _, cx| { let _ = me.update(cx, |h, cx| { h.sl = v; cx.notify() }); });
        super::focus::root(div().id("choice-host").size_full().p(px(40.)).flex().flex_col().gap(px(12.)).items_start()
            .on_key_down(cx.listener(|h: &mut Self, ev: &KeyDownEvent, window, cx| if ev.keystroke.key == "enter" && !super::focus::on_button(window) { h.enters += 1; cx.notify() }))
            .child(div().id("before").track_focus(&self.before).w(px(60.)).h(px(32.)))
            .child(div().relative().child(switch).child(spy(&self.at[0])))
            .child(check)
            .child(div().relative().child(seg).child(spy(&self.at[2])))
            .child(div().w(px(200.)).child(slider)))
    }
}

pub(crate) struct OurChoices { cx: VisualTestContext, host: Entity<ChoiceHost> }
impl OurChoices {
    fn settle(&mut self) { self.cx.run_until_parked(); frames(&mut self.cx, 50); }
    fn read<R>(&mut self, f: impl FnOnce(&ChoiceHost) -> R) -> R { let host = self.host.clone(); self.cx.update(|_, cx| f(host.read(cx))) }
    fn at(&mut self, i: usize) -> Bounds<Pixels> { self.read(|h| h.at[i].get()).expect("drawn") }
}
impl ChoiceDriver for OurChoices {
    fn open(cx: &mut TestAppContext) -> Self {
        let (host, vcx) = cx.add_window_view(|_, cx| ChoiceHost { before: cx.focus_handle().tab_stop(true), sw: false, ck: false, seg: 1, sl: 0.5, enters: 0, at: Default::default() });
        let vcx = vcx.clone();
        vcx.simulate_window_resize(vcx.window_handle(), size(px(600.), px(400.)));
        let mut c = OurChoices { cx: vcx, host };
        c.settle();
        let before = c.read(|h| h.before.clone());
        c.cx.update(|window, cx| window.focus(&before, cx));
        c.settle();
        c
    }
    fn key(&mut self, k: &'static str) {
        self.cx.simulate_keystrokes(k);
        self.cx.simulate_event(KeyUpEvent { keystroke: Keystroke::parse(k).expect("a key") });
        self.settle();
    }
    fn click(&mut self, p: Point<Pixels>) { self.cx.simulate_click(p, Modifiers::default()); self.settle(); }
    fn switch(&mut self) -> Bounds<Pixels> { self.at(0) }
    fn checkbox(&mut self) -> Bounds<Pixels> { self.at(1) }
    // three segments of the same width across the track, `seg_pad` in
    fn segment(&mut self, i: usize) -> Bounds<Pixels> {
        let (t, pad) = (self.at(2), px(super::geo().seg_pad));
        let w = (t.size.width - pad * 2.) / 3.;
        Bounds::new(point(t.left() + pad + w * i as f32, t.top() + pad), size(w, t.size.height - pad * 2.))
    }
    fn state(&mut self) -> (bool, bool, usize, f32, usize) { self.read(|h| (h.sw, h.ck, h.seg, h.sl, h.enters)) }
    fn before(&mut self) -> bool { let host = self.host.clone(); self.cx.update(|window, cx| host.read(cx).before.is_focused(window)) }
}

choice_contract!(choice_ours, super::OurChoices);
