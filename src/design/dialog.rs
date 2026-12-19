//! Dialogs (shadcn's `Dialog`, and `AlertDialog` for a question that wants an answer): a card over
//! a dimmed window.
//!
//! ```ignore
//! scrim().child(Dialog::new("confirm").w(px(420.)).title("删除文档？").description("…")
//!     .footer(div().flex().justify_end().gap(px(8.)).child(Button::outline("no").label("取消")).child(Button::destructive("yes").label("删除"))))
//! ```

use super::base::{element, under};
use super::{color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::sync::atomic::{AtomicU32, Ordering};

/// The veil over the window under a dialog (`black/10`; shadcn blurs what is under it as well,
/// which GPUI cannot), filling its parent, the dialog centred. It takes the pointer: nothing under it
/// lights up or answers a click (#472: the header's 搜索 under the search dialog opened it again).
/// A phone's keyboard up, the dialog is centred in what is left above it: its buttons stay in sight
/// (用恢复码找回's 找回 sat under the keyboard). The black fades in over 100ms (`.cn-dialog-overlay`
/// `fade-in-0 duration-100`): it is its first child, under the dialog.
pub fn scrim() -> Div {
    let veil = super::motion::Enter::new("scrim-veil", div().absolute().inset_0().bg(color::overlay()), super::motion::MENU).side(None);
    div().absolute().inset_0().flex().items_center().justify_center().occlude().pb(px(f32::from_bits(KEYBOARD.load(Ordering::Relaxed)))).child(veil)
}

/// The keyboard's height over the window's bottom edge (0 without one), as the window last laid out.
static KEYBOARD: AtomicU32 = AtomicU32::new(0);
pub fn set_keyboard(h: f32) { KEYBOARD.store(h.max(0.).to_bits(), Ordering::Relaxed) }

/// The dialog card (`DialogContent`: `popover`, `rounded-xl`, p-6, gap-6 between header, body and
/// footer, `sm:max-w-md`) on the popover's edge over a deeper drop. Title (text-sm, `leading-none`)
/// and description (text-sm, `muted-foreground`), gap-2, make its header; the caller's children its
/// body; `footer` its buttons (gap-2, at the end). `Dialog::alert` is shadcn's `AlertDialog`: no ✕,
/// `sm:max-w-lg`, a text-lg title over the description at gap-1.5. It fades in over 100ms
/// (`.cn-dialog-content` `fade-in-0 duration-100`; the zoom is GPUI's to leave out, `motion`).
#[derive(IntoElement)]
pub struct Dialog {
    base: Stateful<Div>, title: Option<SharedString>, description: Option<SharedString>, footer: Option<AnyElement>, children: Vec<AnyElement>,
    close: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    escape: Option<Box<dyn Fn(&mut Window, &mut App)>>,
    enter: Option<Box<dyn Fn(&mut Window, &mut App)>>,
    alert: bool,
    small: bool,
}
element!(Dialog);
impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) { self.children.extend(elements) }
}
impl Dialog {
    pub fn new(id: impl Into<ElementId>) -> Self { Dialog { base: div().id(id), title: None, description: None, footer: None, children: vec![], close: None, escape: None, enter: None, alert: false, small: false } }
    /// `AlertDialog`: a question (delete? replace?) answered by its footer's buttons, cancel
    /// (`outline`) before the action; it has no ✕ (`closable` is ignored).
    pub fn alert(id: impl Into<ElementId>) -> Self { let mut d = Self::new(id); d.alert = true; d }
    /// `AlertDialog` `size="sm"` (`max-w-xs`, 320): a short question, its header centred and its two
    /// buttons side by side at even widths (`footer_buttons` lays them out).
    pub fn small(mut self) -> Self { self.small = true; self }
    pub fn title(mut self, s: impl Into<SharedString>) -> Self { self.title = Some(s.into()); self }
    pub fn description(mut self, s: impl Into<SharedString>) -> Self { self.description = Some(s.into()); self }
    pub fn footer(mut self, el: impl IntoElement) -> Self { self.footer = Some(el.into_any_element()); self }
    /// A ✕ in the top-right corner (`DialogContent`'s close: a ghost `icon-sm` button, 32, 16 in
    /// from the top and the right); `on_close` runs on a click. shadcn's `Dialog` has it unless told
    /// not to; its `AlertDialog` and `CommandDialog` don't.
    pub fn closable(mut self, on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self { self.close = Some(Box::new(on_close)); self }
    /// Holds the keyboard (`DialogFocus`'s handle, key context "QuietDialog": not GPUI Kit's "Dialog", whose Esc and Enter bindings would take the keys): the window's keys under it
    /// no longer reach the editor behind; Tab and ⇧Tab stay inside. `escape` cancels, `enter` runs the
    /// default button, unless the keyboard is on a button (that one is clicked).
    pub fn keys(self, focus: &DialogFocus, escape: impl Fn(&mut Window, &mut App) + 'static, enter: Option<impl Fn(&mut Window, &mut App) + 'static>) -> Self {
        self.keys_on(&focus.handle, escape, enter)
    }
    /// `keys` for a dialog drawn by an entity of its own, given the window's `DialogFocus` handle.
    pub fn keys_on(mut self, focus: &FocusHandle, escape: impl Fn(&mut Window, &mut App) + 'static, enter: Option<impl Fn(&mut Window, &mut App) + 'static>) -> Self {
        self.base = super::focus::trap(self.base, focus).key_context("QuietDialog");
        self.escape = Some(Box::new(escape));
        self.enter = enter.map(|f| Box::new(f) as Box<dyn Fn(&mut Window, &mut App)>);
        self
    }
}

/// Where the keyboard goes while a dialog is open (shadcn's focus trap): `focus::Scope`, `sync`ed with
/// whether one is open each time the window draws. Opening, it takes the focus from whoever had it and
/// gives it to the control marked `focus::autofocus` (the primary button), else the first one;
/// closing, gives it back (unless something else took it meanwhile, as a page opened by 确定). The
/// dialog takes it with `Dialog::keys`, which keeps Tab inside.
pub type DialogFocus = super::focus::Scope;

/// shadcn's `sm` breakpoint: a window narrower stacks a dialog's buttons and centres its header.
pub const NARROW: f32 = 640.;

/// A dialog's footer buttons as shadcn lays them out (`DialogFooter` / `AlertDialogFooter`): at the
/// end, gap-2, cancel first; a `small` alert's side by side at even widths (`grid-cols-2`); under
/// `NARROW`, stacked full width with the action on top (`flex-col-reverse`).
pub fn footer_buttons(window: &Window, small: bool, buttons: impl IntoIterator<Item = AnyElement>) -> Div {
    let narrow = f32::from(window.viewport_size().width) < NARROW;
    let row = div().flex().gap(px(8.));
    if narrow && !small {
        let mut b: Vec<AnyElement> = buttons.into_iter().collect();
        b.reverse();
        row.flex_col().children(b.into_iter().map(|b| div().flex().flex_col().child(b)))
    } else if small {
        row.children(buttons.into_iter().map(|b| div().flex_1().flex().flex_col().child(b)))
    } else {
        row.justify_end().children(buttons)
    }
}

/// The ✕ of `Dialog::closable`: `Button` ghost `icon-sm` at `top-4 right-4`.
fn close_button(on_close: Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>) -> impl IntoElement {
    super::Button::ghost("dialog-close").sized(super::ButtonSize::Sm).icon("x").absolute().top(px(16.)).right(px(16.))
        .on_click(move |e, window, cx| on_close(e, window, cx))
}
impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        // shadcn's `max-w-[calc(100%-2rem)]`: never wider than the window less 16 a side (a phone's is narrower than the card)
        let room = (f32::from(window.viewport_size().width) - 32.).max(0.);
        let Dialog { base, title, description, footer, children, close, escape, enter, alert, small } = self;
        // under shadcn's `sm` breakpoint (640) the header centres (`place-items-center text-center`), as a small one's does
        let centred = small || f32::from(window.viewport_size().width) < NARROW;
        let close = close.filter(|_| !alert);
        // DialogTitle text-sm `leading-none`; AlertDialogTitle text-lg (its line, 28); a long one (a
        // document's name in 是否删除) wraps, as shadcn's does (#521)
        let (title_size, title_line) = if alert { (18., 28.) } else { (g.text, g.text) };
        let header = (title.is_some() || description.is_some()).then(|| div().flex().flex_col().gap(px(if alert { 6. } else { 8. }))
            .when(alert && centred, |d| d.items_center().text_center())
            .when_some(title, |d, t| d.child(div().text_size(px(title_size)).line_height(px(title_line)).text_color(color::foreground()).child(crate::design::ui_text::ui_para(t))))
            .when_some(description, |d, t| d.child(div().text_size(px(g.text)).line_height(px(super::text::SM_LINE)).text_color(color::muted_foreground()).child(crate::design::ui_text::ui_para(t)))));
        let mut d = under(base, |d| {
            d.occlude().w(px(if small { 320. } else if alert { 512. } else { 448. })).max_w(px(room)).bg(color::popover()).rounded(px(g.dialog_r)).shadow(shadow::dialog()).p(px(g.dialog_pad)).flex().flex_col().gap(px(g.dialog_gap))
                .font_family(crate::theme::ui_family()).text_size(px(g.text)).line_height(px(super::text::SM_LINE)).text_color(color::foreground())
                .children(header).children(children).children(footer)
                .when_some(close, |d, f| d.relative().child(close_button(f)))
                .when(escape.is_some() || enter.is_some(), |d| d.on_key_down(move |e, window, cx| {
                    let f = match e.keystroke.key.as_str() { "escape" => escape.as_ref(), "enter" if !e.keystroke.modifiers.modified() && !super::focus::on_button(window) => enter.as_ref(), _ => None };
                    if let Some(f) = f { cx.stop_propagation(); f(window, cx); }
                }))
        });
        let id = d.interactivity().element_id.clone().unwrap_or_else(|| "dialog".into());
        super::motion::Enter::new((id, "enter"), super::base::Raised(d.into_any_element()), super::motion::MENU).side(None)
    }
}
