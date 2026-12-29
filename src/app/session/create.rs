//! Pages, boards, databases and folders made from a 新建 menu (`folders::CreateMenu`) or a key: the
//! library session's, opened at once.
use crate::card_wall::untitled_wall;
use crate::shell::OpenIn;
use crate::app::Workspace;
use crate::folders::{CreateAsk, CreateMenu, Make};
use crate::l10n::tr;
use gpui::*;

impl Workspace {
    pub(crate) fn create_menu(store: crate::shared_store::SharedStore, anchors: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>>>, window: &mut Window, cx: &mut Context<Self>) -> (Entity<CreateMenu>, [Subscription; 2]) {
        let ws = cx.entity().downgrade();
        let imports = std::rc::Rc::new(move |parent, close: std::rc::Rc<dyn Fn(&mut App)>| {
            let ws = ws.clone();
            crate::transfer::items(parent, std::rc::Rc::new(move |pick, parent, window, cx| { close(cx); let _ = ws.update(cx, |w, cx| w.run_import(pick, parent, window, cx)); }))
        });
        let host = crate::folders::CreateHost { imports, import_count: crate::transfer::import_list().len() };
        let menu = cx.new(|_| CreateMenu::new(store, anchors, host, window));
        let subs = [cx.observe(&menu, |_, _, cx| cx.notify()), cx.subscribe_in(&menu, window, Self::create_ask)];
        (menu, subs)
    }

    fn create_ask(&mut self, _: &Entity<CreateMenu>, ask: &CreateAsk, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            CreateAsk::Make(make, parent) => self.make(*make, parent.clone(), window, cx),
            CreateAsk::NewTab => { self.new_tab(None, true, false, window, cx); }
            CreateAsk::Import(i, parent) => self.run_import(crate::transfer::import_list()[*i].4, parent.clone(), window, cx),
            CreateAsk::Picked => self.row_menu = None,
        }
        cx.notify();
    }

    /// Opens the 新建 menu at `at` (None shuts it).
    pub(crate) fn set_create_menu(&mut self, at: Option<crate::folders::CreateAt>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((Some(p), ..)) = &at && self.plus_of(p, window, cx) { return }
        self.create.update(cx, |m, cx| m.set(at, window, cx));
    }

    /// The 新建 menu is shut (a page made, the window's menus closed).
    pub(crate) fn shut_create_menu(&self, cx: &mut Context<Self>) { self.create.update(cx, |m, _| m.open = None); }

    /// 新建文档/Markdown under `parent` (None = top level), opened and focused.
    /// `markdown` picks the on-disk format; the choice is remembered for ⌘N.
    /// #906: a new page is untitled in memory until the user saves it.
    pub(crate) fn create_doc(&mut self, markdown: bool, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_untitled(markdown, parent, String::new(), window, cx);
    }

    /// Make a new document in a tab of its own, with no UUID, library index entry or file on disk
    /// until the first save (VS Code's untitled file, #906).
    pub(crate) fn create_untitled(&mut self, markdown: bool, parent: Option<String>, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        if !self.quick_note && self.still_loading(cx) { return }
        if crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let (m, p, t) = (markdown, parent.clone(), title.clone());
        if !self.save_before(cx, move |w, window, cx| w.create_untitled(m, p.clone(), t.clone(), window, cx)) { return }
        // Its own normal tab: a plain click on a sidebar row must not replace unsaved writing.
        self.new_tab(None, true, false, window, cx);
        let id = crate::tabs::untitled_id();
        let doc = fdl_core::model::Document { title: fdl_core::model::RichText::plain(title), ..Default::default() };
        let editor = cx.new(|cx| {
            let mut e = crate::editor::view::Editor::new(doc, crate::time::now(), None, window, cx);
            e.markdown = markdown;
            e.core.markdown = markdown;
            e.doc_id = id.clone();
            e
        });
        self.watch_editor(&editor, window, cx);
        if !self.search_open && !cfg!(mobile) { let f = editor.read(cx).focus.clone(); window.focus(&f, cx); }
        self.editor = Some(editor);
        self.current = Some(id.clone());
        self.untitled = Some(crate::tabs::Untitled { id, parent, markdown });
        self.view = crate::shell::View::Doc;
        self.status = crate::shell::SaveStatus::Idle;
        self.unsaved = false;
        self.dirty_since = None;
        self.save_task = None;
        self.row_menu = None; self.doc_menu = false; self.doc_sub = None; self.mode_menu = false;
        self.set_pref(|p| p.last_new = if markdown { "markdown" } else { "doc" }.into(), cx);
        cx.notify();
    }

    /// `create_doc` with `title` already written in (a 快速笔记's 名称格式).
    pub(crate) fn create_titled(&mut self, markdown: bool, parent: Option<String>, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        // A 快速笔记 window's own note is written as always; it needs no list.
        if !self.quick_note && self.still_loading(cx) { return }
        if crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let (m, p, t) = (markdown, parent.clone(), title.clone());
        if !self.save_before(cx, move |w, window, cx| w.create_titled(m, p.clone(), t.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        let doc = crate::model::Document { title: crate::model::RichText::plain(title), ..Default::default() };
        let made = if parent.is_some() {
            // In a folder: written into that folder's top-level folder at once.
            if markdown { self.store.create_markdown_in(&doc, "", parent.as_deref()) } else { self.store.create_from_in(&doc, parent.as_deref()) }
        } else if markdown {
            self.store.create_markdown(&doc, "")
        } else if doc.title.is_empty() {
            self.store.create().map(|(id, _)| id)
        } else {
            self.store.create_from(&doc)
        };
        match made {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort(cx);
                if crate::prefs::prefs().folder_name_unfolds { self.reveal_in_tree(&id, cx); }
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
                if let Some(ed) = &self.editor { { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); } }
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.set_pref(|p| p.last_new = if markdown { "markdown" } else { "doc" }.into(), cx);
        self.remember_files(file_before, crate::l10n::tr(if markdown { "新建 Markdown" } else { "新建文档" }, if markdown { "New Markdown" } else { "New document" }));
        cx.notify();
    }

    /// 新建 › 画板: a standalone `.excalidraw` file in `parent`, opened at once.
    pub(crate) fn create_board(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        let p = parent.clone();
        if !self.save_before(cx, move |w, window, cx| w.create_board(p.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        match self.store.create_board_in(crate::l10n::text("未命名画板"), &crate::whiteboard::Board::default(), parent.as_deref()) {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort(cx);
                if crate::prefs::prefs().folder_name_unfolds { self.reveal_in_tree(&id, cx); }
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, tr("新建画板", "New board"));
        cx.notify();
    }

    /// 新建 › 数据库: a standalone `.sqlite` file in `parent`, opened at once.
    pub(crate) fn create_table(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        let p = parent.clone();
        if !self.save_before(cx, move |w, window, cx| w.create_table(p.clone(), window, cx)) { return; }
        let file_before = self.store.track_file_changes();
        match self.store.create_table_in(crate::l10n::text("未命名数据库"), &crate::table::blank_base(), parent.as_deref()) {
            Ok(id) => {
                self.search_open = false;
                self.doc_info = None;
                self.entries.set(self.store.list());
                self.sort(cx);
                if crate::prefs::prefs().folder_name_unfolds { self.reveal_in_tree(&id, cx); }
                self.search.update(cx, |s, cx| s.set_text("", cx));
                self.open(&id, window, cx);
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, tr("新建数据库", "New database"));
        cx.notify();
    }

    pub(crate) fn new_folder(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        if crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { self.shut_create_menu(cx); return cx.notify() }
        let file_before = self.store.track_file_changes();
        self.shut_create_menu(cx);
        match self.store.create_folder(tr("未命名文件夹", "Untitled folder"), parent.as_deref()) {
            Ok(id) => {
                self.entries.set(self.store.list()); self.sort(cx);
                if let Some(p) = parent { self.sidebar.update(cx, |s, _| s.expanded.insert(p)); }
                // Select and open the new folder (like 新建文档), then focus its name
                // field. open_folder focuses the pane, so start_rename must follow it.
                if self.open_in(&id, crate::shell::OpenIn::Here, window, cx) {
                    self.start_rename(&id, window, cx);
                }
            }
            Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx),
        }
        self.remember_files(file_before, crate::l10n::tr("新建文件夹", "New folder"));
        cx.notify();
    }

    /// Makes `make` in `parent` (from a click or the keyboard).
    fn make(&mut self, make: Make, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None; self.shut_create_menu(cx);
        match make {
            Make::Doc => self.create_doc(false, parent, window, cx),
            Make::Markdown => self.create_doc(true, parent, window, cx),
            Make::Wall => self.create_wall(parent, window, cx),
            Make::Gallery => self.create_gallery(parent, window, cx),
            Make::Table => self.create_table(parent, window, cx),
            Make::Board => self.create_board(parent, window, cx),
            Make::Folder => self.new_folder(parent, window, cx),
        }
    }

    /// The "+" of folder `id`, wherever it is (⌘N too), when the folder holds one kind of thing: a
    /// wall's next card, pictures into a 图库. False: any other folder, which makes what is picked.
    pub(crate) fn plus_of(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.next_card(id, window, cx) { return true }
        // a phone puts pictures in from its own sheets, not yet here
        if !self.is_gallery(id) || cfg!(mobile) { return false }
        self.pick_pictures(id, window, cx);
        true
    }

    fn next_card(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.entries.iter().any(|e| e.id == id && e.meta.wall) { return false }
        self.shut_create_menu(cx);
        if self.wall_open().as_deref() == Some(id) || self.open_in(id, OpenIn::Here, window, cx) { self.card_wall.update(cx, |w, cx| w.to_blank(cx)); }
        true
    }

    /// 新建 › 卡片笔记夹: a wall in `parent`, opened with its name to be typed.
    pub(crate) fn create_wall(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        if self.still_loading(cx) || crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let Some(id) = self.make_kind(untitled_wall(), parent, tr("新建卡片笔记夹", "New card folder"), |m| m.wall = true, cx).map(|m| m.0) else { return };
        if self.open_in(&id, OpenIn::Here, window, cx) { self.card_wall.update(cx, |w, _| w.wait()); self.start_rename(&id, window, cx); }
    }

    /// 新建 › 图库: one in `parent`, opened with its name to be typed.
    pub(crate) fn create_gallery(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shut_create_menu(cx);
        if self.still_loading(cx) || crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let made = self.make_kind(crate::folder_page::untitled_gallery(), parent, tr("新建图库", "New gallery"), |m| m.gallery = Some(true), cx);
        if let Some((id, _)) = made && self.open_in(&id, OpenIn::Here, window, cx) { self.start_rename(&id, window, cx); }
    }

    /// A folder named `name` in `parent`, marked as its kind, and the step of the history that made it.
    pub(crate) fn make_kind(&mut self, name: &str, parent: Option<String>, label: &'static str, mark: impl FnOnce(&mut crate::store::Meta), cx: &mut Context<Self>) -> Option<(String, u64)> {
        let before = self.store.track_file_changes();
        let made = self.store.create_folder(name, parent.as_deref()).and_then(|id| self.store.update_meta(&id, mark).map(|_| id));
        let id = match made { Ok(id) => Some(id), Err(e) => { self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx); None } };
        self.entries.set(self.store.list());
        self.sort(cx);
        if let Some(p) = parent { self.sidebar.update(cx, |s, _| s.expanded.insert(p)); }
        let step = self.remember_files(before, label);
        cx.notify();
        id.map(|id| (id, step))
    }
}
