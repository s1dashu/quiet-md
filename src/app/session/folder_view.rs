//! The window's side of a folder's page: its view and sort order (kept in `folder_page::FolderPage`,
//! remembered in settings.json), the level a page lists, a card picked in 批量管理.
use crate::l10n::tr;
use crate::app::Workspace;
use crate::masonry::files::Pics;
use crate::file_history::PictureFolder;
use crate::folder_page::{fetch_card_grids, Order, PageSort, SortSpec, held_generation, hold};
use crate::store::Entry;
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

impl Workspace {
    /// In 批量管理 a click checks or unchecks; otherwise it opens.
    pub(crate) fn card_click(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id.starts_with(crate::folder_page::PICTURES) { if !self.batch.read(cx).on() { self.folder_page.read(cx).masonry.clone().open_card(id, window, cx); } return }
        if !self.batch.read(cx).on() { return self.open(id, window, cx) }
        if !self.in_batch_scope(id, cx) { return }
        self.batch.update(cx, |b, _| b.tree_focus = false);
        self.toggle_check(id, cx);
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

    /// A phone: `folder`'s own sort, in a sheet.
    pub(crate) fn open_folder_sort(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.folder_page.update(cx, |p, _| { p.view_menu = false; p.sort_sheet = Some(folder.to_string()); });
        cx.notify();
    }

    /// Whether the rows under `parent` keep the order they were dragged into; if not, a toast says
    /// why and what lets them: 手动排序 in 显示, or — under a folder sorted on its own — 跟随全局 there.
    pub(crate) fn placed_by_hand(&mut self, parent: Option<&str>, cx: &mut Context<Self>) -> bool {
        if self.level_order(parent, cx).field == PageSort::Manual { return true }
        let own = self.folder_page.read(cx).sort_owner(parent, &self.entries).is_some();
        let how = if own { crate::l10n::tr("所在文件夹设了自己的排序，在它的「排序」里选「跟随全局」后可以拖动", "Its folder sorts on its own. Choose Follow global in that folder's Sort menu to drag them") }
            else { crate::l10n::tr("在文件夹页的「显示」里选「手动排序」后可以拖动", "Choose Manual order in a folder's View menu to drag them") };
        self.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Info, crate::l10n::tr("当前按自动顺序排列", "Pages are sorted automatically")).description(how), cx);
        false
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
        let stamp = fdl_core::vfs::metadata(crate::store::Store::settings_dir().join("settings.json")).ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        self.folder_page.update(cx, |p, _| p.refresh_view(stamp, || self.store.settings()));
        let fp = self.folder_page.read(cx);
        self.store.set_new_order(fp.manual(), fp.new_first, fp.overrides().clone());
    }

    pub(crate) fn save_page_view(&mut self, cx: &App) {
        let mut s = self.store.settings();
        let fp = self.folder_page.read(cx);
        fp.save_view(&mut s);
        self.store.set_new_order(fp.manual(), fp.new_first, fp.overrides().clone());
        if let Err(e) = self.store.save_settings(&s) { eprintln!("无法保存文件夹视图：{e}"); }
    }

    /// How folder page `folder` shows what it lists (`FolderPage::page_view`); `None` while that
    /// depends on a listing still being read.
    pub(crate) fn page_view(&self, folder: &str, entries: &[Entry], cx: &mut Context<Self>) -> Option<crate::masonry::PageView> {
        if self.is_gallery(folder) || self.folder_page.read(cx).pictures_open(folder) { return Some(crate::masonry::PageView::Masonry) }
        let store = &self.store;
        self.folder_page.update(cx, |p, cx| p.page_view(folder, entries, store, cx))
    }

    /// A phone's page as a list (`FolderPage::phone_list`), for the open folder.
    pub(crate) fn phone_list(&self, cx: &App) -> bool { self.folder_page.read(cx).phone_list(self.folder_current.as_deref()) }

    /// The view picked in 显示 for folder page `folder`.
    pub(crate) fn set_page_view(&mut self, folder: &str, v: crate::masonry::PageView, cx: &mut App) {
        if self.entries.iter().any(|e| e.id == folder && e.meta.wall) { return self.folder_page.update(cx, |p, _| p.set_wall_view(folder, v)) }
        if self.folder_page.update(cx, |p, _| p.set_page_view(folder, v)) { self.save_page_view(cx); }
    }

    /// Page `e`'s first page in miniature, as its card shows it (`FolderPage::thumb`).
    pub(crate) fn thumb(&self, e: &Entry, cx: &App) -> crate::folder_page::Thumb { self.folder_page.read(cx).thumb(e, &self.store, &self.entries) }

    /// A document's first page in miniature (`FolderPage::thumb_page`). `pad`: its margin.
    pub(crate) fn thumb_page(&self, e: &Entry, pad: f32, cx: &App) -> gpui::Div {
        let thumb = self.thumb(e, cx);
        crate::folder_page::thumb_page_with(e, &thumb, pad, 0., crate::folder_page::GRID_ROOM, crate::folder_page::THUMB_TITLE)
    }

    /// Only one file in flight per window. Keep it in the queue until it lands, so a
    /// hover frame cannot request it a second time while the background thread reads it.
    pub(crate) fn pump_thumbs(&mut self, cx: &mut Context<Self>) {
        if self.folder_page.read(cx).thumb_task.is_some() || self.folder_page.read(cx).thumb_queue.borrow().is_empty() { return }
        let task = cx.spawn(async move |this: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            loop {
                let Ok(Some((e, generation, load))) = this.update(cx, |w, cx| {
                    let mut q = w.folder_page.read(cx).thumb_queue.borrow_mut();
                    q.retain(|(_, g)| *g == w.entries.generation());
                    let (e, generation) = q.last()?.clone();
                    let load = w.store.preview_load(e.note.as_deref().unwrap_or(&e.id));
                    Some((e, generation, load))
                }) else { break };
                let read = match load {
                    Some(job) => Some(cx.background_executor().spawn(async move { job.run() }).await),
                    None => None,
                };
                // code's card: its first lines, read and coloured there too
                #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
                if e.meta.code() && let Ok(Some(path)) = this.update(cx, |w, _| w.store.file_path(&e.id)) {
                    let p = path.clone();
                    let cover = cx.background_executor().spawn(async move { crate::folder_page::code_cover::read(&p) }).await;
                    crate::folder_page::code_cover::keep(&path, cover);
                }
                let built = this.update(cx, |w, cx| {
                    let page = w.folder_page.read(cx);
                    page.thumb_queue.borrow_mut().retain(|(card, g)| card.id != e.id || *g != generation);
                    if generation != w.entries.generation() { cx.notify(); return }
                    let id = e.note.as_deref().unwrap_or(&e.id);
                    let doc = match read { Some(r) => r.and_then(|r| w.store.finish_preview(id, r)), None => w.store.load(id) };
                    if let Ok(doc) = doc {
                        page.thumb_with(&e, &w.store, &w.entries, Some(doc));
                        page.thumb_failed.borrow_mut().remove(&e.id);
                        fetch_card_grids(cx);
                    } else {
                        page.thumb_failed.borrow_mut().insert(e.id.clone(), web_time::Instant::now());
                    }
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

    // ---- 图库 (`masonry`): pictures put in, taken out and moved, and an ordinary folder's own pictures.

    pub(crate) fn is_gallery(&self, id: &str) -> bool { self.entries.iter().any(|e| e.id == id && e.meta.is_gallery()) }

    pub(crate) fn folder_kind(&self, id: &str) -> crate::folders::row_menu::FolderKind {
        use crate::folders::row_menu::FolderKind;
        let Some(e) = self.entries.iter().find(|e| e.id == id) else { return FolderKind::Folder { turns: false } };
        if e.meta.wall { return FolderKind::Wall }
        if e.meta.is_gallery() { return FolderKind::Gallery }
        // a folder with notes in it makes a 图库 of its pictures instead (整理成图库)
        let turns = crate::shared_store::top_of_row(id).is_none() && !self.entries.iter().any(|c| c.meta.parent.as_deref() == Some(id) && !crate::masonry::is_subfolder(c));
        FolderKind::Folder { turns }
    }

    /// Ordinary folder `folder`'s own pictures, a card each after its pages. `None`: none, or a folder that isn't an ordinary one.
    pub(crate) fn loose(&self, folder: &str, cx: &mut Context<Self>) -> Option<crate::folder_page::Loose> {
        if self.entries.iter().any(|e| e.id == folder && (e.meta.wall || e.meta.is_gallery())) || self.folder_page.read(cx).pictures_open(folder) { return None }
        let store = &self.store;
        self.folder_page.update(cx, |p, cx| p.loose_cards(folder, store, cx))
    }

    /// The 表格's 「图片」 row opened: the page shows ordinary folder `folder`'s own pictures.
    pub(crate) fn open_pictures(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        self.reset_folder_scroll(cx);
        self.folder_page.update(cx, |p, _| p.pics_open = Some(folder.to_string()));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Back from them to the folder's page. True when they were open.
    pub(crate) fn shut_pictures(&mut self, cx: &mut Context<Self>) -> bool {
        if self.folder_page.update(cx, |p, _| p.pics_open.take()).is_none() { return false }
        self.reset_folder_scroll(cx);
        cx.notify();
        true
    }

    /// 图库 `id`'s 「添加图片」: files picked, copied in.
    pub(crate) fn pick_pictures(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        cx.notify();
        if crate::lock_ui::refuse_folder(&self.store, Some(id), self.window, cx) { return }
        let picked = crate::devtools::take_pick();
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions {
            files: true, directories: false, multiple: true,
            prompt: Some(crate::folder_page::add_label().into()),
            extensions: Some(fdl_core::shown::PICTURES.iter().map(|e| SharedString::from(*e)).collect()),
        }));
        let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let paths = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
            let Some(paths) = paths.filter(|p| !p.is_empty()) else { return };
            let _ = this.update_in(cx, |w, window, cx| w.bring_pictures(&id, Pics::Files(paths), window, cx));
        }).detach();
    }

    /// ⌘V on a 图库's page: pictures copied as files, or a picture itself. False: none there, or no 图库.
    pub(crate) fn paste_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.folder_current.clone().filter(|f| self.view == crate::shell::View::Folder && self.is_gallery(f)) else { return false };
        let fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().clone();
        let (mut files, mut images) = (vec![], vec![]);
        match fake {
            Some(f) => images = f.images,
            None => for e in cx.read_from_clipboard().iter().flat_map(|i| i.entries()) {
                match e { ClipboardEntry::ExternalPaths(p) => files.extend(p.paths().to_vec()), ClipboardEntry::Image(i) => images.push(i.clone()), _ => {} }
            },
        }
        let files = crate::masonry::files::only_pictures(&files);
        if !files.is_empty() { self.bring_pictures(&id, Pics::Files(files), window, cx); return true }
        let pics: Vec<(String, Vec<u8>)> = images.iter().filter_map(|i| crate::pictures::clipboard_image_data(i).ok())
            .map(|(b, ext)| (format!("{}.{ext}", tr("粘贴的图片", "Pasted Picture")), b.into_owned())).filter(|(n, _)| fdl_core::shown::is_picture(n)).collect();
        if pics.is_empty() { return false }
        self.bring_pictures(&id, Pics::Pasted(pics), window, cx);
        true
    }

    /// The library's folder for what is taken out of it today: undoing an addition puts it there too.
    fn pictures_bin(&self, id: &str) -> Option<std::path::PathBuf> {
        Some(crate::store::Store::removed_today(&self.store.top_path(&self.store.top_of(id)?)?))
    }

    /// `pics` into 图库 `id`, off the window's thread; one step of the history.
    pub(crate) fn bring_pictures(&mut self, id: &str, pics: Pics, window: &mut Window, cx: &mut Context<Self>) {
        if crate::lock_ui::refuse_folder(&self.store, Some(id), self.window, cx) { return cx.notify() }
        let (Some(dir), Some(bin)) = (self.store.folder_dir(Some(id)), self.pictures_bin(id)) else { return };
        let id = id.to_string();
        let work = cx.background_executor().spawn(async move {
            use crate::masonry::files;
            let (moves, failed) = match pics { Pics::Files(p) => files::copy_in(&files::only_pictures(&p), &dir, &bin), Pics::Pasted(p) => files::write_in(&p, &dir, &bin) };
            (files::gallery_ids(&moves), moves, failed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (ids, moves, failed) = work.await;
            let _ = this.update_in(cx, |w, _, cx| {
                let n = moves.len();
                if n > 0 {
                    w.keep_gallery(&id);
                    w.remember_pictures(0, Some(PictureFolder::AddedTo(id)), moves, ids, crate::folder_page::add_label());
                    w.pictures_changed(cx);
                }
                if failed > 0 { w.show_toast_kind(crate::ui::ToastKind::Error, &crate::localized_count!(failed, "{} 张图片没能放进来", "{} picture could not be added", "{} pictures could not be added", failed), cx); }
                else if n > 0 { w.show_toast(&crate::localized_count!(n, "已添加 {} 张图片", "Added {} picture", "Added {} pictures", n), cx); }
                cx.notify();
            });
        }).detach();
    }

    /// A folder that was a 图库 by what is in it is one from now on, whatever is put in or taken out.
    fn keep_gallery(&mut self, id: &str) {
        if self.entries.iter().any(|e| e.id == id && e.meta.gallery.is_none() && e.meta.is_gallery()) { let _ = self.store.update_meta(id, |m| { m.gallery = Some(true); m.kept = true; }); }
    }

    /// The folders' pictures are read again, and the list with them (a folder of pictures shows by them).
    fn pictures_changed(&mut self, cx: &mut Context<Self>) {
        self.folder_page.read(cx).masonry.recheck();
        self.entries.set(self.store.list());
        self.sort(cx);
        cx.notify();
    }

    /// A picture's 删除: into the library's folder for the day (`Store::removed_today`), undone from the toast or ⌘Z.
    pub(crate) fn delete_picture(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some(id) = self.folder_current.clone() else { return };
        if crate::lock_ui::refuse_folder(&self.store, Some(&id), self.window, cx) { return cx.notify() }
        let Some(bin) = self.pictures_bin(&id) else { return };
        let (moves, failed) = crate::masonry::files::move_into(&[path.to_path_buf()], &bin);
        if failed > 0 { return self.show_toast_kind(crate::ui::ToastKind::Error, tr("图片没能删除", "The picture could not be deleted"), cx) }
        self.keep_gallery(&id);
        let ids = crate::masonry::files::gallery_ids(&moves);
        let folder = self.store.folder_dir(Some(&id)).and_then(|dir| path.parent()?.strip_prefix(dir).ok())
            .map(|sub| PictureFolder::DeletedFrom(id, sub.to_path_buf()));
        let step = self.remember_pictures(0, folder, moves, ids, tr("删除图片", "Delete Picture"));
        self.pictures_changed(cx);
        let ws = cx.entity().downgrade();
        self.show_toast_with(crate::design::Toast::new(crate::ui::ToastKind::Success, tr("已删除图片", "Picture deleted"))
            .action(tr("撤销", "Undo"), move |window, cx| { let _ = ws.update(cx, |w, cx| w.undo_step(step, window, cx)); }), cx);
    }

    /// 整理成图库: a 图库 made in ordinary folder `folder`, its own pictures moved in, opened with its name
    /// to be typed; one step of the history.
    pub(crate) fn tidy_pictures(&mut self, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) || crate::lock_ui::refuse_folder(&self.store, Some(folder), self.window, cx) { return cx.notify() }
        let store = &self.store;
        let (paths, _) = self.folder_page.update(cx, |p, cx| p.loose_pictures(folder, usize::MAX, store, cx));
        if paths.is_empty() { return }
        let label = crate::folder_page::menus::tidy_label();
        let Some((id, step)) = self.make_kind(tr("图片", "Pictures"), Some(folder.to_string()), label, |m| m.gallery = Some(true), cx) else { return };
        let Some(dir) = self.store.folder_dir(Some(&id)) else { return };
        let paths: Vec<_> = paths.iter().map(|p| p.to_path_buf()).collect();
        let (moves, failed) = crate::masonry::files::move_into(&paths, &dir);
        let ids = crate::masonry::files::gallery_ids(&moves);
        self.remember_pictures(step, None, moves, ids, label);
        self.pictures_changed(cx);
        if failed > 0 { self.show_toast_kind(crate::ui::ToastKind::Error, &crate::localized_count!(failed, "{} 张图片没能移过去", "{} picture could not be moved", "{} pictures could not be moved", failed), cx); }
        if self.open_new_kind(&id, step, window, cx) { self.start_rename(&id, window, cx); }
    }

    /// 转为图库 / 转回普通文件夹: folder `id`'s mark, no file moved.
    pub(crate) fn set_gallery(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        if crate::lock_ui::refuse(&self.store, id, self.window, cx) { return cx.notify() }
        if let Err(e) = self.store.update_meta(id, |m| { m.gallery = Some(on); m.kept = true; }) { return self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx) }
        self.folder_page.update(cx, |p, _| { p.pics_open = None; p.view_menu = false; });
        self.pictures_changed(cx);
    }

    /// Notes out of 图库 `id`, to the folder it is in.
    pub(crate) fn notes_out(&mut self, id: &str, notes: &[String], cx: &mut Context<Self>) {
        let up = self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.clone());
        self.keep_gallery(id);
        self.move_docs(notes, up, cx);
    }

    /// A picture's right-click menu, when open.
    pub(crate) fn picture_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::design::{MenuItem, Popover, hang};
        let (path, at) = self.folder_page.read(cx).pic_menu.clone()?;
        crate::design::menu::set_viewport(window);
        let (pos, corner) = hang(Bounds::new(at, size(px(0.), px(0.))), crate::design::Align::Start, Some(120.));
        let act = |f: fn(&mut Workspace, &std::path::Path, &mut Context<Workspace>)| {
            let path = path.clone();
            cx.listener(move |w: &mut Workspace, _: &ClickEvent, _, cx| { w.folder_page.update(cx, |p, _| p.pic_menu = None); f(w, &path, cx); cx.notify(); })
        };
        let menu = Popover::new("picture-menu").menu().fit(crate::design::room(pos, corner)).w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.folder_page.update(cx, |p, _| p.pic_menu = None); cx.notify(); }))
            .keyboard(crate::app::docmenu::on_ws(cx, |w, cx| { w.folder_page.update(cx, |p, _| p.pic_menu = None); cx.notify(); }))
            .child(MenuItem::new("pic-copy").icon("copy").label(tr("复制图片", "Copy Picture")).on_click(act(|w, path, cx| {
                let mime = path.extension().map(|e| e.to_string_lossy().to_lowercase()).map(|e| match e.as_str() { "jpg" => "image/jpeg".into(), "svg" => "image/svg+xml".into(), e => format!("image/{e}") });
                let image = mime.and_then(|m| ImageFormat::from_mime_type(&m)).and_then(|f| Some(Image::from_bytes(f, std::fs::read(path).ok()?)));
                let Some(image) = image else { return w.show_toast_kind(crate::ui::ToastKind::Error, crate::l10n::text("无法读取这张图片"), cx) };
                match crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() {
                    Some(f) => *f = crate::clipboard::FakeClipboard { images: vec![image], ..Default::default() },
                    None => cx.write_to_clipboard(ClipboardItem::new_image(&image)),
                }
                w.show_toast(crate::l10n::text("已复制图片"), cx);
            })))
            .when(crate::local_files::can_reveal(), |m| m.child(MenuItem::new("pic-reveal").icon("folder").label(crate::local_files::show_in_files()).on_click(act(|_, path, cx| cx.reveal_path(path)))))
            .child(MenuItem::new("pic-delete").icon("bin").label(tr("删除", "Delete")).destructive(true).on_click(act(|w, path, cx| w.delete_picture(path, cx))));
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(crate::design::layer::MENU).into_any_element())
    }
}
