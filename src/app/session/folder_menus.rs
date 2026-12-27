//! The window's side of a folder page's sort and view menus (`folder_page::menus`): what their
//! rows ask (`SortAct`), done; which menu's 排序 submenu is open.
use crate::app::Workspace;
use crate::folder_page::menus::{OnSort, SortAct, SubSet};
use crate::design::MenuItem;
use crate::l10n::display_title;
use gpui::*;
use std::rc::Rc;

/// Opens (`true`) or shuts a menu's 排序 submenu, in the window: a row menu's, or 显示's.
pub(crate) type SortSubSet = Rc<dyn Fn(&mut Workspace, bool, &mut App) -> bool>;

/// `SortSubSet` for a row's menu (a folder's, a top-level folder's): its `sub`.
pub(crate) fn row_sort_sub() -> SortSubSet {
    Rc::new(|w, on, _| w.row_menu.as_mut().filter(|m| m.sub != on).map(|m| m.sub = on).is_some())
}

/// `SortSubSet` for the page's 显示 menu.
pub(crate) fn view_sort_sub() -> SortSubSet {
    Rc::new(|w, on, cx| { let changed = w.folder_page.read(cx).sort_sub != on; w.folder_page.update(cx, |p, _| p.sort_sub = on); changed })
}

impl Workspace {
    /// What the sort and view menus' rows ask, sent here.
    pub(crate) fn sort_to(&self, cx: &Context<Self>) -> OnSort {
        let ws = cx.entity().downgrade();
        Rc::new(move |a, window, cx| { let _ = ws.update(cx, |w, cx| w.sort_act(a, window, cx)); })
    }

    /// `set` as the menus call it: the window drawn again when it changed something.
    pub(crate) fn sub_set(&self, set: SortSubSet, cx: &Context<Self>) -> SubSet {
        let ws = cx.entity().downgrade();
        Rc::new(move |on, _, cx| ws.update(cx, |w, cx| { let changed = set(w, on, cx); if changed { cx.notify(); } changed }).unwrap_or(false))
    }

    fn sort_act(&mut self, a: SortAct, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            SortAct::Sort(field) => return self.sort_by(field, cx),
            SortAct::FolderSort(folder, spec) => return self.set_folder_sort(&folder, spec, cx),
            SortAct::Sheet(folder) => return self.open_folder_sort(&folder, cx),
            SortAct::Dir(dir) => {
                self.folder_page.update(cx, |p, _| p.sort_dir = dir);
                self.save_page_view(cx);
                let fp = self.folder_page.read(cx);
                fp.folder_grid_scroll.scroll_to_item(0, ScrollStrategy::Top);
                fp.folder_list_scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
            SortAct::NewFirst(first) => {
                self.folder_page.update(cx, |p, _| p.new_first = first);
                self.save_page_view(cx);
            }
            SortAct::FoldersFirst => {
                // the hand order has no groups; a folder sorted on its own under 手动排序 does
                if self.level_order(self.folder_current.as_deref(), cx).field == crate::folder_page::PageSort::Manual { return }
                self.folder_page.update(cx, |p, _| p.folders_first = !p.folders_first);
                self.save_page_view(cx);
            }
            SortAct::Tidy(folder) => {
                self.folder_page.update(cx, |p, _| p.view_menu = false);
                return self.tidy_pictures(&folder, window, cx)
            }
            SortAct::View(folder, v) => self.set_page_view(&folder, v, cx),
            SortAct::Col(c) => {
                self.folder_page.update(cx, |p, _| {
                    let hidden = &mut p.hidden_cols;
                    if let Some(i) = hidden.iter().position(|h| *h == c) { hidden.remove(i); } else { hidden.push(c); }
                });
                self.save_page_view(cx);
            }
            SortAct::CloseView => self.folder_page.update(cx, |p, _| p.view_menu = false),
            SortAct::CloseSortMenu => self.folder_page.update(cx, |p, _| p.sort_menu = None),
            SortAct::FollowGlobal(folders) => {
                self.folder_page.update(cx, |p, _| { p.sort_menu = None; for f in &folders { p.set_override(f, None); } });
                self.save_page_view(cx);
            }
        }
        cx.notify();
    }

    /// The sidebar header's 排序 menu, hung off its button, when open (`FolderPage::global_sort_menu`).
    /// A pick shuts it (shadcn's DropdownMenu).
    pub(crate) fn sidebar_sort_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.folder_page.read(cx).sort_menu?;
        let to = self.sort_to(cx);
        let shut: OnSort = { let to = to.clone(); Rc::new(move |a, window, cx| { let close = !matches!(a, SortAct::CloseSortMenu); to(a, window, cx); if close { to(SortAct::CloseSortMenu, window, cx); } }) };
        let menu = self.folder_page.read(cx).global_sort_menu(&self.entries, &shut);
        let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(crate::design::layer::MENU).into_any_element())
    }

    /// The folder whose sort a phone's 排序 row opens in a sheet: the row menu's, else the open folder's.
    fn sheet_folder(&self) -> Option<String> {
        self.row_menu.as_ref().filter(|m| m.from.is_none()).map(|m| m.id.clone()).or_else(|| self.folder_current.clone())
    }

    /// A folder menu's 排序 row (`FolderPage::sort_row`).
    pub(crate) fn folder_sort_row(&self, id: &'static str, label: &'static str, open: bool, set: SortSubSet, cx: &Context<Self>) -> MenuItem {
        self.folder_page.read(cx).sort_row(id, label, open, self.sub_set(set, cx), self.sheet_folder(), &self.sort_to(cx))
    }

    /// For the menu holding the 排序 row: the pointer elsewhere shuts its submenu.
    pub(crate) fn sort_sub_shut(&self, set: SortSubSet, cx: &Context<Self>) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
        crate::folder_page::menus::sub_shut(self.sub_set(set, cx))
    }

    /// The 排序 row's submenu (`FolderPage::sort_sub`).
    pub(crate) fn folder_sort_sub(&self, folder: &str, open: bool, set: SortSubSet, cx: &Context<Self>) -> Option<AnyElement> {
        self.folder_page.read(cx).sort_sub(folder, open, self.sub_set(set, cx), &self.sort_to(cx))
    }

    /// 显示 for the open folder's page (`FolderPage::view_menu`).
    pub(crate) fn view_menu(&self, phone: bool, cx: &mut Context<Self>) -> crate::design::Popover {
        use crate::masonry::PageView;
        let folder = self.folder_current.clone();
        if !phone && let Some(w) = self.wall_open() { return self.folder_page.read(cx).wall_menu(&w, &self.sort_to(cx)) }
        let f = folder.clone().unwrap_or_default();
        let current = if phone { if self.phone_list(cx) { PageView::List } else { PageView::Grid } }
            else { self.page_view(&f, &self.level_entries(Some(&f), cx), cx).unwrap_or(PageView::Masonry) };
        let masonry = if current == PageView::Masonry { self.folder_page.read(cx).masonry.clone().menu_rows(&f, self.is_gallery(&f)) } else { vec![] };
        let tidy = !phone && current != PageView::Masonry && self.loose(&f, cx).is_some();
        let (set, to, sheet) = (self.sub_set(view_sort_sub(), cx), self.sort_to(cx), self.sheet_folder());
        self.folder_page.read(cx).view_menu(folder.as_deref(), current, phone, masonry, tidy, &self.entries, set, sheet, &to)
    }

    /// A phone's sheet for a folder's own sort, `open_folder_sort`'s. Under 手动排序 no folder has one, which it says.
    pub(crate) fn folder_sort_sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let folder = self.folder_page.read(cx).sort_sheet.clone().filter(|_| self.phone(window))?;
        let rows = self.folder_page.read(cx).sort_sheet_rows(&folder, &self.sort_to(cx));
        let name = self.entries.iter().find(|e| e.id == folder).map(|e| display_title(&e.title).to_string()).unwrap_or_default();
        let title = crate::localized_format!("「{}」的排序", "Sort “{}”", name);
        Some(crate::settings::phone_sheet("folder-sort-sheet", title.into(), false, crate::settings::sheet_rows("folder-sort-list", rows), |w, _, cx| { w.folder_page.update(cx, |p, _| p.sort_sheet = None); cx.notify(); }, window, cx))
    }

    /// 显示设置 and the sort dropdown: the menu panel; the sort item is a
    /// native menu row.
    pub(crate) fn render_page_menus(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![];
        if !matches!(self.view, crate::shell::View::Default | crate::shell::View::Folder) {
            return out;
        }
        let place = |pos: Point<Pixels>, corner: Anchor, menu: crate::design::Popover| {
            deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(crate::design::layer::MENU).into_any_element()
        };
        out.extend(self.picture_menu(window, cx));
        if self.folder_page.read(cx).view_menu && let Some(b) = self.folder_page.read(cx).anchor("page-view") {
            let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
            out.push(place(pos, corner, self.view_menu(self.phone_pages(window, cx), cx)));
            if let Some(folder) = self.folder_current.as_deref() { out.extend(self.folder_sort_sub(folder, self.folder_page.read(cx).sort_sub, view_sort_sub(), cx)); }
        }
        out
    }
}
