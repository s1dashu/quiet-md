//! What floats over a PDF's pages: the bar with the page and the size, what is selected, the right-
//! click menu; and what the pane shows when there are no pages (a password to type, a file that
//! can't be read).

use super::layout::Zoom;
use super::{Failure, PdfView, State};
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Field, FieldError, FieldSize, MenuItem, MenuSeparator, Popover, Spinner, Toolbar, color, menu};
use crate::design::Pointer as _;
use crate::design::tooltip::{TipExt, TipSide};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::{Error, Target};
use quiet_pdf::edit::Markup;

const SIZES: [f32; 7] = [0.5, 0.75, 1., 1.25, 1.5, 2., 4.];
/// The selection's bar above it, or under when there is no room.
const OFF: f32 = 8.;

/// What to say of a page that couldn't be drawn, and whether trying again may help.
fn page_error(e: &Error) -> (&'static str, bool) {
    match e {
        Error::TimedOut | Error::OutOfMemory | Error::Worker(_) => (tr("这一页太复杂，没能画出来", "This page is too complex to show"), true),
        Error::TooLarge | Error::TooComplex => (tr("这一页太复杂，没能画出来", "This page is too complex to show"), false),
        _ => (tr("这一页读不出来", "This page can’t be read"), false),
    }
}

impl PdfView {
    /// The bar at the bottom: the page out of how many (a click types one), the size, the tools, and
    /// the way back after a jump.
    pub(super) fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.sheets.all.len();
        let (_, top, _, vh) = self.window_on();
        let page = self.sheets.reading(top, vh) + 1;
        let number = |s: String| div().px(px(8.)).text_size(px(13.)).line_height(px(20.)).whitespace_nowrap().child(s);
        let where_ = match &self.page_field {
            Some((f, _)) => div().flex().items_center()
                .child(Field::new("pdf-page").sized(FieldSize::Sm).focused(true).w(px(56.)).child(f.clone()))
                .child(number(format!("/ {count}"))).into_any_element(),
            None => Button::ghost("pdf-page-no").label(format!("{page} / {count}")).tip_label(tr("跳到页码", "Go to page").into(), TipSide::Above)
                .on_click(cx.listener(|v, _, window, cx| v.type_page(window, cx))).into_any_element(),
        };
        let at = self.zoom_at.clone();
        let tool = |id: &'static str, icon: &'static str, tip: &str, keys: &str| Button::ghost(id).icon(icon).tip_label(crate::design::tooltip::doc_tip(tip, Some(keys), None), TipSide::Above);
        let tools = self.tools(cx);
        let (items, look) = tools.map_or_else(Default::default, |t| (t.items, t.look));
        // where there is no room for both in one row, the tools go under the page and the size, whole
        let narrow = self.window_on().2 < if self.forms.on { 750. } else { 514. };
        let group = || div().max_w_full().min_h(px(32.)).flex().flex_wrap().items_center().justify_center().gap(px(2.));
        let bar = Toolbar::new("pdf-bar").wraps().occlude().cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, cx.listener(|v, _, window, cx| { cx.stop_propagation(); if v.page_field.is_none() { window.focus(&v.focus, cx) } }))
            .child(group().child(where_)
            .child(ButtonGroupSeparator::new().my(px(6.)))
            .child(tool("pdf-out", "minus", tr("缩小", "Zoom out"), "⌘ + −").on_click(cx.listener(|v, _, _, cx| v.step_zoom(false, None, cx))))
            .child(Button::ghost("pdf-zoom").min_w(px(56.)).label(format!("{}%", (self.sheets.zoom * 100.).round())).selected(self.zoom_menu).has_popup()
                .child(canvas(move |b, _, _| at.set(b), |_, _, _, _| {}).absolute().inset_0())
                .on_click(cx.listener(|v, _, _, cx| { v.zoom_menu = !v.zoom_menu; cx.notify(); })))
            .child(tool("pdf-in", "plus", tr("放大", "Zoom in"), "⌘ + +").on_click(cx.listener(|v, _, _, cx| v.step_zoom(true, None, cx)))))
            .when(!items.is_empty(), |b| b.when(!narrow, |b| b.child(ButtonGroupSeparator::new().my(px(6.)))).child(group().children(items)))
            .when_some(self.back.map(|at| at.0 + 1), |b, n| b.child(ButtonGroupSeparator::new().my(px(6.)))
                .child(Button::ghost("pdf-back").icon("arrow-undo").label(crate::localized_format!("回到第 {} 页", "Back to page {}", n))
                    .on_click(cx.listener(|v, _, _, cx| v.go_back(cx)))));
        div().absolute().bottom(px(16.)).left_0().right_0().px(px(8.)).flex().flex_col().items_center().gap(px(6.)).children(look).child(bar).into_any_element()
    }

    pub(super) fn zoom_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.zoom_menu { return None }
        let set = |id: usize, label: String, z: Zoom| MenuItem::new(("pdf-size", id)).label(label).checked(self.zoom == z)
            .on_click(cx.listener(move |v, _, _, cx| { v.zoom_menu = false; v.set_zoom(z, None, cx); }));
        let h = 2. * menu::PAD + (3 + SIZES.len()) as f32 * menu::ROW_H + menu::SEP_H;
        let (p, corner) = menu::hang(self.zoom_at.get(), menu::Align::Center, Some(h));
        let me = cx.entity().downgrade();
        let list = Popover::new("pdf-sizes").menu().w(px(crate::design::menu_w::SM)).fit(menu::room(p, corner))
            .modal(move |_, cx| { let _ = me.update(cx, |v, cx| { v.zoom_menu = false; cx.notify(); }); })
            .child(set(0, tr("自动", "Automatic").into(), Zoom::Auto))
            .child(set(1, tr("适合宽度", "Fit width").into(), Zoom::Width))
            .child(set(2, tr("适合页面", "Fit page").into(), Zoom::Page))
            .child(MenuSeparator::new())
            .children(SIZES.iter().enumerate().map(|(i, z)| set(3 + i, format!("{}%", z * 100.), Zoom::At(*z))));
        Some(deferred(anchored().position(p).anchor(corner).snap_to_window_with_margin(menu::margin())
            .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list))).with_priority(crate::design::layer::MENU).into_any_element())
    }

    /// Over what is selected, once the button is up: the colours to highlight it with go here too.
    pub(super) fn selection_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.bar_hidden || self.find.is_some() || self.drag.is_some() || self.edit.tool.is_some() || self.menu.is_some() || self.moving != super::Moving::Still { return None }
        let (first, last) = self.selected_ends()?;
        let (vx, vy, vw, vh) = self.window_on();
        let h = crate::design::toolbar::TOOLBAR_H;
        let y = if first.1 - vy >= h + 2. * OFF { first.1 - vy - h - OFF } else { last.1 - vy + OFF };
        if y < 0. || y > vh - h - 72. { return None }
        let half: f32 = if self.can_edit() { 230. } else { 90. };
        let x = ((first.0 + last.0) / 2. - vx).clamp(half.min(vw / 2.), (vw - half).max(vw / 2.));
        let short = self.short_selection().is_some();
        let last = super::edit::look(super::edit::Style::Light).0.color;
        let mark = |id: &'static str, icon: &'static str, tip: &str, k: Markup| Button::ghost(id).icon(icon).tip_label(tip.to_string(), TipSide::Above).on_click(cx.listener(move |v, _, _, cx| v.mark_selection(k, None, cx)));
        let bar = Toolbar::new("pdf-selected").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(self.can_edit(), |b| b
                // a colour is a highlight: one click
                .children(super::edit::LIGHTS.into_iter().enumerate().map(|(i, c)| div().h(px(32.)).px(px(3.)).flex().items_center().child(
                    crate::design::Swatch::new(("pdf-sel-light", i), Rgba { r: c[0], g: c[1], b: c[2], a: 1. }.into()).sized(20.).selected(c == last).cursor_pointer().tip_label(tr("高亮", "Highlight").into(), TipSide::Above)
                        .on_click(cx.listener(move |v, _, _, cx| v.mark_selection(Markup::Highlight, Some(c), cx))))))
                .child(mark("pdf-sel-under", "underline", tr("下划线", "Underline"), Markup::Underline))
                .child(mark("pdf-sel-strike", "strikethrough", tr("删除线", "Strikethrough"), Markup::StrikeOut))
                .child(ButtonGroupSeparator::new().my(px(6.))))
            .child(Button::ghost("pdf-sel-copy").icon("copy").tip_label(crate::design::tooltip::doc_tip(text("复制"), Some("⌘ + C"), None), TipSide::Above).on_click(cx.listener(|v, _, _, cx| v.copy(cx))))
            .when(short, |b| b.child(Button::ghost("pdf-sel-find").icon("search").label(text("查找")).on_click(cx.listener(|v, _, window, cx| v.open_find(window, cx)))));
        Some(div().absolute().top(px(y)).left(px(x - 300.)).w(px(600.)).flex().justify_center().child(bar).into_any_element())
    }

    pub(super) fn right_click_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, link) = self.menu.clone()?;
        let close = |v: &mut Self, cx: &mut Context<Self>| { v.menu = None; cx.notify(); };
        let row = |id: &'static str, icon: &'static str, label: &'static str| MenuItem::new(id).icon(icon).label(label);
        let url = match &link { Some(Target::Uri(u)) => Some(u.clone()), _ => None };
        let me = cx.entity().downgrade();
        let some = self.sel.is_some_and(|s| !s.is_empty());
        let list = Popover::new("pdf-menu").menu().w(px(crate::design::menu_w::SM)).fit(menu::room(at, Anchor::TopLeft))
            .modal(move |_, cx| { let _ = me.update(cx, close); });
        let thing = self.content.on || self.edit.picked.is_some() && !some;
        let list = if thing { self.thing_menu(at, list, cx) } else { list
            .when_some(link, |p, t| p.child(row("pdf-m-open", "globe", tr("打开链接", "Open link"))
                .on_click(cx.listener(move |v, _, window, cx| { close(v, cx); v.follow(&t, window, cx); }))))
            .when_some(url, |p, u| p.child(row("pdf-m-link", "copy", text("复制链接"))
                .on_click(cx.listener(move |v, _, _, cx| { close(v, cx); cx.write_to_clipboard(ClipboardItem::new_string(u.clone())); }))))
            .when(some, |p| p.child(row("pdf-m-copy", "copy", text("复制")).shortcut("⌘C").on_click(cx.listener(move |v, _, _, cx| { close(v, cx); v.copy(cx); }))))
            .when(self.can_edit(), |p| p.child(MenuItem::new("pdf-m-paste").inset().label(tr("粘贴", "Paste")).shortcut("⌘V").disabled(!self.can_paste(cx)).on_click(cx.listener(move |v, _, window, cx| { close(v, cx); window.focus(&v.focus, cx); v.paste(Some(at), window, cx); }))))
            .child(row("pdf-m-all", "batch", text("全选")).shortcut("⌘A").on_click(cx.listener(move |v, _, _, cx| { close(v, cx); v.select_all(cx); })))
            .child(row("pdf-m-find", "search", text("查找")).shortcut("⌘F").on_click(cx.listener(move |v, _, window, cx| { close(v, cx); v.open_find(window, cx); })))
            .child(MenuSeparator::new())
            .child(row("pdf-m-app", "export", tr("用其他应用打开", "Open in another app")).on_click(cx.listener(move |v, _, _, cx| { close(v, cx); cx.open_with_system(&v.path); }))) };
        Some(deferred(anchored().position(menu::at_pointer(at)).anchor(Anchor::TopLeft).snap_to_window_with_margin(menu::margin())
            .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list))).with_priority(crate::design::layer::DIALOG).into_any_element())
    }

    /// A page with nothing drawn yet, or that can't be.
    pub(super) fn page_notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (vx, vy, _, vh) = self.window_on();
        self.shown.clone().filter_map(|n| {
            let s = self.sheets.all.get(n)?;
            // in the middle of what shows of it
            let (a, b) = ((s.y - vy).max(0.), (s.y + s.h - vy).min(vh));
            let within = || div().absolute().left(px(s.x - vx)).w(px(s.w)).top(px(a)).h(px((b - a).max(0.))).flex().flex_col().items_center().justify_center().gap(px(12.)).overflow_hidden();
            if let Some(e) = self.cache.failed.get(&n) {
                let (say, again) = page_error(e);
                // the sheet is white in the dark too: a gray that reads on it
                return Some(within().child(div().px(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(rgb(0x737373)).child(crate::design::ui_text::ui_para(say)))
                    .when(again, |d| d.child(Button::secondary(("pdf-again", n)).sized(ButtonSize::Sm).label(text("重试"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |v, _, _, cx| { v.cache.failed.remove(&n); cx.notify(); })))).into_any_element())
            }
            self.late.contains(&n).then(|| within().child(Spinner::new(20.).color(rgb(0xa3a3a3).into()).id(("pdf-wait", n))).into_any_element())
        }).collect()
    }

    /// The pane without pages.
    pub(super) fn instead(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let pane = || div().size_full().flex().flex_col().items_center().justify_center().p(px(24.)).gap(px(16.));
        let title = |s: &'static str| div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(s);
        let said = |s: String| div().max_w(px(360.)).text_center().text_size(px(13.)).line_height(px(20.)).text_color(color::muted_foreground()).child(crate::design::ui_text::ui_para(s));
        let head = |icon: &'static str| crate::ui::icon(icon, 28., color::muted_foreground());
        match &self.state {
            State::Opening => pane().when(self.late_open, |d| d.child(Spinner::new(20.))).into_any_element(),
            State::Locked { wrong, busy } => {
                let focused = self.password.read(cx).focus_handle(cx).is_focused(window);
                let empty = self.password.read(cx).text.is_empty();
                let ready = !empty && !*busy;
                let name = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                // the file, locked: a sheet with the lock on its corner
                let mark = div().relative().size(px(56.)).flex().items_center().justify_center().rounded(px(crate::design::R + 6.)).bg(color::card())
                    .child(crate::ui::icon("doc-pdf", 28., color::muted_foreground()))
                    .child(div().absolute().right(px(-6.)).bottom(px(-6.)).size(px(24.)).flex().items_center().justify_center().rounded_full().bg(color::primary())
                        .child(crate::ui::icon("lock", 13., color::primary_foreground())));
                // the way in is in the field, as on a login window: ↩ or the arrow
                let go = div().id("pdf-unlock").flex_none().size(px(24.)).flex().items_center().justify_center().rounded_full()
                    .bg(if ready { color::primary() } else { color::muted() })
                    .when(ready, |d| d.cursor_control().hover(|s| s.opacity(0.9)).on_click(cx.listener(|v, _, _, cx| v.try_password(cx))))
                    .child(if *busy { Spinner::new(14.).into_any_element() } else { crate::ui::icon("arrow-right", 14., if ready { color::primary_foreground() } else { color::muted_foreground() }).into_any_element() })
                    .tip(tr("打开", "Open"), Some("↩"));
                pane().child(mark)
                    .child(div().mt(px(4.)).flex().flex_col().items_center().gap(px(4.)).max_w(px(360.))
                        .child(div().max_w_full().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(name))
                        .child(said(tr("输入密码打开，密码不会保存", "Enter the password to open it. It isn’t saved.").into())))
                    .child(div().mt(px(4.)).w(px(264.)).max_w_full().flex().flex_col().items_center().gap(px(8.))
                        .child(Field::new("pdf-password").w_full().pr(px(5.)).focused(focused).invalid(*wrong).child(div().flex_1().min_w_0().child(self.password.clone())).child(go))
                        // its line is kept, so nothing moves when it comes
                        .child(div().h(px(21.)).when(*wrong, |d| d.child(FieldError::new(tr("密码不对，请再试一次", "That password isn’t right. Try again."))))))
                    .into_any_element()
            }
            State::Failed(f) => {
                let (t, s) = f.said();
                let file = !matches!(f, Failure::Gone);
                pane().child(head("doc-pdf")).child(div().flex().flex_col().items_center().gap(px(4.)).child(title(t)).child(said(s.to_string())))
                    .child(div().flex().flex_wrap().justify_center().gap(px(8.))
                        .when(f.again(), |d| d.child(Button::outline("pdf-retry").label(text("重试")).on_click(cx.listener(|v, _, _, cx| v.open(None, cx)))))
                        .when(file, |d| d.child(Button::outline("pdf-app").label(tr("用其他应用打开", "Open in another app")).on_click(cx.listener(|v, _, _, cx| cx.open_with_system(&v.path))))))
                    .into_any_element()
            }
            State::Open => div().into_any_element(),
        }
    }
}

impl Failure {
    pub(super) fn of(e: Error) -> Self {
        match e {
            Error::Invalid(_) | Error::NoPage(_) => Failure::Broken,
            Error::Encryption(_) => Failure::Encryption,
            Error::TooLarge | Error::TooComplex | Error::OutOfMemory | Error::TimedOut => Failure::TooBig,
            _ => Failure::Other,
        }
    }
    fn again(&self) -> bool { matches!(self, Failure::Other | Failure::Gone | Failure::TooBig) }
    fn said(&self) -> (&'static str, &'static str) {
        match self {
            Failure::Broken => (tr("打不开这个 PDF", "This PDF can’t be opened"), tr("文件不是 PDF，或者损坏得读不出来", "The file isn’t a PDF, or is too damaged to read")),
            Failure::Encryption => (tr("打不开这个 PDF", "This PDF can’t be opened"), tr("它的加密方式这里还不支持", "It is encrypted in a way Quiet doesn’t support yet")),
            Failure::TooBig => (tr("这个 PDF 太大了", "This PDF is too large"), tr("在这里打开会占用太多内存，可以用其他应用打开", "It would take too much memory here. You can open it in another app.")),
            Failure::Gone => (tr("找不到这个文件", "File not found"), tr("文件已移走或删除", "The file was moved or deleted")),
            Failure::Other => (tr("打不开这个 PDF", "This PDF can’t be opened"), tr("读取时出了问题", "Something went wrong while reading it")),
        }
    }
}
