//! The page around the web client (web/boot.js): its own picture of the window shown while the app
//! loads, which gives way at the first frame drawn, and the pictures of the window it keeps for the
//! next visit.

use crate::theme;
use gpui::App;
use wasm_bindgen::JsCast as _;

/// A window has drawn a frame (src/app.rs `render`): the skeleton can go without a blank between.
pub static DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The first time: the skeleton goes right after this frame's task (by then the canvas holds the frame),
/// not at the next tick.
pub fn drawn() {
    if DRAWN.swap(true, std::sync::atomic::Ordering::Relaxed) { return }
    let Some(w) = web_sys::window() else { return };
    let f = wasm_bindgen::closure::Closure::once_into_js(skeleton_off);
    let _ = w.set_timeout_with_callback(f.unchecked_ref());
}
/// Pictures for the next visit (web/boot.js `picture`): the sidebar's, from what the sidebar showed at
/// the last picture and what it shows now (`Workspace::note_snap`, every frame) with since when; and the
/// whole window's, every few seconds at rest (boot.js skips one that looks as the last did).
struct Snap { taken: u64, taken_at: f64, full_at: f64, sig: u64, since: f64, rest: bool, side: f32, foot: f32 }
thread_local! { static SNAP: std::cell::RefCell<Snap> = const { std::cell::RefCell::new(Snap { taken: 0, taken_at: f64::MIN, full_at: f64::MIN, sig: 0, since: 0., rest: false, side: 0., foot: 0. }) }; }
fn now_ms() -> f64 { web_sys::window().and_then(|w| w.performance()).map_or(0., |p| p.now()) }
pub fn note_snap(sig: u64, rest: bool, side: f32, foot: f32) {
    SNAP.with(|s| { let mut s = s.borrow_mut(); if s.sig != sig || !rest { s.since = now_ms() } s.sig = sig; s.rest = rest; s.side = side; s.foot = foot; });
}
/// The sidebar a second after it last changed and while it is at rest, or a minute after its last
/// picture; the whole window every 3 s at rest: the next frame is taken (boot.js reads the canvas in
/// the frame's own task, the only time it holds the picture).
pub fn snap_tick(cx: &mut App) {
    let t = now_ms();
    let want = SNAP.with(|s| { let mut s = s.borrow_mut();
        // not in the first seconds: the account's picture comes from Google after the first frames
        let ok = t > 3000. && s.rest && t - s.since > 1000.;
        let side = ok && (s.sig != s.taken || t - s.taken_at > 60_000.);
        let full = ok && t - s.full_at > 3000.;
        if side { s.taken = s.sig; s.taken_at = t; }
        if full { s.full_at = t; }
        (side || full).then(|| (s.side, s.foot, side, full)) });
    let Some((side, foot, side_too, full)) = want else { return };
    let Some(w) = web_sys::window() else { return };
    let o = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&o, &"side".into(), &side.into());
    let _ = js_sys::Reflect::set(&o, &"foot".into(), &foot.into());
    let _ = js_sys::Reflect::set(&o, &"dark".into(), &theme::dark().into());
    let _ = js_sys::Reflect::set(&o, &"side_too".into(), &side_too.into());
    let _ = js_sys::Reflect::set(&o, &"full".into(), &full.into());
    let _ = js_sys::Reflect::set(&w, &"quietSnapWanted".into(), &o);
    cx.refresh_windows();
}

/// The page's own picture of the window (web/boot.js) gives way: to ours, or to a message.
pub fn skeleton_off() {
    let Some(w) = web_sys::window() else { return };
    if let Some(el) = w.document().and_then(|d| d.get_element_by_id("skeleton")) {
        // web/boot.js fades it out; without that, it just goes.
        let fade = js_sys::Reflect::get(&w, &"quietDrawn".into()).ok().and_then(|f| f.dyn_into::<js_sys::Function>().ok());
        match fade { Some(f) => { let _ = f.call0(&w); } None => el.remove() }
        // When the window took over, for measuring (`performance.getEntriesByName("quiet-drawn")`).
        if let Some(p) = w.performance() { let _ = p.mark("quiet-drawn"); }
    }
}
