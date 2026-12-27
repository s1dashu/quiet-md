//! The window's side of `disk_poll` (its `impl Workspace`): moved here from src/disk_poll.rs,
//! which keeps the feature's own types and logic.

use crate::disk_watch::{Target, Watch};
use crate::shared_store::SharedStore;
use crate::store::FolderShape;
use gpui::{App, AsyncApp, EntityId};
use std::{collections::HashMap, path::PathBuf, time::Duration};
use crate::disk_poll::{ChangedFolder, Changes, RUNNING, on_external_change};

/// With each window; the look runs while one is open and stops with the last.
pub fn start(cx: &mut App) {
    if RUNNING.replace(true) { return }
    cx.spawn(async |cx: &mut AsyncApp| { run(cx).await; RUNNING.set(false); }).detach();
}

fn windows(cx: &App) -> Vec<crate::app::Win> { crate::app::workspaces(cx).into_iter().collect() }

/// Every open top-level folder, and each window's open document's own folder (it may be outside them).
fn targets(mut t: Vec<Target>, files: Vec<PathBuf>) -> Vec<Target> {
    for file in files {
        // A document that is a link: the folder of the file it points to too, where that file changes.
        let real = fdl_core::links::is_link(&file).then(|| fdl_core::links::contents(&file).ok()).flatten();
        for dir in [Some(&file), real.as_ref()].into_iter().flatten().filter_map(|p| p.parent()) {
            if !t.iter().any(|x| dir.starts_with(&x.path)) { t.push(Target { path: dir.to_path_buf(), deep: false }); }
        }
    }
    t
}

async fn run(cx: &mut AsyncApp) {
    let bg = cx.background_executor().clone();
    let shape = |mut previous: HashMap<PathBuf, FolderShape>, dirs: Vec<(String, PathBuf)>| bg.spawn(async move {
        let mut next = HashMap::new();
        let mut shapes = Vec::with_capacity(dirs.len());
        for (key, dir) in dirs {
            let mut folder = previous.remove(&dir).unwrap_or_default();
            shapes.push((key, folder.poll(&dir)));
            next.insert(dir, folder);
        }
        (next, shapes)
    });
    let dirs = |cx: &mut AsyncApp| cx.update(|cx| cx.try_global::<SharedStore>().map(|s| s.top_keys_dirs()).unwrap_or_default());
    let writes = |cx: &mut AsyncApp| cx.update(|cx| cx.try_global::<SharedStore>().map(|s| s.top_keys_dirs().into_iter().map(|(k, _)| { let n = s.writes(&k); (k, n) }).collect()).unwrap_or_default());
    let (mut folders, mut last) = shape(HashMap::new(), dirs(cx)).await;
    let mut last_writes: HashMap<String, Option<u64>> = writes(cx);
    // Each window's open file as last looked at.
    let mut last_files: HashMap<EntityId, Option<(PathBuf, _, u64)>> = HashMap::new();
    let mut paths: Option<Vec<PathBuf>> = Some(vec![]);
    let mut watch = Watch::default();
    // A look put off (a write on its way, a rename open) is tried again soon.
    let mut soon = false;
    loop {
        let open = cx.update(|cx| windows(cx));
        if open.is_empty() { break }
        // Symlink metadata and resolving its destination may hydrate a cloud file.
        let (roots, files) = cx.update(|cx| {
            let roots = cx.global::<SharedStore>().top_keys_dirs().into_iter().map(|(_, path)| Target { path, deep: true }).collect();
            let files = open.iter().filter_map(|w| w.read_with(cx, |w, _| w.current.as_ref().and_then(|id| w.store.file_path(id))).ok().flatten()).collect();
            (roots, files)
        });
        watch.follow(bg.spawn(async move { targets(roots, files) }).await);
        // Reported changes leave a look every half minute for what the system can't report (a
        // folder's parent renamed, `folders.json` moves); without them, every couple of seconds
        // while a window is seen, every half minute while none is.
        let shown = cx.update(|cx| open.iter().any(|w| w.update(cx, |_, window, _| window.is_visible()).unwrap_or(false)));
        let fallback = Duration::from_secs(if soon || (shown && !watch.covers()) { 2 } else { 30 });
        watch.wait(Some(fallback), &bg).await;
        let open = cx.update(|cx| windows(cx));
        if open.is_empty() { break }
        let entities: Vec<_> = cx.update(|cx| open.iter().filter_map(|w| w.entity(cx).ok()).collect());
        let busy = cx.update(|cx| { let s = cx.global::<SharedStore>(); s.file_task_busy() || s.loading() || entities.iter().any(|w| w.read(cx).tree_writes_pending()) });
        soon = busy;
        // A top-level folder gone from the disk leaves the sidebar (and nothing is written there
        // any more); one that is back returns. The first window tells the others.
        if !busy && let Some(w) = entities.first() {
            let paths = cx.update(|cx| cx.global::<SharedStore>().top_folders().into_iter().map(|(_, _, p, _)| p).collect());
            let presence = bg.spawn(async move { folder_presence(paths) }).await;
            cx.update(|cx| w.update(cx, |w, cx| { let _s = crate::devtools::span("check-folders"); w.check_folders(&presence, cx) }));
        }
        let (next, now) = shape(folders, dirs(cx)).await;
        folders = next;
        match (paths.as_mut(), watch.take_paths()) { (Some(p), Some(more)) => p.extend(more), (_, None) => paths = None, _ => {} }
        // Each window's own open document.
        let mut open_files = vec![];
        last_files.retain(|id, _| entities.iter().any(|w| w.entity_id() == *id));
        for w in &entities {
            let path = cx.update(|cx| { let w = w.read(cx); w.current.as_ref()
                .filter(|id| !w.store.file_task_busy() && !w.tree_writes_pending() && w.store.kind(id) != crate::doc_kind::DocKind::Table)
                .and_then(|id| w.store.file_path(id)) });
            let file = bg.spawn(async move {
                let path = path?;
                let meta = fdl_core::vfs::metadata(&path).ok()?;
                Some((path, meta.modified().ok()?, meta.len()))
            }).await;
            let seen = last_files.entry(w.entity_id()).or_default();
            if file == *seen { continue }
            let settled = cx.update(|cx| w.update(cx, |w, cx| { let _s = crate::devtools::span("refresh-external"); w.refresh_external(None, cx) }));
            #[cfg(feature = "devtools")]
            eprintln!("disk-poll: window {:?} looked at {:?}, settled {settled}", w.entity_id(), file.as_ref().map(|f| &f.0));
            // the same document changed (not another one opened since)
            if let (Some((p, ..)), Some((q, ..))) = (&file, &*seen) && p == q && !open_files.contains(p) { open_files.push(p.clone()); }
            *seen = if settled { file } else { None };
            soon |= !settled;
        }
        let mut changes = Changes { open_files, ..Default::default() };
        // What the app wrote is counted from the last look that took the folders' changes in.
        let mut settled_writes = true;
        if now != last {
            // Only what changed; a top-level folder just added is listed as it is added.
            let changed: Vec<String> = now.iter().filter(|(k, s)| last.iter().any(|(l, t)| l == k && t != s)).map(|(k, _)| k.clone()).collect();
            // Not while a window has a rename open (the row under the field would be rebuilt) or a write on its way.
            let relisted = cx.update(|cx| {
                if entities.iter().any(|w| { let w = w.read(cx); w.rename.is_some() || w.move_dlg.is_some() || w.tree_writes_pending() }) { return false }
                let s = cx.global::<SharedStore>();
                if s.file_task_busy() || s.loading() { return false }
                entities.first().is_some_and(|w| w.update(cx, |w, cx| w.relist(changed.clone(), cx)))
            });
            settled_writes = relisted;
            if relisted {
                let wrote = writes(cx);
                let places: HashMap<String, PathBuf> = dirs(cx).into_iter().collect();
                changes.folders = changed.into_iter().map(|key| ChangedFolder {
                    wrote_here: wrote.get(&key) != last_writes.get(&key), path: places.get(&key).cloned().unwrap_or_default(), key,
                }).collect();
                last = now;
            } else { soon = true }
        }
        if settled_writes { last_writes = writes(cx); }
        // a 文件夹表 follows its pages' contents too, which change no folder's shape
        cx.update(|cx| crate::table::follow_folders(cx, &mut paths));
        if changes.folders.is_empty() && changes.open_files.is_empty() { continue }
        changes.paths = paths.replace(vec![]);
        cx.update(|cx| on_external_change(cx, &changes));
    }
}

// An I/O error on a virtual drive is not evidence the folder disappeared.
fn folder_presence(paths: Vec<PathBuf>) -> HashMap<PathBuf, bool> {
    use fdl_core::vfs::PathExt as _;
    paths.into_iter().filter_map(|path| {
        let here = path.join(fdl_core::library_paths::INTERNAL).join("format.json").fs_try_exists().ok()?;
        Some((path, here))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polling_tracks_external_parents_and_missing_libraries() {
        let base = fdl_core::vfs::TestDir::new("poll-folders");
        let dir = base.join("notes");
        let meta = dir.join(fdl_core::library_paths::INTERNAL);
        fdl_core::vfs::create_dir_all(&meta).unwrap();
        fdl_core::vfs::write(meta.join("format.json"), b"{}").unwrap();
        let other = base.join("other");
        let found = folder_presence(vec![dir.clone(), other.clone()]);
        assert!(found[&dir] && !found[&other]);
        let roots = vec![Target { path: dir.clone(), deep: true }];
        let watched = targets(roots, vec![dir.join("sub/a.md"), other.join("b.md"), other.join("c.md")]);
        assert_eq!(watched, [Target { path: dir, deep: true }, Target { path: other, deep: false }]);
    }
}
