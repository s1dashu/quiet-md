//! A folder page's sort and view menus: 显示 (its views, the 瀑布流's settings, the columns, the
//! sort rows), a folder menu's 排序 row and its submenu (文件夹级排序), and a phone's sheet in the
//! submenu's place. Each row says what it asks (`SortAct`); the window does it.
use super::{COLS, Col, FolderPage, PageSort, SORT_ROW, SORT_SUB, SORTS, SortDir, SortSpec, in_sort_sub};
use crate::design::{MenuItem, MenuLabel, MenuSeparator, Popover};
use crate::l10n::tr;
use crate::masonry::PageView;
use crate::store::Entry;
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

/// What a row of the sort and view menus asks for.
#[derive(Clone)]
pub(crate) enum SortAct {
    /// 整理成图库: this folder's own pictures into a 图库 of their own.
    Tidy(String),
    /// The order every folder follows (手动排序 made ready first); the one it has flips.
    Sort(PageSort),
    Dir(SortDir),
    /// 文件夹优先 on or off (not under 手动排序).
    FoldersFirst,
    NewFirst(bool),
    /// A folder's own sort picked, or `None`: it follows the one above it again.
    FolderSort(String, Option<SortSpec>),
    /// 显示's view for a folder's page.
    View(String, PageView),
    /// 列表's column shown or hidden.
    Col(Col),
    /// 显示 shut.
    CloseView,
    /// A phone: a folder's own sort, in a sheet (`open_folder_sort`).
    Sheet(String),
    /// The sidebar's 排序 menu shut.
    CloseSortMenu,
    /// Every folder sorted on its own (these) follows the global order again.
    FollowGlobal(Vec<String>),
}

pub(crate) type OnSort = Rc<dyn Fn(SortAct, &mut Window, &mut App)>;

/// Opens (`true`) or shuts a menu's 排序 submenu; true when that changed something.
pub(crate) type SubSet = Rc<dyn Fn(bool, &mut Window, &mut App) -> bool>;

/// A phone's window, too narrow for a submenu beside its menu (`Workspace::phone`).
fn phone(window: &Window) -> bool { crate::theme::compact(f32::from(window.viewport_size().width)) }

fn ask(to: &OnSort, a: SortAct) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a.clone(), window, cx)
}

/// For the menu holding the 排序 row: the pointer on any other row shuts its submenu (Radix),
/// after the grace on the way to it (`design::sub_move`).
pub(crate) fn sub_shut(set: SubSet) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
    crate::design::sub_move(move |ev: &MouseMoveEvent, window, cx| {
        if SORT_ROW.with(|r| r.get()).is_some_and(|b| b.contains(&ev.position)) { return }
        set(false, window, cx);
    })
}

impl FolderPage {
    /// A folder menu's 排序 row (文件夹级排序), `label` for its menu; its submenu (`sort_sub`) is
    /// `open`; under 手动排序 too, the folder then sorting on its own while the rest stay as
    /// arranged. On a phone a tap opens `sheet`'s sort in a sheet instead.
    pub(crate) fn sort_row(&self, id: &'static str, label: &'static str, open: bool, set: SubSet, sheet: Option<String>, to: &OnSort) -> MenuItem {
        let (hover, key, click, to) = (set.clone(), set.clone(), set, to.clone());
        MenuItem::new(id).icon("sort-down").label(label).submenu(true).open(open)
            .child(canvas(|b, _, _| SORT_ROW.with(|r| r.set(Some(b))), |_, _, _, _| {}).absolute().inset_0())
            .on_hover(crate::design::sub_hover(move |on: &bool, window, cx| { if *on && !phone(window) { hover(true, window, cx); } }))
            .opens(move |window, cx| { key(true, window, cx); })
            // A click opens it too (Radix's sub-trigger), which is all a finger has: a tap leaves no
            // pointer resting on the row for the hover to open it (a phone's 显示 › 仅此文件夹 never did).
            // A phone has no room beside the menu: its sheet (`sort_sheet`) in their place.
            .on_click(move |_, window, cx| {
                if phone(window) {
                    if let Some(id) = sheet.clone() { to(SortAct::Sheet(id), window, cx) }
                } else { click(true, window, cx); }
            })
    }

    /// The 排序 row's submenu, beside the row, when `open`: 跟随全局, the five automatic orders,
    /// and 升序 / 降序 once `folder` sorts on its own. Picking the order it has flips it, as the
    /// global rows do.
    pub(crate) fn sort_sub(&self, folder: &str, open: bool, set: SubSet, to: &OnSort) -> Option<AnyElement> {
        let row = SORT_ROW.with(|r| r.get()).filter(|_| open);
        let Some(row) = row else { SORT_SUB.with(|s| s.set(None)); return None };
        let pad = px(crate::design::menu::PAD);
        let own = self.own_sort(folder);
        // the menu's span across, its top a row's padding above this one: the first row levels with it;
        // lifted as far as it would reach under a phone's home indicator (the window only snaps a menu
        // back that runs off its edge, not one that stops in the safe area)
        use crate::design::menu::{PAD, ROW_H, SEP_H};
        let h = 2. * PAD + if own.is_some() { 8. * ROW_H + 2. * SEP_H } else { 6. * ROW_H + SEP_H };
        let top = row.top() - px(crate::design::menu::SUB_RISE);
        let top = top - px((h - crate::design::room(point(row.left(), top), Anchor::TopLeft)).max(0.));
        let span = Bounds::new(point(row.left() - pad, top), size(row.size.width + pad * 2., px(0.)));
        let mut sub = Popover::new("folder-sort-sub").menu().submenu().w(px(crate::design::menu_w::SM))
            .keyboard(move |window, cx| { set(false, window, cx); })
            .child(canvas(|b, _, _| SORT_SUB.with(|s| s.set(Some(b))), |_, _, _, _| {}).absolute().inset_0())
            .child(MenuItem::new("folder-sort-follow").label(tr("跟随全局", "Follow global")).checked(own.is_none())
                .on_click(ask(to, SortAct::FolderSort(folder.to_string(), None))))
            .child(MenuSeparator::new());
        for (index, field) in SORTS[1..].iter().copied().enumerate() {
            let dir = match own { Some(s) if s.field == field => s.dir.flip(), _ => field.default_dir() };
            sub = sub.child(MenuItem::new(SharedString::from(format!("folder-sort-{index}"))).label(crate::l10n::label(field.label()))
                .checked(own.is_some_and(|s| s.field == field))
                .on_click(ask(to, SortAct::FolderSort(folder.to_string(), Some(SortSpec { field, dir })))));
        }
        if let Some(spec) = own {
            sub = sub.child(MenuSeparator::new());
            for (index, dir) in [SortDir::Asc, SortDir::Desc].into_iter().enumerate() {
                sub = sub.child(MenuItem::new(SharedString::from(format!("folder-dir-{index}"))).label(dir.label()).checked(spec.dir == dir)
                    .on_click(ask(to, SortAct::FolderSort(folder.to_string(), Some(SortSpec { field: spec.field, dir })))));
            }
        }
        Some(deferred(crate::design::beside(span, crate::design::menu::SUB_GAP, false).child(sub)).with_priority(crate::design::layer::MENU).into_any_element())
    }

    /// The rows of a phone's sheet for `folder`'s own sort: what `sort_sub` lists. A pick shows
    /// behind it at once and the sheet stays, so the direction can be picked after the order.
    pub(crate) fn sort_sheet_rows(&self, folder: &str, to: &OnSort) -> Vec<AnyElement> {
        let own = self.own_sort(folder);
        let pick = |id: SharedString, label: SharedString, on: bool, spec: Option<SortSpec>| {
            let (to, f) = (to.clone(), folder.to_string());
            MenuItem::new(id).label(label).checked(on).on_click(move |_, window, cx| {
                crate::platform::haptic(crate::platform::Haptic::Selection);
                to(SortAct::FolderSort(f.clone(), spec), window, cx);
            }).into_any_element()
        };
        let mut rows = vec![pick("folder-sort-follow".into(), tr("跟随全局", "Follow global").into(), own.is_none(), None), MenuSeparator::new().into_any_element()];
        for (index, field) in SORTS[1..].iter().copied().enumerate() {
            let on = own.filter(|s| s.field == field);
            rows.push(pick(format!("folder-sort-{index}").into(), crate::l10n::label(field.label()).into(), on.is_some(), Some(on.unwrap_or(SortSpec { field, dir: field.default_dir() }))));
        }
        if let Some(spec) = own {
            rows.push(MenuSeparator::new().into_any_element());
            for (index, dir) in [SortDir::Asc, SortDir::Desc].into_iter().enumerate() {
                rows.push(pick(format!("folder-dir-{index}").into(), dir.label().into(), spec.dir == dir, Some(SortSpec { field: spec.field, dir })));
            }
        }
        rows
    }

    /// The sort rows, shared by the sort dropdown and 显示: the orders, then 升序 / 降序 for
    /// the automatic ones, then 文件夹优先. Radio and checkbox rows: a pick keeps the menu open
    /// (Base UI's `Menu.RadioItem` / `CheckboxItem`, `closeOnClick` off). `folder`: the open
    /// folder's page, whose 仅此文件夹 row (`sort_row`) opens with `set` (a phone's: `sheet`'s sheet).
    pub(crate) fn sort_rows(&self, mut menu: Popover, folder: Option<&str>, entries: &[Entry], set: SubSet, sheet: Option<String>, to: &OnSort) -> Popover {
        // #732: on a folder inside a top-level folder the rows are the order its page shows and set
        // that folder's own (文件夹级排序), not the default every folder follows; the top-level
        // folder's page sets the default. Under 手动排序 too: 审核 can list by 最近修改时间 alone.
        if let Some(folder) = folder.filter(|f| crate::shared_store::top_of_row(f).is_none()) {
            return self.folder_sort_rows(menu, folder, entries, to);
        }
        for (index, order) in SORTS.into_iter().enumerate() {
            let g = SharedString::from(format!("page-order-{index}"));
            menu = menu.child(MenuItem::new(g).label(crate::l10n::label(order.label())).checked(self.sort == order).on_click(ask(to, SortAct::Sort(order))));
        }
        if self.sort.directional() {
            menu = menu.child(MenuSeparator::new());
            for (index, dir) in [SortDir::Asc, SortDir::Desc].into_iter().enumerate() {
                menu = menu.child(MenuItem::new(SharedString::from(format!("page-dir-{index}"))).label(dir.label()).checked(self.sort_dir == dir).on_click(ask(to, SortAct::Dir(dir))));
            }
        }
        if self.effective_order(folder, entries).field == PageSort::Manual { menu = self.new_position_rows(menu, to); }
        menu = menu.child(MenuSeparator::new()).child(MenuItem::new("page-folders-first").label(tr("文件夹优先", "Folders first")).checked(self.folders_first && !self.manual())
            .when(self.manual(), |d| d.opacity(0.4))
            .on_click(ask(to, SortAct::FoldersFirst)));
        // 文件夹级排序: the open folder's own sort, in a submenu (`sort_sub`)
        if folder.is_some() {
            menu = menu.child(self.sort_row("page-folder-sort", tr("仅此文件夹", "This folder only"), self.sort_sub, set, sheet, to));
        }
        menu
    }

    /// The order the wall `folder` shows in: its own, else newest first. It follows no folder above
    /// it: what is written goes on top until this folder is told otherwise.
    pub(crate) fn wall_sort(&self, folder: &str) -> SortSpec { self.own_sort(folder).filter(|s| WALL_SORTS.contains(&s.field)).unwrap_or(crate::page_order::NEWEST) }

    /// 显示 for the page of a 卡片笔记夹: it has the one view, so its order alone.
    pub(crate) fn wall_menu(&self, folder: &str, to: &OnSort) -> Popover {
        let now = self.wall_sort(folder);
        let (out, keys) = (to.clone(), to.clone());
        // its first order is kept as none of its own
        let pick = |spec: SortSpec| ask(to, SortAct::FolderSort(folder.to_string(), (spec != crate::page_order::NEWEST).then_some(spec)));
        let mut menu = Popover::new("view-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(move |_: &MouseDownEvent, window, cx| out(SortAct::CloseView, window, cx))
            .keyboard(move |window, cx| keys(SortAct::CloseView, window, cx))
            .child(MenuLabel::new(tr("排序", "Sort by")));
        for (index, field) in WALL_SORTS.into_iter().enumerate() {
            let spec = if field == now.field { now } else { SortSpec { field, dir: field.default_dir() } };
            menu = menu.child(MenuItem::new(SharedString::from(format!("wall-order-{index}"))).label(crate::l10n::label(field.label())).checked(field == now.field).on_click(pick(spec)));
        }
        menu = menu.child(MenuSeparator::new());
        for (index, dir) in [SortDir::Asc, SortDir::Desc].into_iter().enumerate() {
            menu = menu.child(MenuItem::new(SharedString::from(format!("page-dir-{index}"))).label(dir.label()).checked(now.dir == dir).on_click(pick(SortSpec { field: now.field, dir })));
        }
        menu
    }

    fn new_position_rows(&self, menu: Popover, to: &OnSort) -> Popover {
        menu.child(MenuSeparator::new())
            .child(MenuItem::new("page-new-top").label(tr("新建项放在顶部", "New items at top")).checked(self.new_first).on_click(ask(to, SortAct::NewFirst(true))))
            .child(MenuItem::new("page-new-bottom").label(tr("新建项放在底部", "New items at bottom")).checked(!self.new_first).on_click(ask(to, SortAct::NewFirst(false))))
    }

    /// [`Self::sort_rows`] for `folder`'s page: what it shows by (its own sort, else the nearest
    /// folder's above it, else the default) checked; a pick gives it a sort of its own, and
    /// 跟随上级 hands it back to the folder above.
    fn folder_sort_rows(&self, mut menu: Popover, folder: &str, entries: &[Entry], to: &OnSort) -> Popover {
        let own = self.own_sort(folder);
        let owner = self.sort_owner(Some(folder), entries).map(str::to_string);
        let shown = owner.as_deref().and_then(|o| self.own_sort(o)).unwrap_or(SortSpec { field: self.sort, dir: self.sort_dir });
        for (index, order) in SORTS.into_iter().enumerate() {
            let g = SharedString::from(format!("page-order-{index}"));
            let dir = if shown.field == order { shown.dir.flip() } else { order.default_dir() };
            // 手动排序 is everyone's order, as it was; the folder whose own sort this page showed
            // follows it again, so the page shows the hand order it asked for
            let picks = if order == PageSort::Manual { [Some(SortAct::Sort(order)), owner.clone().map(|o| SortAct::FolderSort(o, None))] }
                else { [Some(SortAct::FolderSort(folder.to_string(), Some(SortSpec { field: order, dir }))), None] };
            let to = to.clone();
            menu = menu.child(MenuItem::new(g).label(crate::l10n::label(order.label())).checked(shown.field == order)
                .on_click(move |_, window, cx| { to(SortAct::CloseView, window, cx); for a in picks.iter().flatten() { to(a.clone(), window, cx); } }));
        }
        // 手动排序 has no direction
        if shown.field.directional() {
            menu = menu.child(MenuSeparator::new());
            for (index, dir) in [SortDir::Asc, SortDir::Desc].into_iter().enumerate() {
                menu = menu.child(MenuItem::new(SharedString::from(format!("page-dir-{index}"))).label(dir.label()).checked(shown.dir == dir)
                    .on_click(ask(to, SortAct::FolderSort(folder.to_string(), Some(SortSpec { field: shown.field, dir })))));
            }
        }
        let (first, by_hand) = (to.clone(), !shown.field.directional());
        if by_hand { menu = self.new_position_rows(menu, to); }
        menu.child(MenuSeparator::new())
            .child(MenuItem::new("page-folders-first").label(tr("文件夹优先", "Folders first")).checked(self.folders_first && !by_hand).when(by_hand, |d| d.opacity(0.4))
                .on_click(move |_, window, cx| { first(SortAct::FoldersFirst, window, cx); first(SortAct::CloseView, window, cx); }))
            .child(MenuItem::new("page-sort-follow").label(tr("跟随上级排序", "Same as the folder above")).checked(own.is_none())
                .on_click(ask(to, SortAct::FolderSort(folder.to_string(), None))))
    }

    /// 显示 (Finder's and Notion's view options) for `folder`'s page, which shows `current`: 视图
    /// and 排序 in one menu. `phone`: a phone's page, which shows the folder's view as 宫格 or 列表
    /// (`phone_list`). `masonry`: the 瀑布流's settings, a 图库's instead of the views. `tidy`: the folder has
    /// pictures of its own to make a 图库 of.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn view_menu(&self, folder: Option<&str>, current: PageView, phone: bool, masonry: Vec<AnyElement>, tidy: bool, entries: &[Entry], set: SubSet, sheet: Option<String>, to: &OnSort) -> Popover {
        let f = folder.unwrap_or_default().to_string();
        // a view picked shows behind the open menu, which keeps it (a radio row) and turns to its options
        let view = |id: &'static str, label: &'static str, v: PageView| {
            MenuItem::new(id).icon(v.icon()).label(label).checked(current == v).on_click(ask(to, SortAct::View(f.clone(), v)))
        };
        let is_masonry = current == PageView::Masonry;
        let (out, keys) = (to.clone(), to.clone());
        let menu = Popover::new("view-menu").menu().w(px(if is_masonry { crate::design::menu_w::LG } else { crate::design::menu_w::SM }))
            .on_mouse_down_out(move |ev: &MouseDownEvent, window, cx| { if in_sort_sub(ev.position) { return } out(SortAct::CloseView, window, cx); })
            .on_mouse_move(sub_shut(set.clone()))
            .keyboard(move |window, cx| keys(SortAct::CloseView, window, cx))
            // a 图库 has its one view
            .when(is_masonry, |m| m.children(masonry))
            .when(!is_masonry, |m| m.child(MenuLabel::new(tr("视图", "View")))
            .child(view("tb-grid", tr("宫格", "Grid"), PageView::Grid))
            .child(view("tb-list", tr("列表", "List"), PageView::List))
            .when(!phone, |m| m.child(view("tb-table", tr("表格", "Table"), PageView::Table)))
            // where 图片瀑布流 was: pictures show in a 图库
            .when(tidy, |m| m.child(MenuItem::new("tb-tidy").icon("folder-image").label(tidy_label()).on_click(ask(to, SortAct::Tidy(f.clone()))))))
            // 列表: which time columns show beside 标题 (#536: none, a list of titles alone).
            .when(!phone && current == PageView::List, |m| {
                let mut m = m.child(MenuSeparator::new()).child(MenuLabel::new(tr("列", "Columns")));
                for c in COLS {
                    m = m.child(MenuItem::new(SharedString::from(format!("tb-col-{}", c.label()))).label(crate::l10n::label(c.label()))
                        .checked(!self.hidden_cols.contains(&c)).on_click(ask(to, SortAct::Col(c))));
                }
                m
            })
            .child(MenuSeparator::new())
            .child(MenuLabel::new(tr("排序", "Sort by")));
        self.sort_rows(menu, folder, entries, set, sheet, to)
    }
}

impl FolderPage {
    /// The sidebar header's 排序 menu: the global order every folder follows (显示 › 排序 on a
    /// top-level folder's page sets the same), and, when some folders sort on their own, how many
    /// and a way to hand them all back. A folder's own sort still wins over the global one.
    pub(crate) fn global_sort_menu(&self, entries: &[Entry], to: &OnSort) -> Popover {
        let (out, keys) = (to.clone(), to.clone());
        let menu = Popover::new("sidebar-sort-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(move |_: &MouseDownEvent, window, cx| out(SortAct::CloseSortMenu, window, cx))
            .keyboard(move |window, cx| keys(SortAct::CloseSortMenu, window, cx))
            .child(MenuLabel::new(tr("排序", "Sort by")));
        let none: SubSet = Rc::new(|_, _, _| false);
        let mut menu = self.sort_rows(menu, None, entries, none, None, to);
        let own = self.own_sorted(entries);
        if !own.is_empty() {
            let n = own.len();
            menu = menu.child(MenuSeparator::new())
                .child(MenuLabel::new(if n == 1 { crate::localized_format!("{} 个文件夹单独排序", "{} folder sorts on its own", n) } else { crate::localized_format!("{} 个文件夹单独排序", "{} folders sort on their own", n) }))
                .child(MenuItem::new("sidebar-sort-follow").label(tr("全部改回跟随全局", "All follow global")).on_click(ask(to, SortAct::FollowGlobal(own))));
        }
        menu
    }
}

/// The orders a 卡片笔记夹 has: no order by hand yet, and its cards are of one kind.
const WALL_SORTS: [PageSort; 4] = [PageSort::Created, PageSort::Modified, PageSort::Visited, PageSort::Title];

/// The pictures in an ordinary folder made a 图库.
pub(crate) fn tidy_label() -> &'static str { tr("整理成图库", "Make a Gallery") }
