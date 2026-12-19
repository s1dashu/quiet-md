//! The window's side of a folder's page: its view and sort order (kept in `folder_page::FolderPage`,
//! remembered in settings.json), the level a page lists, a card picked in 批量管理.
use crate::app::Workspace;
use crate::folder_page::{fetch_card_grids, Order, PageSort, SortSpec, held_generation, hold};
use crate::store::Entry;
use gpui::*;
use std::rc::Rc;

impl Workspace {
    /// In 批量管理 a click checks or unchecks; otherwise it opens.
    pub(crate) fn card_click(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.batch.read(cx).on() { return self.open(id, window, cx) }
        if !self.in_batch_scope(id, cx) { return }
        if !self.toggle_check(id, cx) {
            self.show_toast_kind(crate::ui::ToastKind::Error, &crate::localized_format!("一次最多选择 {} 项", "Select up to {} items at a time", crate::sidebar::BATCH_LIMIT), cx);
        }
        cx.notify();
    }

    /// One level of the tree as a folder's page shows it.
    /// Cards show no body, links or reminders: the entries come without them (`tree::face`).
    pub(crate) fn level_entries(&self, parent: Option<&str>, cx: &App) -> Rc<Vec<Entry>> { self.folder_page.read(cx).level_entries(&self.entries, parent) }

    /// The order the rows under `parent` show in: the nearest folder set on its own
    /// (文件夹级排序) wins, else the global one — the sidebar's tree and the folder
    /// page both sort through this, so the two lists agree.
    pub(crate) fn level_order(&self, parent: Option<&str>, cx: &App) -> Order {
        self.folder_page.read(cx).effective_order(parent, &self.entries)
    }

    /// Numbers the pages not yet placed by hand. `record`: as an undo step of its own (picking
    /// 手动排序); opening a folder (`open_folder`) writes it into whatever is being recorded, so
    /// ⌘Z never first undoes a renumbering nobody sees.
    pub(crate) fn prepare_manual_order(&mut self, record: bool, cx: &mut Context<Self>) -> bool {
        if self.tree_writes_pending() { return false; }
        let previous = self.store.track_file_changes();
        match self.store.initialize_manual_order() {
            Err(e) => { self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx); return false; }
            // Already in order: nothing written, the rows stand.
            Ok(false) => return true,
            Ok(true) => self.entries.set(self.store.list()),
        }
        if record { self.remember_files(previous, crate::l10n::tr("初始化手动排序", "Initialize manual order")); }
        true
    }

    pub(crate) fn manual_page_sort(&self, cx: &App) -> bool { self.folder_page.read(cx).manual() }

    /// What the lists' cached orders depend on: the entries and the visits held (`HELD`).
    pub(crate) fn list_key(&self) -> (u64, u64) { (self.entries.generation(), held_generation()) }

    /// Before `store.touch(id)`: under 最近访问时间 the item keeps sorting by its visit until now.
    /// The order that matters is the one of the level the row is shown in — a folder the
    /// entry sits in may sort by visits on its own while the global setting does not.
    pub(crate) fn hold_visit(&self, id: &str, cx: &App) {
        let Some(e) = self.entries.iter().find(|e| e.id == id) else { return };
        if self.level_order(e.meta.parent.as_deref(), cx).field != PageSort::Visited { return }
        hold(e)
    }

    /// A column header on the open folder's page edits the order the page shows, where it is
    /// set: the folder's own sort, or the ancestor's it follows; otherwise (手动排序 too) the
    /// global order, as the header always did. A header never gives a folder a sort of its own.
    pub(crate) fn sort_open_folder(&mut self, field: PageSort, cx: &mut Context<Self>) {
        let owner = self.folder_page.read(cx).sort_owner(self.folder_current.as_deref(), &self.entries).map(str::to_string);
        let Some((owner, own)) = owner.and_then(|o| Some((o.clone(), self.folder_page.read(cx).own_sort(&o)?))) else { return self.sort_by(field, cx) };
        let dir = if own.field == field { own.dir.flip() } else { field.default_dir() };
        self.set_folder_sort(&owner, Some(SortSpec { field, dir }), cx);
    }

    /// Pick or clear (`None`: 跟随全局) a folder's own sort (文件夹级排序).
    pub(crate) fn set_folder_sort(&mut self, folder: &str, spec: Option<SortSpec>, cx: &mut Context<Self>) {
        self.folder_page.update(cx, |p, _| p.pick_folder_sort(folder, spec));
        self.save_page_view(cx);
        // a radio row: the menu stays (Base UI's `closeOnClick` off), the order shows behind it
        cx.notify();
    }

    /// A phone: `folder`'s own sort, in a sheet. Under 手动排序 no folder has one, which it says.
    pub(crate) fn open_folder_sort(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.folder_page.update(cx, |p, _| p.view_menu = false);
        if self.folder_page.read(cx).sort == PageSort::Manual {
            self.show_toast(crate::l10n::tr("手动排序时，文件夹不能单独排序", "Folders can’t sort on their own while pages are sorted manually"), cx);
        } else { self.folder_page.update(cx, |p, _| p.sort_sheet = Some(folder.to_string())); }
        cx.notify();
    }

    /// Pick a sort field. Picking the current one flips 升序 / 降序; picking
    /// 手动排序 freezes the order shown right now, so later edits cannot
    /// reshuffle it.
    pub(crate) fn sort_by(&mut self, field: PageSort, cx: &mut Context<Self>) {
        if field == PageSort::Manual && !self.folder_page.read(cx).manual() && !self.prepare_manual_order(true, cx) { return; }
        self.folder_page.update(cx, |p, _| p.pick_sort(field));
        self.save_page_view(cx);
        cx.notify();
    }

    /// The grid's scroll position (a carried card scrolls it).
    pub(crate) fn page_grid_scroll(&self, cx: &App) -> ScrollHandle { self.folder_page.read(cx).folder_grid_scroll.0.borrow().base_handle.clone() }

    /// A newly opened folder page starts at its top.
    pub(crate) fn reset_folder_scroll(&self, cx: &App) { self.folder_page.read(cx).reset_scroll() }

    /// The folder pages' view and sort order are remembered (`settings.json`).
    pub(crate) fn load_page_view(&mut self, cx: &mut App) {
        let s = self.store.settings();
        self.folder_page.update(cx, |p, _| p.load_view(s));
        self.store.set_place_by_hand(self.folder_page.read(cx).manual());
    }

    pub(crate) fn save_page_view(&mut self, cx: &App) {
        let mut s = self.store.settings();
        let fp = self.folder_page.read(cx);
        fp.save_view(&mut s);
        self.store.set_place_by_hand(fp.manual());
        if let Err(e) = self.store.save_settings(&s) { eprintln!("无法保存文件夹视图：{e}"); }
    }

    /// How folder page `folder` shows what it lists (`FolderPage::page_view`); `None` while that
    /// depends on a listing still being read.
    pub(crate) fn page_view(&self, folder: &str, entries: &[Entry], cx: &mut Context<Self>) -> Option<crate::masonry::PageView> {
        let store = &self.store;
        self.folder_page.update(cx, |p, cx| p.page_view(folder, entries, store, cx))
    }

    /// A phone's page as a list (`FolderPage::phone_list`), for the open folder.
    pub(crate) fn phone_list(&self, cx: &App) -> bool { self.folder_page.read(cx).phone_list(self.folder_current.as_deref()) }

    /// The view picked in 显示 for folder page `folder`.
    pub(crate) fn set_page_view(&mut self, folder: &str, v: crate::masonry::PageView, cx: &mut App) {
        if self.folder_page.update(cx, |p, _| p.set_page_view(folder, v)) { self.save_page_view(cx); }
    }

    /// Page `e`'s first page in miniature, as its card shows it (`FolderPage::thumb`).
    pub(crate) fn thumb(&self, e: &Entry, cx: &App) -> crate::folder_page::Thumb { self.folder_page.read(cx).thumb(e, &self.store, &self.entries) }

    /// A document's first page in miniature (`FolderPage::thumb_page`). `pad`: its margin.
    pub(crate) fn thumb_page(&self, e: &Entry, pad: f32, cx: &App) -> gpui::Div {
        let thumb = self.thumb(e, cx);
        crate::folder_page::thumb_page_with(e, &thumb, pad, 0., crate::folder_page::GRID_ROOM)
    }

    /// Builds the previews a phone's cards asked for, one document a turn, each file read
    /// off the UI thread first: scrolling never waits for a card's document.
    pub(crate) fn pump_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.folder_page.read(cx).thumb_task.is_some() || self.folder_page.read(cx).thumb_queue.borrow().is_empty() { return }
        let task = cx.spawn(async move |this: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            loop {
                // The card asked for last is the one on screen now.
                let Ok(Some((id, path))) = this.update(cx, |w, cx| { let id = w.folder_page.read(cx).thumb_queue.borrow_mut().pop()?; let path = w.store.file_path(&id); Some((id, path)) }) else { break };
                // Warms the file for the read below.
                if let Some(path) = path { cx.background_executor().spawn(async move { let _ = std::fs::read(path); }).await; }
                let built = this.update(cx, |w, cx| {
                    let Some(e) = w.entries.iter().find(|e| e.id == id).cloned() else { return };
                    let was = w.folder_page.read(cx).thumb_deferred.replace(false);
                    let _ = w.thumb(&e, cx);
                    w.folder_page.read(cx).thumb_deferred.set(was);
                    // the 数据库 grids it asked for, read off the main thread (the grid view does this per frame)
                    fetch_card_grids(cx);
                    if w.folder_page.read(cx).thumbs.borrow().contains_key(&id) { w.folder_page.read(cx).thumb_failed.borrow_mut().remove(&id); } else { w.folder_page.read(cx).thumb_failed.borrow_mut().insert(id.clone(), web_time::Instant::now()); }
                    cx.notify();
                });
                if built.is_err() { break }
                cx.background_executor().timer(std::time::Duration::from_millis(1)).await;
            }
            let _ = this.update(cx, |w, cx| w.folder_page.update(cx, |p, _| p.thumb_task = None));
        });
        self.folder_page.update(cx, |p, _| p.thumb_task = Some(task));
    }

    /// Folder pages as cards: the desktop's choice, or on a phone the folder's view as near as
    /// a phone shows it (`phone_list`; 批量管理 there keeps the cards it had).
    pub(crate) fn shows_grid(&self, window: &Window, cx: &App) -> bool {
        if crate::theme::compact(f32::from(window.viewport_size().width)) { !self.phone_list(cx) || self.batch.read(cx).on() } else { self.folder_page.read(cx).grid }
    }
}
