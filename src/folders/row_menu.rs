//! A folder's row menu (its sidebar row's "…" or right click, a card's, its page header's "…"):
//! each row says what it asks (`RowAct`); the window does it.
use crate::design::{MenuItem, MenuSeparator, Popover};
use crate::l10n::tr;
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;
use std::rc::Rc;

/// What a folder's row menu asks.
#[derive(Clone)]
pub(crate) enum RowAct {
    /// Shut (a press outside it, Esc).
    Close,
    /// 批量管理 over the page.
    Batch,
    NewDoc,
    NewFolder,
    Open(crate::shell::OpenIn),
    Comments,
    Rename,
    Duplicate,
    /// 存为模板.
    Template,
    Move,
    /// Shown in the Finder (its folder).
    Reveal(PathBuf),
    /// Exported as one .zip.
    Zip(PathBuf),
    Pin,
    /// 转为图库 / 转回普通文件夹: the mark alone, no file moved.
    Gallery(bool),
    Delete,
    /// 三栏's column: its notes from the subfolders too, or this folder's own.
    Subfolders,
}

pub(crate) type OnRow = Rc<dyn Fn(RowAct, &mut Window, &mut App)>;

/// What a folder is, for its menu.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FolderKind {
    /// `turns`: it can become a 图库 (no notes in it, a folder of its own).
    Folder { turns: bool },
    Wall,
    Gallery,
}

/// What the menu shows of folder `id`, the window's answers.
pub(crate) struct FolderMenu {
    pub pos: Point<Pixels>,
    pub corner: Anchor,
    /// Its page header's "…": 批量管理 first, no 排序 (显示 › 仅此文件夹 is the same thing).
    pub page: bool,
    /// Right-clicked: 新建 straight from the menu (a "…" has the "+" beside it).
    pub create: bool,
    pub kind: FolderKind,
    pub pinned: bool,
    /// It can be saved as a template.
    pub template: bool,
    /// Its folder, where it can be shown in the Finder / exported as a .zip.
    pub reveal: Option<PathBuf>,
    pub zip: Option<PathBuf>,
    /// From 三栏's column header: whether it lists the subfolders' notes too (a check row, first).
    pub subfolders: Option<bool>,
}

fn ask(to: &OnRow, a: RowAct) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a.clone(), window, cx)
}

/// The menu: `sort` its 排序 row (文件夹级排序), `copy` the 复制路径 rows, `lock` 锁定 / 解锁, and
/// `shut` what the pointer moving over it does to an open submenu.
pub(crate) fn folder_menu(m: FolderMenu, sort: Option<MenuItem>, copy: Vec<MenuItem>, lock: MenuItem, shut: impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static, to: &OnRow) -> Popover {
    let row = |id: &'static str, glyph: &'static str, label: &'static str| MenuItem::new(id).icon(glyph).label(label);
    let (out, keys) = (to.clone(), to.clone());
    Popover::new("folder-row-menu").menu().fit(crate::design::room(m.pos, m.corner)).w(px(crate::design::menu_w::SM))
        .on_mouse_down_out(move |ev: &MouseDownEvent, window, cx| { if crate::folder_page::in_sort_sub(ev.position) { return } out(RowAct::Close, window, cx); })
        .on_mouse_move(shut)
        .keyboard(move |window, cx| keys(RowAct::Close, window, cx))
        // the page header's "…" leads with 批量管理 over the page (the header has no button of its own), as a
        // top-level folder's "…" does
        .when(m.page, |d| d.child(row("fr-batch", "batch", crate::l10n::text("批量管理")).on_click(ask(to, RowAct::Batch))))
        .when_some(m.subfolders, |d, on| d.child(MenuItem::new("fr-subfolders").icon("folder-open").label(tr("包含子文件夹", "Include Subfolders")).checked(on).on_click(ask(to, RowAct::Subfolders))).child(MenuSeparator::new()))
        .when(m.create && m.kind == FolderKind::Gallery, |d| d.child(row("fr-add-pictures", "image-broken", crate::folder_page::add_label()).on_click(ask(to, RowAct::NewDoc))))
        .when(m.create && matches!(m.kind, FolderKind::Folder { .. }), |d| d
            .child(row("fr-new-doc", "doc", tr("新建文档", "New document")).on_click(ask(to, RowAct::NewDoc)))
            .child(row("fr-new-folder", "folder", tr("新建文件夹", "New folder")).on_click(ask(to, RowAct::NewFolder))))
        // as a page's row menu has it (after 新建, before the rest): its page in a window of its own
        .child(row("fr-tab", "plus", tr("在新标签页中打开", "Open in New Tab")).on_click(ask(to, RowAct::Open(crate::shell::OpenIn::Tab))))
        .child(row("fr-side", "page-width", tr("在右侧打开", "Open to the Side")).on_click(ask(to, RowAct::Open(crate::shell::OpenIn::Side))))
        .when(!cfg!(any(target_family = "wasm", mobile)), |d| d.child(row("fr-window", "copy", crate::l10n::text("在新窗口中打开")).on_click(ask(to, RowAct::Open(crate::shell::OpenIn::Window)))))
        // 所有评论 under it (comments.md 6)
        // (cards take none)
        .when(m.kind != FolderKind::Wall, |d| d.child(row("fr-comments", "comment", tr("查看评论", "Comments")).on_click(ask(to, RowAct::Comments))))
        .child(row("fr-rename", "pen-line", tr("重命名", "Rename")).on_click(ask(to, RowAct::Rename)))
        // the folder with everything in it, in the background, as a document's 创建副本 is
        .child(row("fr-copy", "copy", tr("创建副本", "Duplicate")).on_click(ask(to, RowAct::Duplicate)))
        // a folder as a template: a project's pages made at once (从模板新建)
        .when(m.template, |d| d.child(row("fr-template", "template", tr("存为模板", "Save as Template")).on_click(ask(to, RowAct::Template))))
        .child(row("fr-move", "folder-input", tr("移动到", "Move to")).on_click(ask(to, RowAct::Move)))
        // 文件夹级排序: how this folder sorts what is in it; not in its page's "…", where 显示 › 仅此文件夹
        // is the same thing
        .children(sort.filter(|_| !m.page))
        .when_some(m.reveal, |d, dir| d.child(row("fr-reveal", "folder", crate::local_files::show_in_files()).on_click(ask(to, RowAct::Reveal(dir)))))
        // the folder as one .zip, its pictures inside wherever the library keeps them (folder_zip)
        .when_some(m.zip, |d, dir| d.child(row("fr-zip", "export", crate::folder_zip::label()).on_click(ask(to, RowAct::Zip(dir)))))
        .children(copy)
        .when(m.kind == FolderKind::Folder { turns: true }, |d| d.child(row("fr-gallery", "folder-image", tr("转为图库", "Turn into Gallery")).on_click(ask(to, RowAct::Gallery(true)))))
        .when(m.kind == FolderKind::Gallery, |d| d.child(row("fr-ungallery", "folder", tr("转回普通文件夹", "Turn into Folder")).on_click(ask(to, RowAct::Gallery(false)))))
        // 置顶 takes a folder as it takes a page: its row there opens the folder's page
        .child(row("fr-pin", if m.pinned { "pin-off" } else { "pin" }, if m.pinned { crate::l10n::text("从“置顶”移除") } else { crate::l10n::text("添加到“置顶”") })
            .on_click(ask(to, RowAct::Pin)))
        // 锁定 / 解锁 (lock_ui.rs): everything in it, also what is put in later
        .child(lock)
        .child(row("fr-delete", "bin", tr("删除", "Delete")).on_click(ask(to, RowAct::Delete)))
}
