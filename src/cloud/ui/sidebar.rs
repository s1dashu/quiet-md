//! The 12pt mark right of a synced top-level folder's name in the sidebar, only when it wants a look:
//! a thin ring turning while it syncs, once that has gone on for `SETTLE` (a cloud with an arrow
//! down on a first download), a cloud with a slash offline, an amber dot when it needs the person;
//! a click on the dot explains, with the one thing to do, a click on the others opens 设置 › 同步.
//! Up to date it shows nothing, encrypted or not (the lock went, 2026-12-12: end-to-end encryption
//! is the default, not news on every row); hovering the row shows a cloud beside its "…" (`cloud`).

use super::*;
use crate::design::{Notice, Popover, Spinner, StatusDot, color, icon};
use crate::ui::TipExt;
use crate::design::Pointer;
use gpui::prelude::FluentBuilder as _;

thread_local! {
    /// Since when each top-level folder (by key) has been syncing, for `SETTLE`.
    pub(crate) static SYNCING: std::cell::RefCell<std::collections::HashMap<String, web_time::Instant>> = Default::default();
}

/// The slot's side: the mark is 12, the slot a little larger to hit.
pub const SLOT: f32 = 18.;

/// What the name's tooltip says: where the folder's sync stands (None when sync is off).
pub fn tip(f: &FolderSync) -> Option<String> { f.library.as_ref().map(|_| state_line(f)) }

/// How long a sync goes on before the row shows it: shorter ones would only flicker.
pub const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

/// The mark for folder `f`, if it shows one. `open` runs on a click on the amber dot, with where
/// to hang the explanation; `settings` on a click on the others (设置 › 同步).
pub fn mark(f: &FolderSync, open: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static, settings: impl Fn(&mut Window, &mut App) + 'static) -> Option<AnyElement> {
    if f.library.is_none() && !matches!(f.state, SyncState::Attention(Reason::LocalOnly)) { return None }
    let id = SharedString::from(format!("sync-mark-{}", f.key));
    let settings = std::rc::Rc::new(settings);
    let slot = || { let go = settings.clone(); div().id(id.clone()).size(px(SLOT)).flex_none().flex().items_center().justify_center()
        .cursor_control().rounded(px(5.)).hover(|s| s.bg(crate::theme::Theme::sidebar_hover()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| { cx.stop_propagation(); go(window, cx) }) };
    let line = state_line(f);
    Some(match &f.state {
        // A first download: the folder fills as it comes; the tooltip says how far.
        SyncState::Syncing { phase: Phase::FirstDownload, .. } => slot().child(icon("cloud-download", 12., color::muted_foreground())).tip(&line, None).into_any_element(),
        SyncState::Syncing { .. } => slot().child(Spinner::new(12.).id(SharedString::from(format!("{id}-spin")))).tip(&line, None).into_any_element(),
        SyncState::Paused { .. } => slot().child(icon("sync-ring", 12., color::muted_foreground())).tip(&line, None).into_any_element(),
        SyncState::Offline => slot().child(icon("cloud-slash", 12., color::muted_foreground())).tip(&line, None).into_any_element(),
        SyncState::Attention(r) => {
            // hung on the dot itself (Radix: bottom, start, sideOffset 4), wherever on it the click landed
            let at = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
            let set = at.clone();
            let dot_tip: String = match r {
                Reason::Locked => tr("本机文件完好，输入恢复码后继续同步", "Local files are safe; enter the recovery code to keep syncing").into(),
                // a file or a few left out: the folder syncs, orange
                Reason::Missing { files } => super::missing_line(files.len()),
                _ => tr("需要处理", "Needs attention").into(),
            };
            let missing = matches!(r, Reason::Missing { .. });
            slot().relative().child(StatusDot::new().size(px(7.)).when(missing, |d| d.color(color::warning())))
            .child(canvas(move |b, _, _| set.set(b), |_, _, _, _| {}).absolute().inset_0())
            .tip(&dot_tip, None)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| { cx.stop_propagation(); let b = at.get(); open(point(b.left(), b.bottom() + px(4.)), window, cx) })
            .into_any_element()
        }
        _ => return None,
    })
}

/// What the hover cloud's tooltip says.
pub fn cloud_tip() -> &'static str { tr("已同步到云端", "Synced to the cloud") }

/// A synced folder that is up to date, its row hovered: a small cloud beside the "…", as wide as
/// the row's buttons, at `alpha` (the row's reveal).
pub fn cloud(f: &FolderSync, alpha: f32) -> Stateful<Div> {
    div().id(SharedString::from(format!("sync-cloud-{}", f.key))).size(px(CLOUD_W)).flex_none().flex().items_center().justify_center()
        .opacity(alpha).child(icon("cloud", 14., color::muted_foreground())).tip(cloud_tip(), None)
}

/// The hover cloud's width: the row's Xs buttons'.
pub const CLOUD_W: f32 = 24.;

/// The explanation the dot opens: the folder, the sentence, its buttons.
pub fn explain(f: &FolderSync, quota: Option<u64>, on: &OnAct) -> Popover {
    let (text, fixes) = attention(f, quota).unwrap_or_default();
    let id = format!("sync-pop-{}", f.key);
    let mut n = Notice::new(text).title(f.name.clone()).plain();
    for b in fix_buttons(&id, fixes, on) { n = n.action(b); }
    Popover::new(SharedString::from(id)).padded().w(px(crate::design::menu_w::LG + 32.)).child(n)
}

/// The explanation open in this window (`Cloud::pop`), hung under the dot.
pub fn pop_in(window: &Window, cx: &mut App) -> Option<AnyElement> {
    let (at, key, pos) = Cloud::pop(cx)?.clone();
    if at != window.window_handle() { return None }
    let s = Cloud::status(cx);
    let f = s.folders.iter().find(|f| f.key == key && matches!(f.state, SyncState::Attention(_)))?.clone();
    let quota = s.usage.map(|u| u.quota);
    let pop = explain(&f, quota, &act::on()).occlude().on_mouse_down_out(|_, window, cx| { Cloud::set_pop(None, cx); window.refresh(); });
    Some(deferred(anchored().position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(pop)).with_priority(crate::design::layer::MENU).into_any_element())
}

/// The mark beside top-level folder `key`'s name in the sidebar of window `at`.
pub fn mark_of(key: &str, at: AnyWindowHandle, cx: &mut App) -> Option<AnyElement> {
    // a phone's folder only on this device has no library and still shows the dot
    let f = Cloud::status(cx).folders.iter().find(|f| f.key == key && (f.library.is_some() || matches!(f.state, SyncState::Attention(Reason::LocalOnly)))).cloned()?;
    // a sync shows once it has gone on for SETTLE; a redraw then puts the ring up if it still is
    if matches!(f.state, SyncState::Syncing { .. }) {
        let (fresh, young) = SYNCING.with_borrow_mut(|m| { let fresh = !m.contains_key(key); let at = *m.entry(key.to_string()).or_insert_with(web_time::Instant::now); (fresh, at.elapsed() < SETTLE) });
        if young {
            if fresh { cx.spawn(async move |cx| { cx.background_executor().timer(SETTLE).await; let _ = at.update(cx, |_, window, _| window.refresh()); }).detach(); }
            return None
        }
    } else { SYNCING.with_borrow_mut(|m| m.remove(key)); }
    let k = f.key.clone();
    mark(&f, move |pos, window, cx| {
        let open = Cloud::pop(cx).is_some_and(|p| p.0 == window.window_handle() && p.1 == k);
        Cloud::set_pop((!open).then(|| (window.window_handle(), k.clone(), pos)), cx);
        window.refresh();
    }, |window, cx| { crate::cloud::ask(crate::cloud::Ask::In(window.window_handle(), Box::new(crate::cloud::Ask::OpenSync)), cx); })
}

/// Top-level folder `key` synced and up to date: its hover cloud, at `alpha`.
pub fn hover_of(key: &str, alpha: f32, cx: &App) -> Option<Stateful<Div>> {
    let s = Cloud::status(cx);
    let f = s.folders.iter().find(|f| f.key == key && f.library.is_some() && matches!(f.state, SyncState::Synced { .. }))?;
    Some(cloud(f, alpha))
}
