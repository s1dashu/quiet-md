//! The optional desktop sidebar transition. Keep unsupported platforms instant.
use std::time::Duration;
use web_time::Instant;

pub(crate) const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "windows"));
const DURATION: Duration = Duration::from_millis(170);

pub(crate) fn allowed(enabled: bool, system_allows: impl FnOnce() -> bool) -> bool { enabled && system_allows() }

#[cfg(target_os = "windows")]
pub(crate) fn system_allows() -> bool {
    use windows::core::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut enabled = BOOL(0);
    // This SPI action writes a BOOL and does not change any system setting.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&mut enabled as *mut BOOL).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok() && enabled.as_bool()
}

#[cfg(target_os = "macos")]
pub(crate) fn system_allows() -> bool {
    use objc::{class, msg_send, sel, sel_impl};
    use objc::runtime::{BOOL, Object, YES};
    // Called on the AppKit/UI thread.
    unsafe {
        let workspace: *mut Object = msg_send![class!(NSWorkspace), sharedWorkspace];
        if workspace.is_null() { return false }
        let reduce: BOOL = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduce != YES
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn system_allows() -> bool { false }

pub(crate) struct SidebarMotion { from: f32, open: bool, start: Instant }

impl SidebarMotion {
    pub(crate) fn new(previous: Option<&Self>, was_open: bool, open: bool, now: Instant) -> Self {
        let from = previous.filter(|m| m.open == was_open).map_or(if was_open { 1. } else { 0. }, |m| m.position(now));
        Self { from, open, start: now }
    }

    fn position(&self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / DURATION.as_secs_f32()).min(1.);
        let ease_out = 1. - (1. - t).powi(3);
        self.from + ((if self.open { 1. } else { 0. }) - self.from) * ease_out
    }

    pub(crate) fn fraction(&self, open: bool, now: Instant) -> Option<f32> {
        (open == self.open && now.saturating_duration_since(self.start) < DURATION).then(|| self.position(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_requires_opt_in_and_system_permission() {
        assert!(!allowed(false, || panic!("disabled must not query the system")));
        assert!(!allowed(false, || true));
        assert!(!allowed(true, || false));
        assert!(allowed(true, || true));
    }

    #[test]
    fn sidebar_motion_finishes_and_cancels_on_unrelated_state_change() {
        let start = Instant::now();
        let m = SidebarMotion::new(None, false, true, start);
        assert_eq!(m.fraction(true, start), Some(0.));
        assert!(m.fraction(true, start + DURATION / 2).is_some_and(|p| p > 0. && p < 1.));
        assert_eq!(m.fraction(true, start + DURATION), None);
        assert_eq!(m.fraction(false, start), None);
    }

    #[test]
    fn sidebar_reversal_starts_at_the_current_position() {
        let start = Instant::now();
        let opening = SidebarMotion::new(None, false, true, start);
        let toggle = start + DURATION / 2;
        let closing = SidebarMotion::new(Some(&opening), true, false, toggle);
        assert_eq!(closing.fraction(false, toggle), opening.fraction(true, toggle));
        assert!(closing.position(toggle + DURATION / 2) < closing.position(toggle));
        assert_eq!(closing.position(toggle + DURATION), 0.);
    }
}
