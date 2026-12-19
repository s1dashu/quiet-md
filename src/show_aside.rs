//! A page an agent opens (`quiet open` without --focus, MCP `open_in_quiet`) is shown where the
//! user can see it without taking what they are doing from them (the user, 2026-12-18): Quiet's
//! window comes up in front, on a screen the user is not working on when there is one, but the
//! app is not activated and the window does not take the keyboard, so typing in another app
//! goes on there. 设置 › Agent › 打开文档时显示在 picks the screen: another one (the default), the
//! one in use, or none (the window switches where it is, behind, as `quiet open` did first).

use gpui::*;

/// Where a page an agent opens shows (`Preferences::agent_open_on`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum On { Other, Here, Behind }

impl On {
    pub const ALL: [On; 3] = [On::Other, On::Here, On::Behind];
    pub fn from_pref(s: &str) -> On { match s { "here" => On::Here, "behind" => On::Behind, _ => On::Other } }
    pub fn pref(self) -> &'static str { match self { On::Other => "", On::Here => "here", On::Behind => "behind" } }
}

/// Which screen the window goes to, if it moves: `screens` in the order to try, `at` the one it is
/// on, `busy` those the user is working on (the mouse's, the window in front's). Another screen:
/// it stays where it is unless that is busy, else the first free one; with no free one (a single
/// screen) it stays. This screen: the busy one the mouse is on (`busy[0]`).
pub fn choose<D: Copy + PartialEq>(on: On, screens: &[D], at: Option<D>, busy: &[D]) -> Option<D> {
    match on {
        On::Behind => None,
        On::Here => busy.first().copied().filter(|b| Some(*b) != at && screens.contains(b)),
        On::Other => {
            if at.is_some_and(|a| !busy.contains(&a)) { return None }
            screens.iter().copied().find(|s| !busy.contains(s))
        }
    }
}

/// Show `window`, which has just switched to what an agent opened, as 设置 says, without taking
/// the keyboard (a script calls this only to check it: devtools `aside`).
pub fn present(window: &mut Window, on: On, cx: &mut App) {
    if on != On::Behind && !window.is_fullscreen() {
        let screens: Vec<DisplayId> = screens(cx);
        let at = window.display(cx).map(|d| d.id());
        if let Some(to) = choose(on, &screens, at, &busy(&screens)) && let Some(d) = cx.find_display(to) {
            // Centred in the screen's free area, as `quiet window center` does.
            let (all, free, me) = (d.bounds(), d.visible_bounds(), window.bounds().size);
            let p = point(free.origin.x - all.origin.x + (free.size.width - me.width).max(px(0.)) / 2., free.origin.y - all.origin.y + (free.size.height - me.height).max(px(0.)) / 2.);
            window.move_to(p, Some(to));
        }
        raise(window);
    }
    nudge(window);
}

/// The screens, the main one first.
fn screens(cx: &App) -> Vec<DisplayId> {
    let main = cx.primary_display().map(|d| d.id());
    main.into_iter().chain(cx.displays().into_iter().map(|d| d.id()).filter(|d| Some(*d) != main)).collect()
}

/// The screens the user is working on: the mouse's first, then the one with the window in front
/// (another app's). Empty where that can't be told (Linux).
#[allow(unused_variables)]
fn busy(screens: &[DisplayId]) -> Vec<DisplayId> {
    let mut out: Vec<DisplayId> = vec![];
    #[cfg(target_os = "macos")]
    {
        use core_graphics::display::{CGDisplay, CGPoint};
        let on = |p: CGPoint| -> Option<DisplayId> {
            let ids = CGDisplay::active_displays().ok()?;
            ids.into_iter().find(|id| CGDisplay::new(*id).bounds().contains(&p)).map(|id| DisplayId::new(id as u64))
        };
        let mouse = core_graphics::event_source::CGEventSource::new(core_graphics::event_source::CGEventSourceStateID::CombinedSessionState).ok()
            .and_then(|s| core_graphics::event::CGEvent::new(s).ok()).map(|e| e.location());
        out.extend(mouse.and_then(on));
        out.extend(front_window_center().and_then(on));
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::{Foundation::POINT, Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONULL}, UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow}};
        let mut p = POINT::default();
        if GetCursorPos(&mut p).is_ok() { let m = MonitorFromPoint(p, MONITOR_DEFAULTTONULL); if !m.is_invalid() { out.push(DisplayId::new(m.0 as u64)) } }
        let w = GetForegroundWindow();
        if !w.is_invalid() { let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL); if !m.is_invalid() { out.push(DisplayId::new(m.0 as u64)) } }
    }
    out.dedup();
    out.retain(|d| screens.contains(d));
    out
}

/// The middle of the frontmost ordinary window of another app, in global display coordinates.
#[cfg(target_os = "macos")]
fn front_window_center() -> Option<core_graphics::display::CGPoint> {
    use core_foundation::{base::{CFType, TCFType}, dictionary::CFDictionary, number::CFNumber, string::CFString};
    use core_graphics::window::{copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly};
    let list = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID)?;
    let me = std::process::id() as i64;
    let num = |d: &CFDictionary<CFString, CFType>, k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_f64());
    for item in list.iter() {
        let d: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(*item as _) };
        // Ordinary windows are on layer 0; menus, the Dock and the menu bar above it.
        if num(&d, "kCGWindowLayer") != Some(0.) || num(&d, "kCGWindowOwnerPID") == Some(me as f64) { continue }
        let b = d.find(CFString::new("kCGWindowBounds")).and_then(|v| v.downcast::<CFDictionary>())?;
        let b: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(b.as_concrete_TypeRef()) };
        let (x, y, w, h) = (num(&b, "X")?, num(&b, "Y")?, num(&b, "Width")?, num(&b, "Height")?);
        if w < 2. || h < 2. { continue }
        return Some(core_graphics::display::CGPoint::new(x + w / 2., y + h / 2.));
    }
    None
}

/// `window` in front of the others on its screen, in that screen's current Space, without the app
/// coming forward or the window taking the keyboard.
#[allow(unused_variables)]
fn raise(window: &Window) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc::{msg_send, sel, sel_impl, runtime::Object};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(h) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
        let view = h.ns_view.as_ptr() as *mut Object;
        let win: *mut Object = msg_send![view, window];
        if win.is_null() { return }
        // NSWindowCollectionBehaviorMoveToActiveSpace for this once: it comes to the Space on show,
        // not the Space to it (which would switch the user's screen away from what they were on).
        let was: usize = msg_send![win, collectionBehavior];
        let _: () = msg_send![win, setCollectionBehavior: was | (1 << 1)];
        let _: () = msg_send![win, orderFrontRegardless];
        let _: () = msg_send![win, setCollectionBehavior: was];
    }
    #[cfg(windows)]
    unsafe {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{SetWindowPos, ShowWindow, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE}};
        let Ok(h) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        let hwnd = HWND(h.hwnd.get() as _);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// For a script (devtools `aside`): the app in front, whether Quiet is active, and `window`'s
/// state — shown, key, in front of the other apps' windows, in the current Space, its screen.
#[cfg(all(target_os = "macos", feature = "devtools"))]
pub fn probe(window: &Window) -> String {
    use objc::{class, msg_send, sel, sel_impl, runtime::{BOOL, Object, YES}};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    unsafe {
        let ws: *mut Object = msg_send![class!(NSWorkspace), sharedWorkspace];
        let front: *mut Object = msg_send![ws, frontmostApplication];
        let id: *mut Object = if front.is_null() { std::ptr::null_mut() } else { msg_send![front, bundleIdentifier] };
        let front = if id.is_null() { String::new() } else { std::ffi::CStr::from_ptr(msg_send![id, UTF8String]).to_string_lossy().into_owned() };
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let active: BOOL = msg_send![app, isActive];
        let Ok(h) = HasWindowHandle::window_handle(window) else { return format!("front={front}") };
        let RawWindowHandle::AppKit(h) = h.as_raw() else { return format!("front={front}") };
        let win: *mut Object = msg_send![h.ns_view.as_ptr() as *mut Object, window];
        let (visible, key, space): (BOOL, BOOL, BOOL) = (msg_send![win, isVisible], msg_send![win, isKeyWindow], msg_send![win, isOnActiveSpace]);
        let number: isize = msg_send![win, windowNumber];
        let screen: *mut Object = msg_send![win, screen];
        let display = if screen.is_null() { 0 } else {
            let d: *mut Object = msg_send![screen, deviceDescription];
            let k: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"NSScreenNumber".as_ptr()];
            let n: *mut Object = msg_send![d, objectForKey: k];
            if n.is_null() { 0 } else { msg_send![n, unsignedIntValue] }
        };
        // In front: the first ordinary window on screen, of any app, is this one.
        use core_foundation::{base::{CFType, TCFType}, dictionary::CFDictionary, number::CFNumber, string::CFString};
        use core_graphics::window::{copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly};
        let first = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID).and_then(|list| list.iter().find_map(|item| {
            let d: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_get_rule(*item as _);
            let num = |k: &str| d.find(CFString::new(k)).and_then(|v| v.downcast::<CFNumber>()).and_then(|n| n.to_i64());
            (num("kCGWindowLayer") == Some(0)).then(|| num("kCGWindowNumber")).flatten()
        }));
        let mouse = busy(&screens_of(window));
        format!("front={front} active={} visible={} key={} topmost={} space={} display={display} busy={mouse:?}", active == YES, visible == YES, key == YES, first == Some(number as i64), space == YES)
    }
}

#[cfg(all(target_os = "macos", feature = "devtools"))]
fn screens_of(_: &Window) -> Vec<DisplayId> {
    use core_graphics::display::CGDisplay;
    CGDisplay::active_displays().unwrap_or_default().into_iter().map(|d| DisplayId::new(d as u64)).collect()
}

/// The Dock icon bounces once (macOS, only while Quiet is not the app in front), the taskbar button
/// flashes until the window is looked at (Windows). Linux: nothing, rather than ask for the keyboard.
#[allow(unused_variables)]
pub fn nudge(window: &Window) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc::{class, msg_send, sel, sel_impl, runtime::Object};
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: isize = msg_send![app, requestUserAttention: 10isize]; // NSInformationalRequest
    }
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{FlashWindowEx, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY}};
        let Ok(h) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: HWND(h.hwnd.get() as _), dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
        unsafe { let _ = FlashWindowEx(&info); }
    }
}

#[cfg(test)]
mod tests {
    use super::{On, choose};

    /// Screens 1 (main) and 2, a third sometimes; the user on `busy`.
    #[test]
    fn a_page_goes_to_a_screen_not_in_use() {
        // Another screen: off the busy one to the first free; staying put when already on a free one.
        assert_eq!(choose(On::Other, &[1, 2], Some(1), &[1]), Some(2));
        assert_eq!(choose(On::Other, &[1, 2], Some(2), &[1]), None);
        assert_eq!(choose(On::Other, &[1, 2, 3], Some(1), &[1, 2]), Some(3));
        // the mouse on one screen, the window in front on the other: no free screen, it stays
        assert_eq!(choose(On::Other, &[1, 2], Some(1), &[1, 2]), None);
        // one screen: shown there
        assert_eq!(choose(On::Other, &[1], Some(1), &[1]), None);
        // nothing known (Linux): it stays
        assert_eq!(choose(On::Other, &[1, 2], Some(1), &[]), None);
        // a window whose screen is gone
        assert_eq!(choose(On::Other, &[1, 2], None, &[1]), Some(2));
        // This screen: to the mouse's
        assert_eq!(choose(On::Here, &[1, 2], Some(2), &[1]), Some(1));
        assert_eq!(choose(On::Here, &[1, 2], Some(1), &[1, 2]), None);
        // Behind: never moves
        assert_eq!(choose(On::Behind, &[1, 2], Some(1), &[1]), None);
        for on in On::ALL { assert_eq!(On::from_pref(on.pref()), on) }
    }
}
