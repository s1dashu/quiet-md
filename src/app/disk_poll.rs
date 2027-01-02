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
    // A real file watcher wakes the loop from outside GPUI's deterministic test scheduler.
    if cx.is_test() || RUNNING.replace(true) { return }
    cx.spawn(async |cx: &mut AsyncApp| { run(cx).await; RUNNING.set(false); }).detach();
}

fn windows(cx: &App) -> Vec<crate::app::Win> { crate::app::workspaces(cx).into_iter().collect() }

type FileStamp = (PathBuf, web_time::SystemTime, u64);

fn file_stamp(path: PathBuf) -> std::io::Result<FileStamp> {
    let m = fdl_core::vfs::metadata(&path)?;
    Ok((path, m.modified()?, m.len()))
}

// Only read the open note's sidecars when their stamps change. A partial
// sync write must leave the previous stamps in place for the next poll.
fn probe_comments(base: PathBuf, id: String, old: Vec<FileStamp>)
    -> anyhow::Result<(Vec<FileStamp>, Option<fdl_core::comment_sidecar::Sidecar>)> {
    use fdl_core::{comment_sidecar::Sidecar, vfs};
    let devices = match vfs::read_dir(base) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((vec![], None)),
        Err(e) => return Err(e.into()),
    };
    let mut stamps = vec![];
    let name = format!("{id}.json");
    for dev in devices {
        let dev = dev?;
        if !dev.file_type()?.is_dir() { continue }
        if let Some(stamp) = polled_file(file_stamp(dev.path().join(&name)))? { stamps.push(stamp); }
    }
    stamps.sort_by(|a, b| a.0.cmp(&b.0));
    if stamps == old || stamps.is_empty() { return Ok((stamps, None)) }
    let mut files = vec![];
    for (path, ..) in &stamps { files.push(serde_json::from_str(&vfs::read_to_string(path)?)?); }
    Ok((stamps, Some(Sidecar::merged(&files))))
}

// A network or sharing error is not a deletion. Retain the last stamp and
// retry off-thread instead of immediately repeating the I/O on the window.
fn polled_file(result: std::io::Result<FileStamp>) -> std::io::Result<Option<FileStamp>> {
    match result {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

// A virtual drive's stat can outlast an autosave. Decide whether to read
// the saved bytes only after the stat, while still doing both I/O steps off the UI.
async fn probe_file(bg: &gpui::BackgroundExecutor, path: PathBuf, previous: Option<&FileStamp>, clean_now: impl FnOnce() -> bool)
    -> std::io::Result<(Option<FileStamp>, Option<String>)> {
    let file = bg.spawn(async move { polled_file(file_stamp(path)) }).await?;
    let text = if let (Some(f), Some(old)) = (&file, previous) && f != old && f.0 == old.0 && clean_now() {
        let probe = f.clone();
        bg.spawn(async move { prefetch_text(&probe) }).await
    } else { None };
    Ok((file, text))
}

fn prefetch_text(file: &FileStamp) -> Option<String> {
    let (path, _, len) = file;
    const LIMIT: u64 = 8 << 20;
    if *len == 0 || *len > LIMIT
        || !(crate::local_files::is_markdown_path(path) || path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xml")))
        || fdl_core::vfs::is_dataless(path) { return None }
    let bytes = fdl_core::vfs::read_bounded(path, LIMIT).ok()?;
    if bytes.len() as u64 != *len { return None }
    String::from_utf8(bytes).ok()
}

/// Every open top-level folder, and each window's open document's own folder (it may be outside them).
fn targets(mut t: Vec<Target>, files: Vec<PathBuf>) -> Vec<Target> {
    for file in files {
        // A document that is a link: the folder of the file it points to too, where that file changes.
        let real = fdl_core::links::is_link(&file).then(|| fdl_core::links::contents(&file).ok()).flatten();
        for dir in [Some(&file), real.as_ref()].into_iter().flatten().filter_map(|p| p.parent()) {
            if !t.iter().any(|x| dir == x.path || (x.deep && dir.starts_with(&x.path))) { t.push(Target { path: dir.to_path_buf(), deep: false }); }
        }
    }
    t
}

fn split_files(w: &super::Workspace) -> Vec<(String, PathBuf)> {
    if w.tabs.compact.get() || w.tabs.panes.len() < 2 { return vec![] }
    let mut files = vec![];
    for pane in &w.tabs.panes {
        let Some(tab) = pane.tabs.get(pane.active).and_then(|t| t.state.as_ref()) else { continue };
        let Some(id) = tab.current.as_ref() else { continue };
        if tab.pending.is_some() || tab.editor.is_none() { continue }
        if tab.view != crate::shell::View::Doc || w.current.as_ref() == Some(id)
            || !w.store.is_markdown(id)
            || files.iter().any(|(other, _)| other == id) { continue }
        if let Some(path) = w.store.file_path(id) { files.push((id.clone(), path)); }
    }
    files
}

fn split_busy(w: &super::Workspace, id: &str, cx: &App) -> bool {
    let same = |doc: &str| w.store.same_file(doc, id);
    (w.current.as_deref().is_some_and(same) && (w.unsaved || w.autosave.busy() || w.previewing(cx)
        || w.editor.as_ref().is_some_and(|e| e.read(cx).marked.is_some())))
        || w.tabs.panes.iter().flat_map(|p| &p.tabs).filter_map(|t| t.state.as_ref())
            .any(|s| (s.unsaved || s.versions.read(cx).preview.is_some()
                || s.editor.as_ref().is_some_and(|e| e.read(cx).marked.is_some())) && s.current.as_deref().is_some_and(same))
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
    let mut last_files: HashMap<EntityId, Option<FileStamp>> = HashMap::new();
    let mut last_comments: HashMap<EntityId, Vec<FileStamp>> = HashMap::new();
    let mut last_splits = HashMap::new();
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
            let files = open.iter().filter_map(|w| w.read_with(cx, |w, _| {
                let current = w.current.as_ref().and_then(|id| w.store.file_path(id));
                current.into_iter().chain(split_files(w).into_iter().map(|(_, path)| path)).collect::<Vec<_>>()
            }).ok()).flatten().collect();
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
        last_comments.retain(|id, _| last_files.contains_key(id));
        for w in &entities {
            let target = cx.update(|cx| {
                let w = w.read(cx);
                let id = w.current.as_ref()?;
                if w.store.file_task_busy() || w.tree_writes_pending() || w.store.kind(id) == crate::doc_kind::DocKind::Table { return None }
                Some((id.clone(), w.store.file_path(id)?))
            });
            let seen = last_files.entry(w.entity_id()).or_default();
            let Some((id, path)) = target else { *seen = None; continue };
            let Ok((file, text)) = probe_file(&bg, path.clone(), seen.as_ref(), || cx.update(|cx| {
                let w = w.read(cx);
                !w.unsaved && w.current.as_ref() == Some(&id) && w.store.file_path(&id).as_ref() == Some(&path)
            })).await else { soon = true; continue };
            // A slow stat can outlive a tab switch, rename or move.
            let current = cx.update(|cx| {
                let w = w.read(cx);
                w.current.as_ref() == Some(&id) && !w.store.file_task_busy() && !w.tree_writes_pending() && w.store.file_path(&id).as_ref() == Some(&path)
            });
            if !current { *seen = None; soon = true; continue }
            if file == *seen {
                let idle = |cx: &App| !entities.iter().any(|other| split_busy(other.read(cx), &id, cx));
                let base = cx.update(|cx| {
                    let w = w.read(cx);
                    if file.is_none() || !w.store.is_markdown(&id) || !idle(cx) { return None }
                    w.store.with(Some(&id), |s| Ok(s.comments_base())).ok()
                });
                let Some(base) = base else { continue };
                let old = last_comments.get(&w.entity_id()).cloned().unwrap_or_default();
                let doc_id = id.clone();
                let Ok((stamps, incoming)) = bg.spawn(async move { probe_comments(base, doc_id, old) }).await else { soon = true; continue };
                if let Some(sidecar) = incoming {
                    let accepted = cx.update(|cx| idle(cx) && w.update(cx, |w, cx| {
                        if w.current.as_ref() != Some(&id) || w.store.file_path(&id).as_ref() != Some(&path)
                            || w.store.file_task_busy() || w.tree_writes_pending() || w.store.loading() { return false }
                        let Some(editor) = &w.editor else { return false };
                        let e = editor.read(cx);
                        if e.rest.is_some() || e.board_busy(cx) { return false }
                        let Ok(Some(next)) = w.store.with(Some(&id), |s| {
                            if s.saving(&id) { return Ok(None) }
                            Ok(Some(s.refresh_comments(&id, &e.core.doc, sidecar)))
                        }) else { return false };
                        if let Some(doc) = next { w.adopt_revision(&id, doc, true, cx); }
                        true
                    }));
                    if !accepted { soon = true; continue }
                }
                last_comments.insert(w.entity_id(), stamps);
                continue
            }
            last_comments.remove(&w.entity_id());
            let settled = cx.update(|cx| w.update(cx, |w, cx| {
                if let (Some((path, ..)), Some(text), Some(id)) = (&file, &text, &w.current)
                    && !w.unsaved && !w.store.file_task_busy() && !w.tree_writes_pending()
                    && w.store.with(Some(id), |s| Ok(s.poll_matches_save(id, path, text))).unwrap_or(false) {
                    return true
                }
                let _s = crate::devtools::span("refresh-external");
                w.refresh_external(None, cx)
            }));
            #[cfg(feature = "devtools")]
            eprintln!("disk-poll: window {:?} looked at {:?}, settled {settled}", w.entity_id(), file.as_ref().map(|f| &f.0));
            // the same document changed (not another one opened since)
            if let (Some((p, ..)), Some((q, ..))) = (&file, &*seen) && p == q && !open_files.contains(p) { open_files.push(p.clone()); }
            *seen = if settled { file } else { None };
            soon |= !settled;
        }
        // Only the visible tab of each unfocused pane. Never switch focus to reload.
        let mut next_splits = HashMap::new();
        for window in &entities {
            for (id, path) in cx.update(|cx| split_files(window.read(cx))) {
                let key = (window.entity_id(), id.clone());
                let previous = last_splits.remove(&key);
                let idle = |cx: &App| !entities.iter().any(|other| split_busy(other.read(cx), &id, cx));
                let (stamp, text) = match probe_file(&bg, path, previous.as_ref(), || cx.update(|cx| idle(cx))).await {
                    Ok((Some(stamp), text)) => (stamp, text),
                    Ok((None, _)) => continue,
                    Err(_) => {
                        if let Some(old) = previous { next_splits.insert(key, old); }
                        soon = true;
                        continue
                    }
                };
                let settled = previous.as_ref() == Some(&stamp) || cx.update(|cx| {
                    // A gesture, edit or new window can start while the read is pending.
                    if windows(cx).into_iter().filter_map(|h| h.entity(cx).ok()).any(|other| split_busy(other.read(cx), &id, cx)) { return false }
                    window.update(cx, |w, cx| {
                        // The pane may have changed during the stat.
                        if w.store.file_task_busy() || w.store.loading() || w.tree_writes_pending()
                            || !split_files(w).iter().any(|(doc, path)| doc == &id && path == &stamp.0) { return false }
                        match w.store.with(Some(&id), |s| {
                            if s.saving(&id) { return Ok(None) }
                            if text.as_deref().is_some_and(|disk| s.poll_matches_save(&id, &stamp.0, disk)) {
                                return Ok(Some(None))
                            }
                            s.refresh_external(&id).map(Some)
                        }) {
                            Ok(Some(doc)) => {
                                if let Some(doc) = doc {
                                    w.adopt_external(&id, doc, cx);
                                    if !open_files.contains(&stamp.0) { open_files.push(stamp.0.clone()); }
                                }
                                true
                            }
                            _ => false,
                        }
                    })
                });
                if settled { next_splits.insert(key, stamp); } else { soon = true; }
            }
        }
        last_splits = next_splits;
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
    fn poll_comments_retries_partial_writes_and_ignores_other_notes() {
        use fdl_core::vfs;
        let root = vfs::TestDir::new("poll-comments");
        let dir = root.join("device");
        vfs::create_dir_all(&dir).unwrap();
        let probe = |old| probe_comments(root.to_path_buf(), "note".into(), old);
        vfs::write(dir.join("other.json"), "{").unwrap();
        assert!(probe(vec![]).unwrap().1.is_none());
        vfs::write(dir.join("note.json"), "{").unwrap();
        assert!(probe(vec![]).is_err());
        vfs::write(dir.join("note.json"), r#"{"v":1,"threads":[]}"#).unwrap();
        let (old, update) = probe(vec![]).unwrap();
        assert!(update.is_some());
        assert!(probe(old.clone()).unwrap().1.is_none());
        vfs::write(dir.join("note.json"), r#"{"v":1, "threads":[]}"#).unwrap();
        assert!(probe(old).unwrap().1.is_some());
    }

    #[test]
    fn poll_prefetch_covers_every_markdown_extension_without_reading_html() {
        let dir = fdl_core::vfs::TestDir::new("poll-formats");
        for ext in crate::local_files::MARKDOWN_EXTS.into_iter().chain(["MDX", "html", "pdf"]) {
            let path = dir.join(format!("note.{ext}"));
            fdl_core::vfs::write(&path, "saved").unwrap();
            let file = file_stamp(path).unwrap();
            assert_eq!(prefetch_text(&file).as_deref(), (!matches!(ext, "html" | "pdf")).then_some("saved"));
        }
    }

    #[gpui::test]
    fn poll_prefetch_only_reads_changed_text_at_the_same_path(cx: &mut gpui::TestAppContext) {
        let dir = fdl_core::vfs::TestDir::new("poll-prefetch");
        let path = dir.join("note.md");
        fdl_core::vfs::write(&path, "saved").unwrap();
        let file = file_stamp(path.clone()).unwrap();
        let old = (path.clone(), file.1, 4);
        let bg = cx.executor();
        let read = |previous: Option<&FileStamp>, clean| {
            cx.foreground_executor().block_test(probe_file(&bg, path.clone(), previous, || clean)).unwrap().1
        };
        assert_eq!(read(Some(&old), true).as_deref(), Some("saved"));
        assert_eq!(read(Some(&old), false), None);
        assert_eq!(read(None, true), None);
        assert_eq!(read(Some(&file), true), None);
        assert_eq!(read(Some(&(dir.join("other.md"), file.1, 4)), true), None);
        assert_eq!(prefetch_text(&(path.clone(), file.1, 6)), None);
        fdl_core::vfs::write(&path, [255u8; 5]).unwrap();
        assert_eq!(read(Some(&old), true), None);
    }

    #[gpui::test]
    fn poll_prefetch_checks_save_state_after_the_stat(cx: &mut gpui::TestAppContext) {
        let dir = fdl_core::vfs::TestDir::new("poll-save-state");
        let path = dir.join("note.xml");
        fdl_core::vfs::write(&path, "old").unwrap();
        let old = file_stamp(path.clone()).unwrap();
        fdl_core::vfs::write(&path, "saved").unwrap();
        let bg = cx.executor();
        // At the window callback a second write races the read. The stamp
        // must be the first save's and a different length must not match.
        let (stamp, text) = cx.foreground_executor().block_test(probe_file(&bg, path.clone(), Some(&old), || {
            fdl_core::vfs::write(&path, "newer save").unwrap();
            true
        })).unwrap();
        assert_eq!(stamp.unwrap().2, 5);
        assert_eq!(text, None);
    }

    #[test]
    fn shallow_watches_cover_only_their_own_directory() {
        let base = fdl_core::vfs::TestDir::new("split-watch");
        let dir = base.join("outside");
        let sub = dir.join("sub");
        let watched = targets(vec![], vec![dir.join("a.md"), sub.join("b.md"), sub.join("c.md")]);
        assert_eq!(watched, [Target { path: dir, deep: false }, Target { path: sub, deep: false }]);
    }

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
