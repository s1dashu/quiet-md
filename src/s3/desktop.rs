//! The S3 runtime as a global of the app: started once, a pump on the main
//! thread that turns what the folder threads report into [`S3`]'s status, and
//! the status rebuilt from the links and the last state each folder kept.

use super::runtime::{Event, Runtime};
use super::S3;
use fdl_core::remote::cloud::status::{FolderSync, SyncState};
use gpui::*;
use std::time::Duration;

pub fn init(cx: &mut App) {
    let (mut rt, rx) = Runtime::start();
    rt.reconcile();
    cx.set_global(rt);
    rebuild(cx);
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_millis(250)).await;
        let events: Vec<Event> = rx.try_iter().collect();
        if events.is_empty() { continue }
        cx.update(|cx| { for e in events { apply(e, cx) } rebuild(cx); cx.refresh_windows() });
    }).detach();
    cx.on_app_quit(|cx| {
        if cx.has_global::<Runtime>() { cx.global_mut::<Runtime>().quiet() }
        async {}
    }).detach();
}

fn apply(e: Event, cx: &mut App) {
    match e {
        Event::Folder(key, state) => {
            let Some(rt) = cx.try_global::<Runtime>() else { return };
            let home = rt.home.clone();
            if cx.has_global::<Runtime>() { cx.global_mut::<Runtime>().states.insert(key.clone(), state.clone()); }
            // A folder unlinked while its thread was still finishing: its news is not a state.
            if home.load().link(&key).is_none() { if cx.has_global::<Runtime>() { cx.global_mut::<Runtime>().states.remove(&key); } return }
            // Settled: the sidebar after a restart shows it before the first round.
            if !matches!(state, SyncState::Syncing { .. }) { home.set_last_state(&key, &state) }
        }
    }
}

/// Each top-level folder, where its sync with a bucket stands (off when it has none).
pub fn rebuild(cx: &mut App) {
    let Some(rt) = cx.try_global::<Runtime>() else { return };
    let cfg = rt.home.load();
    let tops = cx.try_global::<crate::shared_store::SharedStore>().map(|s| s.shown_tops()).unwrap_or_default();
    let mut out = Vec::with_capacity(tops.len());
    for (key, name, _path, _) in tops {
        let link = cfg.link(&key).cloned();
        // A bucket chosen away (an account chosen instead) keeps no folder: they are only on
        // this computer, and 停止同步's late news is not a state either.
        let on = cfg.active && link.is_some();
        let state = match on {
            true => rt.states.get(&key).cloned().or_else(|| rt.home.last_state(&key)).unwrap_or(SyncState::Off),
            false => SyncState::Off,
        };
        out.push(FolderSync { key, name, library: on.then(|| link.as_ref().map(|l| l.branch())).flatten(), state, conflicts: 0 });
    }
    let st = cx.default_global::<S3>();
    st.config = cfg;
    if st.status != out { st.status = out }
}

/// Folders a bucket keeps: 设置 › 同步's folder list shows them as syncing, with the
/// bucket's state, so its own 同步 / 取消同步 buttons serve them too (the action
/// routes to the bucket, `cloud::ui::cloud_act`).
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub fn fill_unlinked(folders: &mut [FolderSync], buckets: &[FolderSync]) {
    for f in folders.iter_mut().filter(|f| f.library.is_none()) {
        if let Some(s) = buckets.iter().find(|s| s.key == f.key && s.library.is_some()) {
            f.library = s.library.clone();
            f.state = s.state.clone();
        }
    }
}
