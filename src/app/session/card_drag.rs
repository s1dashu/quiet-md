//! The window's side of a card carried on a folder page (`folder_card::drag`): what the page
//! under it shows, a pane's edge it would open by, and what a drop asks (`DragEnd`), done.
use crate::app::Workspace;
use crate::masonry::files::Pics;
use crate::folder_card::drag::{DragEnd, Pickup};
use crate::folder_card::{EDGE_SPEED, Face, Paper, edge_scroll, seed};
use crate::theme::{self, Theme};
use gpui::{prelude::FluentBuilder, *};

impl Workspace {
    /// The card's bounds are kept for picking it up (and for the flight back).
    pub(crate) fn record_card(&self, id: &str, cx: &App) -> impl IntoElement + use<> { self.folder_page.read(cx).folders.record_card(id) }

    /// A card or list row pressed on a folder page (`FolderCards::arm`).
    pub(crate) fn arm_card_drag(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        // a phone's page shows the folder's view as near as it can (`phone_list`)
        let list = if self.phone_paged() { self.phone_list(cx) } else { !self.folder_page.read(cx).grid };
        let folder_card = self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some() && e.note.is_none());
        let order = if self.level_order(self.folder_current.as_deref(), cx).field == crate::folder_page::PageSort::Manual { self.level_entries(self.folder_current.as_deref(), cx).iter().map(|e| e.id.clone()).collect() } else { vec![] };
        let folder = self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some());
        let excluded = if folder { crate::tree::Tree::new(&self.entries).subtree(id).into_iter().collect() } else { Default::default() };
        self.folder_page.update(cx, |p, _| p.folders.arm(id, at, Pickup { list, folder_card, order, excluded }));
    }

    /// Touch: a long press on a card or a folder page's row picks it up at once (there is
    /// no pointer to move 5pt first). Returns whether it did.
    fn touch_card_press(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        // A top-level folder never goes into a folder (as in the sidebar): its card keeps to its menu.
        let top = crate::shared_store::top_of_row(id).is_some();
        // A phone's page: the card's menu first; the finger moving on carries the card (`phone.rs`).
        if self.phone_paged() { self.hold_card(id, (!top).then_some(at), cx); return true; }
        if top { return false; }
        self.lift_card(id, at, cx)
    }

    pub(crate) fn lift_card(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        self.arm_card_drag(id, at, cx);
        if !self.folder_page.update(cx, |p, _| p.folders.lift()) { return false }
        log::info!("touch: card {id} picked up at {at:?}");
        crate::platform::haptic(crate::platform::Haptic::Medium);
        self.row_menu = None;
        cx.notify();
        true
    }

    /// Touch: the rest of a long press that picked a card up.
    fn on_card_long_press(&mut self, ev: &LongPressEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.folder_page.read(cx).folders.drag.as_ref().is_some_and(|d| d.touch) { return; }
        match ev.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => self.move_card_drag(ev.position, cx),
            TouchPhase::Ended => {
                log::info!("touch: card let go at {:?} over {:?}", ev.position, self.folder_page.read(cx).folders.drag.as_ref().and_then(|d| d.over.clone()));
                self.move_card_drag(ev.position, cx);
                if !self.let_go_card_on_pages(window, cx) { self.end_card_drag(cx); }
            }
            // Taken away (a system gesture): it flies back.
            TouchPhase::Cancelled => {
                log::info!("touch: card drag cancelled");
                self.folder_page.update(cx, |p, _| if let Some(d) = p.folders.drag.as_mut() { d.over = None; });
                self.end_card_drag(cx);
            }
        }
    }

    pub(crate) fn card_drop_over(&self, id: &str, cx: &App) -> bool { self.folder_page.read(cx).folders.drop_over(id) }

    pub(crate) fn card_dragging(&self, id: &str, cx: &App) -> bool { self.folder_page.read(cx).folders.dragging(id) }

    fn move_card_drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.folder_page.read(cx).folders.carried().is_none() { return }
        let shown = self.level_entries(self.folder_current.as_deref(), cx);
        // by a pane's edge or on a strip it would open there (tabs.rs)
        let pages = self.doc_drop_at(at, true);
        let on_pages = pages.is_some();
        self.tabs.doc_drop = pages;
        if self.folder_page.update(cx, |p, _| p.folders.move_to(at, &shown, on_pages)) { cx.notify(); }
    }

    pub(crate) fn has_card_drag(&self, cx: &App) -> bool { self.folder_page.read(cx).folders.drag.is_some() }

    /// The button up on a carried card held by a pane's edge or on a strip: its page opens there and
    /// the card goes back. Says whether it did.
    fn let_go_card_on_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let id = self.folder_page.read(cx).folders.carried();
        let (Some(at), Some(id)) = (self.tabs.doc_drop.take(), id) else { return false };
        self.folder_page.update(cx, |p, _| p.folders.drag = None);
        self.open_dropped(vec![id], at, window, cx);
        true
    }

    pub(crate) fn cancel_card_drag(&mut self, cx: &mut Context<Self>) {
        self.tabs.doc_drop = None;
        self.folder_page.update(cx, |p, _| p.folders.drag = None);
        cx.notify();
    }

    fn end_card_drag(&mut self, cx: &mut Context<Self>) {
        self.tabs.doc_drop = None;
        match self.folder_page.update(cx, |p, _| p.folders.end()) {
            DragEnd::Nothing => {}
            DragEnd::Back => cx.notify(),
            DragEnd::Reorder { id, before } => self.reorder_page_item(&id, before, cx),
            DragEnd::Into { id, folder, opened: false } => self.move_into_folder(&id, &folder, cx),
            DragEnd::Into { id, folder, opened: true } => {
                let parent = self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.clone());
                if parent.as_deref() != Some(folder.as_str()) {
                    crate::platform::haptic(crate::platform::Haptic::Medium);
                    self.move_into_folder(&id, &folder, cx);
                }
                cx.notify();
            }
        }
    }

    /// Touch: a card held over a folder long enough opens that folder under it, as
    /// Finder's spring-loaded folders do (`FolderCards::spring_due`).
    fn spring_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder_page.update(cx, |p, _| p.folders.spring_due(window)) else { return };
        let opened = if self.phone_nav_back_to(&folder) { self.go_back(window, cx); true } else { self.open_folder(&folder, window, cx) };
        if self.folder_page.update(cx, |p, _| p.folders.sprung(folder, opened)) { cx.notify(); }
    }

    /// Touch: `folder`'s way up (「‹」, a path's folder), which a carried card held on goes back to.
    pub(crate) fn up_target(&self, folder: &str, cx: &App) -> impl IntoElement + use<> { self.folder_page.read(cx).folders.up_target(folder) }

    /// A carried card is held on `folder`'s way up: it lights up.
    pub(crate) fn up_lit(&self, folder: &str, cx: &App) -> bool { self.folder_page.read(cx).folders.up_lit(folder) }

    pub(crate) fn render_card_drag_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.view, crate::shell::View::Default | crate::shell::View::Folder) { self.folder_page.update(cx, |p, _| p.folders.drag = None); return None; }
        let dt = self.folder_page.read(cx).folders.frame_dt();
        // Touch: held near the grid's top or bottom, the grid scrolls under the
        // card, and the folder under it is looked for again.
        if let Some((at, list)) = self.folder_page.read(cx).folders.drag.as_ref().filter(|d| d.touch && d.started && !d.returning).map(|d| (d.at, d.list)) {
            let scroll = self.phone_grid_scroll().unwrap_or_else(|| if list { self.folder_page.read(cx).folder_list_scroll.0.borrow().base_handle.clone() } else { self.page_grid_scroll(cx) });
            let (v, off, max) = (scroll.bounds(), scroll.offset(), scroll.max_offset());
            let dir = edge_scroll(f32::from(at.y), f32::from(v.top()), f32::from(v.bottom()));
            let y = (off.y - px(dir * EDGE_SPEED * dt)).clamp(-max.y, px(0.));
            if y != off.y { scroll.set_offset(point(off.x, y)); }
            self.move_card_drag(at, cx);
            self.spring_open(window, cx);
        }
        let folder_bounds = self.folder_page.read(cx).folders.drag.as_ref().and_then(|d| d.over.clone()).and_then(|f| self.folder_page.read(cx).folders.bounds.borrow().get(&f).copied());
        let (moving, returning, rect, did, chip) = self.folder_page.update(cx, |p, _| p.folders.fly(folder_bounds))?;
        if returning && !moving { self.folder_page.update(cx, |p, _| p.folders.drag = None); cx.notify(); return None; }
        window.request_animation_frame();
        let [x, y, w, h] = rect;
        let e = self.entries.iter().find(|e| e.id == did)?.clone();
        // The carried card is a page's skeleton (a heading bar and lines of text),
        // painted straight onto the GPU: nothing is laid out while it moves.
        let paper = Paper { cx: w / 2., cy: h / 2., w, h, rot: 0., seed: seed(&e.id) };
        let lines = canvas(|_, _, _| {}, move |b, _, window, _| paper.paint(b.origin, Face::Sketch, window)).absolute().inset_0();
        // A folder or a list row: its face as the sidebar draws it, on a lifted card.
        let face = chip.then(|| div().size_full().flex().items_center().pr(px(10.)).rounded(px(10.)).bg(theme::raised(Theme::bg_body())).text_color(Theme::text())
            .child(crate::sidebar_drag::row_face(&e).pl(px(10.))));
        let ws = cx.entity();
        let held = canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble { ws.update(cx, |w, cx| w.on_card_long_press(ev, window, cx)); }
            });
        }).absolute().inset_0();
        let layer = div().id("page-drag-overlay").absolute().inset_0().occlude().cursor(CursorStyle::ClosedHand).child(held)
            .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button != Some(MouseButton::Left) { w.cancel_card_drag(cx); return; }
                w.move_card_drag(ev.position, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|w, ev: &MouseUpEvent, window, cx| {
                let p = ev.position;
                let size = window.viewport_size();
                if p.x < px(0.) || p.y < px(0.) || p.x >= size.width || p.y >= size.height { w.cancel_card_drag(cx); return; }
                w.move_card_drag(p, cx);
                if !w.let_go_card_on_pages(window, cx) { w.end_card_drag(cx); }
            }))
            .children(self.render_doc_drop(false, window))
            .child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
                .shadow(crate::design::shadow::toast()).rounded(px(10.))
                .map(|d| match face { Some(f) => d.child(f), None => d.child(lines) }))
            .children(self.render_doc_drop(true, window));
        Some(deferred(layer).with_priority(crate::design::layer::PAGE).into_any_element())
    }
}

/// Touch: a card's or a row's long press, which picks it up. The hitbox makes
/// a menu or the sidebar's drawer over the card take the press instead.
pub(crate) fn card_hold(ws: &Entity<Workspace>, id: &str) -> impl IntoElement + use<> {
    let (id, ws) = (id.to_string(), ws.clone());
    canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
        window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || ev.phase != TouchPhase::Started || !hitbox.is_hovered(window) { return; }
            if ws.update(cx, |w, cx| w.touch_card_press(&id, ev.position, cx)) { window.prevent_default(); cx.stop_propagation(); }
        });
    }).absolute().inset_0()
}

impl Workspace {
    /// Files dragged over a folder's page (the pointer, the folder
    /// card under it, whether it is over the tray).
    pub(crate) fn file_drag_move(&mut self, ev: &DragMoveEvent<ExternalPaths>, cx: &mut Context<Self>) {
        // Every listener hears every move: off the page (over the sidebar) it steps back.
        if !ev.bounds.contains(&ev.event.position) {
            if self.folder_page.update(cx, |p, _| p.folders.file_leave()) { cx.notify(); }
            return;
        }
        let paths = ev.drag(cx).paths().to_vec();
        self.file_drag_at(ev.event.position, paths, cx);
    }

    /// `file_drag_move` from a position and the dragged paths (scripted runs too).
    pub(crate) fn file_drag_at(&mut self, at: Point<Pixels>, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        if !matches!(self.view, crate::shell::View::Default | crate::shell::View::Folder) { return; }
        // onto a card being written: its text shows where they go
        if self.wall_open().is_some() && self.card_wall.read(cx).writing_at(at).is_some() {
            if self.folder_page.update(cx, |p, _| p.folders.file_leave()) { cx.notify(); }
            return
        }
        let shown = self.level_entries(self.folder_current.as_deref(), cx);
        let wall = self.wall_open().is_some();
        let gallery = self.view == crate::shell::View::Folder && self.folder_current.as_deref().is_some_and(|f| self.is_gallery(f));
        self.folder_page.update(cx, |p, _| p.folders.file_at(at, paths, &shown, (gallery, wall)));
        cx.notify();
    }

    /// Let go over the list: import into the folder under the pointer, the
    /// folder page shown, or the top of 我的文档; nothing to import, a shake.
    pub(crate) fn file_dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.file_drop_paths(paths.paths().to_vec(), window, cx);
    }

    pub(crate) fn file_drop_paths(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        use fdl_core::vfs::PathExt as _;
        if !matches!(self.view, crate::shell::View::Default | crate::shell::View::Folder) { return; }
        // The first listing still running: Markdown files and folders open where they are, as from the Finder.
        if self.store.loading() {
            self.folder_page.update(cx, |p, _| p.folders.file_drop = None);
            let open: Vec<_> = paths.into_iter().filter(|p| p.fs_is_dir() || crate::local_files::is_markdown_path(p)).collect();
            if open.is_empty() { self.still_loading(cx); } else { self.open_paths(&open, crate::local_files::Landing::Tab, window, cx); }
            return;
        }
        let page = if self.view == crate::shell::View::Folder { self.folder_current.clone() } else { None };
        let Some(landed) = self.folder_page.update(cx, |p, _| p.folders.file_drop(paths, page)) else { return };
        if let Some((Some(target), paths)) = &landed && self.is_gallery(target) { self.bring_pictures(&target.clone(), Pics::Files(paths.clone()), window, cx); return cx.notify() }
        let mut landed = landed;
        if let Some((Some(target), paths)) = &mut landed && self.entries.iter().any(|e| e.id == *target && e.meta.wall) {
            let pics = self.pictures_to_wall(&target.clone(), paths, window, cx);
            paths.retain(|p| !pics.contains(p));
        }
        if let Some((target, paths)) = landed && !paths.is_empty() { self.import_paths(&paths, target, false, window, cx); }
        cx.notify();
    }

    /// The pictures among `paths` onto the wall `folder`, a card each; which they were.
    pub(crate) fn pictures_to_wall(&mut self, folder: &str, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<Self>) -> Vec<std::path::PathBuf> {
        let pics = crate::masonry::files::only_pictures(paths);
        if !pics.is_empty() { self.card_wall.update(cx, |w, cx| w.drop_pictures(folder, &pics, window, cx)); }
        pics
    }

    /// The veil and the tray, over the page while files are dragged in.
    pub(crate) fn render_file_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.view, crate::shell::View::Default | crate::shell::View::Folder) { self.folder_page.update(cx, |p, _| p.folders.file_drop = None); return None; }
        let dragging = cx.has_active_drag() || crate::devtools::file_drag();
        let page = if self.view == crate::shell::View::Folder { self.folder_current.clone() } else { None };
        let target = self.folder_page.read(cx).folders.file_target()?;
        let place = target.or(page).and_then(|id| self.entries.iter().find(|e| e.id == id)).map(|e| crate::l10n::display_title(&e.title))
            .unwrap_or_else(|| self.front_top_name());
        let shown = self.folder_page.update(cx, |p, _| p.folders.file_layer(dragging, place.into(), window));
        if shown.is_none() { cx.notify(); }
        shown
    }
}
