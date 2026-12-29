//! The window's side of the sidebar's tree (`sidebar::rows`): the rows built from the library and
//! the folder pages' order, a row pressed, carried and let go (moved, undone and written as the
//! library's), a click on a row, and the rows drawn with each row's own face (`doc_row`).
use crate::app::Workspace;
use crate::sidebar_drag::{faded, folder_click, row_face, Row};
use crate::theme::{self, Theme};
use crate::tree_writes::{PendingMove, TreeWrite};
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

impl Workspace {
    /// The tree's rows as shown (folded folders' insides left out), each with its depth, for the
    /// keys (`tree_keys`).
    pub(crate) fn tree_rows(&self, cx: &App) -> Vec<(String, usize)> { self.drag_rows(cx).iter().map(|r| (r.entry.id.clone(), r.depth)).collect() }
    /// Whether row `id` opens (a folder, a page with child pages).
    pub(crate) fn tree_opens(&self, id: &str, cx: &App) -> bool { self.sidebar.read(cx).opens(id, &self.entries) }
    /// Row `i`'s box in the window as last laid out, the list scrolled as it is now.
    pub(crate) fn tree_row_box(&self, i: usize, cx: &App) -> Option<Bounds<Pixels>> { self.sidebar.read(cx).row_box(i, &self.drag_rows(cx)) }
    /// Scrolls the list so row `i` shows whole.
    pub(crate) fn tree_reveal(&self, i: usize, cx: &App) { self.sidebar.read(cx).reveal_row(i, &self.drag_rows(cx)) }

    // Rows are in display order, with collapsed descendants already removed.
    // Stay below the focused row's parent, including expanded siblings' children.
    fn selection_rows<'a>(&self, rows: &'a [Row], cx: &App) -> &'a [Row] {
        let sidebar = self.sidebar.read(cx);
        let batch = self.batch.read(cx);
        let find = |id: &String| rows.iter().position(|r| &r.entry.id == id || r.entry.note.as_ref() == Some(id));
        let at = sidebar.cursor.as_ref().and_then(find)
            .or_else(|| rows.iter().position(|r| batch.has(&r.entry.id)))
            .or_else(|| self.current.as_ref().and_then(find))
            .or_else(|| self.folder_current.as_ref().and_then(find));
        let Some(at) = at else { return &[] };
        let depth = rows[at].depth;
        let start = if crate::shared_store::top_of_row(&rows[at].entry.id).is_some() {
            at + 1
        } else {
            let Some(parent) = rows[..at].iter().rposition(|r| r.depth < depth) else { return &[] };
            parent + 1
        };
        let parent_depth = rows[start - 1].depth;
        let rest = &rows[start..];
        &rest[..rest.iter().position(|r| r.depth <= parent_depth).unwrap_or(rest.len())]
    }

    pub(crate) fn sidebar_scope(&self, cx: &App) -> Vec<String> {
        let batch = self.batch.read(cx);
        self.selection_rows(&self.drag_rows(cx), cx).iter().filter(|r| batch.accepts(&r.entry)).map(|r| r.entry.id.clone()).collect()
    }

    pub(crate) fn sidebar_all_checked(&self, cx: &App) -> bool {
        let batch = self.batch.read(cx);
        let mut n = 0;
        for r in self.selection_rows(&self.drag_rows(cx), cx).iter().filter(|r| batch.accepts(&r.entry)) {
            if !batch.has(&r.entry.id) { return false }
            n += 1;
        }
        n > 0 && n == batch.len()
    }

    fn drag_rows(&self, cx: &App) -> Rc<Vec<Row>> {
        let page = self.folder_page.read(cx);
        self.sidebar.read(cx).rows(&self.entries, self.list_key(), page.order(), page.overrides().clone(), self.notes.width > 0.)
    }

    pub(crate) fn arm_folder_drag(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let rows = self.drag_rows(cx);
        if !rows.iter().any(|r| r.entry.id == id) { return }
        let excluded = crate::tree::Tree::new(&self.entries).subtree(id).into_iter().collect();
        self.sidebar.update(cx, |s, _| s.arm(id, at, &rows, excluded));
        cx.notify();
    }

    pub(crate) fn move_folder_drag(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, start, started)) = self.sidebar.update(cx, |s, _| s.drag.active.as_mut().map(|d| { d.at = at; (d.id.clone(), d.start, d.started) })) else { return };
        // A top-level folder's row moves among the others only (`project_drop`), never into one; in 批量操作 not at all.
        let top = crate::shared_store::top_of_row(&id).is_some();
        if !started && (!top || (!self.batch.read(cx).on() && self.store.shown_tops().len() > 1)) && (f32::from(at.x - start.x).hypot(f32::from(at.y - start.y)) >= 4.) {
            self.lift_folder_drag(window, cx);
        }
        self.project_folder_drop(cx);
        // out of the list, over the pages: where it would open there (tabs.rs)
        let out = { let s = self.sidebar.read(cx); s.drag.active.as_ref().is_some_and(|d| d.started && crate::shared_store::top_of_row(&d.id).is_none() && !s.list_scroll.bounds().contains(&at)) };
        self.tabs.doc_drop = if out { self.doc_drop_at(at, false) } else { None };
        cx.notify();
    }

    /// The button up on a lifted row: over the pages, the row's page opens there (in a tab, or split
    /// off by a pane's edge) and the row goes back where it was; otherwise it lands in the tree.
    fn let_go_folder_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.sidebar.read(cx).drag.active.as_ref().filter(|d| d.started).map(|d| d.id.clone());
        match (self.tabs.doc_drop.take(), id) {
            (Some(at), Some(id)) => { self.end_folder_drag(true, cx); self.open_dropped(vec![id], at, window, cx); }
            _ => self.end_folder_drag(false, cx),
        }
    }

    fn lift_folder_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar.update(cx, |s, _| s.lift()) { return }
        self.row_menu = None; self.shut_create_menu(cx);
        window.focus(&self.focus, cx);
    }

    /// Touch: a long press on a row lifts it at once (as a press and a 4pt move
    /// does with the mouse). Returns whether it did.
    fn touch_row_press(&mut self, id: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        // A phone's drawer: the row's menu first; the finger moving on carries the row (`on_row_long_press`).
        if self.drawer(window) { self.hold_drawer_row(id, at, cx); return true; }
        self.lift_row(id, at, window, cx)
    }

    fn lift_row(&mut self, id: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.arm_folder_drag(id, at, cx);
        if self.sidebar.read(cx).drag.active.is_none() { return false; }
        log::info!("touch: sidebar row {id} picked up at {at:?}");
        crate::platform::haptic(crate::platform::Haptic::Medium);
        self.lift_folder_drag(window, cx);
        self.project_folder_drop(cx);
        true
    }

    /// Touch: the rest of a long press that lifted a row.
    pub(crate) fn on_row_long_press(&mut self, ev: &LongPressEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.held_moved(ev, cx) {
            Ok(id) => { if !self.lift_row(&id, ev.position, window, cx) { return; } }
            Err(true) => return,
            Err(false) => {}
        }
        if !self.sidebar.read(cx).carrying() { return; }
        match ev.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => self.move_folder_drag(ev.position, window, cx),
            TouchPhase::Ended => {
                log::info!("touch: sidebar row let go at {:?}", ev.position);
                self.move_folder_drag(ev.position, window, cx);
                self.let_go_folder_drag(window, cx);
            }
            TouchPhase::Cancelled => { log::info!("touch: sidebar row drag cancelled"); self.end_folder_drag(true, cx); }
        }
    }

    /// Touch: a row's long press, which lifts it. The hitbox keeps a menu over
    /// the row from passing the press through.
    pub(crate) fn sidebar_row_hold(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let (id, ws) = (id.to_string(), cx.entity());
        canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
            window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || ev.phase != TouchPhase::Started || !hitbox.is_hovered(window) { return; }
                if ws.update(cx, |w, cx| w.touch_row_press(&id, ev.position, window, cx)) { window.prevent_default(); cx.stop_propagation(); }
            });
        }).absolute().inset_0().into_any_element()
    }

    /// Where the row carried would land now (`Sidebar::project_drop`); each frame asks.
    fn project_folder_drop(&mut self, cx: &mut Context<Self>) {
        // the rows are only built while a row is carried
        if !self.sidebar.read(cx).carrying() { return }
        let rows = self.drag_rows(cx);
        self.sidebar.update(cx, |s, _| s.project_drop(&rows));
    }

    /// Where something dragged in from outside the tree lands at `at` (`Sidebar::target`).
    pub(crate) fn sidebar_target(&self, at: Point<Pixels>, cx: &App) -> Option<crate::sidebar_drop::SidebarDropAt> {
        if !self.sidebar.read(cx).list_scroll.bounds().contains(&at) { return None; }
        self.sidebar.read(cx).target(at, &self.drag_rows(cx))
    }

    pub(crate) fn folder_drop_target(&self, id: &str, cx: &App) -> bool { self.sidebar.read(cx).drop_target(id) }

    pub(crate) fn end_folder_drag(&mut self, cancel: bool, cx: &mut Context<Self>) {
        self.tabs.doc_drop = None;
        if self.sidebar.read(cx).drag.pins.active.is_some() { return self.end_pin_drag(cancel, cx); }
        let rows = self.drag_rows(cx);
        let Some((id, parent, index, at, started)) = self.sidebar.read(cx).drag.active.as_ref().map(|d| (d.id.clone(), d.parent.clone(), d.index, d.at, d.started)) else { return };
        let held = self.entries.iter().find(|e| e.id == id).map(|e| e.meta.parent.clone());
        if !started { self.sidebar.update(cx, |s, _| s.drag.active = None); cx.notify(); return; }
        let b = self.sidebar.read(cx).list_scroll.bounds();
        let cancel = cancel || at.x < b.left() || at.x > b.right() || at.y < b.top() || at.y > b.bottom();
        let top = crate::shared_store::top_of_row(&id).map(str::to_string);
        // 自动排序 (the global one, or the folder's own) decides the order among siblings, the
        // top-level folders' rows too: a drop that only reorders them springs back, saying why.
        let reorder = !cancel && held.as_ref() == Some(&parent) && self.level_order(parent.as_deref(), cx).field != crate::folder_page::PageSort::Manual;
        let level = parent.clone();
        let before = rows.get(index).filter(|r| r.entry.meta.parent == parent).map(|r| r.entry.id.clone());
        // A top-level folder: the order of the headings, written to folders.json under 手动排序
        // (`reorder` cancels it first); the same order again means nothing to write.
        let tops = top.as_ref().map(|k| {
            let was: Vec<String> = self.store.top_folders().into_iter().map(|t| t.0).collect();
            let mut now: Vec<String> = was.iter().filter(|x| *x != k).cloned().collect();
            let at = before.as_deref().and_then(crate::shared_store::top_of_row).and_then(|b| now.iter().position(|x| x == b)).unwrap_or(now.len());
            now.insert(at, k.clone());
            (was, now)
        });
        let cancel = cancel || reorder || tops.as_ref().is_some_and(|(was, now)| was == now);
        // 锁定: a locked page (or one in a locked folder) goes back where it was, and so does one dropped into a locked folder
        let cancel = cancel || (top.is_none()
            && (crate::lock_ui::refuse(&self.store, &id, self.window, cx) || crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx)));
        let Some((_, index)) = self.sidebar.update(cx, |s, _| s.land(cancel, &rows)) else { return };
        let mut movement = PendingMove { id, parent, before, history: 0, joined: false };
        if !cancel && let Some((was, now)) = tops {
            match self.store.arrange_tops(&now) {
                Ok(()) => self.remember_places(crate::file_history::Places { pins: vec![], tops: Some((was, now)) }, crate::l10n::tr("拖拽移动", "Drag move")),
                Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx),
            }
            self.tops_changed(cx);
        } else if !cancel && let Some(sel) = self.batch.read(cx).ids.clone().filter(|b| b.len() > 1 && b.contains(&movement.id)) {
            // the checked rows go together, in the list's order, before the first sibling there not among them
            let before = rows.iter().skip(index).filter(|r| r.entry.meta.parent == movement.parent).map(|r| r.entry.id.clone()).find(|id| !sel.contains(id));
            let checked = self.batch.read(cx).checked(&self.entries);
            self.place_docs(&checked, movement.parent.clone(), before, crate::l10n::tr("拖拽移动", "Drag move"), cx);
        } else if !cancel {
            if let Some(parent) = &movement.parent { self.sidebar.update(cx, |s, _| s.expanded.insert(parent.clone())); }
            let file_before = self.entries.to_vec();
            self.apply_tree_move(&movement);
            movement.history = self.remember_tree_move(file_before, crate::l10n::tr("拖拽移动", "Drag move"));
            self.queue_tree_write(TreeWrite::Move(movement), cx);
            self.sync_sub_pages(cx);
        }
        if reorder { self.placed_by_hand(level.as_deref(), cx); }
        cx.notify();
    }

    /// Put `id` last in `folder` (a drop on a folder card), saved like a sidebar drop.
    pub(crate) fn move_into_folder(&mut self, id: &str, folder: &str, cx: &mut Context<Self>) {
        if crate::lock_ui::refuse(&self.store, id, self.window, cx) || crate::lock_ui::refuse(&self.store, folder, self.window, cx) { return cx.notify() }
        let mut movement = PendingMove { id: id.to_string(), parent: Some(folder.to_string()), before: None, history: 0, joined: false };
        let file_before = self.entries.to_vec();
        self.apply_tree_move(&movement);
        movement.history = self.remember_tree_move(file_before, crate::l10n::tr("拖拽移动", "Drag move"));
        self.queue_tree_write(TreeWrite::Move(movement), cx);
        self.sync_sub_pages(cx);
        cx.notify();
    }

    /// 手动排序 on a folder's page: `id` put before `before` among its siblings (`None`: last),
    /// saved and undone like a sidebar drop.
    pub(crate) fn reorder_page_item(&mut self, id: &str, before: Option<String>, cx: &mut Context<Self>) {
        let parent = self.entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.clone());
        if crate::lock_ui::refuse(&self.store, id, self.window, cx) || crate::lock_ui::refuse_folder(&self.store, parent.as_deref(), self.window, cx) { return cx.notify() }
        let mut movement = PendingMove { id: id.to_string(), parent, before, history: 0, joined: false };
        let file_before = self.entries.to_vec();
        self.apply_tree_move(&movement);
        movement.history = self.remember_tree_move(file_before, crate::l10n::tr("拖拽移动", "Drag move"));
        self.queue_tree_write(TreeWrite::Move(movement), cx);
        self.sync_sub_pages(cx);
        cx.notify();
    }

    /// The tree: every row's springs stepped for this frame (`Sidebar::step`), each row drawn with
    /// its own face and controls (`doc_row`).
    pub(crate) fn render_folder_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (dt, scrolled) = self.sidebar.update(cx, |s, _| s.begin_frame());
        if scrolled { window.request_animation_frame(); }
        self.project_folder_drop(cx);
        self.update_sidebar_here(cx);
        let rows = self.drag_rows(cx);
        let width = self.sidebar_w(window) - 2. * crate::sidebar::SB_X;
        let renaming = self.rename.as_ref().map(|r| r.id.clone());
        let viewport_h = f32::from(window.viewport_size().height);
        let batch = self.batch.read(cx).ids.clone();
        // its "…" or "+" menu, or the one a right click on it opened
        let menu = self.row_menu.as_ref().filter(|m| !m.batch).map(|m| (m.id.clone(), m.from.as_ref().map(|f| f.starts_with("sidebar:"))));
        let add = self.create.read(cx).open.as_ref().and_then(|(p, _, _)| p.clone()).filter(|p| self.create.read(cx).open_from(&format!("add-doc-{p}")));
        self.sidebar.update(cx, |s, _| s.drag.held = add.or_else(|| menu.and_then(|(id, from)| from.unwrap_or_else(|| [&s.drag.hovered, &s.drag.held].contains(&&Some(id.clone()))).then_some(id))));
        let laid = self.sidebar.update(cx, |s, _| s.step(rows, width, renaming, viewport_h, dt, batch.as_deref()));
        if laid.moving { window.request_animation_frame(); }
        let sidebar = self.sidebar.downgrade();
        crate::sidebar_tree::rows::rows_view(laid, |r| self.doc_row(&r.entry, "doc", 0, r.entry.meta.folder.is_some(), cx).into_any_element(), sidebar)
    }

    /// A click on a row. A folder's row folds or unfolds it in one click, as Obsidian's do, and
    /// opens its page if another is shown (#470: a folder left open over the page you came from
    /// used to take a click to open it and another to fold it; #623's name that left the fold
    /// alone was undone 2026-12-12, most people expect the name to unfold it); its chevron only
    /// folds and unfolds it, and ⌥ on the chevron does the same to every folder inside. Enter and Space click the row's name; ← and → fold (`tree_keys`).
    pub(crate) fn sidebar_click(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (batch_press, icon, alt, tab, double) = self.sidebar.update(cx, |s, _| s.take_press());
        if batch_press && self.batch.read(cx).on() {
            // the ⌘ of a press that checked or unchecked the row waits for the next click, as it always has
            self.sidebar.update(cx, |s, _| s.drag.tab_press = tab);
            self.toggle_check(id, cx); cx.notify(); return
        }
        let (icon, alt) = if batch_press { (false, false) } else { (icon, alt) };
        let on_icon = icon && self.sidebar.read(cx).drag.has_children(id);
        if tab && !on_icon { self.open_in(id, crate::shell::OpenIn::Behind, window, cx); return }
        let how = if double { crate::shell::OpenIn::Pin } else { crate::shell::OpenIn::Here };
        if self.notes.width > 0. && !on_icon && self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some() && !e.meta.wall && !e.meta.is_gallery()) {
            self.browse_folder(id, window, cx);
            return;
        }
        // A document with children opens; its chevron folds it.
        if let Some(note) = self.entries.iter().find(|e| e.id == id).and_then(|e| e.note.clone()) {
            if on_icon {
                self.sidebar.update(cx, |s, _| if !s.expanded.remove(id) { s.expanded.insert(id.to_string()); });
                cx.notify();
            } else { self.open_in(&note, how, window, cx); }
            return;
        }
        if self.entries.iter().any(|e| e.id == id && e.meta.folder.is_some()) {
            let shown = self.view == crate::shell::View::Folder && self.folder_current.as_deref() == Some(id);
            let (open_page, fold) = folder_click(on_icon, shown, self.sidebar.read(cx).expanded.contains(id), crate::prefs::prefs().folder_name_unfolds);
            if open_page && !self.open_in(id, how, window, cx) { return; }
            let Some(opening) = fold else { cx.notify(); return };
            let folders: Vec<String> = if on_icon && alt {
                crate::tree::Tree::new(&self.entries).subtree(id).into_iter()
                    .filter(|k| self.entries.iter().any(|e| &e.id == k && e.meta.folder.is_some())).collect()
            } else { vec![id.to_string()] };
            // Unfolded again: what was opened in it moves to its latest visit (`HELD`).
            self.sidebar.update(cx, |s, _| {
                for f in folders { if opening { crate::folder_page::release_visits(Some(&f)); s.expanded.insert(f); } else { s.expanded.remove(&f); } }
                s.drag.kick(id, 3.5);
            });
            cx.notify();
        } else { self.open_in(id, how, window, cx); }
    }

    pub(crate) fn track_sidebar_press(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.read(cx).pressed().is_none() { return; }
        if ev.pressed_button == Some(MouseButton::Left) { self.move_folder_drag(ev.position, window, cx); }
        else { self.sidebar.update(cx, |s, _| s.drag.active = None); }
    }

    /// The row pressed and not yet dragged: the one a release now clicks.
    pub(crate) fn pressed_row(&self, cx: &App) -> Option<String> { self.sidebar.read(cx).pressed().map(str::to_string) }

    fn click_tree_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_click(id, window, cx);
        // a 卡片墙: its first card has the keys, clicked again too
        if self.wall_open().is_some_and(|w| w == id) && self.rename.is_none() && !self.batch.read(cx).on() {
            self.sidebar.update(cx, |s, _| s.cursor = Some(id.to_string()));
            self.batch.update(cx, |b, _| b.tree_focus = false);
            return self.card_wall.update(cx, |w, cx| w.to_blank(cx))
        }
        if self.notes.focus.is_focused(window) {
            self.sidebar.update(cx, |s, _| s.cursor = Some(id.to_string()));
            self.batch.update(cx, |b, _| b.tree_focus = false);
            return
        }
        if !self.drawer(window) && self.sidebar_open && self.confirm.is_none() && self.rename.is_none() {
            self.sidebar.update(cx, |s, _| s.cursor = Some(id.to_string()));
            self.batch.update(cx, |b, _| b.tree_focus = true);
            window.focus(&self.focus, cx);
        }
    }

    pub(crate) fn finish_sidebar_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.pressed_row(cx) { self.sidebar.update(cx, |s, _| s.drag.active = None); self.click_tree_row(&id, window, cx); }
    }

    pub(crate) fn render_folder_drag_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(pin) = self.render_pin_drag_overlay(cx) { return Some(pin); }
        let (id, [x, y, width], l, a, inside) = self.sidebar.read(cx).drag.active.as_ref().filter(|d| d.started)
            .map(|d| (d.id.clone(), d.ghost.p, d.lift.p.max(0.), d.lift.unit(), d.excluded.len().saturating_sub(1)))?;
        let ws = cx.entity();
        let held = canvas(|_, _, _| {}, move |_, _, window, _| {
            window.on_mouse_event(move |ev: &LongPressEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble { ws.update(cx, |w, cx| w.on_row_long_press(ev, window, cx)); }
            });
        }).absolute().inset_0();
        let mut layer = div().id("folder-drag-overlay").absolute().inset_0().occlude().child(held)
            .on_mouse_move(cx.listener(|w, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button != Some(MouseButton::Left) { w.end_folder_drag(true, cx); return; }
                w.move_folder_drag(ev.position, window, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|w, _, window, cx| {
                if let Some(id) = w.pressed_row(cx) { w.sidebar.update(cx, |s, _| s.drag.active = None); w.click_tree_row(&id, window, cx); }
                else { w.let_go_folder_drag(window, cx); }
            }))
            .children(self.render_doc_drop(false, window));
        if let Some(e) = self.entries.iter().find(|e| e.id == id) {
            // Lifted: a touch wider and higher than the row, with a shadow that grows in.
            layer = layer.child(div().absolute().left(px(x - 3. * l)).top(px(y - l)).w(px(width + 6. * l)).h(px(crate::sidebar::ROW_H)).pr(px(6.)).rounded(px(crate::sidebar::ROW_R))
                .bg(theme::raised(Theme::bg_body())).shadow(faded(crate::design::shadow::toast(), l.min(1.))).flex().items_center().text_color(Theme::text())
                .child(row_face(e).flex_1().min_w_0().pl(px(6. + 3. * l)))
                .when(inside > 0, |g| g.child(div().flex_none().h(px(18.)).min_w(px(18.)).px(px(5.)).rounded(px(9.)).flex().items_center().justify_center()
                    .bg(Theme::sidebar_drop_slot()).text_size(px(11.)).text_color(Theme::sidebar_text()).font_weight(FontWeight::MEDIUM)
                    .opacity(a).child(inside.to_string()))));
        }
        Some(deferred(layer.children(self.render_doc_drop(true, window))).with_priority(crate::design::layer::PAGE).into_any_element())
    }
}
