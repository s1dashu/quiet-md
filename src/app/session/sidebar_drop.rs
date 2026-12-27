//! The window's side of files dragged in from the Finder over the sidebar (`sidebar_drop`): where
//! they would land (`Sidebar::hover_drop`), 是否导入 asked, and the import put where it showed.
use fdl_core::vfs::PathExt as _;
use crate::app::Workspace;
use crate::l10n::tr;
use gpui::*;
use std::path::PathBuf;
use crate::sidebar_drop::{SidebarDropAt, importable};

impl Workspace {
    /// Something dragged over the sidebar at `at`: where it would land
    /// (`Some(None)`: the top of 我的文档).
    pub(crate) fn sidebar_drop_at(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let target = if self.view == crate::shell::View::Settings || self.view == crate::shell::View::Trash { None } else { self.sidebar_target(at, cx) };
        if self.sidebar.update(cx, |s, _| s.hover_drop(target)) { cx.notify(); }
        // Over the sidebar, the page's own drop veil steps back.
        if self.sidebar.read(cx).drop.is_some() && self.folder_page.update(cx, |p, _| p.folders.file_drop.as_mut().map(|d| d.leave()).is_some()) { cx.notify(); }
        self.sidebar.read(cx).drop.is_some()
    }

    /// Files from the Finder let go over the sidebar.
    pub(crate) fn sidebar_files_dropped(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.sidebar.update(cx, |s, _| s.drop.take()) else { return };
        if let Some(id) = target.parent.as_deref().filter(|p| self.is_gallery(p)) { return self.bring_pictures(id, crate::masonry::files::Pics::Files(paths), window, cx) }
        // onto a 卡片笔记夹: its pictures a card each
        let mut paths = paths;
        if let Some(id) = target.parent.as_deref().filter(|p| self.entries.iter().any(|e| e.id == **p && e.meta.wall)) {
            let pics = self.pictures_to_wall(id, &paths, window, cx);
            paths.retain(|p| !pics.contains(p));
            if paths.is_empty() { return cx.notify() }
        }
        let (dirs, files): (Vec<_>, Vec<_>) = paths.into_iter().filter(|p| importable(p)).partition(|p| p.fs_is_dir());
        if dirs.is_empty() && files.is_empty() {
            self.show_toast_kind(crate::ui::ToastKind::Error, tr("支持导入 Markdown、DocxXML 文件和文件夹", "Markdown and DocxXML files and folders can be imported"), cx);
            cx.notify();
            return;
        }
        self.ask_import(crate::shell::DropImport::Files(dirs.into_iter().chain(files).collect()), target, cx);
    }

    /// 是否导入: asked before anything from outside comes into the library.
    fn ask_import(&mut self, what: crate::shell::DropImport, target: SidebarDropAt, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.confirm = Some(crate::app::Confirm::Import { what, target });
        cx.notify();
    }

    /// The place a drop goes, for the dialog and the toast.
    pub(crate) fn drop_place(&self, target: &SidebarDropAt) -> String {
        target.parent.as_ref().and_then(|t| self.entries.iter().find(|e| &e.id == t)).map(|e| crate::l10n::display_title(&e.title))
            .unwrap_or_else(|| self.front_top_name())
    }

    /// 导入 confirmed: bring it in where it was dropped.
    pub(crate) fn import_dropped(&mut self, what: crate::shell::DropImport, target: SidebarDropAt, window: &mut Window, cx: &mut Context<Self>) {
        let crate::shell::DropImport::Files(paths) = what;
        self.import_dropped_files(paths, target, window, cx)
    }

    fn import_dropped_files(&mut self, paths: Vec<PathBuf>, target: SidebarDropAt, window: &mut Window, cx: &mut Context<Self>) {
        let parent = target.parent.clone();
        self.landed_in(parent.as_deref(), cx);
        // Files and folders in one import, off the window's thread (one at a time: a second import
        // would be dropped while the first runs); into the slot it showed once in, before the row below it.
        self.import_paths_then(&paths, parent, false, Some(Box::new(move |w, ids, cx| w.place_dropped(ids, &target, cx))), window, cx);
        cx.notify();
    }

    /// Put what a drop brought in into the slot it showed (a folder row: as imported).
    fn place_dropped(&mut self, ids: &[String], target: &SidebarDropAt, cx: &mut App) {
        let journal = self.store.track_file_changes();
        if target.slot.is_some() {
            for id in ids { let _ = self.store.move_in_tree(id, target.parent.as_deref(), target.before.as_deref()); }
        }
        self.entries.set(self.store.list());
        self.sort(cx);
        // Part of the import: undo checks every place it recorded.
        self.amend_file_record(ids, journal.take());
    }

    /// The folder that took a drop opens and bounces.
    fn landed_in(&mut self, folder: Option<&str>, cx: &mut App) {
        if let Some(f) = folder { self.sidebar.update(cx, |s, _| s.landed_in(f)); }
    }

    /// Nothing is being dragged any more: forget the drop target.
    pub(crate) fn settle_sidebar_drop(&mut self, cx: &mut App) {
        if self.sidebar.read(cx).drop.is_some() && !cx.has_active_drag() && !crate::devtools::file_drag() { self.sidebar.update(cx, |s, _| s.drop = None); }
    }

    /// The sidebar list's handlers for files dragged in.
    pub(crate) fn sidebar_drop_zone(&self, list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        list.on_drag_move(cx.listener(|w, ev: &DragMoveEvent<ExternalPaths>, _, cx| {
                let at = ev.event.position;
                if ev.bounds.contains(&at) { w.sidebar_drop_at(at, cx); } else if w.sidebar.update(cx, |s, _| s.drop.take()).is_some() { cx.notify(); }
            }))
            // Where it is let go decides, not the last move heard.
            .on_drop(cx.listener(|w, paths: &ExternalPaths, window, cx| { w.sidebar_drop_at(window.mouse_position(), cx); w.sidebar_files_dropped(paths.paths().to_vec(), window, cx) }))
    }
}
