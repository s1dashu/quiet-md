//! The window's side of a page's row menu in the sidebar and of 批量操作 (`sidebar_tree::row_menu`):
//! which menu a row's "…" or right click opens (a top-level folder's, a folder's, a page's), what it
//! shows of the page, and what its rows ask done; the checked rows copied, moved or deleted.
use crate::app::{Confirm, Workspace};
use crate::sidebar_tree::row_menu::{BatchAct, DocAct, DocMenu, OnBatch, OnDoc, batch_menu, card_menu, doc_menu};
use gpui::*;
use std::rc::Rc;

impl Workspace {
    /// The open row menu: a top-level folder's, a folder's, or a page's (a document with children,
    /// a folder with a 正文 #357, is the document's: its file for what concerns the page, the folder
    /// for 移动到, 重命名 and 删除); in 批量操作, the checked rows'.
    pub(crate) fn render_row_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(m) = self.row_menu.clone() else { return vec![] };
        if let Some(key) = crate::shared_store::top_of_row(&m.id).map(str::to_string) { return self.top_row_menu(&key, m, cx); }
        if !m.batch && self.entries.iter().any(|e| e.id == m.id && e.meta.folder.is_some() && e.note.is_none()) { return self.folder_row_menu(m, cx); }
        let doc = self.note_or(&m.id);
        // iOS offers no 新建子文档: child pages are kept low-key, for Feishu's documents (#357)
        let child = !m.batch && !cfg!(mobile) && self.takes_children(&m.id);
        let Some((pinned, kind, markdown, html, raw)) = self.entries.iter().find(|e| e.id == doc).map(|e| (e.meta.pinned, e.meta.kind, e.meta.markdown, e.meta.html(), e.meta.raw())) else { return vec![] };
        let ws = cx.entity().downgrade();
        if m.batch {
            let to: OnBatch = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.batch_act(a, window, cx)); });
            return vec![batch_menu(self.batch.read(cx).len(), m.pos, m.corner, &to)];
        }
        // 在文件夹内置顶 is the row's own (a folder with a 正文 pins the folder)
        let (in_folder, folder_pinned) = self.entries.iter().find(|e| e.id == m.id).map_or((false, false), |e| (e.meta.parent.is_some(), e.meta.folder_pinned));
        if m.from.is_none() && self.on_wall(&m.id) {
            let id = m.id.clone();
            let to: OnDoc = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.doc_row_act(&id, &id, a, window, cx)); });
            return vec![card_menu(m.pos, m.corner, &to)]
        }
        let sidebar_button = m.from.as_deref().is_some_and(|s| s.starts_with("sidebar:")) && !cfg!(mobile);
        let info = DocMenu {
            sidebar_button,
            pos: m.pos, corner: m.corner, pointer: m.from.is_none(), sub: m.sub, child, pinned, in_folder, folder_pinned,
            template: crate::templates::can_save_as(&self.entries, &doc),
            // 转换为 Markdown / 转换为 Quiet 文档: documents only, not a 画板, a 数据表, a folder's 正文, an HTML page, a PDF or code.
            convertible: kind.is_doc() && !html && !raw && doc == m.id, markdown,
            // a PDF is one already, code is no page
            download: !raw,
        };
        let copy = crate::copy_path::items(&m.id, true, self.closes_row_menu(cx));
        let lock = crate::lock_ui::lock_row("rm-lock", &m.id, &self.store, self.window);
        let scroll = window.use_keyed_state("row-menu-scroll", cx, |_, _| ScrollHandle::new()).read(cx).clone();
        let (row, page) = (m.id.clone(), doc);
        let to: OnDoc = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.doc_row_act(&row, &page, a, window, cx)); });
        doc_menu(info, copy, lock, self.sidebar.read(cx).row_sub_bounds.clone(), &scroll, &to)
    }

    /// What a page's row menu asks, of its row `row` and its page `doc` (the row's 正文 for a folder with one).
    fn doc_row_act(&mut self, row: &str, doc: &str, a: DocAct, window: &mut Window, cx: &mut Context<Self>) {
        use crate::shell::OpenIn;
        let (row, doc) = (row.to_string(), doc.to_string());
        match a {
            DocAct::Close => { self.row_menu = None; cx.notify(); }
            DocAct::Sub(open) => { if let Some(m) = self.row_menu.as_mut() { m.sub = open; } cx.notify(); }
            DocAct::NewChild => { self.row_menu = None; self.new_child(&row, window, cx); }
            DocAct::Open(OpenIn::Window) => { self.open_in(&doc, OpenIn::Window, window, cx); }
            DocAct::Open(how) => { self.row_menu = None; self.open_in(&doc, how, window, cx); }
            DocAct::Duplicate => self.duplicate_doc(&doc, window, cx),
            DocAct::Template => { self.close_doc_menu(cx); self.row_menu = None; crate::templates::save_as(&self.store, &doc, self.window, cx) }
            DocAct::Move => self.open_move(vec![row], window, cx),
            DocAct::Reveal => {
                self.row_menu = None;
                if let Some(path) = self.store.file_path(&doc) { cx.reveal_path(&path); }
                cx.notify();
            }
            DocAct::Pin => self.toggle_pin(&doc, cx),
            DocAct::FolderPin => self.toggle_folder_pin(&row, cx),
            DocAct::Convert(to_markdown) => self.ask_convert(&doc, to_markdown, window, cx),
            DocAct::Rename => self.start_rename(&row, window, cx),
            DocAct::Delete => self.ask_delete(&row, window, cx),
            DocAct::Pdf => { self.close_menus(); cx.notify(); let d = self.page_now(&doc, cx); crate::export::pdf(d, window, cx) }
            DocAct::Markdown => self.open_export_md(&doc, window, cx),
        }
    }

    /// What the checked rows' menu asks.
    pub(super) fn batch_act(&mut self, a: BatchAct, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            BatchAct::Close => { self.row_menu = None; cx.notify(); }
            BatchAct::Copy => self.batch_copy(window, cx),
            BatchAct::Move => self.batch_move(window, cx),
            BatchAct::ToEnd(last) => self.batch_to_end(last, cx),
            BatchAct::Delete => self.ask_batch_delete(cx),
        }
    }

    /// A row 批量管理 can check: not a heading, and in the top-level folder it was entered from.
    pub(crate) fn in_batch_scope(&self, id: &str, cx: &App) -> bool { self.batch.read(cx).in_scope(id, &self.entries) }

    /// Check or uncheck a document row, entering batch mode as needed.
    pub(crate) fn toggle_check(&mut self, id: &str, cx: &mut Context<Self>) -> bool { self.batch.update(cx, |b, _| b.toggle(id)) }

    /// The checked rows, in list order.
    fn checked(&self, cx: &App) -> Vec<String> { self.batch.read(cx).checked(&self.entries) }

    /// 批量创建副本: a "… 副本" of each checked row, folders with everything in them; leaves 批量操作.
    pub(crate) fn batch_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.checked(cx);
        if !ids.is_empty() { self.copy_docs(&ids, false, crate::l10n::tr("批量创建副本", "Duplicate selection"), window, cx); }
    }

    pub(crate) fn batch_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.checked(cx);
        if !ids.is_empty() {
            self.open_move(ids, window, cx);
        }
    }

    pub(crate) fn ask_batch_delete(&mut self, cx: &mut Context<Self>) {
        let ids = self.checked(cx);
        if ids.iter().any(|id| crate::lock_ui::refuse_delete(&self.store, id, self.window, cx)) { self.row_menu = None; return cx.notify() }
        if !ids.is_empty() {
            self.confirm = Some(Confirm::Delete { ids, batch: true });
            self.row_menu = None;
            cx.notify();
        }
    }
}
