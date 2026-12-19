//! What the app asks of the device it runs on, below every view: the Taptic Engine, the
//! system's text size and motion settings (iOS, Android), and in the browser the page's files.
//! It names nothing of the app's.

#[cfg(any(target_os = "ios", target_os = "android"))]
use std::time::Duration;
#[cfg(any(target_os = "ios", target_os = "android"))]
use web_time::Instant;
#[cfg(target_family = "wasm")]
use wasm_bindgen::JsCast as _;
#[cfg(target_family = "wasm")]
use wasm_bindgen_futures::JsFuture;

/// The Taptic Engine's vocabulary (`UIFeedbackGenerator`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Haptic {
    /// Something landed or crossed a line: a snap, a threshold, a button.
    Light,
    /// Something was picked up: a long press.
    Medium,
    /// A value ticked over: a switch, a detent.
    Selection,
    /// About to destroy something.
    Warning,
}

/// A tap of the Taptic Engine (Android: the vibrator's haptic feedback); nothing on the desktop.
/// `p` as the system writes it: backslashes on Windows.
pub fn shown_path(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('/', "\\") } else { s.into_owned() }
}

pub fn haptic(kind: Haptic) {
    #[cfg(target_os = "ios")]
    gpui_platform_ios::ios::haptic(match kind {
        Haptic::Light => gpui_platform_ios::ios::Haptic::Light,
        Haptic::Medium => gpui_platform_ios::ios::Haptic::Medium,
        Haptic::Selection => gpui_platform_ios::ios::Haptic::Selection,
        Haptic::Warning => gpui_platform_ios::ios::Haptic::Warning,
    });
    #[cfg(target_os = "android")]
    gpui_android::haptic(match kind {
        Haptic::Light => gpui_android::Haptic::Light,
        Haptic::Medium => gpui_android::Haptic::Medium,
        Haptic::Selection => gpui_android::Haptic::Selection,
        Haptic::Warning => gpui_android::Haptic::Warning,
    });
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    let _ = kind;
}

/// The system settings an iOS app follows: Dynamic Type, Bold Text, Reduce
/// Motion. Read from UIKit at most once a second (they change while the app
/// is in the background); everywhere else they are at their defaults.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct System { pub text_scale: f32, pub bold: bool, pub reduce_motion: bool }

/// How often `system()` has seen them change (they redraw every theme: `themes::generation`).
pub fn changes() -> u64 { CHANGES.load(std::sync::atomic::Ordering::Relaxed) }
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn system() -> System {
    #[cfg(target_os = "ios")]
    {
        thread_local! { static SEEN: std::cell::Cell<Option<(Instant, System)>> = const { std::cell::Cell::new(None) }; }
        if let Some((at, s)) = SEEN.get() && at.elapsed() < Duration::from_secs(1) { return s }
        // Dynamic Type's accessibility sizes go past 3x; a page of text stays usable up to 2x.
        let s = System { text_scale: gpui_platform_ios::ios::text_scale().clamp(0.8, 2.), bold: gpui_platform_ios::ios::bold_text_enabled(), reduce_motion: gpui_platform_ios::ios::reduce_motion_enabled() };
        if SEEN.replace(Some((Instant::now(), s))).is_some_and(|(_, was)| was != s) { CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
        s
    }
    // Android: the system's font size (Settings › Display › Font size), read at most once a second.
    #[cfg(target_os = "android")]
    {
        thread_local! { static SEEN: std::cell::Cell<Option<(Instant, System)>> = const { std::cell::Cell::new(None) }; }
        if let Some((at, s)) = SEEN.get() && at.elapsed() < Duration::from_secs(1) { return s }
        let s = System { text_scale: gpui_android::font_scale().clamp(0.8, 2.), bold: false, reduce_motion: false };
        if SEEN.replace(Some((Instant::now(), s))).is_some_and(|(_, was)| was != s) { CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
        s
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    System { text_scale: 1., bold: false, reduce_motion: false }
}

/// A text size at the reader's Dynamic Type size (whole points).
pub fn text(size: f32) -> f32 {
    let k = system().text_scale;
    if k == 1. { size } else { (size * k).round() }
}

/// Set by a shake of the device (and by devtools' `shake`): the note undoes its last edit.
pub static SHAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set by a tap on the status bar (and by devtools' `statustap`): the page shown scrolls to its top.
pub static TO_TOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where a file the build puts beside the page is: the web client's are renamed by content
/// (web/build-cloud.sh lists them in `window.QUIET_ASSETS`, from its boot script), the
/// demo's keep their names.
#[cfg(target_family = "wasm")]
pub fn asset_url(name: &str) -> String {
    web_sys::window().and_then(|w| js_sys::Reflect::get(&w, &"QUIET_ASSETS".into()).ok()).filter(|m| m.is_object())
        .and_then(|m| js_sys::Reflect::get(&m, &name.into()).ok()).and_then(|v| v.as_string()).unwrap_or_else(|| name.to_string())
}

/// The bytes at `url`, with the page's `fetch`.
#[cfg(target_family = "wasm")]
pub async fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(url)).await
        .map_err(|e| format!("{url}: {e:?}"))?.dyn_into().map_err(|_| format!("{url}: not a response"))?;
    if !resp.ok() { return Err(format!("{url}: HTTP {}", resp.status())) }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{e:?}"))?).await.map_err(|e| format!("{url}: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
}

/// The system draws Liquid Glass (macOS 26: `NSGlassEffectView`), which the sidebar sits on (`native_header`).
pub fn glass() -> bool {
    #[cfg(target_os = "macos")]
    return objc::runtime::Class::get("NSGlassEffectView").is_some();
    #[cfg(not(target_os = "macos"))]
    false
}

/// The page is app.quiet.md's web client (web/cloud.html sets `QUIET_CLOUD`), not the site's demo;
/// always false off the web.
pub fn web_client() -> bool {
    #[cfg(target_family = "wasm")]
    return web_sys::window().and_then(|w| js_sys::Reflect::get(&w, &"QUIET_CLOUD".into()).ok()).is_some_and(|v| v.is_truthy());
    #[cfg(not(target_family = "wasm"))]
    false
}

/// The page embeds the app without a window frame (an agent's side panel sets `window.QUIET_MD_EMBED`):
/// no traffic lights to leave room for. Always false off the web.
pub fn embedded() -> bool {
    #[cfg(target_family = "wasm")]
    thread_local! { static EMBED: bool = web_sys::window().and_then(|w| js_sys::Reflect::get(&w, &"QUIET_MD_EMBED".into()).ok()).is_some_and(|v| v.is_truthy()); }
    #[cfg(target_family = "wasm")]
    return EMBED.with(|e| *e);
    #[cfg(not(target_family = "wasm"))]
    false
}

/// A command that opens no console window on Windows.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(target_os = "windows")]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c
}

/// The GPUI window's native handle: its NSView on macOS (a print panel or a file
/// panel opens as its sheet), its HWND on Windows (owner of the print dialog).
pub fn handle_of(window: &gpui::Window) -> usize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) {
        Some(RawWindowHandle::AppKit(h)) => h.ns_view.as_ptr() as usize,
        Some(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
        _ => 0,
    }
}

/// Android: where the top-level folders live (the app's own `Documents`, or the shared one), as
/// `android` finds it at launch.
#[cfg(target_os = "android")]
static DOCUMENTS: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);
#[cfg(target_os = "android")]
pub fn set_documents(docs: std::path::PathBuf) { *DOCUMENTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(docs); }
#[cfg(target_os = "android")]
pub fn documents() -> Option<std::path::PathBuf> { DOCUMENTS.lock().unwrap_or_else(|e| e.into_inner()).clone() }

/// The browser: an attachment handed to it to show in a tab of its own or to save. The web
/// client says how at its start (`web::show_file`: a file not yet here is fetched, the
/// account's through the sync worker).
#[cfg(target_family = "wasm")]
static SHOW_FILE: std::sync::OnceLock<fn(&std::path::Path, Option<&str>)> = std::sync::OnceLock::new();
#[cfg(target_family = "wasm")]
pub fn set_show_file(show: fn(&std::path::Path, Option<&str>)) { let _ = SHOW_FILE.set(show); }
/// `path` shown by the browser, or saved under `save` (its downloads).
#[cfg(target_family = "wasm")]
pub fn show_file(path: &std::path::Path, save: Option<&str>) { if let Some(show) = SHOW_FILE.get() { show(path, save) } }

/// Quitting to restart into another version (`update`): what is left of a sync is not waited for, as
/// the new version takes it up at once (`cloud::runtime::Runtime::quit`).
pub static RESTARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(not(target_family = "wasm"))]
pub fn restarting() -> bool { RESTARTING.load(std::sync::atomic::Ordering::Relaxed) }
