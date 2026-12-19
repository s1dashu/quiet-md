//! The header's 编辑 / 阅读 mode switch, the 快捷键 drawer (⌘ + /) and the
//! "?" help button at the bottom right of the page that opens it.

use crate::design::{MenuItem, Popover};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::{cell::Cell, rc::Rc};

use crate::shell::{EditMode, ReadMode, ToggleShortcuts};

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-alt-e", EditMode, None),
        KeyBinding::new("ctrl-alt-v", ReadMode, None),
        KeyBinding::new("cmd-/", ToggleShortcuts, None),
        KeyBinding::new("cmd-alt-n", crate::shell::NewDoc, None),
    ]);
}

/// The mode button: 85×32, 16px left of "…" (whose right edge is
/// `MENU_RIGHT` from the window's).
pub(crate) const DRAWER_W: f32 = 314.;

/// 快捷键 rows: icon, description, keys; `None` separates groups.
type Row = Option<(&'static str, &'static str, &'static str)>;

pub(crate) const STANDARD: &[Row] = &[
    // 复制, 剪切, 粘贴 and 全选 are the live rows above (with the user's keys), not repeated here.
    Some(("keyboard", "阅读模式切回编辑", "E")), Some(("keyboard", "逐字扩选", "⇧← / ⇧→")), Some(("keyboard", "逐行扩选", "⇧↑ / ⇧↓")),
    Some(("keyboard", "选到行首 / 行尾", "⌘⇧← / ⌘⇧→")), Some(("keyboard", "选到文档开头 / 结尾", "⌘⇧↑ / ⌘⇧↓")),
];
pub(crate) const MARKDOWN: &[Row] = &[
    Some(("heading-1", "一级标题", "# 空格")),
    Some(("heading-2", "二级标题", "## 空格")),
    Some(("heading-3", "三级标题", "### 空格")),
    Some(("list-ordered", "有序列表", "1. 空格")),
    Some(("list", "无序列表", "- 空格 或 * 空格")),
    Some(("list-todo", "任务列表", "[] 空格")),
    Some(("indent-increase", "增加缩进", "Tab")),
    Some(("indent-decrease", "减少缩进", "Shift + Tab")),
    Some(("quote", "引用", "> 空格")),
    Some(("code", "代码", "`代码`")),
    Some(("braces", "代码块", "``` 空格 或 ``` 代码语言 空格")),
    None,
    Some(("bold", "加粗", "**文字** 空格")),
    Some(("italic", "斜体", "*文字* 空格")),
    Some(("underline", "下划线", "~文字~ 空格")),
    Some(("strikethrough", "删除线", "~~文字~~ 空格")),
    Some(("sigma", "公式", "$$文字$$")),
    Some(("divider", "分隔线", "--- 或 ***")),
];

/// Vim 编辑模式's keys (shown while it is on): (中文, English, keys); `None` separates groups.
/// ⌃ reads as Ctrl off the Mac (`shortcuts::keys`).
const VIM: &[Option<(&str, &str, &str)>] = &[
    Some(("回到普通模式", "Back to Normal mode", "Esc / ⌃[")),
    Some(("在光标前 / 行首插入", "Insert before caret / at line start", "i / I")),
    Some(("在光标后 / 行尾插入", "Append after caret / at line end", "a / A")),
    Some(("在下方 / 上方新起一行", "Open a line below / above", "o / O")),
    Some(("可视 / 整行可视", "Visual / Visual line", "v / V")),
    None,
    Some(("左 / 下 / 上 / 右", "Left / down / up / right", "h / j / k / l")),
    Some(("下一词 / 词尾 / 上一词", "Next word / word end / previous word", "w / e / b")),
    Some(("行首 / 第一个字 / 行尾", "Line start / first character / line end", "0 / ^ / $")),
    Some(("文档开头 / 结尾", "Document start / end", "gg / G")),
    Some(("上一个 / 下一个标题", "Previous / next heading", "[h / ]h")),
    Some(("上一段 / 下一段", "Previous / next paragraph", "{ / }")),
    Some(("向下 / 向上半页", "Half a page down / up", "⌃D / ⌃U")),
    Some(("在行内找字符", "Find a character in the line", "f / F / t / T")),
    Some(("Flash 跳转", "Flash jump", "s")),
    Some(("查找 / 下一个 / 上一个", "Find / next / previous", "/ / n / N")),
    None,
    Some(("删除 / 整行 / 到行尾", "Delete / line / to line end", "d / dd / D")),
    Some(("修改 / 整行 / 到行尾", "Change / line / to line end", "c / cc / C")),
    Some(("复制 / 整行 / 粘贴", "Yank / line / paste", "y / yy / p / P")),
    Some(("缩进 / 减少缩进", "Indent / outdent", ">> / <<")),
    Some(("撤销 / 重做 / 重复", "Undo / redo / repeat", "u / ⌃R / .")),
    Some(("切换大小写 / 合并行", "Toggle case / join lines", "~ / J")),
    Some(("文本对象", "Text objects", "iw / aw / i\" / i(")),
    None,
    Some(("后退 / 前进", "Back / forward", "⌃O / ⌃I")),
    Some(("搜索文档", "Search documents", "Space b")),
    Some(("目录 / 侧栏 / 快捷键", "Outline / sidebar / shortcuts", "Space o / Space e / Space ?")),
];

pub(crate) fn vim_rows() -> Vec<AnyElement> {
    VIM.iter().map(|r| match r {
        None => div().h(px(12.)).into_any_element(),
        Some((zh, en, keys)) => row(crate::l10n::tr(zh, en), None, seq(crate::shortcuts::keys(keys))),
    }).collect()
}

pub(crate) fn rows(list: &[Row]) -> Vec<AnyElement> {
    list.iter()
        .map(|r| match r {
            None => div().h(px(12.)).into_any_element(),
            Some((ic, desc, keys)) => row(crate::l10n::text(desc), (*ic != "keyboard").then_some(*ic), seq(crate::shortcuts::keys(crate::l10n::text(keys)))),
        })
        .collect()
}

/// One line: shadcn's small `Item` without its frame — an optional muted glyph, the action in
/// `text-sm`, its keys on the right.
pub(crate) fn row(title: impl Into<SharedString>, glyph: Option<&'static str>, keys: AnyElement) -> AnyElement {
    let g = crate::design::geo();
    div().min_h(px(32.)).py(px(4.)).flex().items_center().gap(px(g.menu_gap))
        .children(glyph.map(|ic| div().flex_none().child(crate::design::icon(ic, 16., crate::design::color::muted_foreground()))))
        .child(div().flex_1().min_w_0().text_size(px(g.text)).line_height(px(crate::design::text::SM_LINE)).text_color(crate::design::color::foreground()).child(title.into()))
        .child(div().flex_none().max_w(px(150.)).flex().flex_wrap().justify_end().items_center().gap(px(4.)).child(keys))
        .into_any_element()
}

/// A sequence (`# 空格`, `- 空格 或 * 空格`, `⌘C / ⌘X / ⌘V`): each way to type it a `Kbd`, the
/// language's "or" (as the translated string has it) or the / between. The 键盘快捷键 rows
/// go without the keyboard glyph, as the ones above them.
pub(crate) fn seq(keys: &'static str) -> AnyElement {
    const OR: &[&str] = &[" / ", " 或 ", " or ", " o ", " ou ", " または ", " 또는 ", " veya ", " أو "];
    let sep = OR.iter().find(|o| keys.contains(**o)).copied();
    let parts: Vec<&str> = match sep { Some(o) => keys.split(o).collect(), None => vec![keys] };
    let mut d = div().flex().flex_wrap().justify_end().items_center().gap(px(4.));
    for (i, k) in parts.into_iter().enumerate() {
        if i > 0 { d = d.child(div().text_size(px(crate::design::geo().text_xs)).text_color(crate::design::color::muted_foreground()).child(sep.unwrap_or("").trim())); }
        d = d.child(crate::design::Kbd::new(k));
    }
    d.into_any_element()
}

pub(crate) fn caps(key: &str) -> AnyElement {
    if key.is_empty() { return div().text_size(px(crate::design::geo().text_xs)).text_color(crate::design::color::muted_foreground()).child(crate::shortcuts::pretty(key)).into_any_element() }
    crate::design::KbdGroup::new(crate::shortcuts::strokes(key)).into_any_element()
}

/// A section's heading: a group label (`text-xs`, `muted-foreground`, medium), as a menu's.
pub(crate) fn section(title: &'static str) -> Div {
    let g = crate::design::geo();
    div().pb(px(4.)).text_size(px(g.text_xs)).line_height(px(crate::design::text::XS_LINE)).font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::muted_foreground()).child(title)
}

/// The mode menu: a native menu with two-line rows (name over a
/// description); hovering paints the accent, the current mode carries a check.
/// `btn` is the mode button's place (the menu hangs off it, and a click on it toggles the menu
/// itself), `pick` switches the open page's mode, `close` closes the menu.
pub(crate) fn mode_menu(btn: Rc<Cell<Option<Bounds<Pixels>>>>, reading: bool, pick: Rc<dyn Fn(bool, &mut Window, &mut App)>, close: Rc<dyn Fn(&mut Window, &mut App)>) -> Option<AnyElement> {
    let at = btn.get()?;
    let item = |id: &'static str, ic: &'static str, title: &'static str, desc: &'static str, selected: bool, to_reading: bool| {
        MenuItem::new(id).icon(ic).label(crate::l10n::label(title)).description(crate::l10n::label(desc)).checked(selected)
            .on_click({ let pick = pick.clone(); move |_, window, cx| pick(to_reading, window, cx) })
    };
    let shut = close.clone();
    let menu = Popover::new("doc-mode-menu")
        .menu()
        .w(px(crate::design::menu_w::MD))
        .on_mouse_down_out(move |ev: &MouseDownEvent, window, cx| {
            // The button toggles the menu itself.
            if btn.get().is_none_or(|b| !b.contains(&ev.position)) { shut(window, cx) }
        })
        .keyboard(move |window, cx| close(window, cx))
        .child(item("mode-edit", "pen-line", crate::l10n::text("编辑"), crate::l10n::text("可编辑文档"), !reading, false))
        .child(item("mode-read", "eye-open", crate::l10n::text("阅读"), crate::l10n::text("仅查看或评论文档"), reading, true));
    let (pos, corner) = crate::design::hang(at, crate::design::Align::Start, None);
    Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(crate::design::layer::MENU).into_any_element())
}

/// The 快捷键 drawer to the right of the page, below the top bar: shadcn's `Sheet` (side
/// right) — `background`, a `border` on its open side, the title in `font-semibold` beside a
/// ghost ✕, then the keys in labelled groups split by a `Separator`.
/// `close` is its ✕.
pub(crate) fn shortcuts_drawer(close: impl Fn(&mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let g = crate::design::geo();
        div()
            .id("shortcuts")
            .flex_none()
            .w(px(DRAWER_W))
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(crate::design::color::border())
            .bg(crate::design::color::background())
            .child(
                div()
                    .flex_none()
                    .h(px(52.))
                    .pl(px(16.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::foreground()).child(crate::l10n::tr("快捷键", "Keyboard shortcuts")))
                    .child(crate::design::Button::ghost("shortcuts-close").sized(crate::design::ButtonSize::Sm).icon("x").on_click(move |_, window, cx| close(window, cx))),
            )
            .child(
                div()
                    .id("shortcuts-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&crate::design::scroll::handle("shortcuts-body"))
                    .pt(px(4.))
                    .px(px(16.))
                    .pb(px(24.))
                    .child(section(crate::l10n::text("键盘快捷键")))
                    .children(crate::shortcuts::rows(cx).into_iter().map(|(_, title, key)| row(title, None, caps(&key))))
                    .children(rows(STANDARD))
                    // a link, a row, a card or a result: where it opens (tabs.rs `OpenIn`)
                    .child(row(crate::l10n::tr("在后台标签页中打开", "Open in background tab"), None, seq(crate::shortcuts::keys(crate::l10n::tr("⌘ + 点击 / 中键点击", "⌘ + Click / Middle-click")))))
                    .child(row(crate::l10n::tr("在新标签页中打开搜索结果", "Open search result in new tab"), None, seq(crate::shortcuts::keys("⌘ + Enter"))))
                    .child(crate::design::Separator::new().my(px(16.)))
                    .child(section("Markdown"))
                    .child(
                        div()
                            .pb(px(8.))
                            .text_size(px(g.text_xs))
                            .line_height(px(crate::design::text::XS_LINE + 2.))
                            .text_color(crate::design::color::muted_foreground())
                            .child(crate::l10n::text("Markdown 是一种快速输入带格式文本的方式，让你书写文档时行云流水，一气呵成，例如输入#空格，即可输入一级标题。")),
                    )
                    .children(rows(MARKDOWN))
                    .when(crate::prefs::vim(), |d| d.child(crate::design::Separator::new().my(px(16.))).child(section(crate::l10n::tr("Vim 编辑模式", "Vim mode"))).children(vim_rows()))
                    // the shared scrollbar, down to the window's corner (the rows keep 16 from the side: room enough)
                    .child(crate::design::scroll::bar_corners("shortcuts-body", &crate::design::scroll::handle("shortcuts-body"), 0., crate::design::scroll::WINDOW_R)),
            )
            .into_any_element()
}
