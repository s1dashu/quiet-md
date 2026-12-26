//! GPUI Kit's base (`gpui-base` =1.0.0, longbridge/gpui-component, Apache-2.0): Base UI's primitives
//! for GPUI, unstyled, that Quiet's components put shadcn's styles on. The one module that names it
//! (`tools/dsm`, `kit_outside_design`): the rest of the app sees Quiet's components (`design::*`) and
//! the window's root through `open` / `content` here.
//!
//! Every window's root is GPUI Kit's `Root` over the view it shows; the layers Quiet's components
//! keep for the whole window (the tooltip's) are its plugins, drawn above the view. `Root` binds Tab
//! and ⇧Tab itself; those bindings are switched off (`init`) so the keys go on to `focus::root` and
//! the layers' `focus::trap`, which keep Quiet's order, rings and traps.

use gpui::*;

pub use gpui_base::Root;

/// GPUI Kit's globals, its key bindings and the plugins Quiet's windows carry: once, before any window.
pub fn init(cx: &mut App) {
    let before = cx.key_bindings().borrow().bindings().count();
    gpui_base::init(cx);
    // ⇧⌘Z's Ctrl+Shift+Z on a PC as well as Kit's Ctrl+Y: redo in Quiet's own fields there too
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("ctrl-shift-z", gpui_base::input::Redo, Some("Input"))]);
    let own: Vec<_> = cx.key_bindings().borrow().bindings().skip(before).cloned().collect();
    crate::shortcuts::bound_for_the_platform(&own);
    super::tooltip::install(cx);
    // `Root`'s Tab / ⇧Tab would walk GPUI's tab order before `focus::root` hears the key
    cx.bind_keys([KeyBinding::new("tab", NoAction, Some("Root")), KeyBinding::new("shift-tab", NoAction, Some("Root"))]);
}

/// Opens a window whose root is `Root` over the view `build` makes.
pub fn open<V: Render + 'static>(options: WindowOptions, build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static, cx: &mut App) -> Task<anyhow::Result<WindowHandle<Root>>> {
    cx.open_window(options, move |window, cx| {
        // the kind first, so `shows` (`app::Win::of`) knows the window from inside `build` (the
        // self-test and the script driver start there); the view once it is made
        let id = window.window_handle().window_id();
        SHOWS.with(|m| m.borrow_mut().insert(id, (std::any::TypeId::of::<V>(), None)));
        let view = build(window, cx);
        SHOWS.with(|m| m.borrow_mut().insert(id, (std::any::TypeId::of::<V>(), Some(AnyView::from(view.clone()).downgrade()))));
        cx.new(|cx| Root::new(view, window, cx))
    })
}

thread_local! {
    /// The kind of view each window `open` made shows, by window: told without reading the window,
    /// which can't be read while it is being updated (a click in it asking for "the window").
    static SHOWS: std::cell::RefCell<std::collections::HashMap<WindowId, (std::any::TypeId, Option<AnyWeakView>)>> = Default::default();
}

/// Whether `window` shows a `V` under its `Root` (`open`); works from inside that window's update too.
pub fn shows<V: 'static>(window: AnyWindowHandle) -> bool {
    SHOWS.with(|m| m.borrow().get(&window.window_id()).is_some_and(|v| v.0 == std::any::TypeId::of::<V>()))
}

/// The view a window shows under its `Root` (`open`), if it is a `V`; from inside that window's
/// update too.
pub fn content<V: 'static>(window: AnyWindowHandle, _: &App) -> Option<Entity<V>> {
    SHOWS.with(|m| m.borrow().get(&window.window_id())?.1.as_ref()?.upgrade())?.downcast::<V>().ok()
}

/// The view under a window's root view `root` (the `AnyView` a window's `update` hands over), if it
/// is a `V`.
pub fn inner<V: 'static>(root: &AnyView, cx: &App) -> Option<Entity<V>> {
    let root = root.clone().downcast::<Root>().ok()?;
    root.read(cx).view().clone().downcast::<V>().ok()
}

#[cfg(test)]
pub(crate) fn test_window<V: Render + 'static>(cx: &mut TestAppContext, build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static) -> (Entity<V>, VisualTestContext) {
    cx.update(|cx| { if !cx.has_global::<Ready>() { gpui_kit::init(cx); init(cx); cx.set_global(Ready); } });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let put = slot.clone();
    let open = cx.update(|cx| open(WindowOptions::default(), move |window, cx| { let v = build(window, cx); *put.borrow_mut() = Some(v.clone()); v }, cx));
    let handle = cx.foreground_executor().block_test(open).expect("a window");
    let vcx = VisualTestContext::from_window(handle.into(), cx);
    let view = slot.borrow_mut().take().expect("built");
    (view, vcx)
}
#[cfg(test)]
struct Ready;
#[cfg(test)]
impl Global for Ready {}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's `test` macro would come along with it
    use super::test_window;
    use gpui::{AppContext, Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Styled, TestAppContext, Window, div, px};

    /// Two tab stops and a field that takes Tab itself (as the editor and tables do).
    struct Stops { a: FocusHandle, b: FocusHandle, own: FocusHandle, took: usize }
    impl Render for Stops {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            crate::design::focus::root(div().id("stops").size_full()
                .child(div().id("a").track_focus(&self.a).tab_index(0).size(px(20.)))
                .child(div().id("b").track_focus(&self.b).tab_index(0).size(px(20.)))
                .child(div().id("own").track_focus(&self.own).size(px(20.)).on_key_down(cx.listener(|s, ev: &KeyDownEvent, _, cx| if ev.keystroke.key == "tab" { s.took += 1; cx.stop_propagation(); }))))
        }
    }

    /// Under GPUI Kit's `Root`, Tab is Quiet's: `focus::root` walks the stops, a control that takes
    /// Tab itself gets it.
    #[gpui::test]
    fn tab_stays_ours_under_the_root(cx: &mut TestAppContext) {
        let (v, mut vcx) = test_window(cx, |_, cx| cx.new(|cx| Stops { a: cx.focus_handle().tab_stop(true), b: cx.focus_handle().tab_stop(true), own: cx.focus_handle(), took: 0 }));
        vcx.run_until_parked();
        let (a, b, own) = vcx.update(|_, cx| { let s = v.read(cx); (s.a.clone(), s.b.clone(), s.own.clone()) });
        vcx.update(|window, cx| window.focus(&a, cx));
        vcx.simulate_keystrokes("tab");
        assert!(vcx.update(|window, _| b.is_focused(window)), "Tab goes from a to b");
        vcx.update(|window, cx| window.focus(&own, cx));
        vcx.simulate_keystrokes("tab");
        assert_eq!(vcx.update(|_, cx| v.read(cx).took), 1, "a control that takes Tab gets it");
        assert!(vcx.update(|window, _| own.is_focused(window)), "and keeps the focus");
    }

    /// A window's view is found from inside that window's update (a click in it asking for "the
    /// window it is in": 用邮箱登录 opened nothing when the lookup read the window, out on loan then).
    #[gpui::test]
    fn the_view_is_found_from_inside_its_window(cx: &mut TestAppContext) {
        let (v, mut vcx) = test_window(cx, |_, cx| cx.new(|cx| Stops { a: cx.focus_handle(), b: cx.focus_handle(), own: cx.focus_handle(), took: 0 }));
        let (found, other) = vcx.update(|window, cx| {
            let h = window.window_handle();
            (super::content::<Stops>(h, cx), super::shows::<gpui::Empty>(h))
        });
        assert_eq!(found.map(|e| e.entity_id()), Some(v.entity_id()), "the window's own view, mid-update");
        assert!(!other, "and only as what it is");
    }
}
