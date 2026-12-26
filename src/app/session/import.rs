//! Bringing files into the window's library: 导入 of files, folders, SiYuan and the guides, written
//! in the background as a file task, then listed, shown and opened here, kept for 撤销, said how it
//! went. What to import and how to read it is `transfer`'s; its panel is `import_apps`.
use fdl_core::vfs::PathExt as _;
use crate::app::Workspace;
use crate::ui::ToastKind;
use gpui::*;
use std::path::{Path, PathBuf};
use crate::import_apps::ImportAsk;
use crate::transfer::{Choice, IMPORT_FOLDER_LIMIT, ImportKind, ImportPick, Imported, ImportedFiles, Listed, cloud_skipped, import_all, import_problems, import_tree, is_siyuan_zip, open_paths, scan_folder};

/// What to do with a folder 导入文件夹 brought in (a drop puts it in its slot).
pub(crate) type AfterImport = Box<dyn FnOnce(&mut Workspace, &str, &mut App)>;

/// What `import_paths_then` does with what it made, once it is in (a drop puts it in its slot).
pub(crate) type AfterImports = Box<dyn FnOnce(&mut Workspace, &[String], &mut App)>;

impl Workspace {
    /// 上传 / 导入为文档: pick Markdown or DocxXML files, each becoming a
    /// document; the last one opens.
    pub fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        if self.still_loading(cx) { return }
        cx.notify();
        let paths = open_paths(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.import_paths(&paths, None, true, window, cx));
        })
        .detach();
    }

    /// Import files into `parent` (a folder; None: the top of 我的文档); with
    /// `open`, the last one opens (a drop on a list stays on the list).
    pub(crate) fn import_paths(&mut self, paths: &[PathBuf], parent: Option<String>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.import_paths_then(paths, parent, open, None, window, cx)
    }

    /// `import_paths` of files and folders, then `then` with what came in at `parent`.
    /// A lone folder is 导入文件夹's (its own messages); with files beside it, all in one import (`import_all`).
    pub(crate) fn import_paths_then(&mut self, paths: &[PathBuf], parent: Option<String>, open: bool, then: Option<AfterImports>, window: &mut Window, cx: &mut Context<Self>) {
        // 思源笔记 (a workspace, a notebook folder, a .sy.zip): its own import, with its report.
        if let [p] = paths && fdl_core::siyuan::recognizes(p) { return self.import_siyuan(p, parent, window, cx); }
        let paths: Vec<PathBuf> = paths.iter().filter(|p| !is_siyuan_zip(p)).cloned().collect();
        let paths = paths.as_slice();
        if paths.is_empty() { return; }
        if let [dir] = paths && dir.fs_is_dir() {
            let then = then.map(|t| Box::new(move |w: &mut Workspace, id: &str, cx: &mut App| t(w, &[id.to_string()], cx)) as AfterImport);
            return self.import_folder_then(dir, parent, open, then, window, cx);
        }
        if self.store.file_task_busy() || self.file_history.busy { return; }
        // Behind a rename or move on its way: the folder it goes into may be the one moving.
        if self.tree_writes_pending() {
            let (later, into) = (paths.to_vec(), parent.clone());
            self.after_tree_writes(move |w, window, cx| w.import_paths_then(&later, into, open, then, window, cx));
            return;
        }
        let held = std::rc::Rc::new(std::cell::Cell::new(then));
        let (again, retry, later) = (paths.to_vec(), parent.clone(), held.clone());
        if !self.save_before(cx, move |w, window, cx| w.import_paths_then(&again, retry.clone(), open, later.take(), window, cx)) {
            return;
        }
        let then = held.take();
        let Some((key, mut writer)) = self.store.tree_writer(parent.as_deref()) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let place = self.place_name(parent.as_deref());
        let parent = self.store.real_parent(parent.as_deref()).map(str::to_string);
        let paths = paths.to_vec();
        let task = cx.background_executor().spawn(async move {
            let journal = writer.track_file_changes();
            let batch = writer.begin_batch().is_ok();
            let mut brought = import_all(&mut writer, &paths, parent.as_deref());
            if batch && writer.end_batch().is_err() { brought.bad = true; }
            (ImportedFiles { brought, changes: journal.take() }, Listed::of(key, writer))
        });
        self.show_toast_kind(ToastKind::Info, crate::l10n::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (imported, listed) = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| {
                w.take_import(listed, cx);
                w.remember_file_changes(imported.changes, crate::l10n::tr("导入", "Import"));
                let b = imported.brought;
                let made: Vec<String> = b.made.iter().map(|(id, _)| id.clone()).collect();
                if let Some(then) = then { then(w, &made, cx); }
                for (id, _) in b.made.iter().filter(|(_, folder)| *folder) { w.reveal_in_tree(id, cx); }
                // The last document, else the last folder.
                if let Some(id) = b.last.clone().or_else(|| made.last().cloned()).filter(|_| open) { w.reveal_in_tree(&id, cx); w.open(&id, window, cx); }
                if let Some(files) = b.too_many {
                    w.show_toast_kind(ToastKind::Error, &crate::localized_format!("共有 {} 个文件，一次最多导入 {} 个", "There are {} files; up to {} can be imported at once", files, IMPORT_FOLDER_LIMIT), cx);
                } else if b.bad { w.show_toast_kind(ToastKind::Error, crate::l10n::text("导入失败，请检查文件格式"), cx); }
                else if let Some(msg) = import_problems(b.failed, b.cloud) { w.show_toast_kind(ToastKind::Error, &msg, cx); }
                else if b.done == 0 && b.empty > 0 { w.show_toast_kind(ToastKind::Error, crate::l10n::tr("请选含有 Markdown 或 XML 文件的文件夹", "Pick a folder with Markdown or XML files"), cx); }
                // 导入 copies: say into where, and that the originals stay as they were.
                else { w.show_toast_with(crate::design::Toast::new(ToastKind::Success, crate::localized_count!(b.done, "已复制 {} 个文件到「{}」", "Copied {} file into “{}”", "Copied {} files into “{}”", b.done, place))
                    .description(crate::l10n::tr("原文件保持原样", "The originals stay as they were")), cx); }
                cx.notify();
            });
        }).detach();
    }

    /// 导入 (a folder's "+", the app menu): what it imports goes
    /// into the folder shown, or the top of 我的文档.
    pub(crate) fn open_import_kind(&mut self, kind: ImportKind, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_import_kind_asking(kind, parent, true, window, cx)
    }

    /// `open_import_kind`; `ask`: a folder picked that is an Obsidian vault asks first (not when that was just answered).
    fn open_import_kind_asking(&mut self, kind: ImportKind, parent: Option<String>, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        cx.notify();
        let picked = crate::devtools::take_pick();
        let (folders, extensions): (bool, &[&str]) = match kind {
            ImportKind::Markdown => (false, &["md", "markdown", "mdown", "mdx", "excalidraw"]),
            ImportKind::Folder => (true, &[]),
            // A workspace or notebook folder, or a `.sy.zip`.
            ImportKind::SiYuan => (true, &["zip"]),
            ImportKind::DocxXml => (false, &["xml"]),
            ImportKind::Csv => (false, &["csv", "tsv"]),
        };
        let options = PathPromptOptions {
            files: !folders || !extensions.is_empty(), directories: folders, multiple: !folders,
            // The confirm button says where the copy goes.
            prompt: Some(crate::localized_format!("导入到「{}」", "Import into “{}”", self.place_name(parent.as_deref())).into()),
            extensions: (!extensions.is_empty()).then(|| extensions.iter().map(|e| SharedString::from(*e)).collect()),
        };
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(options));
        cx.spawn_in(window, async move |this, cx| {
            let paths = match prompt {
                Some(p) => p.await.ok().and_then(Result::ok).flatten(),
                None => picked,
            };
            let Some(paths) = paths.filter(|p| !p.is_empty()) else { return };
            let _ = this.update_in(cx, |w, window, cx| match kind {
                // An Obsidian vault: ask first, open where it is or copy (the 从其他应用导入 panel).
                ImportKind::Folder if ask && paths[0].join(".obsidian").is_dir() => {
                    let name = paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    w.open_import_apps(parent.clone(), window, cx);
                    if let Some(a) = &w.import_apps { a.view.update(cx, |a, cx| { a.choose = Some(Choice::At(paths[0].clone(), name)); cx.notify(); }); }
                }
                ImportKind::Folder => w.import_folder(&paths[0], parent.clone(), true, window, cx),
                ImportKind::SiYuan => w.import_siyuan(&paths[0], parent.clone(), window, cx),
                _ => w.import_paths(&paths, parent.clone(), true, window, cx),
            });
        })
        .detach();
    }

    /// 从其他应用导入…: the panel listing the apps notes come in from (`import_apps`). What it
    /// imports goes into `parent`.
    pub(crate) fn open_import_apps(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        let place = self.place_name(parent.as_deref());
        // Never a folder already open here, nor one around or inside it.
        let skip: Vec<PathBuf> = self.store.top_folders().into_iter().map(|(_, _, p, _)| p).collect();
        let keys = self.dialog_focus.handle.clone();
        let view = cx.new(|cx| crate::import_apps::ImportApps::new(parent, place, skip, keys, cx));
        self.import_apps = Some(self.layer_on(view, |w| &mut w.import_apps, Self::import_ask, window, cx));
        cx.notify();
    }

    /// What the 从其他应用导入… panel asks.
    fn import_ask(&mut self, ask: &ImportAsk, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            ImportAsk::Close => {}
            ImportAsk::Kind { kind, parent, ask } => self.open_import_kind_asking(*kind, parent.clone(), *ask, window, cx),
            ImportAsk::Folder { path, name, parent } => self.import_folder_as(path, name.clone(), parent.clone(), true, None, window, cx),
            ImportAsk::SiYuan { path, parent } => self.import_siyuan(path, parent.clone(), window, cx),
            ImportAsk::AddFolder(p) => self.add_folders(std::slice::from_ref(p), window, cx),
            ImportAsk::PickFolder => self.open_folder_dialog(window, cx),
        }
        cx.notify();
    }

    /// Where an import into `parent` lands, by name (None: the top-level folder in front).
    pub(crate) fn place_name(&self, parent: Option<&str>) -> String {
        match parent {
            Some(p) => self.entries.iter().find(|e| e.id == p).map(|e| if crate::shared_store::top_of_row(&e.id).is_some() { self.folder_name(&e.top) } else { crate::l10n::display_title(&e.title) }).unwrap_or_default(),
            None => self.front_top_name(),
        }
    }

    /// What a 导入 row does, into `parent` (from a click or the keyboard).
    pub(crate) fn run_import(&mut self, pick: ImportPick, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        match pick { ImportPick::Kind(kind) => self.open_import_kind(kind, parent, window, cx), ImportPick::Apps => self.open_import_apps(parent, window, cx) }
    }

    /// 导入文件夹: pick a folder; it lands at the top of 我的文档 as a folder,
    /// its sub-folders as folders, its Markdown and DocxXML files as documents.
    pub fn open_import_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        self.open_import_kind(ImportKind::Folder, None, window, cx);
    }

    /// Import `dir` as a folder inside `parent` (None: the top of 我的文档).
    pub(crate) fn import_folder(&mut self, dir: &Path, parent: Option<String>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.import_folder_then(dir, parent, open, None, window, cx);
    }

    /// `import_folder`, then `then` with the new folder once it is in.
    pub(crate) fn import_folder_then(&mut self, dir: &Path, parent: Option<String>, open: bool, then: Option<AfterImport>, window: &mut Window, cx: &mut Context<Self>) {
        self.import_folder_as(dir, None, parent, open, then, window, cx);
    }

    /// `import_folder_then` under `name` (None: the folder's own), as an app's
    /// iCloud folder, called Documents, comes in under the app's name.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn import_folder_as(&mut self, dir: &Path, name: Option<String>, parent: Option<String>, open: bool, then: Option<AfterImport>, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        if self.tree_writes_pending() {
            let (later, named, into) = (dir.to_path_buf(), name.clone(), parent.clone());
            self.after_tree_writes(move |w, window, cx| w.import_folder_as(&later, named, into, open, then, window, cx));
            return;
        }
        let held = std::rc::Rc::new(std::cell::Cell::new(then));
        let (again, named, retry, later) = (dir.to_path_buf(), name.clone(), parent.clone(), held.clone());
        if !self.save_before(cx, move |w, window, cx| w.import_folder_as(&again, named.clone(), retry.clone(), open, later.take(), window, cx)) {
            return;
        }
        let then = held.take();
        // Scanning and writing hundreds of files takes seconds (an fsync each),
        // so it runs on its own store off the window's thread; the library
        // lock keeps it one write, as `tree_writer` does for drags.
        let Some((key, mut writer)) = self.store.tree_writer(parent.as_deref()) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let parent = self.store.real_parent(parent.as_deref()).map(str::to_string);
        let dir = dir.to_path_buf();
        let task = cx.background_executor().spawn(async move {
            match scan_folder(&dir, 0) {
                None => Imported::Empty { cloud: 0 },
                Some(tree) if tree.files == 0 => Imported::Empty { cloud: tree.cloud },
                Some(tree) if tree.files > IMPORT_FOLDER_LIMIT => Imported::TooMany(tree.files),
                Some(mut tree) => {
            if let Some(n) = name { tree.name = n; }
            let journal = writer.track_file_changes();
            let mut failed = 0;
            // One write for the whole folder: each file is written where it
            // goes and the index once at the end (120 notes took 7 s one by one).
            // Without the batch each file is still written on its own.
            let batch = writer.begin_batch().is_ok();
            let top = import_tree(&mut writer, &tree, parent.as_deref(), &mut failed);
            let saved = if batch { writer.end_batch() } else { Ok(()) };
            let changes = journal.take();
            Imported::Done { top, failed, cloud: tree.cloud, saved, changes, listed: Listed::of(key, writer) }
                }
            }
        });
        self.show_toast_kind(ToastKind::Info, crate::l10n::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let imported = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| w.finish_import_folder(imported, open, then, window, cx));
        }).detach();
    }

    /// 导入思源笔记: a workspace, notebook or `.sy.zip` into `parent`, off the
    /// window's thread on its own store as `import_folder_then` does.
    pub(crate) fn import_siyuan(&mut self, path: &Path, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        let (later, into) = (path.to_path_buf(), parent.clone());
        if self.after_tree_writes(move |w, window, cx| w.import_siyuan(&later, into, window, cx)) { return; }
        if !fdl_core::siyuan::recognizes(path) {
            return self.show_toast_kind(ToastKind::Error, crate::l10n::tr("请选择思源笔记的工作空间、笔记本文件夹或 .sy.zip 文件", "Pick a SiYuan workspace, notebook folder or .sy.zip file"), cx);
        }
        let (again, retry) = (path.to_path_buf(), parent.clone());
        if !self.save_before(cx, move |w, window, cx| w.import_siyuan(&again, retry.clone(), window, cx)) { return; }
        let Some((key, mut writer)) = self.store.tree_writer(parent.as_deref()) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let parent = self.store.real_parent(parent.as_deref()).map(str::to_string);
        let path = path.to_path_buf();
        let task = cx.background_executor().spawn(async move {
            let journal = writer.track_file_changes();
            let batch = writer.begin_batch().is_ok();
            let done = crate::siyuan::import(&mut writer, &path, parent.as_deref());
            let saved = if batch { writer.end_batch() } else { Ok(()) };
            let changes = journal.take();
            (done.and_then(|d| saved.map(|_| d)), changes, Listed::of(key, writer))
        });
        self.show_toast_kind(ToastKind::Info, crate::l10n::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (done, changes, listed) = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| {
                w.take_import(listed, cx);
                w.remember_file_changes(changes, crate::l10n::tr("导入思源笔记", "Import from SiYuan"));
                match done {
                    Ok((top, report)) => {
                        if let Some(id) = &top { w.reveal_in_tree(id, cx); w.open(id, window, cx); }
                let (error, text) = crate::siyuan::summary(&report);
                        w.show_toast_kind(if error { ToastKind::Error } else { ToastKind::Info }, &text, cx);
                    }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::l10n::tr("导入中断", "Import stopped")).description(crate::l10n::diagnostic(&e.to_string())), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// 设置 › 关于 › 导入最新的开始指南: this build's guides as a new folder at the top of the
    /// default top-level folder (the one the first launch put them in, `default_folder`), named
    /// for the interface language and numbered when taken; written off the window's thread
    /// on its own store as `import_siyuan` does, then shown in the sidebar with its first page
    /// open. One step of the folders' history: 撤销 takes the whole folder back.
    pub(crate) fn import_guides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        if self.after_tree_writes(move |w, window, cx| w.import_guides(window, cx)) { return; }
        if !self.save_before(cx, move |w, window, cx| w.import_guides(window, cx)) { return; }
        let row = self.default_folder();
        let Some((key, mut writer)) = row.as_deref().and_then(|r| self.store.tree_writer(Some(r))) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let files = crate::guides::import_files(crate::l10n::lang() == crate::l10n::Lang::Zh);
        let name = crate::l10n::tr("Quiet 指南", "Quiet Guide");
        let task = cx.background_executor().spawn(async move {
            let journal = writer.track_file_changes();
            let done = writer.import_guides(&files, name);
            let changes = journal.take();
            (done, changes, Listed::of(key, writer))
        });
        self.show_toast_kind(ToastKind::Info, crate::l10n::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (done, changes, listed) = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| {
                w.take_import(listed, cx);
                match done {
                    Ok(folder) => {
                        w.remember_file_changes(changes, crate::l10n::tr("导入开始指南", "Import the guide"));
                        // 欢迎使用 Quiet: the folder's first page, as a first launch opens it.
                        let first = w.level_entries(Some(&folder), cx).iter().find(|e| e.meta.folder.is_none()).map(|e| e.id.clone());
                        w.reveal_in_tree(&folder, cx);
                        if let Some(id) = &first { w.reveal_in_tree(id, cx); w.open(id, window, cx); }
                        let title = w.entries.iter().find(|e| e.id == folder).map(|e| crate::l10n::display_title(&e.title)).unwrap_or_else(|| name.to_string());
                        w.show_toast_with(crate::design::Toast::new(ToastKind::Success, crate::localized_format!("已导入「{}」到「{}」", "Imported “{}” into “{}”", title, w.place_name(row.as_deref())))
                            .description(crate::l10n::tr("已有的指南和文档保持原样", "Your existing guides and documents stay as they were")), cx);
                    }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::l10n::tr("未能导入开始指南", "Couldn’t import the guide")).description(crate::l10n::diagnostic(&e.to_string())), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// After an import written off the window's thread, its file task let go (`open` waits while
    /// one runs): the window's library takes over what the writer read and wrote (`Store::adopt`),
    /// so opening a new page finds it, and the list the writer made there. Reading the library
    /// again here instead held the window 90 ms for 2000 notes.
    fn take_import(&mut self, listed: Listed, cx: &mut Context<Self>) {
        let Listed { key, writer, entries } = listed;
        let entries = self.store.adopt_listed(&key, writer, entries);
        self.sync_peers(cx, &entries, None);
        self.entries.set(entries);
        self.sort(cx);
    }

    fn finish_import_folder(&mut self, imported: Imported, open: bool, then: Option<AfterImport>, window: &mut Window, cx: &mut Context<Self>) {
        let (top, failed, cloud, saved, changes) = match imported {
            Imported::Empty { cloud } => {
                let msg = if cloud > 0 { cloud_skipped(cloud) } else { crate::l10n::tr("请选含有 Markdown 或 XML 文件的文件夹", "Pick a folder with Markdown or XML files").to_string() };
                self.show_toast_kind(ToastKind::Error, &msg, cx);
                return;
            }
            Imported::TooMany(files) => {
                self.show_toast_kind(ToastKind::Error, &crate::localized_format!("文件夹里有 {} 个文件，一次最多导入 {} 个", "The folder has {} files; up to {} can be imported at once", files, IMPORT_FOLDER_LIMIT), cx);
                return;
            }
            Imported::Done { top, failed, cloud, saved, changes, listed } => { self.take_import(listed, cx); (top, failed, cloud, saved, changes) }
        };
        self.remember_file_changes(changes, crate::l10n::tr("导入文件夹", "Import folder"));
        if let Some(id) = top.clone() {
            if let Some(then) = then { then(self, &id, cx); }
            self.reveal_in_tree(&id, cx);
            if open { self.open(&id, window, cx); }
        }
        if let Err(e) = saved {
            self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::l10n::tr("导入中断", "Import stopped")).description(crate::l10n::diagnostic(&e.to_string())), cx);
        } else if let Some(msg) = import_problems(failed, cloud) {
            self.show_toast_kind(ToastKind::Error, &msg, cx);
        } else if let Some(e) = top.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)) {
            // 导入 copies: say what went where, and that the original stayed as it was.
            let (name, place) = (crate::l10n::display_title(&e.title), self.place_name(e.meta.parent.as_deref()));
            self.show_toast_with(crate::design::Toast::new(ToastKind::Success, crate::localized_format!("已复制「{}」到「{}」", "Copied “{}” into “{}”", name, place))
                .description(crate::l10n::tr("原文件夹保持原样", "The original folder stays as it was")), cx);
        } else { self.dismiss_progress(crate::l10n::tr("正在导入…", "Importing…"), cx); }
        cx.notify();
    }

}

#[cfg(feature = "devtools")]
impl Workspace {
    pub(crate) fn check_export_safety(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::model::*;
        let root = crate::store::Store::active_dir();
        assert!(std::env::var_os("FDL_SCRIPT").is_some() && std::env::var_os("QUIET_MD_HOME").is_some());
        fdl_core::vfs::create_dir_all(root.join("assets")).unwrap();
        fdl_core::vfs::write(root.join("assets/report.pdf"), b"attachment-content").unwrap();
        let outside = root.parent().unwrap().join("outside-private.txt");
        fdl_core::vfs::write(&outside, b"PRIVATE-MUST-NOT-EXPORT").unwrap();
        let file = FileBlock { src_kind: "path".into(), src: "assets/report.pdf".into(), name: "Report".into(), view: FileView::Card };
        let mut text = RichText::plain("Attachment: ");
        text.push("\u{fffc}", Marks { inline: Some(crate::docxml::to_inline(InlineKind::File(file))), ..Default::default() });
        let mut doc = Document { title: RichText::plain("Export safety"), blocks: vec![Block::new(BlockKind::Text, text)], ..Default::default() };
        let image = crate::docxml::parse(&format!("<img href=\"{}\"/>", outside.display())).unwrap();
        assert!(image.blocks.iter().any(|b| matches!(b.kind, BlockKind::Image { .. })));
        doc.blocks.extend(image.blocks);
        let html = crate::html::to_html(&doc, &crate::html::Options { sub_pages: &[], style: crate::themes::active() });
        assert!(!html.contains("PRIVATE-MUST-NOT-EXPORT"));
        assert!(!html.contains("UFJJVkFURS1NVVNULU5PVC1FWFBPUlQ="));
        assert!(!html.contains(&*outside.to_string_lossy()));
        let id = self.store.create_from(&doc).unwrap();
        self.entries.set(self.store.list());
        self.open(&id, window, cx);
        let Some((doc, subs)) = self.page_now(&id, cx) else { return };
        let view = cx.new(|_| crate::export::ExportMd::new(doc, subs, true, self.dialog_focus.handle.clone()));
        view.update(cx, |e, cx| e.export(window, cx));
        eprintln!("export-safety: HTML rejected outside file; Markdown export dispatched");
    }
}
