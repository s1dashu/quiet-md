use crate::store::{Entry, FileState, FileDelta};
use std::collections::VecDeque;

#[derive(Clone)]
pub(crate) struct Record { pub(crate) token: u64, pub(crate) label: &'static str, pub(crate) changes: Vec<FileDelta>, pub(crate) entries: Vec<(Option<Entry>, Option<Entry>)>,
    /// Pages this step moved into another top-level folder: undone by moving them back (`Store::move_across`).
    pub(crate) across: Vec<Across>,
    /// Top-level folders this step took off the sidebar with their folder (deleted through the one
    /// holding them): back on it when undone, off again when redone.
    pub(crate) tops: Vec<fdl_core::top_folders::TopFolderEntry>,
    /// Places only, no file touched: 置顶's (id, `pin_order` before, after) and the top-level folders'
    /// order (keys before, after), dragged by hand.
    pub(crate) places: Places,
    /// Pictures this step put elsewhere, from where to where (`masonry::files`).
    pub(crate) pics: Vec<(std::path::PathBuf, std::path::PathBuf)> }

#[derive(Clone, Default)]
pub(crate) struct Places { pub pins: Vec<(String, Option<String>, Option<String>)>, pub tops: Option<(Vec<String>, Vec<String>)> }

/// A change as the window's rows have it, at a top-level folder's top level (under its row), not as its library does.
pub(crate) fn rows_only(c: &FileDelta) -> bool {
    [&c.before, &c.after].into_iter().flatten().any(|s| s.parent.as_deref().is_some_and(|p| crate::shared_store::top_of_row(p).is_some()))
}

/// A page (or folder) moved from top-level folder `from` to `to`, with its place in each as that library has it.
#[derive(Clone)]
pub(crate) struct Across { pub(crate) id: String, pub(crate) from: String, pub(crate) to: String, pub(crate) before: FileState, pub(crate) after: FileState }
#[derive(Default)]
pub(crate) struct FileHistory {
    pub(crate) undo: Vec<Record>, pub(crate) redo: Vec<Record>, pub(crate) next: u64,
    pub busy: bool,
    pub(crate) requests: VecDeque<bool>,
}

/// Whose ⌘Z it is: the folders', unless a field of the workspace's own (重命名, 搜索, 移动到) or the open
/// document has the keys.
pub(crate) fn files_take_undo(field: bool, doc_keys: bool) -> bool { !field && !doc_keys }

#[cfg(test)]
mod tests {
    // (`test` here is GPUI's, through the glob)
    use super::*;

    /// The report (2026-11-27): 创建副本 of a 数据库 on a folder's page, the copy opened and a cell edited,
    /// ⌘Z undid the 创建副本. Whatever the folders did last, the document's keys keep its ⌘Z, its own
    /// history spent or not; back in the sidebar or a folder's page, ⌘Z is the folders' again.
    #[core::prelude::v1::test]
    fn the_folders_undo_only_without_the_document() {
        let mut h = FileHistory::default();
        h.undo.push(Record { token: 1, label: "创建副本", changes: vec![], entries: vec![], across: vec![], tops: vec![], places: Places::default(), pics: vec![] });
        let mut table = fdl_core::table::Doc::new(fdl_core::table::Base::blank_seeded(0, 2));
        let (t, f) = (table.base.tables[0].id, table.base.tables[0].fields[0].id);
        let r = table.base.tables[0].records[0].id;
        assert!(table.set_cells(t, vec![(r, f, fdl_core::table::Value::Text("改过".into()))]));
        // in the table: its ⌘Z, the cell back, the folders' step still there
        assert!(!files_take_undo(false, true));
        assert!(table.undo());
        assert_eq!(h.undo.len(), 1);
        // its history spent: still not the folders'
        assert!(!files_take_undo(false, true) && !table.undo());
        // the sidebar or the folder's page: the folders'; a field of the workspace's own keeps its keys
        assert!(files_take_undo(false, false));
        assert!(!files_take_undo(true, false));
    }
}
