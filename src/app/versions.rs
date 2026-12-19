//! The open page's versions, as the window holds them: each tab's 版本历史 (`history::Versions`) and
//! what only the window does with one — saving what's typed before, writing a version back over the
//! page, opening a copy. The drawer and the bar are `history::{drawer, banner}`; what their buttons
//! ask (`history::Act`) is answered here.
use crate::app::Workspace;
use fdl_core::editor::core::Core;
use gpui::*;
use crate::history::{cloud_commit, hhmm};

/// Whether a top-level folder's menus offer 版本历史 (`history_folder`): the desktop, for a folder that
/// syncs (its history is the cloud's until the folder keeps its own, history-and-sync.md §5).
pub(crate) fn folder_history_offered(key: &str, cx: &App) -> bool {
    crate::history::UNDO && cx.has_global::<crate::cloud::Cloud>() && crate::cloud::Cloud::folder(key, cx).is_some()
}

/// What 版本历史 reads from cloud sync (`history::CloudReads`), given once: the feature sits below sync.
pub(crate) fn give_cloud_reads(cx: &mut App) {
    if cx.has_global::<crate::history::CloudReads>() { return }
    cx.set_global(crate::history::CloudReads {
        syncs: |key, cx| cx.has_global::<crate::cloud::Cloud>() && crate::cloud::Cloud::folder(key, cx).is_some(),
        history: crate::cloud::Cloud::history,
        version: crate::cloud::Cloud::version,
        #[cfg(not(target_family = "wasm"))]
        folder_history: crate::cloud::Cloud::folder_history,
    });
}

impl Workspace {
    /// A top-level folder's 版本历史 (never offered on the web).
    pub(crate) fn folder_history(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        self.open_folder_history(key, window, cx);
        #[cfg(target_family = "wasm")]
        let _ = (key, window, cx);
    }

    /// Whether the page shows a version in its place (nothing typed is saved then).
    pub(crate) fn previewing(&self, cx: &App) -> bool { self.versions.read(cx).preview.is_some() }
    /// Whether 版本历史 is open (a page's or a folder's).
    pub(crate) fn history_open(&self, cx: &App) -> bool { self.versions.read(cx).view.is_some() }

    /// The window following the tab in front's 版本历史 (each tab has its own: `TabState`).
    pub(crate) fn watch_versions(&mut self, cx: &mut Context<Self>) {
        let id = self.versions.entity_id();
        if self.versions_watched.as_ref().is_some_and(|(w, _)| *w == id) { return }
        self.versions_watched = Some((id, cx.observe(&self.versions, |_, _, cx| cx.notify())));
    }

    pub fn open_history(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        self.doc_menu = false;
        self.doc_sub = None;
        let (store, ed) = (self.store.clone(), self.editor.clone());
        if !self.versions.update(cx, |v, cx| v.open(id, &store, ed.as_ref(), window, cx)) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Show a snapshot in the page, read-only.
    pub fn preview_version(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (store, ed) = (self.store.clone(), self.editor.clone());
        self.versions.update(cx, |v, cx| v.preview(name, &store, ed.as_ref(), window, cx));
    }

    /// Back to the live document: the exact editor state from before.
    pub fn exit_preview(&mut self, cx: &mut Context<Self>) {
        let ed = self.editor.clone();
        self.versions.update(cx, |v, cx| v.exit_preview(ed.as_ref(), cx));
    }

    pub fn close_history(&mut self, cx: &mut Context<Self>) {
        let ed = self.editor.clone();
        self.versions.update(cx, |v, cx| v.close(ed.as_ref(), cx));
        cx.notify();
    }

    pub(crate) fn set_history_error(&mut self, msg: String, cx: &mut Context<Self>) {
        self.versions.update(cx, |v, cx| v.set_error(msg, cx));
    }

    fn is_table(&self, id: &str) -> bool { self.entries.iter().any(|e| e.id == id && e.meta.kind == crate::doc_kind::DocKind::Table) }

    pub fn restore_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name)) = self.versions.read(cx).selected() else { return };
        if cloud_commit(&name).is_some() {
            let ed = self.editor.clone();
            return self.versions.update(cx, |v, cx| v.restore_cloud(ed.as_ref(), window, cx));
        }
        self.restore_to(&id, &name, window, cx);
    }

    /// In an agent's panel: another program (the agent, through the `quiet` CLI) changed the open
    /// document and the editor took it in. 撤销 writes back what the editor held before, as
    /// 版本历史 › 恢复 would (versions are kept only every so often, so not the newest of them).
    #[cfg(target_family = "wasm")]
    pub(crate) fn offer_undo_external(&mut self, id: &str, before: crate::model::Document, cx: &mut Context<Self>) {
        if !fdl_core::vfs::mirrored() { return }
        let (id, ws) = (id.to_string(), cx.entity().downgrade());
        self.show_toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Info, crate::l10n::tr("这篇在别处改过，已载入", "Changed elsewhere, reloaded"))
            .action(crate::l10n::tr("撤销", "Undo"), move |window, cx| { let _ = ws.update(cx, |w, cx| if w.current.as_deref() == Some(id.as_str()) {
                w.put_back(&id, before.clone(), crate::l10n::tr("已撤销那次改动", "Undid that change"), window, cx) }); }), cx);
    }

    fn restore_to(&mut self, id: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // a 数据库 writes as it is edited: nothing of the present may be pending when its file is replaced
        let table = self.is_table(id);
        // a build without 数据库 leaves its file as it is
        if table { if let Some(ed) = self.editor.clone() { ed.update(cx, |e, cx| e.commit_tables(cx)); } crate::table::flush_all(cx); }
        let doc = match self.store.restore_version(id, name) {
            Ok(d) => d,
            Err(e) => return self.set_history_error(e.to_string(), cx),
        };
        self.put_back(id, doc, crate::l10n::tr("已恢复到所选版本", "Restored that version"), window, cx);
    }

    /// `doc` as `id`'s text, saved and shown.
    fn put_back(&mut self, id: &str, doc: crate::model::Document, done: &str, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.is_table(id);
        // Leave the preview first: from here on the editor holds the live
        // document again, and `flush` must work.
        self.exit_preview(cx);
        self.versions.update(cx, |v, _| v.view = None);
        if self.store.save(id, &doc).is_err() {
            self.show_toast_with(crate::design::Toast::new(crate::editor_ui::ToastKind::Error, crate::l10n::tr("恢复失败", "Restore failed"))
                .description(crate::l10n::tr("当前版本保持原样", "The current version stays as it was")), cx);
            return;
        }
        if table && let Some(p) = self.store.file_path(id) { crate::table::reload(&p, cx); }
        if let Some(ed) = &self.editor {
            ed.update(cx, |e, cx| { if e.table_file { e.reset_tables(); } e.receive_document(&Core::new(doc), cx) });
        }
        self.unsaved = false;
        self.status = crate::shell::SaveStatus::Saved;
        self.sync_document(window, cx);
        self.entries.set(self.store.list());
        self.sort(cx);
        self.show_toast_kind(crate::editor_ui::ToastKind::Success, done, cx);
    }

    pub fn version_as_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name)) = self.versions.read(cx).selected() else { return };
        let meta = self.versions.read(cx).view.as_ref().and_then(|h| h.versions.iter().find(|v| v.name == name)).map(|v| (v.label.clone(), v.ms));
        if self.is_table(&id) {
            let (label, ms) = meta.unwrap_or_default();
            let tag = label.unwrap_or_else(|| match ms { 0 => String::new(), ms => hhmm(ms / 1000) });
            let base = self.entries.iter().find(|e| e.id == id).map(|e| crate::l10n::display_title(&e.title).to_string()).unwrap_or_default();
            let title = if tag.is_empty() { base } else { crate::localized_format!("{}（{}）", "{} ({})", base, tag) };
            match self.store.copy_table_version(&id, &name, &title) {
                Ok(new) => {
                    self.entries.set(self.store.list());
                    self.sort(cx);
                    self.close_history(cx);
                    self.open(&new, window, cx);
                }
                Err(e) => self.set_history_error(e.to_string(), cx),
            }
            return;
        }
        match self.store.version_document(&id, &name) {
            Ok(mut doc) => {
                // Name the copy after *which* snapshot it is: a bare "副本" or
                // "的历史版本" says nothing when several exist side by side.
                let (label, ms) = meta.unwrap_or_default();
                let tag = label.unwrap_or_else(|| match ms { 0 => String::new(), ms => hhmm(ms / 1000) });
                let base = crate::l10n::display_title(&doc.title.text);
                let title = if tag.is_empty() { base.to_string() } else { crate::localized_format!("{}（{}）", "{} ({})", base, tag) };
                doc.title = crate::model::RichText::plain(title);
                match self.store.create_from(&doc) {
                    Ok(new) => {
                        self.entries.set(self.store.list());
                        self.sort(cx);
                        self.close_history(cx);
                        self.open(&new, window, cx);
                    }
                    Err(e) => self.set_history_error(e.to_string(), cx),
                }
            }
            Err(e) => self.set_history_error(e.to_string(), cx),
        }
    }

    /// The page's 版本历史 with the cloud version of `commit` shown, once the cloud's list is read.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub fn open_history_at(&mut self, id: &str, commit: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_history(id, window, cx);
        self.versions.update(cx, |v, _| if let Some(h) = v.view.as_mut() { h.pending = Some(commit.to_string()) });
    }

    /// 撤回这一轮 / 撤回这次改动 on the selected cloud version (`Versions::undo_cloud`): the page left as
    /// it is now, what's typed saved first, as what's merged with.
    #[cfg(not(target_family = "wasm"))]
    pub fn undo_cloud(&mut self, round: bool, take: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.versions.read(cx).cloud_undo(round).is_none() { return }
        self.exit_preview(cx);
        self.flush(cx);
        let ed = self.editor.clone();
        self.versions.update(cx, |v, cx| v.undo_cloud(round, take, ed.as_ref(), window, cx));
    }
    #[cfg(target_family = "wasm")]
    pub fn undo_cloud(&mut self, _round: bool, _take: bool, _window: &mut Window, _cx: &mut Context<Self>) {}

    /// 仍然撤回: the blocked undo again, later edits to those blocks dropped (they stay in the history).
    pub fn undo_anyway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(round) = self.versions.update(cx, |v, _| v.take_blocked()) else { return };
        self.undo_cloud(round, true, window, cx);
    }

    /// The bar over a version being viewed.
    pub(crate) fn render_history_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.history_on(cx);
        let v = self.versions.read(cx);
        crate::history::banner(v.view.as_ref()?, v.preview.as_ref()?, &on)
    }

    /// The drawer: the page's versions, or a top-level folder's changes.
    pub(crate) fn render_history(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.history_on(cx);
        let v = self.versions.read(cx);
        let h = v.view.as_ref()?;
        // Only with the drawer open: it reads the settings from disk, and this runs every frame.
        let keeps = self.store.keeps_history();
        #[cfg(not(target_family = "wasm"))]
        if let Some(f) = &h.folder { return Some(crate::history_folder::drawer(h, f, &on, window)) }
        let renaming = v.rename.as_ref().map(|r| (r.name.clone(), r.field.clone()));
        Some(crate::history::drawer(h, renaming, keeps, &on, window))
    }

    fn history_on(&self, cx: &Context<Self>) -> crate::history::OnAct {
        let ws = cx.entity().downgrade();
        std::rc::Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.history_act(a, window, cx)); })
    }

    fn history_act(&mut self, a: crate::history::Act, window: &mut Window, cx: &mut Context<Self>) {
        use crate::history::Act;
        match a {
            Act::Preview(name) => self.preview_version(&name, window, cx),
            Act::Round { round, name } => {
                if let Some(b) = &round { self.versions.update(cx, |v, _| v.flip_round(b)); }
                self.preview_version(&name, window, cx)
            }
            Act::Rename(name) => {
                let (store, back) = (self.store.clone(), self.focus.clone());
                self.versions.update(cx, |v, cx| v.start_rename(&name, &store, back, window, cx));
            }
            Act::Close => self.close_history(cx),
            Act::Named(named) => self.versions.update(cx, |v, cx| v.set_named(named, cx)),
            Act::Marks => { let (store, ed) = (self.store.clone(), self.editor.clone()); self.versions.update(cx, |v, cx| v.toggle_marks(&store, ed.as_ref(), cx)) }
            Act::Back => self.exit_preview(cx),
            Act::Restore => self.restore_selected(window, cx),
            Act::SaveNow => {
                if !self.flush(cx) { return }
                let (store, ed) = (self.store.clone(), self.editor.clone());
                self.versions.update(cx, |v, cx| v.save_now(&store, ed.as_ref(), window, cx));
            }
            Act::Copy => self.version_as_copy(window, cx),
            Act::Delete => { let (store, ed) = (self.store.clone(), self.editor.clone()); self.versions.update(cx, |v, cx| v.delete_selected(&store, ed.as_ref(), window, cx)) }
            Act::UndoCloud(round) => self.undo_cloud(round, false, window, cx),
            Act::UndoAnyway => self.undo_anyway(window, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::SelectChange(commit) => self.select_folder_change(&commit, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::OpenChangeFile { rel, commit } => self.open_change_file(&rel, &commit, window, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::ExportGit => self.export_folder_git(window, cx),
            #[cfg(not(target_family = "wasm"))]
            Act::UndoFolder(round) => self.undo_folder_change(round, false, window, cx),
            Act::RestoreFolder => { self.confirm = Some(crate::app::Confirm::RestoreFolder); cx.notify() }
            #[cfg(not(target_family = "wasm"))]
            Act::UndoFolderAnyway => {
                let Some((round, _)) = self.versions.update(cx, |v, _| v.view.as_mut().and_then(|h| h.blocked.take())) else { return };
                self.undo_folder_change(round, true, window, cx)
            }
            #[cfg(target_family = "wasm")]
            Act::SelectChange(_) | Act::OpenChangeFile { .. } | Act::ExportGit | Act::UndoFolder(_) | Act::UndoFolderAnyway => {}
        }
    }
}
