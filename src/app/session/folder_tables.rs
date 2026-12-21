//! Pages made, renamed and put in the trash from a table (a folder page's 表格, an Obsidian `.base`):
//! the library session's, as the sidebar's own gestures. The tables themselves are
//! `folder_table::FolderTables`.
use crate::app::Workspace;
use crate::folder_table::{FolderTableAsk, FolderTables, file_name};
use crate::table::BaseState;
use fdl_core::table::folder::Change;
use gpui::*;
use std::path::{Path, PathBuf};

impl Workspace {
    pub(crate) fn folder_tables(window: &mut Window, cx: &mut Context<Self>) -> (Entity<FolderTables>, [Subscription; 2]) {
        let tables = cx.new(|_| FolderTables::default());
        let subs = [cx.observe(&tables, |_, _, cx| cx.notify()), cx.subscribe_in(&tables, window, Self::folder_table_ask)];
        (tables, subs)
    }

    fn folder_table_ask(&mut self, _: &Entity<FolderTables>, ask: &FolderTableAsk, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            FolderTableAsk::Views(f, j) => self.folder_page.read(cx).masonry.set_table_views(f, j),
            FolderTableAsk::Ops { folder, state, ops } => self.folder_table_ops(folder, state, ops.clone(), window, cx),
            FolderTableAsk::OpenPage { folder, path } => if let Some(id) = self.table_row_doc(folder, path, cx) { self.open(&id, window, cx) },
            FolderTableAsk::Toast(msg) => self.show_toast(msg, cx),
        }
    }

    /// The folder on disk behind folder page `folder`: a folder's own, or a top-level folder's.
    pub(crate) fn table_dir(&self, folder: &str) -> Option<PathBuf> {
        match crate::shared_store::top_of_row(folder) { Some(k) => self.store.top_path(k), None => self.store.folder_dir(Some(folder)) }
    }

    /// The document in folder page `folder` that is file `path`.
    fn table_row_doc(&self, folder: &str, path: &Path, cx: &App) -> Option<String> {
        self.level_entries(Some(folder), cx).iter().find(|e| self.store.file_path(&e.id).as_deref() == Some(path)).map(|e| e.id.clone())
    }

    /// An Obsidian `.base`'s table (#498) on folder `dir`: its rows made, renamed and deleted as the
    /// folder table's are. A row deleted and brought back by ⌘Z is a new page here (the folder
    /// table's own keeps which page it trashed).
    pub(crate) fn base_table_ops(&mut self, dir: &Path, state: &Entity<BaseState>, ops: Vec<Change>, window: &mut Window, cx: &mut Context<Self>) {
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let want = real(dir);
        let top = self.store.top_keys_dirs().into_iter().find(|(_, p)| real(p) == want).map(|(k, _)| crate::shared_store::top_row(&k));
        let folder = top.or_else(|| self.entries.iter().find(|e| e.meta.folder.is_some() && self.store.folder_dir(Some(&e.id)).is_some_and(|d| real(&d) == want)).map(|e| e.id.clone()));
        let Some(folder) = folder else { return self.show_toast_kind(crate::ui::ToastKind::Error, crate::l10n::tr("这个文件夹不在文档库里，不能在这里新建、改名或删除页面", "This folder isn't in the library: pages can't be added, renamed or deleted here"), cx) };
        self.folder_table_ops(&folder, state, ops, window, cx);
    }

    /// New, renamed and deleted rows: pages made, renamed and put in the trash as the sidebar does.
    fn folder_table_ops(&mut self, folder: &str, state: &Entity<BaseState>, ops: Vec<Change>, window: &mut Window, cx: &mut Context<Self>) {
        // what the rows say of the pages already there is in their files before anything moves
        state.update(cx, |s, _| s.write());
        let mut trash = vec![];
        for op in ops {
            match op {
                Change::Create { rec, title, .. } if self.folder_tables.read(cx).trashed(folder, rec).is_some() => {
                    let id = self.folder_tables.update(cx, |t, _| t.untrash(folder, rec)).unwrap_or_default();
                    match self.store.restore(&id) {
                        Ok(_) => {
                            let file = self.store.file_path(&id).map(|p| file_name(&p)).unwrap_or_default();
                            state.update(cx, |s, _| s.folder_restored(rec, &file, &title));
                        }
                        Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("恢复失败：{}", "Could not restore: {}", crate::l10n::diagnostic(&e.to_string()))),
                    }
                }
                Change::Create { rec, title, sets } => {
                    let doc = crate::model::Document { title: crate::model::RichText::plain(title.clone()), ..Default::default() };
                    let front = fdl_core::table::folder::new_page(&sets);
                    match self.store.create_markdown_in(&doc, &front, Some(folder)) {
                        Ok(id) => {
                            let file = self.store.file_path(&id).map(|p| file_name(&p)).unwrap_or_default();
                            state.update(cx, |s, cx| s.folder_created(rec, &file, &title, cx));
                        }
                        Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
                    }
                }
                Change::Rename { file, title } => {
                    let Some(id) = self.table_row_doc(folder, &file, cx) else { continue };
                    self.rename_ahead(&id, &id, &title, cx);
                    self.settle_tree_writes(cx);
                    let to = self.store.file_path(&id).map(|p| file_name(&p)).unwrap_or_default();
                    state.update(cx, |s, _| s.folder_renamed(&file_name(&file), &to, &title));
                }
                Change::Trash { rec, file } => if let Some(id) = self.table_row_doc(folder, &file, cx) {
                    self.folder_tables.update(cx, |t, _| t.trash(folder, rec, id.clone()));
                    trash.push(id)
                },
                Change::Props { .. } => {}
            }
        }
        if let [id] = trash.as_slice() { self.ask_delete(id, window, cx); }
        else if !trash.is_empty() { self.delete_docs(&trash, window, cx); }
        self.entries.set(self.store.list());
        self.sort(cx);
        state.update(cx, |s, _| s.folder_settled());
        cx.notify();
    }
}
