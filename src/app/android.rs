//! The window's side of `android`: the system's Back.

/// The system's Back (the button, or the swipe in from either side): what Esc would close goes
/// first (a menu, a picker, a dialog; Radix's order), then a phone's drawer, then the page goes back a level (the
/// phone's 「‹」), and at the top level the app goes to the background as Android's own apps do
/// (QuietActivity keeps it, it isn't closed). The Activity hides an open keyboard before this.
pub(crate) fn install_back() {
    gpui_android::on_back(|cx| {
        let Some(h) = cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)) else { return false };
        let Ok(ws) = h.entity(cx) else { return false };
        // The editor's own menus and selections first; then, the editor out of the way (it spends Esc
        // on selecting its block, which Back is not), what Esc closes in the window.
        let closed = gpui::AppContext::update_window(cx, h.handle(), |_, window, cx| {
            let editor = ws.read(cx).editor.clone();
            if let Some(e) = editor {
                if e.update(cx, |e, cx| e.back(window, cx)) { return true }
                if e.read(cx).focus.is_focused(window) { window.blur(cx); }
            }
            gpui::Keystroke::parse("escape").is_ok_and(|k| window.dispatch_keystroke(k, cx))
        }).unwrap_or(false);
        closed || h.update(cx, |w, window, cx| {
            if w.close_list_menus(window, cx) { return true }
            // A phone's drawer closes before the page goes back.
            if w.sidebar_open && w.drawer(window) { w.sidebar_open = false; cx.notify(); return true }
            // 设置 and 回收站 aren't places on the page stack: 返回 as their own ← does (回收站 to 设置's
            // list when opened from it, a page of 设置 to the list, the list to where it was opened from).
            if matches!(w.view, crate::shell::View::Settings | crate::shell::View::Trash) { w.close_settings(window, cx); return true }
            if w.back_target().is_none() { return false }
            w.go_back(window, cx);
            true
        }).unwrap_or(false)
    });
}
