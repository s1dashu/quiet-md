//! The window's side of a folder page's header (`folder_page::header`): the path, the page
//! header around it, and what its controls ask (`HeaderAct`), done.
use crate::app::Workspace;
use crate::design::{Align, hang};
use crate::folder_page::header::{HeaderAct, OnHeader, Open, TB_MORE};
use crate::ui::TitleBarExt;
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

impl Workspace {
    pub(crate) fn folder_scope(&self, folder: &str, cx: &App) -> Vec<String> {
        self.level_entries(Some(folder), cx).iter().filter(|e| self.batch.read(cx).accepts(e)).map(|e| e.id.clone()).collect()
    }

    /// Folder `folder`'s header; in 批量管理 the whole row is its toolbar. Its "…" and "+" are its
    /// sidebar row's: what acts on the folder, and 新建 with 导入 at its end.
    pub(crate) fn topbar(&self, folder: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let main = self.pane_w(window);
        let to = self.header_to(folder, cx);
        if let Some(sel) = &self.batch.read(cx).ids {
            let n = sel.len();
            let ids = self.folder_scope(folder, cx);
            let all = n > 0 && n == ids.len() && ids.iter().all(|id| sel.contains(id));
            let left = crate::folder_page::FolderPage::batch_title(n, all, ids, &to);
            let right = self.folder_page.read(cx).batch_actions(n, main < 640., &to);
            return crate::app::regions::page_header_with(self, left, 18., cx).child(right).into_any_element();
        }
        // the clip leaves room for a crumb's focus ring, in where it stood
        let ring = crate::design::focus::RING_W;
        let left = div().relative().min_w_0().m(px(-ring)).p(px(ring)).overflow_hidden().flex().items_center().children(self.history_buttons(main, cx)).child(self.folder_crumbs(folder, main < 640., cx));
        let shown = self.page_view(folder, &self.level_entries(Some(folder), cx), cx).unwrap_or(crate::masonry::PageView::Masonry);
        let open = Open {
            view: self.folder_page.read(cx).view_menu,
            more: self.row_menu.as_ref().is_some_and(|m| m.from.as_deref() == Some(TB_MORE)),
            create: self.create.read(cx).open_from("create-folder"),
            add: self.is_gallery(folder).then(crate::folder_page::add_label),
        };
        let right = self.folder_page.read(cx).header_actions(if self.wall_open().is_some() { self.folder_page.read(cx).wall_view(folder) } else { shown }, open, &to);
        crate::app::regions::page_header_with(self, left, 18., cx).child(div().w(px(16.)).flex_none())
            .when(self.wall_open().is_some(), |d| d.on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| w.card_wall.update(cx, |c, cx| c.blur(window, cx)))))
            .children(self.folder_page.read(cx).pictures_open(folder).then(|| crate::design::Button::outline("page-tidy").sized(crate::design::ButtonSize::Sm).no_drag().mr(px(8.)).label(crate::folder_page::menus::tidy_label())
                .on_click({ let to = to.clone(); move |_, window, cx| to(HeaderAct::Tidy, window, cx) })))
            .child(right).into_any_element()
    }

    /// What folder `folder`'s header asks, sent here.
    fn header_to(&self, folder: &str, cx: &Context<Self>) -> OnHeader {
        let (ws, folder) = (cx.entity().downgrade(), folder.to_string());
        Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.header_act(&folder, a, window, cx)); })
    }

    fn header_act(&mut self, folder: &str, a: HeaderAct, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            HeaderAct::Search => return self.open_search(window, cx),
            HeaderAct::View(on) => self.folder_page.update(cx, |p, _| { p.view_menu = on; p.sort_sub = false; }),
            HeaderAct::More(on) => {
                let Some(b) = self.folder_page.read(cx).anchor(TB_MORE) else { return };
                let (pos, corner) = hang(b, Align::End, None);
                self.row_menu = on.then(|| crate::shell::RowMenu { id: folder.to_string(), pos, corner, sub: false, more: false, batch: false, from: Some(TB_MORE.into()) });
            }
            HeaderAct::Create(on) => {
                let Some(b) = self.folder_page.read(cx).anchor("create-folder") else { return };
                let pos = hang(b, Align::End, None).0;
                return self.set_create_menu(on.then(|| (Some(folder.to_string()), pos, "create-folder".into())), window, cx);
            }
            HeaderAct::Check(ids) => { window.focus(&self.focus, cx); self.batch.update(cx, |b, _| { b.tree_focus = false; b.select(ids); }); }
            HeaderAct::Tidy => return self.tidy_pictures(folder, window, cx),
            HeaderAct::Copy => return self.batch_copy(window, cx),
            HeaderAct::Move => return self.batch_move(window, cx),
            HeaderAct::Delete => return self.ask_batch_delete(cx),
            HeaderAct::Done => { self.batch.update(cx, |b, _| b.ids = None); self.row_menu = None; }
        }
        cx.notify();
    }
}
