//! The window's side of `page_keys` (its `impl Workspace`): moved here from src/page_keys.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace;
use gpui::*;
use crate::page_keys::page_step;

impl Workspace {
    /// The page's items in their keys' box (`body`: the grid or the list).
    pub(crate) fn page_keys(&self, body: AnyElement, ids: Vec<String>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        *self.page_nav.ids.borrow_mut() = ids;
        self.page_ring(window);
        // a click doesn't take the focus here (a part's: the window's keys stay as they were)
        crate::app::regions::part(div().id("page-items"), &self.page_nav.handle, &self.focus).flex_1().min_h_0().flex().flex_col().key_context("PageItems")
            .on_key_down(cx.listener(|w, ev: &KeyDownEvent, window, cx| if w.page_key(&ev.keystroke, window, cx) { cx.stop_propagation() }))
            .child(body).into_any_element()
    }

    /// The cursor's item: where it was, else the first.
    fn page_at(&self) -> Option<usize> {
        let ids = self.page_nav.ids.borrow();
        self.page_nav.cursor.as_ref().and_then(|c| ids.iter().position(|i| i == c)).or((!ids.is_empty()).then_some(0))
    }

    fn page_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.page_nav.handle.is_focused(window) || self.rename.is_some() || self.row_menu.is_some() { return false }
        let m = &k.modifiers;
        let menu = (k.key == "f10" && m.shift && !m.platform && !m.control && !m.alt) || k.key == "menu";
        if !menu && m.modified() { return false }
        let ids = self.page_nav.ids.borrow().clone();
        let at = self.page_at();
        if let Some(i) = at {
            let id = ids[i].clone();
            match k.key.as_str() {
                "enter" | "space" => { self.card_click(&id, window, cx); if self.view == crate::shell::View::Folder && self.batch.read(cx).on() { window.focus(&self.page_nav.handle, cx); } cx.notify(); return true }
                _ if id.starts_with(crate::folder_page::PICTURES) => if menu {
                    let at = self.folder_page.read(cx).folders.slots.borrow().get(&id).map_or(point(px(0.), px(0.)), |b| point(b.left() + px(16.), b.top() + px(16.)));
                    let path = std::path::Path::new(&id[crate::folder_page::PICTURES.len()..]).into();
                    self.folder_page.update(cx, |p, _| p.pic_menu = Some((path, at)));
                    cx.notify();
                    return true;
                },
                "f2" => { self.start_rename(&id, window, cx); return true }
                _ if menu => {
                    let b = self.folder_page.read(cx).folders.slots.borrow().get(&id).copied();
                    let pos = b.map_or(point(px(0.), px(0.)), |b| point(b.left() + px(16.), b.top() + px(16.)));
                    self.row_menu = Some(self.row_menu_at(id, pos, false, window));
                    cx.notify();
                    return true;
                }
                _ => {}
            }
        }
        let cols = self.page_nav.cols.get();
        let Some(to) = page_step(ids.len(), cols, at, &k.key) else { return false };
        self.page_nav.cursor = Some(ids[to].clone());
        self.page_reveal(to / cols.max(1), cx);
        crate::design::focus::show(window);
        cx.notify();
        true
    }

    /// Scrolls the page so row `row` (of cards, or the list's) shows.
    fn page_reveal(&self, row: usize, cx: &App) {
        let s = if self.folder_page.read(cx).grid { &self.folder_page.read(cx).folder_grid_scroll } else { &self.folder_page.read(cx).folder_list_scroll };
        s.scroll_to_item(row, ScrollStrategy::Nearest);
    }

    /// The item the ring goes on this frame (`PageNav::lit`, read by `card_motion`).
    pub(crate) fn page_ring(&self, window: &Window) {
        let on = crate::design::focus::visible() && self.page_nav.handle.is_focused(window);
        *self.page_nav.lit.borrow_mut() = on.then(|| self.page_at().map(|i| self.page_nav.ids.borrow()[i].clone())).flatten();
    }
}
