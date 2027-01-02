//! The window's side of a folder's page and its navigation: opening a folder, its header's path
//! and the crumbs a long path folds, the page laid out in its view, a folder's row menu (its
//! rows `folders::row_menu`'s), and where a new page goes.
use crate::card_wall::{CardWall, WallEvent};
use crate::app::Workspace; use crate::shell::View;
use crate::design::Pointer;
use crate::l10n::{display_title, tr};
use crate::ui::{TipExt, TitleBarExt, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;
use crate::folders::Crumb;

impl Workspace {

    /// The 快捷新建 type for a document made under `parent`: Markdown in a
    /// folder where it is at home (`markdown_by_default`), as Settings say otherwise.
    pub(crate) fn quick_markdown(&self, parent: Option<&str>) -> bool {
        let dir = match parent.map(|p| (p, crate::shared_store::top_of_row(p))) {
            Some((_, Some(key))) => self.store.top_path(key),
            Some((p, None)) => self.store.folder_dir(Some(p)),
            None => self.store.folder_dir(None),
        };
        crate::prefs::quick_new_markdown_in(dir.is_some_and(|d| fdl_core::markdown::markdown_by_default(&d)))
    }

    pub(crate) fn creation_parent(&self) -> Option<String> {
        if self.notes.width > 0. && self.view == View::Doc { self.notes.folder.clone() }
        else if self.view == View::Folder { self.folder_current.clone() }
        // Beside the open page; beside its folder when it is the folder's 正文 (#357).
        else if self.view == View::Doc { self.current.as_ref().map(|id| self.row_of(id)).and_then(|id| self.entries.iter().find(|e| e.id == id)).and_then(|e| e.meta.parent.clone()) }
        else { None }
    }

    pub(crate) fn open_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A folder with a 正文 has no page of its own: it is that document (#357).
        if let Some(note) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.note.clone()) { return self.try_open(&note, window, cx); }
        let target = id.to_string();
        if !self.save_before(cx, move |w, window, cx| { w.open_folder(&target, window, cx); }) { return false; }
        self.editor = None;
        // Left as when another page opens: what was written last stays a version (#488).
        if let Some(previous) = self.current.take() && self.document_peers(&previous, window, cx).is_empty() { self.store.forget_loaded(&previous); }
        if self.folder_current.as_deref() != Some(id) { self.reset_folder_scroll(cx); }
        // Shown again: what was opened in it sorts by its latest visit; the folder itself holds its place.
        crate::folder_page::release_visits(Some(id));
        self.hold_visit(id, cx);
        if let Some(meta) = { let _s = crate::devtools::span("folder-touch"); self.store.touch(id) } && self.entries.iter().any(|e| e.id == id) {
            self.edit_rows_everywhere(cx, |rows| if let Some(entry) = rows.iter_mut().find(|e| e.id == id) { entry.meta = crate::store::Meta { pictures: entry.meta.pictures, ..meta }; });
        }
        self.schedule_view_state(cx);
        if self.manual_page_sort(cx) { let _s = crate::devtools::span("manual-order"); self.prepare_manual_order(false, cx); }
        self.folder_current = Some(id.to_string());
        self.folder_page.update(cx, |p, _| { p.pics_open = None; p.gallery_notes = false; p.pic_menu = None; });
        self.view = View::Folder;
        self.visit_folder(id);
        self.batch.update(cx, |b, _| b.tree_focus = false);
        self.row_menu = None;
        self.shut_create_menu(cx);
        self.doc_menu = false;
        // The sidebar's folders stay as they are (#556); a click on the folder's own row unfolds it (`sidebar_click`).
        window.focus(&self.focus, cx);
        if self.wall_open().is_some() { self.card_wall.update(cx, |w, cx| w.arrive(id, cx)); }
        cx.notify();
        true
    }

    /// Shuts a row's menu, or the 新建 menu unless it has the keys (its own Esc shuts its submenu
    /// first): whether one was open.
    pub(crate) fn close_list_menus(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.folder_page.update(cx, |p, _| p.sort_sheet.take()).is_some() { crate::phone::sheet_closed("folder-sort-sheet"); cx.notify(); return true }
        let create = { let m = self.create.read(cx); m.open.is_some() && !m.has_keys(window) };
        // a row's menu with the keys shuts itself on Esc and gives the focus back (`Popover::keyboard`)
        let row = self.row_menu.is_some() && !crate::design::menu_has_focus(window);
        if !row && !create { return false; }
        if row { self.row_menu = None; }
        if create { self.shut_create_menu(cx); }
        cx.notify();
        true
    }

    /// A folder's path from its top-level folder, as its page's header shows it.
    pub(crate) fn folder_crumbs(&self, id: &str, fold: bool, cx: &mut Context<Self>) -> Div {
        let id = id.to_string();
        let title = self.entries.iter().find(|e| e.id == id).map(|e| display_title(&e.title)).unwrap_or_else(|| tr("文件夹", "Folder").to_string());
        // 我的文档 › … › parent › this folder; a long path folds its middle into "…".
        let sep = || div().mx(px(3.)).flex_none().child(icon("chevron-right", 12., crate::ui::crumb_ink()));
        // A top-level folder's own row (two or more top-level folders) is the first crumb, by name.
        let path: Vec<_> = self.ancestors(&id).into_iter().filter(|e| crate::shared_store::top_of_row(&e.id).is_none()).collect();
        // a long path folds its middle into a "…" that opens the folded crumbs
        // `fold` (a tight header): every crumb between the top-level folder and this one folds.
        let (from, to) = if fold { (0, path.len()) } else { (1, path.len().saturating_sub(1)) };
        let folds = if fold { !path.is_empty() } else { path.len() > 2 };
        let mut more = folds.then(|| {
            let hidden: Vec<Crumb> = path[from..to].iter().map(|e| (display_title(&e.title), Some(e.id.clone()))).collect();
            self.crumb_more("folder-crumb-more", hidden, cx)
        });
        let link = |key: String, label: String, target: Option<String>| {
            // the ring goes round the box, so the clipping is the label's own
            crate::design::focus::focusable(div().id(SharedString::from(format!("folder-crumb-{key}"))).no_drag().flex_none().max_w(px(220.)).px(px(4.)).rounded(px(6.))
                .cursor_control()
                .text_color(crate::ui::crumb_ink()).hover(|s| s.text_color(crate::ui::crumb_page()))
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(label).optical())), 6.)
                .on_click(cx.listener(move |w, _, window, cx| match &target { Some(t) => w.open(t, window, cx), None => w.show_view(View::Default, cx) }))
        };
        // The path starts at its top-level folder, by that folder's name (W5).
        let root = self.entries.iter().find(|e| e.id == id).map(|e| e.top.clone()).unwrap_or_default();
        // The path starts at its top-level folder (W5).
        let first = link("top".into(), self.folder_name(&root), self.top_crumb(&root)).into_any_element();
        // A top-level folder's own page is the top-level folder: its name is the page's title, not a crumb before it.
        let own = crate::shared_store::top_of_row(&id).is_some();
        let mut crumbs = div().min_w_0().overflow_hidden().flex().items_center().text_size(px(crate::ui::CRUMB_SIZE)).line_height(px(20.)).when(!own, |d| d.child(first));
        for (i, e) in path.iter().enumerate() {
            if folds && i >= from && i < to {
                if let Some(m) = more.take() { crumbs = crumbs.child(sep()).child(m); }
                continue;
            }
            crumbs = crumbs.child(sep()).child(link(e.id.clone(), display_title(&e.title), Some(e.id.clone())));
        }
        if let Some(r) = self.rename.as_ref().filter(|r| r.at == crate::app::RenameAt::Crumb && r.id == id) {
            return crumbs.when(!own, |d| d.child(sep())).child(div().no_drag().relative().min_w(px(72.)).w(px(180.)).px(px(4.)).h(px(20.)).overflow_hidden()
                .children(crate::devtools::anchor_probe("rename-crumb")).child(r.field.clone()));
        }
        // the folder's own pictures open: its name leads back to its page
        let title = if self.folder_page.read(cx).pictures_open(&id) {
            if !own { crumbs = crumbs.child(sep()); }
            crumbs = crumbs.child(link("pictures-of".into(), title, Some(id.clone())));
            tr("图片", "Pictures").to_string()
        } else { title };
        crumbs.when(!own || self.folder_page.read(cx).pictures_open(&id), |d| d.child(sep())).child(div().min_w_0().px(px(4.)).overflow_hidden().whitespace_nowrap().text_ellipsis()
            .text_color(crate::ui::crumb_page()).child(ui_text(title).optical()))
    }

    /// The folder shown when no page is picked (`View::Default`): the documents folder, else the first top-level folder.
    /// iOS: the top-level folder the window opens on (there is no page above them): the one read in
    /// last, else the first that syncs, else the default folder (`default_folder`).
    pub(crate) fn start_top(&self, cx: &App) -> Option<String> {
        let tops = self.store.shown_tops();
        let synced = |k: &str| cx.try_global::<crate::cloud::Cloud>().is_some_and(|_| crate::cloud::Cloud::folder(k, cx).is_some());
        let last = self.entries.iter().filter(|e| e.meta.opened > 0 && tops.iter().any(|t| t.0 == e.top)).max_by_key(|e| e.meta.opened).map(|e| e.top.clone());
        last.or_else(|| tops.iter().find(|t| synced(&t.0)).map(|t| t.0.clone())).map(|k| crate::shared_store::top_row(&k)).or_else(|| self.default_folder())
    }

    pub(crate) fn default_folder(&self) -> Option<String> {
        let tops = self.store.shown_tops();
        let docs = crate::store::Store::legacy_dir();
        tops.iter().find(|r| r.2 == docs).or(tops.first()).map(|r| crate::shared_store::top_row(&r.0))
    }

    /// A folder's page: one header row (the path on the left, the actions on
    /// the right), then its contents in the view picked.
    pub(crate) fn render_folder(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = self.folder_current.clone().unwrap_or_default();
        let header = self.topbar(&id, window, cx);
        if !self.phone(window) && !self.tabs.parked.get() && self.wall_open().is_some() {
            return div().size_full().flex().flex_col().child(header).child(self.render_wall(&id, window, cx)).into_any_element();
        }
        let children = self.level_entries(Some(&id), cx);
        // 瀑布流 lists the pictures too; until they are read it shows nothing rather than the wrong view
        let view = self.page_view(&id, &children, cx);
        // a phone's page (in 批量管理 here) has no 瀑布流
        if !self.phone(window) && view.is_none_or(|v| v == crate::masonry::PageView::Masonry) {
            // an ordinary folder's pictures by themselves: what else is in it is on its page
            let children = if self.folder_page.read(cx).pictures_open(&id) { Rc::new(vec![]) } else { children };
            let body = self.render_masonry(&id, &children, window, cx).unwrap_or_else(|| div().flex_1().into_any_element());
            return div().size_full().flex().flex_col().child(header).child(body).into_any_element();
        }
        // 表格: the folder's pages as a 数据表, a column per property (`folder_table.rs`)
        if !self.phone(window) && view == Some(crate::masonry::PageView::Table) {
            let (dir, views) = (self.table_dir(&id), self.folder_page.read(cx).masonry.table_views(&id));
            let body = self.folder_tables.update(cx, |t, cx| t.body(&id, dir, views, window, cx));
            let pics = self.loose(&id, cx).map(|l| { let env = self.cards_env(cx); div().flex_none().px(px(24.)).child(self.folder_page.read(cx).pictures_row(&l, &env)) });
            return div().size_full().flex().flex_col().child(header).children(pics).child(body).into_any_element();
        }
        let pics = if self.phone(window) { None } else { self.loose(&id, cx) };
        let empty = children.is_empty() && pics.is_none();
        // the grid scrolls right up to the header: its 8 above the cards is inside the list (`render_page_grid`),
        // not a band between, where a scrolling row was cut off 8 under the header
        // a phone's 批量管理 keeps the cards its page had (`shows_grid`)
        let grid = if self.phone(window) { self.shows_grid(window, cx) } else { view == Some(crate::masonry::PageView::Grid) } && !empty;
        let body = if empty && crate::cloud::ui::mobile::first_downloading(&self.entries, &id, cx) {
            // its folder still coming down (a first download): the grid's skeleton cards, not 还是空的
            let avail = (self.pane_w(window) - 48.).max(1.);
            let n = (((avail + 16.) / (200. + 16.)).floor() as usize).clamp(1, 6);
            let col_w = (avail - 16. * (n - 1) as f32) / n as f32;
            div().pt(px(8.)).px(px(24.)).child(crate::cloud::ui::mobile::skeleton_cards(n * 2, 0, n, col_w, col_w * 6. / 5., 16., window)).into_any_element()
        } else if empty {
            crate::trash::empty_state("illus/empty-list.svg", tr("这个文件夹还是空的", "This folder is empty")).into_any_element()
        } else {
            let items = if grid { self.render_page_grid(&children, window, cx) } else { self.render_page_list(&children, cx) };
            let mut ids: Vec<String> = children.iter().map(|e| e.id.clone()).collect();
            if let Some(l) = &pics { ids.extend((0..l.len()).map(|k| l.id(k))); }
            self.page_keys(items, ids, window, cx)
        };
        // a picture of the grid or the list, opened
        let viewer = pics.is_some().then(|| self.folder_page.read(cx).masonry.over_page(window)).flatten();
        div().relative().size_full().flex().flex_col().child(header).when(!grid, |d| d.child(div().h(px(8.)).flex_none())).child(body).children(viewer).into_any_element()
    }

    /// A folder's row menu (`folders::row_menu`), and its 排序 submenu when open.
    pub(crate) fn folder_row_menu(&self, m: crate::shell::RowMenu, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::folders::row_menu::{FolderMenu, folder_menu};
        let page = m.from.as_deref() == Some(crate::folder_page::header::TB_MORE);
        let sub = crate::app::session::row_sort_sub();
        let info = FolderMenu {
            pos: m.pos, corner: m.corner, page,
            create: m.from.is_none() || m.from.as_deref() == Some("folder-card-context"),
            kind: self.folder_kind(&m.id),
            pinned: self.entries.iter().any(|e| e.id == m.id && e.meta.pinned),
            template: crate::templates::can_save_as(&self.entries, &m.id),
            reveal: self.store.folder_dir(Some(&m.id)).filter(|_| crate::local_files::can_reveal()),
            zip: self.store.folder_dir(Some(&m.id)).filter(|_| crate::folder_zip::offered()),
            subfolders: (m.from.as_deref() == Some("notes")).then(|| !crate::prefs::note_layout().1),
        };
        let sort = (!page).then(|| self.folder_sort_row("fr-sort", crate::l10n::text("排序"), m.sub, sub.clone(), cx));
        let copy = crate::copy_path::items(&m.id, true, self.closes_row_menu(cx));
        let lock = crate::lock_ui::lock_row("fr-lock", &m.id, &self.store, self.window);
        let (ws, id) = (cx.entity().downgrade(), m.id.clone());
        let to: crate::folders::row_menu::OnRow = Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.folder_row_act(&id, a, window, cx)); });
        let more = self.sub_set(crate::app::session::row_more_sub(), cx);
        let (menu, rest) = folder_menu(info, sort, copy, lock, (m.more, more), self.row_subs_shut(cx), &to);
        let mut out = vec![deferred(anchored().anchor(m.corner).position(m.pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(crate::design::layer::MENU).into_any_element()];
        out.extend(self.folder_sort_sub(&m.id, m.sub, sub, cx));
        out.extend(rest);
        out
    }

    /// 设置封面, beside the folder's card when it is on the page, else where its menu was.
    fn open_folder_cover(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.row_menu.take().map(|m| Bounds::new(m.pos, size(px(0.), px(0.))));
        let Some(dir) = self.store.folder_dir(Some(id)) else { return cx.notify() };
        let card = self.folder_page.read(cx).folders.bounds.borrow().get(id).copied().filter(|b| menu.is_none_or(|m| b.contains(&m.origin)));
        let at = card.or(menu).unwrap_or_default();
        let view = cx.new(|cx| crate::folder_cover::CoverPanel::new(dir, at, window, cx));
        self.cover_panel = Some(self.layer_on(view, |w| &mut w.cover_panel, |w, _: &crate::folder_cover::Shut, window, cx| window.focus(&w.focus, cx), window, cx));
        cx.notify();
    }

    fn folder_row_act(&mut self, id: &str, a: crate::folders::row_menu::RowAct, window: &mut Window, cx: &mut Context<Self>) {
        use crate::folders::row_menu::RowAct;
        use crate::shell::OpenIn;
        let id = id.to_string();
        match a {
            RowAct::Close => { self.row_menu = None; cx.notify(); }
            RowAct::Batch => { window.focus(&self.focus, cx); self.batch.update(cx, |b, _| b.tree_focus = false); self.row_menu = None; self.batch.update(cx, |b, _| (b.ids, b.top) = (Some(Default::default()), None)); self.folder_page.update(cx, |p, _| p.view_menu = false); cx.notify(); }
            RowAct::NewDoc => { self.row_menu = None; self.new_child(&id, window, cx); }
            RowAct::NewFolder => { self.row_menu = None; self.new_folder(Some(id), window, cx); }
            RowAct::Open(OpenIn::Window) => { self.open_in(&id, OpenIn::Window, window, cx); }
            RowAct::Open(how) => { self.row_menu = None; self.open_in(&id, how, window, cx); }
            RowAct::Rename => {
                let card = self.row_menu.as_ref().and_then(|m| m.from.as_deref()).is_some_and(|k| k == "folder-card-context" || k.starts_with("page-fmore-"));
                if card { self.rename_at(&id, crate::app::RenameAt::Card, window, cx); }
                else { self.start_rename(&id, window, cx); }
            }
            RowAct::Cover => self.open_folder_cover(&id, window, cx),
            RowAct::Subfolders => { self.row_menu = None; self.toggle_note_subfolders(window, cx); }
            RowAct::Duplicate => self.duplicate_doc(&id, window, cx),
            RowAct::Template => { self.close_doc_menu(cx); self.row_menu = None; crate::templates::save_as(&self.store, &id, self.window, cx) }
            RowAct::Move => self.open_move(vec![id], window, cx),
            RowAct::Reveal(dir) => { self.row_menu = None; cx.reveal_path(&dir); cx.notify(); }
            RowAct::Zip(dir) => { self.row_menu = None; cx.notify(); crate::folder_zip::export(&self.store, dir, window, cx) }
            RowAct::Gallery(on) => { self.row_menu = None; self.set_gallery(&id, on, cx); }
            RowAct::Pin => self.toggle_pin(&id, cx),
            RowAct::Delete => self.ask_delete(&id, window, cx),
        }
    }
}

impl Workspace {
    /// A breadcrumb's "…" for the crumbs it folds (shadcn's BreadcrumbEllipsis): a click opens them
    /// as a menu hung from it; hovering shows the path.
    pub(crate) fn crumb_more(&self, key: &'static str, hidden: Vec<Crumb>, cx: &mut Context<Self>) -> crate::design::focus::Focusable {
        let path = hidden.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" / ");
        let open = self.crumb_menu.is_some();
        crate::design::focus::focusable(div().id(key).no_drag().relative().flex_none().size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).cursor_control()
            .text_color(crate::ui::crumb_ink()).hover(|s| s.text_color(crate::ui::crumb_page())).when(open, |d| d.text_color(crate::ui::crumb_page()))
            .child(self.folder_page.read(cx).track(key)).child("…")
            .when(!open, |d| d.tip(&path, None)), 4.)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |w, _: &ClickEvent, _, cx| {
                // hung from the measured "…", never the pointer
                let Some(b) = w.folder_page.read(cx).anchor(key) else { return };
                let (pos, corner) = crate::design::hang(b, crate::design::Align::Start, None);
                w.crumb_menu = if w.crumb_menu.is_some() { None } else { Some((hidden.clone(), pos, corner)) };
                cx.notify();
            }))
    }

    /// The menu of a breadcrumb's folded crumbs.
    pub(crate) fn render_crumb_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (items, pos, corner) = self.crumb_menu.clone()?;
        let menu = crate::design::Popover::new("crumb-menu").menu().fit(crate::design::room(pos, corner)).w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.crumb_menu = None; cx.notify(); }))
            .keyboard(crate::app::docmenu::on_ws(cx, |w, cx| { w.crumb_menu = None; cx.notify(); }))
            .children(items.into_iter().enumerate().map(|(i, (label, target))| crate::design::MenuItem::new(("crumb-item", i)).label(label)
                .on_click(cx.listener(move |w, _, window, cx| {
                    w.crumb_menu = None;
                    match &target { Some(t) => { w.open(t, window, cx); } None => w.show_view(View::Default, cx) }
                    cx.notify();
                }))));
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(crate::design::layer::DIALOG).into_any_element())
    }

    /// Where a path's top-level folder crumb goes: its own page when it has one, else the default page.
    pub(crate) fn top_crumb(&self, key: &str) -> Option<String> {
        let row = crate::shared_store::top_row(key);
        self.entries.iter().any(|e| e.id == row).then_some(row)
    }

    pub(crate) fn make_card_wall(store: crate::shared_store::SharedStore, window: &mut Window, cx: &mut Context<Self>) -> (Entity<CardWall>, Subscription) {
        let wall = cx.new(|cx| CardWall::new(store, cx));
        let sub = cx.subscribe_in(&wall, window, Self::wall_event);
        (wall, sub)
    }

    fn wall_event(&mut self, _: &Entity<CardWall>, ev: &WallEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            WallEvent::Open(id, how) => { self.open_in(id, *how, window, cx); }
            WallEvent::Relative(url, how) => self.open_relative(url, *how, window, cx),
            WallEvent::Link(url, how) => self.open_link_in(url, *how, window, cx),
            WallEvent::File(path) => self.open_attachment(path, window, cx),
            WallEvent::Listed => {
                self.entries.set(self.store.list());
                self.sort(cx);
                self.sync_peers(cx, &self.entries.shared(), None);
            }
            WallEvent::Saved(n) => {
                if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == n.id) {
                    (e.title, e.icon, e.body) = (n.title.clone(), n.icon.clone(), n.body.clone());
                    e.meta = self.store.as_row(&n.id, n.meta.clone());
                }
                self.sort(cx);
                if let Some(p) = self.store.file_path(&n.id) { crate::cloud::Cloud::saved(&p, cx); }
            }
            WallEvent::Failed(why) => self.show_toast_kind(crate::ui::ToastKind::Error, &crate::l10n::diagnostic(why), cx),
            WallEvent::Delete(ids) => self.delete_docs(ids, window, cx),
        }
        cx.notify();
    }

    /// Page `id` is a card on the wall on screen.
    pub(crate) fn on_wall(&self, id: &str) -> bool {
        self.wall_open().is_some_and(|w| self.entries.iter().any(|e| e.id == id && e.meta.folder.is_none() && e.meta.parent.as_deref() == Some(&w)))
    }

    /// The wall on screen, if the open page is one.
    pub(crate) fn wall_open(&self) -> Option<String> {
        let id = self.folder_current.clone().filter(|_| self.view == View::Folder)?;
        self.entries.iter().any(|e| e.id == id && e.meta.wall).then_some(id)
    }

    /// The wall `id` as the page's body.
    pub(crate) fn render_wall(&self, id: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let env = self.cards_env(cx);
        let entries = self.level_entries(Some(id), cx);
        let (sort, grid) = { let p = self.folder_page.read(cx); (p.wall_sort(id), (p.wall_view(id) == crate::masonry::PageView::Grid).then(|| p.wall_shape(id).tall())) };
        let w = self.pane_w(window);
        self.card_wall.update(cx, |wall, cx| {
            if wall.folder() != id { wall.arrive(id, cx); }
            wall.show(&entries, sort, grid, env, w);
        });
        div().flex_1().min_h_0().child(self.card_wall.clone()).into_any_element()
    }
}
