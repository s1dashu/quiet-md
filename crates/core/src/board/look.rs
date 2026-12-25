//! How the host draws what a board file leaves to it: the sticky note's
//! footer and shadow here, the open arrowhead in `bounds::set_arrow_look`.
//! None of it is saved; a file reads the same under every look. Each change
//! bumps `generation`, which caches of drawn elements key on.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static GEN: AtomicU64 = AtomicU64::new(0);
/// Bumped by every change of look: what a cache of drawn arrows and notes keys on.
pub fn generation() -> u64 { GEN.load(Ordering::Relaxed) }
pub(crate) fn bump() { GEN.fetch_add(1, Ordering::Relaxed); }

/// A sticky note's paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StickyLook {
    /// The creation date in the bottom-right corner, with room kept for it under the
    /// label (upstream's); without it the label has the note's whole padded body.
    pub footer: bool,
    /// A faint soft shadow along the bottom edge only, and no edge line; else upstream's
    /// copy of the paper offset down-right and its 0.5 px inner edge.
    pub soft_shadow: bool,
}
impl StickyLook { pub const UPSTREAM: StickyLook = StickyLook { footer: true, soft_shadow: false }; }
impl Default for StickyLook { fn default() -> Self { StickyLook::UPSTREAM } }

static STICKY: Mutex<StickyLook> = Mutex::new(StickyLook::UPSTREAM);
pub fn set_sticky_look(l: StickyLook) {
    let mut s = STICKY.lock().unwrap();
    if *s != l { *s = l; bump(); }
}
pub fn sticky_look() -> StickyLook { *STICKY.lock().unwrap() }

/// The name an unnamed frame shows (upstream's "Frame"); the host's own word, never saved.
static FRAME_NAME: Mutex<Option<&'static str>> = Mutex::new(None);
pub fn set_frame_name(name: Option<&'static str>) {
    let mut f = FRAME_NAME.lock().unwrap();
    if *f != name { *f = name; bump(); }
}
pub fn frame_name() -> Option<&'static str> { *FRAME_NAME.lock().unwrap() }
