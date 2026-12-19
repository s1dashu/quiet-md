//! The conflict records a page's bars show (`editor::conflict_bar`), read for the window: the sync's, of
//! every top-level folder holding the page's file, and this computer's, from saves that merged a change made
//! outside (`Store::save_editor_since`); and a pick on a bar for one of the latter, applied here.

use crate::cloud::{Cloud, Keep};
use crate::shared_store::SharedStore;
use fdl_core::remote::cloud::conflict::Conflict;
use gpui::App;
use std::path::{Path, PathBuf};

/// Every top-level folder holding `id`'s file, with its path there: the one it was opened from and
/// any it is inside of too (Quiet Notes holds Quiet Notes/Han Meimei, added on its own), whose
/// records name it by another path.
fn roots(store: &SharedStore, id: &str) -> Vec<(String, String)> {
    let Some(file) = store.file_path(id) else { return vec![] };
    store.top_keys_dirs().into_iter().filter_map(|(k, dir)| file.strip_prefix(&dir).ok().map(|r| (k, r.to_string_lossy().replace('\\', "/")))).collect()
}

/// How many records the folders holding `id`'s file have: the bars are read again when it moves.
pub fn count(store: &SharedStore, id: &str, cx: &App) -> usize {
    roots(store, id).iter().map(|(k, _)| Cloud::folder(k, cx).map_or(0, |f| f.conflicts)).sum()
}

/// `id`'s conflict records: the sync's (of every folder holding it with any, `count` of them) and this
/// computer's from saves that merged a change made outside.
pub fn records(store: &SharedStore, id: &str, count: usize) -> Vec<(PathBuf, Conflict)> {
    let mut records = vec![];
    for (key, rel) in roots(store, id) {
        if count > 0 { for r in Cloud::conflicts(&key, &rel) { if !records.iter().any(|(f, _)| *f == r.0) { records.push(r) } } }
        // A save that merged a change made outside keeps its records in this computer's data, synced or
        // not (`Store::save_editor_since`).
        for r in fdl_core::remote::cloud::conflict::load(&fdl_core::app_dirs::local_data_dir(), &key, &rel) {
            if !records.iter().any(|(f, _)| *f == r.0) { records.push(r) }
        }
    }
    records
}

/// A record of a save's merge with a change made outside (`Store::save_editor_since`), in this
/// computer's data rather than the sync's: the pick goes to the file here, the record goes, and
/// the page takes the file in as any outside change. False: not one of those (the sync's own).
pub fn resolve_local(store: &SharedStore, record: &Path, keep: Keep) -> bool {
    use fdl_core::remote::cloud::conflict::{self, Pick};
    if !record.starts_with(fdl_core::app_dirs::local_data_dir().join("roots")) { return false }
    // `<data>/roots/<key>/conflicts/<id>/<time>.json`
    let Some(key) = record.ancestors().nth(3).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()) else { return false };
    let Some(dir) = store.top_keys_dirs().into_iter().find(|(k, _)| *k == key).map(|(_, d)| d) else { return false };
    let Ok(c) = std::fs::read(record).map_err(anyhow::Error::from).and_then(|b| Ok(serde_json::from_slice::<Conflict>(&b)?)) else { return false };
    // the sync's and Feishu's own records may sit in the same data: those go to their runtime
    if !c.outside { return false }
    let pick = match keep { Keep::Mine => Pick::Mine, Keep::Theirs => Pick::Theirs, Keep::Both => Pick::Both };
    use fdl_core::remote::engine::Folder;
    let folder = fdl_core::remote::engine::Dir(dir);
    let current = folder.read(&c.path).unwrap_or_default();
    if let Some(bytes) = conflict::apply(&current, &c, pick) && let Err(e) = folder.write(&c.path, &bytes) {
        crate::logging::write(&format!("conflict: writing {}: {e:#}", c.path));
        return true
    }
    let _ = conflict::resolve(record);
    true
}
