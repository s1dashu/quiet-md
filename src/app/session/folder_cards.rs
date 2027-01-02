//! The window's side of a folder page's cards and list rows (`folder_page::cards`): what they
//! know of the window this frame (`CardEnv`), and what they ask (`CardAct`), done.
use crate::app::Workspace;
use crate::folder_page::cards::{CardAct, CardEnv};
use crate::shell::RowMenu;
use crate::store::Entry;
use gpui::*;
use std::rc::Rc;

impl Workspace {
    /// What the cards know of the window this frame.
    pub(crate) fn cards_env(&self, cx: &Context<Self>) -> CardEnv {
        let ws = cx.entity().downgrade();
        let to = Rc::new(move |a, window: &mut Window, cx: &mut App| { let _ = ws.update(cx, |w, cx| w.card_act(a, window, cx)); });
        let hold_ws = cx.entity();
        CardEnv {
            rename: self.rename.as_ref().filter(|r| r.at == crate::app::RenameAt::Card).map(|r| (r.id.clone(), r.field.clone())),
            entries: self.entries.clone(),
            store: self.store.clone(),
            batch: self.batch.clone(),
            menu: self.row_menu.as_ref().map(|m| (m.id.clone(), m.from.clone())),
            lit: self.page_nav.lit.clone(),
            more_bounds: self.more_bounds.clone(),
            hold: Rc::new(move |id| crate::app::session::card_hold(&hold_ws, id).into_any_element()),
            to,
        }
    }

    fn card_act(&mut self, a: CardAct, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.batch.read(cx).on();
        match a {
            CardAct::Previews => self.pump_thumbs(cx),
            CardAct::Arm(id, at) => self.arm_card_drag(&id, at, cx),
            CardAct::Lifted => { self.row_menu = None; cx.notify(); }
            CardAct::Click { id, modifiers, folder: true } => if batch { self.card_click(&id, window, cx) } else { self.open_in(&id, crate::shell::OpenIn::click(&modifiers, cx), window, cx); },
            CardAct::Click { id, modifiers, folder: false } => if modifiers.secondary(cx) && !batch { self.open_in(&id, crate::shell::OpenIn::Behind, window, cx); } else { self.card_click(&id, window, cx) },
            CardAct::Behind(id) => if !batch { self.open_in(&id, crate::shell::OpenIn::Behind, window, cx); },
            CardAct::FolderMenu(id, at) => {
                let mut m = self.row_menu_at(id, at, false, window);
                m.from = Some("folder-card-context".into());
                self.row_menu = Some(m);
                cx.notify();
            }
            CardAct::Menu(id, at) => {
                self.row_menu = Some(self.row_menu_at(id, at, false, window));
                cx.notify();
            }
            CardAct::More(id, key) => {
                let Some(b) = self.more_bounds.borrow().get(&key).copied() else { return };
                crate::design::menu::set_viewport(window);
                let (pos, corner) = crate::design::hang(b, crate::design::Align::End, Some(self.row_menu_h(&id)));
                self.row_menu = Some(RowMenu { id, pos, corner, sub: false, more: false, batch: false, from: Some(key) });
                cx.notify();
            }
            CardAct::NewChild(id) => self.new_child(&id, window, cx),
            CardAct::Pictures(id) => if !batch { self.open_pictures(&id, window, cx) },
            CardAct::Picture(id) => if !batch { self.folder_page.read(cx).masonry.clone().open_card(&id, window, cx) },
            CardAct::PictureMenu(path, at) => { self.row_menu = None; self.folder_page.update(cx, |p, _| p.pic_menu = Some((path, at))); cx.notify(); }
            CardAct::NotesOut(id, notes) => self.notes_out(&id, &notes, cx),
            CardAct::Sort(field) => self.sort_open_folder(field, cx),
        }
    }

    /// A folder's card (`FolderPage::folder_card`), `w` this frame's column width.
    pub(crate) fn render_folder_card(&mut self, e: &Entry, w: f32, card_h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let env = self.cards_env(cx);
        self.folder_page.update(cx, |p, cx| p.folder_card(e, w, card_h, true, &env, window, cx))
    }

    pub(crate) fn render_doc_card(&self, e: &Entry, card_h: f32, cx: &mut Context<Self>) -> AnyElement { self.render_doc_card_with(e, card_h, true, cx) }

    /// `drag`: pressed, it starts a drag (not in a 瀑布流, whose order is the sort's).
    pub(crate) fn render_doc_card_with(&self, e: &Entry, card_h: f32, drag: bool, cx: &mut Context<Self>) -> AnyElement {
        let env = self.cards_env(cx);
        self.folder_page.read(cx).doc_card(e, card_h, drag, &env, cx)
    }

    pub(crate) fn render_page_list(&self, entries: &Rc<Vec<Entry>>, cx: &mut Context<Self>) -> AnyElement {
        self.page_nav.cols.set(1);
        let pics = self.folder_current.clone().and_then(|f| self.loose(&f, cx));
        let (env, order) = (self.cards_env(cx), self.level_order(self.folder_current.as_deref(), cx));
        self.folder_page.update(cx, |p, cx| p.page_list(entries, pics, order, &env, cx))
    }

    pub(crate) fn render_page_grid(&self, entries: &Rc<Vec<Entry>>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let env = self.cards_env(cx);
        let main_w = self.pane_w(window);
        let pics = self.folder_current.clone().and_then(|f| self.loose(&f, cx));
        let (el, n) = self.folder_page.update(cx, |p, cx| p.page_grid(entries, pics, main_w, &env, cx));
        self.page_nav.cols.set(n);
        el
    }

    /// Folder page `folder` as a 瀑布流 (`FolderPage::masonry_page`). `None` while its pictures are first read.
    pub(crate) fn render_masonry(&self, folder: &str, entries: &Rc<Vec<Entry>>, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let env = self.cards_env(cx);
        let gallery = self.is_gallery(folder);
        let main_w = self.pane_w(window);
        self.folder_page.update(cx, |p, cx| p.masonry_page(folder, gallery, entries, main_w, &env, window, cx))
    }

    /// No folder open (2.8): nothing to list or sort, a way to open one.
    pub(crate) fn render_empty(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let header = crate::app::regions::page_header_with(self, div(), 18., cx);
        div().flex_1().min_w_0().h_full().flex().flex_col().child(header).child(self.empty_main(cx)).into_any_element()
    }
}
