//! A folder page's header: one row — the path on the left, four glyphs on the right
//! ("+" · 显示 · 搜索 · …): the two used most at the ends, "+" first and "…" last (the
//! maintainer, 2026-11-26). Counted from the right "…" and 搜索 sit where a document's do.


/// The `RowMenu::from` of a folder page's header "…".
pub(crate) const TB_MORE: &str = "tb-more";

use super::FolderPage;
use crate::design::{Button, ButtonSize, Pointer};
use crate::l10n::tr;
use crate::masonry::PageView;
use crate::theme::Theme;
use crate::ui::{TipExt, TitleBarExt};
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;

/// What the header's controls ask; the window does it.
#[derive(Clone)]
pub(crate) enum HeaderAct {
    /// 搜索文档.
    Search,
    /// 显示 opened (`true`) or shut, its 排序 submenu shut either way.
    View(bool),
    /// The "…": the folder's row menu under it, or shut when `false`.
    More(bool),
    /// The "+": the 新建 menu under it, or shut when `false`.
    Create(bool),
    /// 整理成图库, on the page of a folder's own pictures.
    Tidy,
    /// 批量管理's 全选: these checked (none: all cleared).
    Check(Vec<String>),
    Copy,
    Move,
    Delete,
    /// 完成: 批量管理 left.
    Done,
}

pub(crate) type OnHeader = Rc<dyn Fn(HeaderAct, &mut Window, &mut App)>;

fn ask(to: &OnHeader, a: HeaderAct) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a.clone(), window, cx)
}

/// What is open of the header's menus at render: a popover's outside press clears it on
/// mouse-down, before a click would fire.
pub(crate) struct Open { pub view: bool, pub more: bool, pub create: bool, /** What the "+" does, where it opens no menu. */ pub add: Option<&'static str> }

impl FolderPage {
    /// The header's controls, right of the path: "+", 显示 (its glyph the view `shown`; a 卡片墙 has the one), 搜索, "…".
    pub(crate) fn header_actions(&self, shown: PageView, open: Open, to: &OnHeader) -> Div {
        let icon_btn = crate::ui::header_icon;
        let Open { view: view_open, more: more_open, create: create_open, add } = open;
        let search = icon_btn("tb-search", "search").has_popup()
            .tip(tr("搜索文档", "Search documents"), Some(crate::shortcuts::hint("workspace::FocusSearch", "⌘ + J")))
            .on_click(ask(to, HeaderAct::Search));
        let (down, keys) = (to.clone(), to.clone());
        let display = icon_btn("page-view", shown.icon()).relative().has_popup().selected(view_open).child(self.track("page-view"))
            .when(!view_open, |d| d.tip(tr("显示", "View"), None))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); down(HeaderAct::View(!view_open), window, cx); })
            .on_click(crate::design::focus::keyboard_click(ask(to, HeaderAct::View(!view_open))))
            .on_key_down(crate::design::menu::arrows_open(move |_, window, cx| keys(HeaderAct::View(true), window, cx)));
        // the folder's "…": its sidebar row's menu (`folder_row_menu`), 批量管理 first
        let more = {
            let to = to.clone();
            icon_btn("tb-more", "ellipsis").relative().has_popup().selected(more_open).child(self.track("tb-more"))
                .when(!more_open, |d| d.tip(tr("更多", "More"), None))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| { cx.stop_propagation(); to(HeaderAct::More(!more_open), window, cx); })
        };
        // its "+", last and in sight: the 新建 menu every "+" opens, its 导入 submenu at its end (`render_create_menu`)
        let primary = icon_btn("folder-new", "plus").relative().has_popup().selected(create_open).child(self.track("create-folder"))
            .when(!create_open, |d| d.tip(add.unwrap_or(tr("新建", "New")), Some(crate::shortcuts::hint("workspace::NewDoc", "⌘ + N"))))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(ask(to, HeaderAct::Create(!create_open)));
        div().relative().flex_none().flex().items_center().gap(px(crate::design::HEADER_ACTIONS_GAP))
            .child(primary).child(display).child(search).child(more).child(self.track("tb-right"))
    }

    /// 批量管理's row, left: 全选 (over `ids`, the level's rows as far as it goes) and the count,
    /// `n` of them checked, `all` when every one is.
    pub(crate) fn batch_title(n: usize, all: bool, ids: Vec<String>, to: &OnHeader) -> Div {
        use crate::sidebar::{Check, checkbox};
        div().flex().items_center().min_w_0()
            .child(div().id("page-batch-all").no_drag().flex_none().ml(px(4.)).size(px(16.)).flex().items_center().justify_center().cursor_control().group("page-batch-all")
                .child(checkbox(if all { Check::On } else if n > 0 { Check::Partial } else { Check::Off }, false))
                .tip(crate::l10n::text("全选"), None)
                .on_click(ask(to, HeaderAct::Check(if all { vec![] } else { ids }))))
            .child(div().ml(px(8.)).text_size(px(15.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text()).whitespace_nowrap()
                .child(crate::localized_format!("已选 {n} 项", "Selected: {n}")))
    }

    /// 批量管理's actions where the controls were, with `n` checked; `compact`: glyphs alone.
    pub(crate) fn batch_actions(&self, n: usize, compact: bool, to: &OnHeader) -> Div {
        let act = |id: &'static str, ic: &'static str, label: &'static str| Button::ghost(id).icon(ic).no_drag().disabled(n == 0).relative().children(crate::devtools::anchor_probe(id))
            .when(!compact, |d| d.label(crate::l10n::label(label))).when(compact, |d| d.size(px(crate::design::HEADER_ACTIONS_H)).tip(label, None));
        div().flex_none().flex().items_center().gap(px(2.))
            .child(act("page-batch-copy", "copy", crate::l10n::text("创建副本")).when(n > 0, |d| d.on_click(ask(to, HeaderAct::Copy))))
            .child(act("page-batch-move", "folder-input", crate::l10n::text("移动到")).when(n > 0, |d| d.on_click(ask(to, HeaderAct::Move))))
            .child(act("page-batch-delete", "bin", crate::l10n::text("删除")).when(n > 0, |d| d.on_click(ask(to, HeaderAct::Delete))))
            .child(Button::secondary("page-batch-exit").sized(ButtonSize::Sm).no_drag().ml(px(6.)).label(tr("完成", "Done")).relative().child(self.track("page-batch-exit"))
                .tip(crate::l10n::text("退出批量操作"), None)
                .on_click(ask(to, HeaderAct::Done)))
    }
}
