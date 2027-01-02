//! The library session's tree: where a page sits (its ancestors, its row), the sidebar's folders
//! unfolded down to it, 新建子文档, 移动到 and 手动排序. The tree itself is `tree`'s; the dialog `move_dialog`.
use crate::app::Workspace;
use crate::editor::view::SubPage;
use crate::store::Entry;
use gpui::*;
use crate::tree::{Tree, one_top, shown_row};
use crate::entries::note_faces;

impl Workspace {
    /// Ancestors of `id`, top level first.
    pub(crate) fn ancestors(&self, id: &str) -> Vec<&Entry> {
        let mut out: Vec<&Entry> = vec![];
        let mut cur = self.entries.iter().find(|e| e.id == id);
        while let Some(p) = cur.and_then(|e| e.meta.parent.as_deref()).and_then(|p| self.entries.iter().find(|e| e.id == p)) {
            if p.id == id || out.iter().any(|e| e.id == p.id) {
                break;
            }
            out.push(p);
            cur = Some(p);
        }
        // A folder's 正文 is the folder's row: the folder is not above it.
        if out.first().is_some_and(|f| f.note.as_deref() == Some(id)) { out.remove(0); }
        out.reverse();
        out
    }

    /// The row document `id` is shown as: its folder when it is the folder's
    /// 正文 (#357), so 删除, 移动 and 重命名 take the whole folder.
    pub(crate) fn row_of(&self, id: &str) -> String {
        self.entries.iter().find(|e| e.note.as_deref() == Some(id)).map_or_else(|| id.to_string(), |f| f.id.clone())
    }

    /// The document row `id` opens: a folder's 正文, or itself.
    pub(crate) fn note_or(&self, id: &str) -> String {
        self.entries.iter().find(|e| e.id == id).and_then(|e| e.note.clone()).unwrap_or_else(|| id.to_string())
    }

    /// Whether 新建子文档 is offered on `id`'s row: a document of the library, or one with children.
    pub(crate) fn takes_children(&self, id: &str) -> bool {
        self.entries.iter().find(|e| e.id == id).is_some_and(|e| match e.meta.folder {
            // a folder with a 正文 page takes pages under it; one a 数据库 lives in (with its 笔记) doesn't
            Some(_) => e.note.as_ref().is_some_and(|n| self.entries.iter().find(|x| &x.id == n).is_none_or(|x| x.meta.kind.is_doc())),
            None => !e.meta.local() && e.meta.kind.is_doc() && !e.meta.markdown && self.store.can_have_children(id),
        })
    }

    /// The folder rows show their 正文's title and icon, also while it is typed.
    pub(crate) fn sync_note_rows(&mut self) {
        let generation = self.entries.generation();
        if generation == self.synced_note_generation { return; }
        self.synced_note_generation = generation;
        // Only when one differs: this runs on every list, a change rebuilds the rows, and the
        // rows the windows share come with them already (`SharedStore::rows`).
        let picks = note_faces(&self.entries);
        if picks.is_empty() { return; }
        let entries = self.entries.edit();
        for (f, title, icon) in picks { let e = &mut entries[f]; e.title = title; e.icon = icon; }
    }

    /// Expand the sidebar down to `id`. Only where the row was just made or changed (renamed,
    /// imported, created) and for 在侧栏中显示: opening a page leaves the folders as they are (#556).
    pub(crate) fn reveal_in_tree(&mut self, id: &str, cx: &mut App) {
        let ids: Vec<String> = self.ancestors(id).iter().map(|e| e.id.clone()).collect();
        self.sidebar.update(cx, |s, _| s.expanded.extend(ids));
    }

    /// The row the sidebar marks for the open page (the document, else the folder page): its own,
    /// or, inside folded folders, the outermost folded one holding it (#556).
    pub(crate) fn here_row(&self, cx: &App) -> Option<String> {
        let id = match self.view {
            crate::shell::View::Doc if self.notes.width > 0. => self.notes.folder.clone()?,
            crate::shell::View::Doc => self.row_of(self.current.as_deref()?),
            crate::shell::View::Folder => self.folder_current.clone()?,
            _ => return None,
        };
        let above: Vec<&str> = self.ancestors(&id).iter().map(|e| e.id.as_str()).collect();
        Some(shown_row(&above, &id, |f| self.sidebar.read(cx).expanded.contains(f)).to_string())
    }

    /// `here_row` for this frame's sidebar, worked out again only when what it reads changed.
    pub(crate) fn update_sidebar_here(&mut self, cx: &mut App) {
        let from = (self.view, self.current.clone(), self.folder_current.clone(), self.entries.generation(), self.sidebar.read(cx).expanded.clone());
        if self.sidebar.read(cx).here_from.as_ref() == Some(&from) { return; }
        let here = self.here_row(cx);
        self.sidebar.update(cx, |s, _| (s.here, s.here_from) = (here, Some(from)));
    }

    /// 在侧栏中显示: the open page's row, its folders unfolded, the sidebar shown and
    /// scrolled to it (after the next layout, which places the rows that just appeared).
    pub(crate) fn reveal_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = match self.view {
            crate::shell::View::Doc => self.current.as_deref().map(|c| self.row_of(c)),
            crate::shell::View::Folder => self.folder_current.clone(),
            _ => None,
        };
        let Some(id) = id else { return };
        if self.focus_mode.on() { self.leave_focus(window, cx); }
        self.set_sidebar(true, cx);
        self.reveal_sidebar_row(id, window, cx);
    }

    /// A confirmed search result also reveals its row, without changing focus mode or opening a hidden sidebar.
    pub(crate) fn reveal_sidebar_row(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_in_tree(&id, cx);
        // Two frames: the first lays out the unfolded rows, the second has measured them.
        let this = cx.entity().downgrade();
        window.on_next_frame(move |window, _| window.on_next_frame(move |_, cx| {
            let _ = this.update(cx, |w, cx| {
                if let Some(i) = w.tree_rows(cx).iter().position(|(r, _)| *r == id) { w.tree_reveal(i, cx); cx.notify(); }
            });
        }));
        cx.notify();
    }

    /// Hand the open document its child pages (for 子页面列表 blocks).
    pub(crate) fn sync_sub_pages(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) else { return };
        self.sync_editor_pages(id, ed, cx);
    }

    pub(crate) fn sync_editor_pages(&self, id: String, ed: Entity<crate::editor::view::Editor>, cx: &mut Context<Self>) {
        let pages = Tree::new(&self.entries)
            .children(self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.as_deref()))
            .iter()
            .filter(|e| e.id != id)
            .map(|e| SubPage { id: e.id.clone(), title: e.title.clone(), icon: e.icon.clone() })
            .collect();
        ed.update(cx, |e, cx| e.set_sub_pages(pages, cx));
        self.sync_editor_links(id, ed, cx);
    }

    /// A new page under `parent`, opened: in a folder (the folder's "+" →
    /// 文档), or 新建子文档 under a document or a document with children (#357),
    /// which puts a document without children in a folder of its name first.
    pub fn new_child(&mut self, parent: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.entries.iter().find(|e| e.id == parent) else { return };
        let plain_folder = e.meta.folder.is_some() && e.note.is_none();
        if !plain_folder && !self.takes_children(parent) { return; }
        if plain_folder && self.plus_of(parent, window, cx) { return }
        // 锁定: nothing added to a locked folder, no child under a locked page (it would move into a folder)
        if crate::lock_ui::refuse(&self.store, parent, self.window, cx) { return cx.notify() }
        let p = parent.to_string();
        if !self.save_before(cx, move |w, window, cx| w.new_child(&p, window, cx)) {
            return;
        }
        let file_before = self.store.track_file_changes();
        let made = if plain_folder { self.store.create_from_in(&crate::model::Document::default(), Some(parent)) }
            else { self.store.create_child(parent, &crate::model::Document::default()) };
        match made {
            Ok(id) => {
                self.entries.set(self.store.list());
                self.sort(cx);
                if let Some(folder) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.clone()) {
                    self.sidebar.update(cx, |s, _| s.expanded.insert(folder.clone()));
                    self.reveal_in_tree(&folder, cx);
                }
                self.open(&id, window, cx);
                if let Some(ed) = &self.editor { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
            }
            Err(e) => self.status = crate::shell::SaveStatus::Failed(crate::localized_format!("新建失败：{}", "Could not create document: {}", crate::l10n::diagnostic(&e.to_string()))),
        }
        self.remember_files(file_before, if plain_folder { crate::l10n::tr("新建文档", "New document") } else { crate::l10n::tr("新建子文档", "New subdocument") });
        cx.notify();
    }

    pub(crate) fn open_move(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let ids: Vec<String> = ids.iter().map(|id| self.row_of(id)).collect();
        // 锁定: stays where it is
        if ids.iter().any(|id| crate::lock_ui::refuse(&self.store, id, self.window, cx)) { self.doc_menu = false; return cx.notify() }
        // the top-level folder the pages are from starts open, as its tree was under 我的文档
        let expanded = self.move_source(&ids).map(|k| crate::shared_store::top_row(&k)).into_iter().collect();
        let from = self.move_source(&ids).map(|k| self.folder_name(&k));
        let rows = self.entries.shared();
        let view = cx.new(|cx| crate::move_dialog::MoveDialog::new(ids, rows, from, expanded, window, cx));
        self.move_dlg = Some(self.layer_on(view, |w| &mut w.move_dlg, Self::move_ask, window, cx));
        cx.notify();
    }

    /// What the 移动到 dialog asks; the keys go back to the window, not the page: ⌘Z right away
    /// undoes the move (`capture_file_history`).
    fn move_ask(&mut self, ask: &crate::move_dialog::MoveAsk, window: &mut Window, cx: &mut Context<Self>) {
        if let crate::move_dialog::MoveAsk::Move { ids, target } = ask { self.batch.update(cx, |b, _| b.ids = None); self.move_docs(ids, target.clone(), cx); }
        self.close_move(window, cx);
    }

    pub(crate) fn close_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.move_dlg = None;
        // The keys back to the window, not the page: ⌘Z right away undoes the move (`capture_file_history`).
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// 移动到: hang each page under `target` (`None`: top level), skipping
    /// moves into its own subtree.
    /// Shown at once and written off the window's thread, as a drop in the
    /// sidebar is (`tree_writes.rs`): moving a folder rewrites the links across
    /// its edge. One that fails goes back where it was, with a toast saying why.
    pub(crate) fn move_docs(&mut self, ids: &[String], target: Option<String>, cx: &mut Context<Self>) {
        use crate::tree_writes::{PendingMove, TreeWrite};
        let ids: Vec<String> = ids.iter().map(|id| self.row_of(id)).collect();
        if ids.iter().any(|id| crate::lock_ui::refuse(&self.store, id, self.window, cx)) || crate::lock_ui::refuse_folder(&self.store, target.as_deref(), self.window, cx) { return cx.notify() }
        if target.as_deref().is_some_and(|t| self.is_gallery(t)) { return self.show_toast_kind(crate::ui::ToastKind::Error, crate::l10n::tr("图库里只能放图片", "A gallery holds pictures only"), cx) }
        let tree = Tree::new(&self.entries);
        // 上层优先: what a moved folder holds goes with it, not out of it.
        let picked = tree.outermost(&ids);
        let ids: Vec<String> = picked.iter().filter(|id| !target.as_ref().is_some_and(|t| tree.subtree(id).contains(t))).cloned().collect();
        if ids.is_empty() {
            // The dialog hides the picked folders; this is its safety net.
            if !picked.is_empty() { self.show_toast_kind(crate::ui::ToastKind::Error, crate::l10n::tr("请选所选文件夹以外的位置", "Pick a place outside the selected folders"), cx); }
            return;
        }
        let file_before = self.entries.to_vec();
        let mut moves: Vec<PendingMove> = ids.iter().map(|id| PendingMove { id: id.clone(), parent: target.clone(), before: None, history: 0, joined: ids.len() > 1 }).collect();
        for m in &moves { self.apply_tree_move(m); }
        // One step of the file history for all of them.
        let history = self.remember_tree_move(file_before, crate::l10n::tr("移动", "Move"));
        for mut m in moves.drain(..) { m.history = history; self.queue_tree_write(TreeWrite::Move(m), cx); }
        if let Some(t) = &target {
            self.sidebar.update(cx, |s, _| s.expanded.insert(t.clone()));
            self.reveal_in_tree(&t.clone(), cx);
        }
        self.sync_sub_pages(cx);
        self.sort(cx);
        self.show_toast(crate::l10n::text("移动成功"), cx);
        cx.notify();
    }

    /// 手动排序 for several rows at once (a drag of the checked rows, 移到最前 / 移到最后): `ids` under
    /// `parent`, before `before` (`None`: last), in the list's order, as one step of the history.
    /// A folder goes with what it holds and never into itself; top-level folders stay put.
    pub(crate) fn place_docs(&mut self, ids: &[String], parent: Option<String>, before: Option<String>, label: &'static str, cx: &mut Context<Self>) {
        use crate::tree_writes::{PendingMove, TreeWrite};
        let tree = Tree::new(&self.entries);
        let order: Vec<String> = tree.rows(|_| true).into_iter().map(|(e, _)| e.id.clone()).collect();
        let mut ids: Vec<String> = tree.outermost(ids).into_iter()
            .filter(|id| crate::shared_store::top_of_row(id).is_none() && !parent.as_ref().is_some_and(|p| tree.subtree(id).contains(p))).collect();
        ids.sort_by_key(|id| order.iter().position(|x| x == id).unwrap_or(usize::MAX));
        let before = before.filter(|b| !ids.contains(b));
        if ids.is_empty() { return }
        // 锁定: nothing moves out of or into a locked folder, nor is a locked page moved
        if ids.iter().any(|id| crate::lock_ui::refuse(&self.store, id, self.window, cx)) || crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let file_before = self.entries.to_vec();
        let mut moves: Vec<PendingMove> = ids.iter().map(|id| PendingMove { id: id.clone(), parent: parent.clone(), before: before.clone(), history: 0, joined: ids.len() > 1 }).collect();
        // each against the rows as the one before left them
        for m in &moves { self.apply_tree_move(m); self.sort(cx); }
        let history = self.remember_tree_move(file_before, label);
        for mut m in moves.drain(..) { m.history = history; self.queue_tree_write(TreeWrite::Move(m), cx); }
        if let Some(p) = &parent { self.sidebar.update(cx, |s, _| s.expanded.insert(p.clone())); }
        self.sync_sub_pages(cx);
        cx.notify();
    }

    /// 移到最前 / 移到最后 on the checked rows: each to the top or the bottom among its siblings, keeping
    /// their order. Where an automatic order lists them nothing moves and a toast says why, as a drag's does.
    pub(crate) fn batch_to_end(&mut self, last: bool, cx: &mut Context<Self>) {
        let Some(sel) = self.batch.read(cx).ids.clone() else { return };
        let mut levels: Vec<Option<String>> = self.entries.iter().filter(|e| sel.contains(&e.id)).map(|e| e.meta.parent.clone()).collect();
        levels.dedup();
        for l in levels { if !self.placed_by_hand(l.as_deref(), cx) { return } }
        let tree = Tree::new(&self.entries);
        let ids = tree.outermost(&self.batch.read(cx).checked(&self.entries));
        let rows: Vec<(String, Option<String>)> = tree.rows(|_| true).into_iter().map(|(e, _)| (e.id.clone(), e.meta.parent.clone())).collect();
        let mut parents: Vec<Option<String>> = vec![];
        for (id, p) in &rows { if ids.contains(id) && !parents.contains(p) { parents.push(p.clone()); } }
        let label = if last { crate::l10n::tr("移到最后", "Move to Bottom") } else { crate::l10n::tr("移到最前", "Move to Top") };
        for parent in parents {
            let group: Vec<String> = rows.iter().filter(|(id, p)| *p == parent && ids.contains(id)).map(|(id, _)| id.clone()).collect();
            let before = if last { None } else { rows.iter().find(|(id, p)| *p == parent && !ids.contains(id)).map(|(id, _)| id.clone()) };
            if !last && before.is_none() { continue }
            self.place_docs(&group, parent, before, label, cx);
        }
        self.row_menu = None;
        cx.notify();
    }

    /// The top-level folder the pages `ids` are all in; `None` when they are in several.
    pub(crate) fn move_source(&self, ids: &[String]) -> Option<String> { one_top(ids.iter().map(|id| self.store.top_of(id))) }
}
