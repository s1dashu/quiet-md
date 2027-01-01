//! The Star button, on the last line of the update card (changelog.rs) and in 设置 › 关于: a click stars Quiet on GitHub
//! through the `gh` signed in on this computer, without a browser; without one it opens the
//! repository's page. One update card offers it, once and for all, clicked or not (the user, 2027-01-01); 关于 always has it. gh is asked only when a card offers it or 关于 opens, not at every launch.
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Hsla};

use crate::design::{color, Button, ButtonSize, tooltip::TipExt};
use crate::l10n::tr;

/// The source repository (关于 › 项目主页).
pub(crate) const REPO: &str = "https://github.com/s1dashu/quiet-md";
/// The sidebar's width from which the line and the longer button fit side by side: 43 of paddings, about 125 and 83, and a gap.
const ROOMY: f32 = 260.;
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
const NAME: &str = "s1dashu/quiet-md";

/// gh has not been asked yet.
const UNKNOWN: u8 = 0;
const ASKING: u8 = 1;
/// gh can star it.
const READY: u8 = 2;
/// No usable gh: the click opens the page.
const BROWSER: u8 = 3;
const STARRING: u8 = 4;
const STARRED: u8 = 5;
static PHASE: AtomicU8 = AtomicU8::new(UNKNOWN);
/// This version's update card offers it (关于 always does).
static CARD: AtomicBool = AtomicBool::new(false);

/// This version's card shows: offer the button with it, and count it (the caller saves `p`).
pub fn offer(p: &mut crate::prefs::Preferences) {
    if p.star_done || p.star_offers > 0 { return }
    p.star_offers += 1;
    CARD.store(true, Ordering::Relaxed);
}

/// At launch: gh is asked now only for a card that offers the button.
pub fn startup(cx: &mut App) { if CARD.load(Ordering::Relaxed) { check(cx) } }

fn done() {
    let mut p = crate::prefs::prefs();
    p.star_done = true;
    if let Err(e) = crate::prefs::save(&p) { log::warn!("github_star: {e:#}"); }
}

#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
fn starred() -> Option<bool> { fdl_core::remote::Gh::system().starred(NAME).ok() }
#[cfg(any(target_family = "wasm", target_os = "ios"))]
fn starred() -> Option<bool> { None }
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
fn star() -> bool { fdl_core::remote::Gh::system().star(NAME).inspect_err(|e| log::info!("github_star: {e}")).is_ok() }
#[cfg(any(target_family = "wasm", target_os = "ios"))]
fn star() -> bool { false }

/// Asks gh once a run whether Quiet is starred. Found so, the card doesn't offer it.
fn check(cx: &mut App) {
    if cfg!(test) || crate::devtools::scripted() { return }
    if PHASE.compare_exchange(UNKNOWN, ASKING, Ordering::Relaxed, Ordering::Relaxed).is_err() { return }
    let ask = cx.background_executor().spawn(async { starred() });
    cx.spawn(async move |cx| {
        let found = ask.await;
        cx.update(|cx| {
            let now = match found { Some(true) => STARRED, Some(false) => READY, None => BROWSER };
            // clicked meanwhile: that answer counts
            if PHASE.compare_exchange(ASKING, now, Ordering::Relaxed, Ordering::Relaxed).is_err() { return }
            if now == STARRED { CARD.store(false, Ordering::Relaxed); done() }
            cx.refresh_windows();
        });
    }).detach();
}

fn open_page(cx: &mut App) {
    PHASE.store(BROWSER, Ordering::Relaxed);
    if crate::urls::open(cx, REPO) { done() }
}

fn click(cx: &mut App) {
    match PHASE.load(Ordering::Relaxed) {
        BROWSER => open_page(cx),
        UNKNOWN | ASKING | READY => {
            PHASE.store(STARRING, Ordering::Relaxed);
            cx.refresh_windows();
            let add = cx.background_executor().spawn(async { star() });
            cx.spawn(async move |cx| {
                let ok = add.await;
                cx.update(|cx| {
                    if ok { PHASE.store(STARRED, Ordering::Relaxed); done() } else { open_page(cx) }
                    cx.refresh_windows();
                });
            }).detach();
        }
        _ => {}
    }
}

/// Its look and click in the phase it is in, on a button of the place's own size.
fn dress(b: Button, short: bool) -> Button {
    let phase = PHASE.load(Ordering::Relaxed);
    if phase == STARRED { return b.child(crate::design::icon("star-filled", 12., color::warning())).label(tr("已 Star", "Starred")) }
    b.icon("star").label(if short { "Star" } else { tr("点个 Star", "Give a star") }).disabled(phase == STARRING)
        .tip(if phase == BROWSER { tr("在浏览器中打开 Quiet 的 GitHub 页面", "Open Quiet's GitHub page in the browser") }
            else { tr("用这台电脑上的 GitHub CLI 给 Quiet 点 Star，不打开浏览器", "Stars Quiet with this computer's GitHub CLI, without opening a browser") }, None)
        .on_click(|_, _, cx| click(cx))
}

/// 设置 › 关于's button; the page being open is what asks gh.
pub fn about(b: Button, cx: &mut App) -> Button { check(cx); dress(b, false) }

/// The card's last line, a hairline above it: what Quiet is in the notes' own type (`body`), and the
/// button at the right. A narrow sidebar has the button say Star alone, so the line stays one.
/// Shows once gh has answered.
pub fn row(body: Hsla, sidebar: f32) -> Option<AnyElement> {
    if !CARD.load(Ordering::Relaxed) || PHASE.load(Ordering::Relaxed) < READY { return None }
    // the right edge under the ✕'s glyph: 6 of the card's padding, 5 here
    Some(div().flex_none().mt(px(6.)).mr(px(5.)).pt(px(8.)).border_t_1().border_color(color::border()).flex().items_center().gap(px(8.))
        .child(div().flex_1().min_w_0().text_size(px(12.)).line_height(px(18.)).text_color(body).child(tr("Quiet 是 MIT 开源应用", "Open source under MIT")))
        .child(dress(Button::outline("changelog-star").sized(ButtonSize::Xs), sidebar < ROOMY)).into_any_element())
}
