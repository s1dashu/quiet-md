//! The window's side of `loading` (its `impl Workspace`): moved here from src/loading.rs,
//! which keeps the feature's own types and logic.
#[cfg(not(target_family = "wasm"))]
use {crate::loading::{Load, LISTED_IN_WAIT, WAIT, finish}, crate::store::{ListProgress, Store}, std::{sync::Arc, time::Duration}, web_time::Instant};
use gpui::*;

/// Never restore a partial tab layout: missing targets, folders and split
/// panes wait for the verified listing. The sidebar can still show its roots.
pub(crate) fn preview(store: &crate::shared_store::SharedStore) -> (crate::shared_store::Rows, bool) {
    use crate::tabs::SavedNode;
    let saved = store.settings().tabs;
    let targets = match saved {
        None => Some(vec![]),
        Some(v) => match serde_json::from_value::<SavedNode>(v) {
            Ok(SavedNode::Pane { tabs, active, .. }) if active < tabs.len() => tabs.into_iter().map(|t| t.target).collect::<Option<Vec<_>>>(),
            _ => None,
        },
    };
    let rows = store.startup_rows(targets.as_deref().unwrap_or_default());
    let ready = targets.is_some_and(|ids| if ids.is_empty() {
        crate::entries::last_read(&rows).is_some()
    } else {
        ids.iter().all(|id| rows.iter().any(|e| e.id == *id && e.meta.folder.is_none()))
    });
    (rows, ready)
}

/// The entries a new window starts with: listed here when quick enough,
/// else none for now (`None`): the listing goes on in the background and
/// every window takes its result (`Workspace::loaded`).
#[cfg(target_family = "wasm")]
pub fn begin(store: &mut crate::shared_store::SharedStore, _: &mut App) -> Option<crate::shared_store::Rows> { Some(store.list()) }

#[cfg(target_family = "wasm")]
pub fn begin_added(store: &mut crate::shared_store::SharedStore, _: &str, _: &mut App) -> Option<crate::shared_store::Rows> { Some(store.list()) }

#[cfg(not(target_family = "wasm"))]
pub fn begin(store: &mut crate::shared_store::SharedStore, cx: &mut App) -> Option<crate::shared_store::Rows> {
    // Once a launch; a window opened while it runs waits with the others.
    // A window opened after it lists again, and the windows open already take that list too:
    // all of them hold one (entries.rs) instead of each its own.
    if let Some(l) = cx.try_global::<Load>() {
        l.done?;
        let rows = store.list();
        crate::app::session::share_with_all(cx, rows.clone());
        return Some(rows)
    }
    let keys = store.top_folders().into_iter().map(|(k, ..)| k).collect();
    start(store, keys, false, cx)
}

/// Top-level folder `key`, just added (添加文件夹…), listed the same way: here when
/// quick enough, else in the background with the layer over the page once it takes a while.
#[cfg(not(target_family = "wasm"))]
pub fn begin_added(store: &mut crate::shared_store::SharedStore, key: &str, cx: &mut App) -> Option<crate::shared_store::Rows> {
    start(store, vec![key.to_string()], true, cx)
}

#[cfg(not(target_family = "wasm"))]
fn start(store: &mut crate::shared_store::SharedStore, keys: Vec<String>, over: bool, cx: &mut App) -> Option<crate::shared_store::Rows> {
    let writers: Vec<(String, Store)> = keys.into_iter().filter_map(|k| store.top_writer(&k).map(|w| (k, w))).collect();
    // a big library takes longer than `WAIT` to list: the window opens without waiting for it
    let big = writers.iter().map(|(_, w)| w.indexed()).sum::<usize>() > LISTED_IN_WAIT;
    let progress = Arc::new(ListProgress::default());
    let counted = progress.clone();
    let started = Instant::now();
    // 手动排序 numbers every page the first time a folder is opened: for a
    // big library that is a write of every entry, done here too.
    let by_hand = crate::page_order::sorts_by_hand(&store.settings());
    let task = cx.background_executor().spawn(async move {
        writers.into_iter().map(|(k, mut w)| {
            let mut e = w.list_with(Some(&counted), true);
            if by_hand && w.initialize_manual_order().is_ok_and(|c| c) { e = w.list(); }
            (k, w, e)
        }).collect::<Vec<_>>()
    });
    store.begin_loading();
    cx.set_global(Load { started, done: None, fading: None, frames: 0, progress, over, remote: false });
    // A folder added under what the window shows needs no wait: nothing is blank meanwhile.
    match cx.foreground_executor().block_with_timeout(if over || big { Duration::ZERO } else { WAIT }, task) {
        Ok(done) => {
            let entries = finish(store, done);
            cx.global_mut::<Load>().done = Some(Instant::now());
            crate::devtools::mark("listed");
            fdl_core::perf::mark_n("listed", entries.len());
            Some(entries)
        }
        Err(task) => {
            crate::logging::write("library: listing in the background");
            cx.spawn(async move |cx| {
                let done = task.await;
                cx.update(|cx| {
                    let back = Instant::now();
                    let mut store = cx.global::<crate::shared_store::SharedStore>().clone();
                    let entries = finish(&mut store, done);
                    cx.global_mut::<Load>().done = Some(back);
                    let taken = back.elapsed();
                    for handle in crate::app::workspaces(cx).into_iter() {
                        let entries = entries.clone();
                        let _ = handle.update(cx, |ws, window, cx| ws.loaded(entries, window, cx));
                    }
                    crate::devtools::mark("listed");
                    fdl_core::perf::mark_n("listed", entries.len());
                    crate::logging::write(&format!("library: listed {} entries in {:.2} s; taken over in {} ms, windows {} ms",
                        entries.len(), back.duration_since(started).as_secs_f32(), taken.as_millis(), back.elapsed().saturating_sub(taken).as_millis()));
                });
            }).detach();
            None
        }
    }
}
