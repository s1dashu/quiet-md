//! A page's row menu in the sidebar (its "…", a right click) and, in 批量操作, the checked rows'
//! menu: each row says what it asks (`DocAct`); the window does it.
use crate::design::{MenuItem, MenuLabel, MenuSeparator, Popover};
use gpui::{prelude::FluentBuilder, *};
use std::cell::Cell;
use std::rc::Rc;

/// What a page's row menu asks.
#[derive(Clone, Copy)]
pub(crate) enum DocAct {
    /// Shut (a press outside it, Esc).
    Close,
    /// 下载's submenu open or shut: hovered into, opened from the keys, or another row hovered.
    Sub(bool),
    NewChild,
    Open(crate::shell::OpenIn),
    Duplicate,
    /// 存为模板.
    Template,
    Move,
    /// Shown in the Finder.
    Reveal,
    Pin,
    /// 在文件夹内置顶.
    FolderPin,
    /// 转换为 Markdown (true) / 转换为 Quiet 文档.
    Convert(bool),
    Rename,
    Delete,
    Pdf,
    Markdown,
}

/// What the checked rows' menu asks.
#[derive(Clone, Copy)]
pub(crate) enum BatchAct { Close, Copy, Move, ToEnd(bool), Delete }

pub(crate) type OnDoc = Rc<dyn Fn(DocAct, &mut Window, &mut App)>;
pub(crate) type OnBatch = Rc<dyn Fn(BatchAct, &mut Window, &mut App)>;

/// What the menu shows of its page, the window's answers.
pub(crate) struct DocMenu {
    pub pos: Point<Pixels>,
    pub corner: Anchor,
    pub pointer: bool,
    pub sidebar_button: bool,
    /// 下载's submenu is open.
    pub sub: bool,
    /// 新建子文档 offered.
    pub child: bool,
    pub pinned: bool,
    pub in_folder: bool,
    pub folder_pinned: bool,
    pub template: bool,
    /// 转换为 Markdown / Quiet 文档 offered, and which way (it is Markdown now).
    pub convertible: bool,
    /// 下载 offered.
    pub download: bool,
    pub markdown: bool,
}

fn item(id: &'static str, ic: &'static str, label: &'static str) -> MenuItem { MenuItem::new(id).icon(ic).label(crate::l10n::label(label)) }

fn ask<A: Copy + 'static>(to: &Rc<dyn Fn(A, &mut Window, &mut App)>, a: A) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a, window, cx)
}

/// The menu over the `n` checked rows, at `pos`: the batch menu minus 添加快捷方式到, 转移所有权.
pub(crate) fn batch_menu(n: usize, pos: Point<Pixels>, corner: Anchor, to: &OnBatch) -> AnyElement {
    let (out, keys) = (to.clone(), to.clone());
    let menu = Popover::new("batch-menu")
        .menu()
        .w(px(crate::sidebar::ROW_MENU_W))
        .on_mouse_down_out(move |_, window, cx| out(BatchAct::Close, window, cx))
        .keyboard(move |window, cx| keys(BatchAct::Close, window, cx))
        .child(MenuLabel::new(crate::localized_format!("已选 {n} 项", "Selected: {n}")))
        .child(item("bm-copy", "copy", crate::l10n::text("创建副本")).on_click(ask(to, BatchAct::Copy)))
        .child(item("bm-move", "folder-input", crate::l10n::text("移动到")).on_click(ask(to, BatchAct::Move)))
        .child(item("bm-top", "move-top", crate::l10n::tr("移到最前", "Move to Top")).on_click(ask(to, BatchAct::ToEnd(false))))
        .child(item("bm-bottom", "move-bottom", crate::l10n::tr("移到最后", "Move to Bottom")).on_click(ask(to, BatchAct::ToEnd(true))))
        .child(item("bm-delete", "bin", crate::l10n::text("删除")).on_click(ask(to, BatchAct::Delete)));
    deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner))))
        .with_priority(crate::design::layer::MENU)
        .into_any_element()
}

/// A card's menu on a 卡片笔记夹: what a card is for, not all a page's row offers.
pub(crate) const CARD_ITEMS: usize = 4;
pub(crate) fn card_menu(pos: Point<Pixels>, corner: Anchor, to: &OnDoc) -> AnyElement {
    let (out, keys) = (to.clone(), to.clone());
    let menu = Popover::new("card-menu").menu().w(px(crate::design::menu_w::SM))
        .on_mouse_down_out(move |_, window, cx| out(DocAct::Close, window, cx))
        .keyboard(move |window, cx| keys(DocAct::Close, window, cx))
        .child(item("cm-tab", "plus", crate::l10n::tr("在新标签页中打开", "Open in New Tab")).on_click(ask(to, DocAct::Open(crate::shell::OpenIn::Tab))))
        .child(item("cm-move", "folder-input", crate::l10n::text("移动到")).on_click(ask(to, DocAct::Move)))
        .when(crate::local_files::can_reveal(), |d| d.child(item("cm-reveal", "folder", crate::local_files::show_in_files()).on_click(ask(to, DocAct::Reveal))))
        .child(MenuSeparator::new())
        .child(item("cm-del", "bin", crate::l10n::text("删除")).destructive(true).on_click(ask(to, DocAct::Delete)));
    deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::menu::window_room())))
        .with_priority(crate::design::layer::MENU)
        .into_any_element()
}

/// A page's row menu, and 下载's submenu when open: `copy` the 复制路径 rows, `lock` 锁定 / 解锁,
/// `sub_bounds` where the submenu was painted (a press there doesn't shut the menu), `scroll` the
/// menu's own scroll.
pub(crate) fn doc_menu(m: DocMenu, copy: Vec<MenuItem>, lock: MenuItem, sub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>, scroll: &ScrollHandle, to: &OnDoc) -> Vec<AnyElement> {
    let divider = MenuSeparator::new;
    // Hovering 下载 opens its submenu; hovering any other item closes it.
    let set_sub = |open: bool| { let to = to.clone(); crate::design::sub_hover(move |hovered: &bool, window, cx| if *hovered { to(DocAct::Sub(open), window, cx) }) };
    let (out, keys, opens) = (to.clone(), to.clone(), to.clone());
    let shown = sub_bounds.clone();
    // The row menu leaves out the cloud entries 在新标签页打开, 分享,
    // 复制链接, 添加快捷方式到, 转移所有权, 设置密级.
    let reveal = crate::local_files::can_reveal();
    let window_row = !cfg!(any(target_family = "wasm", mobile));
    let optional = [m.child, window_row, m.template, reveal, m.in_folder, m.download, m.convertible];
    let items = 8 + copy.len() + optional.into_iter().filter(|&show| show).count();
    let height = crate::sidebar::row_menu_height(items, crate::sidebar::ROW_DIVIDERS);
    let menu = Popover::new("row-menu")
        .menu()
        .w(px(crate::sidebar::ROW_MENU_W))
        .on_mouse_down_out(move |ev: &MouseDownEvent, window, cx| {
            if shown.get().is_none_or(|b| !b.contains(&ev.position)) { out(DocAct::Close, window, cx); }
        })
        .keyboard(move |window, cx| keys(DocAct::Close, window, cx))
        .when(m.child, |d| d.child(
            item("rm-child", "plus", crate::l10n::tr("新建子文档", "New child page"))
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::NewChild)),
        ))
        // in this window: a tab of its own, or a pane to the right (tabs.rs)
        .child(item("rm-tab", "plus", crate::l10n::tr("在新标签页中打开", "Open in New Tab")).on_hover(set_sub(false))
            .on_click(ask(to, DocAct::Open(crate::shell::OpenIn::Tab))))
        .child(item("rm-side", "page-width", crate::l10n::tr("在右侧打开", "Open to the Side")).on_hover(set_sub(false))
            .on_click(ask(to, DocAct::Open(crate::shell::OpenIn::Side))))
        // the web and a phone have one window and no file manager: neither of these
        .when(window_row, |d| d.child(
            item("rm-window", "copy", crate::l10n::text("在新窗口中打开"))
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Open(crate::shell::OpenIn::Window))),
        ))
        .child(
            item("rm-copy", "copy", crate::l10n::text("创建副本"))
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Duplicate)),
        )
        .when(m.template, |d| d.child(
            item("rm-template", "template", crate::l10n::tr("存为模板", "Save as Template"))
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Template)),
        ))
        .child(
            item("rm-move", "folder-input", crate::l10n::text("移动到"))
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Move)),
        )
        .when(reveal, |d| d.child(
            // the file (or folder) picked out in Finder, as a 本机文件夹's row offers
            item("rm-reveal", "folder", crate::local_files::show_in_files())
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Reveal)),
        ))
        // 复制路径, 复制相对路径 (#549): the file an AI tool opens
        .children(copy.into_iter().map(|i| i.on_hover(set_sub(false))))
        .child(
            item("rm-pin", if m.pinned { "pin-off" } else { "pin" }, if m.pinned { crate::l10n::text("从“置顶”移除") } else { crate::l10n::text("添加到“置顶”") })
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Pin)),
        )
        // #735: first in its own folder, apart from 置顶 (which lists it above every folder)
        .when(m.in_folder, |d| d.child(
            item("rm-folder-pin", if m.folder_pinned { "pin-off" } else { "pin" }, if m.folder_pinned { crate::l10n::tr("取消在文件夹内置顶", "Unpin in Folder") } else { crate::l10n::tr("在文件夹内置顶", "Pin in Folder") })
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::FolderPin)),
        ))
        // 锁定 / 解锁 (lock_ui.rs): a page with children, as its folder
        .child(lock.on_hover(set_sub(false)))
        .child(divider())
        .when(m.download, |d| d.child(
            item("rm-download", "export", crate::l10n::text("下载"))
                .child(crate::design::record_row("rm-download"))
                .submenu(true)
                .open(m.sub)
                .on_hover(set_sub(true))
                .opens(move |window, cx| opens(DocAct::Sub(true), window, cx)),
        ))
        .when(m.convertible, |d| d.child(
            item("rm-convert", if m.markdown { "doc" } else { "doc-md" }, if m.markdown { crate::l10n::tr("转换为 Quiet 文档", "Convert to Quiet Document") } else { crate::l10n::tr("转换为 Markdown", "Convert to Markdown") })
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Convert(!m.markdown))),
        ))
        .child(
            item("rm-rename", "pen-line", crate::l10n::text("重命名"))
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Rename)),
        )
        .child(divider())
        .child(
            item("rm-del", "bin", crate::l10n::text("删除")).destructive(true)
                .on_hover(set_sub(false))
                .on_click(ask(to, DocAct::Delete)),
        );
    // From the "…" button: where `design::hang` put it (under the button, or above when there's no
    // room below). From a right-click: at the pointer.
    let (mut origin, corner) = (m.pos, m.corner);
    // If neither side fits, let the menu slide vertically next to the sidebar button.
    // Keep the button uncovered so a second click still closes the menu.
    let mut room = if m.pointer { crate::design::menu::window_room() } else { crate::design::room(origin, corner) };
    if m.sidebar_button && height > room {
        let right = origin.x + px(crate::design::ButtonSize::Xs.h() + crate::design::menu::SIDE_OFFSET);
        if f32::from(right) + crate::sidebar::ROW_MENU_W + crate::design::menu::EDGE <= crate::design::menu::width() {
            origin.x = right;
            room = crate::design::menu::window_room();
        }
    }
    let mut out = vec![
        deferred(anchored().anchor(corner).position(origin).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(room).scroll(scroll)))
            .with_priority(crate::design::layer::MENU)
            .into_any_element(),
    ];
    if m.sub {
        let record = sub_bounds;
        record.set(None);
        // beside 下载 where it was last painted (`design::beside_row`), on its right unless there's no room;
        // 下载 can't open it before it is painted
        let row = crate::design::painted_row("rm-download");
        let shut = to.clone();
        if let Some(row) = row { out.push(
            deferred(
                crate::design::beside_row(row, false).child(
                    Popover::new("rm-download-menu")
                        .menu()
                        .submenu()
                        .keyboard(move |window, cx| shut(DocAct::Sub(false), window, cx))
                        .w(px(crate::design::menu_w::SM))
                        .child(canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                        .when(crate::printing::SUPPORTED, |d| d.child(crate::docmenu::sub_item("rm-pdf", "PDF").on_click(ask(to, DocAct::Pdf))))
                        .child(crate::docmenu::sub_item("rm-md", "Markdown").on_click(ask(to, DocAct::Markdown))),
                ),
            )
            .with_priority(crate::design::layer::MENU)
            .into_any_element(),
        ); }
    } else {
        sub_bounds.set(None);
    }
    out
}
