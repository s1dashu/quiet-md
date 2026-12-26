//! What a PDF is changed with, as it looks: the bar of tools over the pages, how the one in hand (or
//! the annotation picked) draws, the card with a comment and its answers, the pad a signature is drawn
//! on, and all of it painted on the pages. What they do is `edit`.

use super::edit::{self, Act, HANDLE, INKS, LIGHTS, Of, Rgb, SIZES, Seen, Style, Tool, WIDTHS};
use super::{PdfView, State};
use super::lift::Kind;
use crate::design::{Button, ButtonGroupSeparator, ButtonSize, Dialog, Field, FieldSize, MenuItem, MenuSeparator, Pointer as _, Popover, Swatch, Textarea, Toolbar, color, menu};
use crate::design::tooltip::{TipExt, TipSide};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::{text, tr};
use gpui::{prelude::FluentBuilder, *};
use quiet_pdf::Rect;
use quiet_pdf::edit::{Look, Mark, Markup, Outline, Pt, Shape, Tick};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Menu { Marks, Stamps, Signs, /// The tools that aren't on the bar, and what is done to the file.
    More, Size, Family, Align, Opacity, Picture }
/// The open submenu of `Menu::More`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum More { Shapes, Stamps, File }
impl More { fn row(self) -> &'static str { match self { More::Shapes => "pdf-more-shapes", More::Stamps => "pdf-more-stamps", More::File => "pdf-more-file" } } }

/// A stretch of the bar's buttons, and the bar over it that says how the one in hand draws.
#[derive(Default)]
pub(super) struct Row { pub items: Vec<AnyElement>, pub look: Option<AnyElement> }
impl ParentElement for Row { fn extend(&mut self, e: impl IntoIterator<Item = AnyElement>) { self.items.extend(e) } }

/// What a file is chosen for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pick { /// Laid over the page, as an annotation.
    Picture, File, /// Part of the page itself (`content`), new or in place of the one picked.
    OnPage, Instead }

/// Where each menu's button is.
pub(super) type Spots = Rc<RefCell<HashMap<Menu, Bounds<Pixels>>>>;

/// The pad a signature is drawn on.
pub(super) struct Signing { pub strokes: Vec<Vec<Pt>>, down: bool, pad: Rc<Cell<Bounds<Pixels>>>, focus: crate::design::DialogFocus }
const PAD: (f32, f32) = (440., 180.);

/// The signatures kept on this device (never in the library, which may be shared).
mod kept {
    use super::Pt;
    fn file() -> std::path::PathBuf { fdl_core::app_dirs::local_data_dir().join("pdf-signatures.json") }
    pub fn all() -> Vec<Vec<Vec<Pt>>> { if cfg!(test) { return vec![] } std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn set(all: &[Vec<Vec<Pt>>]) {
        let Ok(b) = serde_json::to_vec(all) else { return };
        let f = file();
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let tmp = f.with_extension("tmp");
        if let Err(e) = std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, &f)) { log::warn!("pdf signatures: {e}") }
    }
}
/// The most signatures kept.
const SIGNS: usize = 6;

pub(super) fn hsla(c: Rgb) -> Hsla { Rgba { r: c[0], g: c[1], b: c[2], a: 1. }.into() }

/// `D:20261226093012+08'00'` as `12-26 09:30`.
pub(super) fn when(d: &str) -> Option<String> {
    let d = d.strip_prefix("D:").unwrap_or(d);
    let n = |a: usize, b: usize| d.get(a..b).filter(|s| s.bytes().all(|b| b.is_ascii_digit())).and_then(|s| s.parse::<i64>().ok());
    let (y, mo, day) = (n(0, 4)?, n(4, 6).unwrap_or(1), n(6, 8).unwrap_or(1));
    let at = n(8, 10).unwrap_or(0) * 3600 + n(10, 12).unwrap_or(0) * 60 + n(12, 14).unwrap_or(0);
    // days since 1970, by the civil calendar
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let days = y2 * 365 + y2.div_euclid(4) - y2.div_euclid(100) + y2.div_euclid(400) + (153 * m2 + 2) / 5 + day - 1 - 719_468;
    // its own offset: +08'00'
    let east = match d.as_bytes().get(14) { Some(s @ (b'+' | b'-')) => (n(15, 17).unwrap_or(0) * 3600 + n(18, 20).unwrap_or(0) * 60) * if *s == b'-' { -1 } else { 1 }, _ => 0 };
    Some(crate::ui::format_visit(u64::try_from(days * 86_400 + at - east).ok()?))
}

fn stamps() -> [&'static str; 5] { [tr("已批准", "APPROVED"), tr("草稿", "DRAFT"), tr("机密", "CONFIDENTIAL"), tr("已作废", "VOID"), tr("已收到", "RECEIVED")] }

impl PdfView {
    /// The bar's tools: those used most, the others under `⋯`. Always there, so they are found; while the
    /// page's own content, its form or what is to be blacked out is worked on, that one's instead.
    pub(super) fn tools(&self, cx: &mut Context<Self>) -> Option<Row> {
        if !self.can_edit() { return None }
        if self.black.on { return self.black_bar(cx) }
        if self.content.on { return self.content_bar(cx) }
        if self.forms.on { return self.form_bar(cx) }
        let tool = self.edit.tool.as_ref();
        let pick = |id: &'static str, icon: &'static str, editor: bool, tip: &str, t: Tool, cx: &mut Context<Self>| {
            let on = tool == Some(&t);
            let b = Button::ghost(id);
            (if editor { b.editor_icon(icon) } else { b.icon(icon) }).selected(on).tip_label(tip.to_string(), TipSide::Above)
                .on_click(cx.listener(move |v, _, window, cx| { window.focus(&v.focus, cx); v.take_tool(if on { None } else { Some(t.clone()) }, cx) }))
        };
        let drop = |id: &'static str, icon: &'static str, tip: &str, m: Menu, on: bool, cx: &mut Context<Self>| {
            let spots = self.spots.clone();
            Button::ghost(id).icon(icon).selected(on || self.edit.menu == Some(m)).has_popup().tip_label(tip.to_string(), TipSide::Above)
                .child(canvas(move |b, _, _| { spots.borrow_mut().insert(m, b); }, |_, _, _, _| {}).absolute().inset_0())
                .on_click(cx.listener(move |v, _, _, cx| { v.forms.sign = None; v.edit.sub = None; v.edit.menu = if v.edit.menu == Some(m) { None } else { Some(m) }; cx.notify() }))
        };
        let marks = match tool { Some(Tool::Mark(Markup::Underline)) => "underline", Some(Tool::Mark(Markup::StrikeOut)) => "strikethrough", Some(Tool::Marker) => "pdf-marker", _ => "pdf-highlight" };
        // one in hand that isn't on the bar shows where it is
        let hidden = match tool {
            Some(Tool::Box(Outline::Rectangle)) => Some("shape-square"), Some(Tool::Box(Outline::Oval)) => Some("shape-circle"),
            Some(Tool::Line { arrow: false }) => Some("shape-line"), Some(Tool::Line { arrow: true }) => Some("excalidraw/arrow"),
            Some(Tool::Callout) => Some("pdf-callout"), Some(Tool::Tick(Tick::Check)) => Some("check"), Some(Tool::Tick(Tick::Cross)) => Some("x"), Some(Tool::Tick(Tick::Dot)) => Some("circle-filled"),
            Some(Tool::Eraser) => Some("eraser"), Some(Tool::Stamp(_)) => Some("pdf-stamp"), Some(Tool::Picture | Tool::File) => Some("excalidraw/image"),
            _ => None,
        };
        let undo = |id: &'static str, icon: &'static str, tip: &str, keys: &str, back: bool, n: usize, cx: &mut Context<Self>| Button::ghost(id).icon(icon).disabled(n == 0)
            .tip_label(crate::design::tooltip::doc_tip(tip, Some(keys), None), TipSide::Above).on_click(cx.listener(move |v, _, _, cx| v.step_edit(back, cx)));
        let mut row = Row::default()
            .child(drop("pdf-t-mark", marks, tr("标记文字", "Mark text"), Menu::Marks, matches!(tool, Some(Tool::Mark(_) | Tool::Marker)), cx).icon_end("chevron-down"))
            .child(pick("pdf-t-note", "sticky-note", false, tr("便签", "Note"), Tool::Note, cx))
            .child(pick("pdf-t-text", "type", true, tr("文本框", "Text box"), Tool::Text, cx))
            .child(pick("pdf-t-pen", "pen-line", false, tr("画笔", "Pen"), Tool::Pen, cx))
            .child(drop("pdf-t-sign", "pdf-sign", tr("签名", "Signature"), Menu::Signs, matches!(tool, Some(Tool::Sign(_))), cx).icon_end("chevron-down"))
            .child(Button::ghost("pdf-t-content").icon("pdf-content").tip_label(tr("编辑原有的文字和图片", "Edit the page’s own text and pictures").into(), TipSide::Above).on_click(cx.listener(|v, _, window, cx| { window.focus(&v.focus, cx); v.edit_content(true, cx) })))
            .child(drop("pdf-t-more", hidden.unwrap_or("ellipsis"), tr("更多工具", "More tools"), Menu::More, hidden.is_some(), cx))
            .child(ButtonGroupSeparator::new().my(px(6.)))
            .child(undo("pdf-t-undo", "arrow-undo", text("撤销"), "⌘ + Z", true, self.edit.undo + self.wet().is_some() as usize, cx))
            .child(undo("pdf-t-redo", "arrow-redo", text("重做"), "⌘ + Shift + Z", false, self.edit.redo, cx));
        row.look = tool.and_then(|t| t.style()).filter(|_| self.edit.picked.is_none()).map(|s| {
            let (l, size) = edit::look(s);
            let line = matches!(s, Style::Pen | Style::Shape) && !matches!(tool, Some(Tool::Tick(_)));
            self.look_bar("pdf-look", s, l.color, line.then_some(l.width), (s == Style::Shape && matches!(tool, Some(Tool::Box(_)))).then_some(l.fill), (s == Style::Words).then_some(size), vec![], cx).into_any_element()
        });
        Some(row)
    }

    /// Colours, and what else a kind of thing has: a line's width, a ground, the size of its words.
    #[allow(clippy::too_many_arguments)]
    fn look_bar(&self, id: &'static str, s: Style, now: Rgb, width: Option<f32>, fill: Option<Option<Rgb>>, size: Option<f32>, more: Vec<AnyElement>, cx: &mut Context<Self>) -> Toolbar {
        let colors: &[Rgb] = if s == Style::Light { &LIGHTS } else { &INKS };
        let same = |a: Rgb, b: Rgb| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        let mut bar = Toolbar::new(id).occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (i, c) in colors.iter().copied().enumerate() {
            bar = bar.child(div().h(px(32.)).px(px(3.)).flex().items_center().child(Swatch::new((id, i), hsla(c)).sized(20.).selected(same(c, now)).cursor_control()
                .on_click(cx.listener(move |v, _, _, cx| v.restyle(Some(c), None, None, None, cx)))));
        }
        if let Some(w) = width {
            bar = bar.child(ButtonGroupSeparator::new().my(px(6.)));
            for (i, v) in WIDTHS.into_iter().enumerate() {
                bar = bar.child(Button::ghost((id, 20 + i)).selected((w - v).abs() < 0.01).tip_label([tr("细", "Thin"), tr("中", "Medium"), tr("粗", "Thick")][i].into(), TipSide::Below)
                    .child(div().w(px(14.)).h(px([1.5, 3., 5.][i])).rounded_full().bg(color::foreground())).on_click(cx.listener(move |me, _, _, cx| me.restyle(None, Some(v), None, None, cx))));
            }
        }
        if let Some(f) = fill {
            // the ground follows the line's colour, thinned: one choice, not a second palette
            let thin = now.map(|v| 0.85 + v * 0.15);
            bar = bar.child(ButtonGroupSeparator::new().my(px(6.))).child(Button::ghost((id, 30usize)).selected(f.is_some()).label(tr("填充", "Fill"))
                .on_click(cx.listener(move |v, _, _, cx| v.restyle(None, None, Some(if f.is_some() { None } else { Some(thin) }), None, cx))));
        }
        if let Some(z) = size {
            let spots = self.spots.clone();
            bar = bar.child(ButtonGroupSeparator::new().my(px(6.))).child(Button::ghost((id, 40usize)).label(format!("{}", z.round())).icon_end("chevron-down").selected(self.edit.menu == Some(Menu::Size)).has_popup()
                .child(canvas(move |b, _, _| { spots.borrow_mut().insert(Menu::Size, b); }, |_, _, _, _| {}).absolute().inset_0())
                .on_click(cx.listener(|v, _, _, cx| { v.edit.menu = if v.edit.menu == Some(Menu::Size) { None } else { Some(Menu::Size) }; cx.notify() })));
        }
        if !more.is_empty() { bar = bar.child(ButtonGroupSeparator::new().my(px(6.))).children(more) }
        bar
    }

    /// By what is picked: how it looks, its words, and taking it away.
    pub(super) fn picked_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.edit.act.is_some() || self.edit.words.is_some() || self.edit.card.is_some() && !self.notes_shown() || self.menu.is_some() || self.drag.is_some() || self.moving != super::Moving::Still { return None }
        if self.content.on { return None }
        let m = self.mark(self.edit.picked?)?;
        let many = self.several().and_then(|(_, all)| super::clip::around(&all));
        let r = many.unwrap_or(m.rect);
        let s = self.sheets.all.get(m.page)?;
        let (vx, vy, vw, vh) = self.window_on();
        let (top, bottom) = (s.y + r.y0 * s.k - vy, s.y + r.y1 * s.k - vy);
        if bottom < 0. || top > vh { return None }
        let h = crate::design::toolbar::TOOLBAR_H;
        let clear = 8.;
        let y = if top >= h + 12. + clear { top - h - 12. } else { (bottom + 12.).min(vh - h - 72.).max(clear) };
        let x = (s.x + (r.x0 + r.x1) / 2. * s.k - vx).clamp(200_f32.min(vw / 2.), (vw - 200.).max(vw / 2.));
        let at = (m.page, m.index);
        let tool = |id: &'static str, icon: &'static str, editor: bool, tip: &str| { let b = Button::ghost(id); (if editor { b.editor_icon(icon) } else { b.icon(icon) }).tip_label(tip.to_string(), TipSide::Above) };
        let mut more = vec![];
        let callout = m.kind == "FreeText" && !m.points.is_empty();
        if m.kind != "FreeText" || callout { more.push(tool("pdf-p-note", "comment", true, if m.text.is_some() { tr("查看批注", "Show comment") } else { tr("写批注", "Add a comment") }).on_click(cx.listener(move |v, _, window, cx| v.open_card(Of::Mark(at), window, cx))).into_any_element()) }
        if m.kind == "FileAttachment" { more.push(tool("pdf-p-save", "export", false, tr("把附件另存出来", "Save the attached file")).on_click(cx.listener(move |v, _, _, cx| v.save_attached(at, cx))).into_any_element()) }
        more.push(tool("pdf-p-delete", "bin", false, text("删除")).on_click(cx.listener(|v, _, _, cx| { v.remove_picked(cx); })).into_any_element());
        let bar = match edit::style_of(m).filter(|_| m.restylable && !m.locked) {
            _ if many.is_some() => self.several_bar(cx),
            Some(st) => {
                let line = matches!(m.kind.as_str(), "Ink" | "Square" | "Circle" | "Line");
                self.look_bar("pdf-picked", st, m.color.unwrap_or(INKS[0]), line.then_some(m.width.unwrap_or(1.)), matches!(m.kind.as_str(), "Square" | "Circle").then_some(m.fill), (m.kind == "FreeText").then_some(m.size.unwrap_or(12.)), more, cx)
            }
            None => Toolbar::new("pdf-picked").occlude().cursor(CursorStyle::Arrow).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(more),
        };
        Some(div().absolute().top(px(y)).left(px(x - 300.)).w(px(600.)).flex().justify_center().child(bar).into_any_element())
    }

    /// The menu a button of the bar opened.
    pub(super) fn tool_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.edit.menu?;
        let at = match self.forms.sign.filter(|_| m == Menu::Signs) { Some((page, r)) => self.in_window(page, &r)?, None => *self.spots.borrow().get(&m)? };
        let me = cx.entity().downgrade();
        let tool = self.edit.tool.clone();
        let row = |id: usize, icon: &'static str, label: &str, t: Tool, cx: &mut Context<Self>| tool_row(id, icon, label, t, tool.as_ref(), cx);
        let list = Popover::new("pdf-tool-menu").menu().modal(move |_, cx| { let _ = me.update(cx, |v, cx| { v.edit.menu = None; cx.notify() }); });
        let (list, rows, seps) = match m {
            _ if self.content.on => self.content_menu(m, list, cx),
            Menu::Family | Menu::Align | Menu::Opacity | Menu::Picture => return None,
            Menu::Marks => (list.w(px(crate::design::menu_w::SM))
                .child(row(0, "pdf-highlight", tr("高亮", "Highlight"), Tool::Mark(Markup::Highlight), cx))
                .child(row(1, "underline", tr("下划线", "Underline"), Tool::Mark(Markup::Underline), cx))
                .child(row(2, "strikethrough", tr("删除线", "Strikethrough"), Tool::Mark(Markup::StrikeOut), cx))
                .child(MenuSeparator::new())
                .child(row(3, "pdf-marker", tr("荧光笔", "Freehand highlighter"), Tool::Marker, cx)), 4, 1),
            // a stamp's own words, typed
            Menu::Stamps => {
                let f = self.stamp_words.as_ref().map(|(f, _)| f.clone())?;
                (list.w(px(crate::design::menu_w::SM)).child(div().px(px(4.)).py(px(2.)).child(Field::new("pdf-stamp-own").sized(FieldSize::Sm).focused(f.read(cx).focus_handle(cx).is_focused(window)).w_full().child(f))), 1, 0)
            }
            Menu::Signs => {
                let all = kept::all();
                let n = all.len();
                let mut list = list.w(px(200.));
                for (i, s) in all.into_iter().enumerate() {
                    let (t, shown) = (Tool::Sign(s.clone()), s);
                    list = list.child(div().id(("pdf-sign", i)).group("pdf-sign").relative().h(px(56.)).mx(px(4.)).rounded(px(crate::design::R - 2.)).bg(gpui::white()).border_1().border_color(color::border()).mb(px(4.)).cursor_control()
                        .hover(|s| s.border_color(color::ring()))
                        .child(canvas(|_, _, _| {}, move |b, _, window, _| signature(&shown, b, 10., window)).absolute().inset_0())
                        .child(div().absolute().top(px(4.)).right(px(4.)).opacity(0.).group_hover("pdf-sign", |s| s.opacity(1.)).child(Button::secondary(("pdf-sign-x", i)).sized(ButtonSize::Xs).icon("bin")
                            .on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); let mut all = kept::all(); if i < all.len() { all.remove(i); kept::set(&all) } cx.notify() }))))
                        .on_click(cx.listener(move |v, _, window, cx| { window.focus(&v.focus, cx); v.take_tool(Some(t.clone()), cx) })))
                }
                let list = list.when(n > 0, |l| l.child(MenuSeparator::new()))
                    .child(MenuItem::new("pdf-sign-new").icon("pen-line").label(tr("手写签名", "Draw a signature")).on_click(cx.listener(|v, _, window, cx| v.start_signing(window, cx))))
                    .child(MenuItem::new("pdf-sign-image").icon("excalidraw/image").label(tr("用图片签名", "Use a picture")).on_click(cx.listener(|v, _, _, cx| v.pick_file(Pick::Picture, cx))));
                (list, 2 + 2 * n, (n > 0) as usize)
            }
            Menu::More => {
                let open = self.edit.sub;
                let me = cx.entity().downgrade();
                let rest = |to: Option<More>| { let me = me.clone(); crate::design::sub_hover(move |on: &bool, _: &mut Window, cx: &mut App| if *on { let _ = me.update(cx, |v, cx| if v.edit.sub != to { v.edit.sub = to; cx.notify() }); }) };
                let more = |k: More, icon: &'static str, label: &str, cx: &mut Context<Self>| MenuItem::new(k.row()).icon(icon).label(label.to_string()).submenu(true).open(open == Some(k)).child(crate::design::record_row(k.row()))
                    .on_hover(rest(Some(k))).on_click(cx.listener(move |v, _, _, cx| { v.edit.sub = Some(k); cx.notify() }));
                (list.w(px(crate::design::menu_w::SM))
                    .child(more(More::Shapes, "shape-square", tr("形状", "Shapes"), cx))
                    .child(more(More::Stamps, "pdf-stamp", tr("图章", "Stamp"), cx))
                    .child(row(20, "eraser", tr("橡皮", "Eraser"), Tool::Eraser, cx).on_hover(rest(None)))
                    .child(MenuItem::new("pdf-add-image").icon("excalidraw/image").label(tr("插入图片", "Insert a picture")).on_hover(rest(None)).on_click(cx.listener(|v, _, _, cx| v.pick_file(Pick::Picture, cx))))
                    .child(MenuItem::new("pdf-add-file").editor_icon("paperclip").label(tr("插入附件", "Attach a file")).on_hover(rest(None)).on_click(cx.listener(|v, _, _, cx| v.pick_file(Pick::File, cx))))
                    .child(MenuSeparator::new())
                    .child(super::side::act_row("pdf-s-black", "pdf-blackout", tr("涂黑", "Black out"), |v, _, cx| v.black_out(true, cx), cx).on_hover(rest(None)))
                    .child(super::side::act_row("pdf-s-form", "ft-check", tr("编辑表单", "Edit form"), |v, _, cx| v.make_form(true, cx), cx).on_hover(rest(None)))
                    .child(MenuSeparator::new())
                    .child(more(More::File, "doc-pdf", tr("页面和文件", "Pages and file"), cx)), 8, 2)
            }
            Menu::Size => {
                let now = self.edit.picked.and_then(|at| self.mark(at)).and_then(|m| m.size).unwrap_or(edit::look(Style::Words).1);
                (list.w(px(crate::design::menu_w::SM)).children(SIZES.iter().enumerate().map(|(i, z)| MenuItem::new(("pdf-words-size", i)).label(format!("{z}")).checked((now - z).abs() < 0.1)
                    .on_click(cx.listener(move |v, _, _, cx| { v.edit.menu = None; v.restyle(None, None, None, Some(*z), cx) })))), SIZES.len(), 0)
            }
        };
        let h = 2. * menu::PAD + rows as f32 * menu::ROW_H + seps as f32 * menu::SEP_H;
        let (p, corner) = menu::hang(at, menu::Align::Start, Some(h));
        Some(deferred(anchored().position(p).anchor(corner).snap_to_window_with_margin(menu::margin())
            .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list.fit(menu::room(p, corner))))).with_priority(crate::design::layer::MENU).into_any_element())
    }

    /// The submenu of the row open under `⋯`.
    pub(super) fn tool_submenu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let k = self.edit.sub.filter(|_| self.edit.menu == Some(Menu::More))?;
        let at = crate::design::painted_row(k.row())?;
        let tool = self.edit.tool.clone();
        let row = |id: usize, icon: &'static str, label: &str, t: Tool, cx: &mut Context<Self>| tool_row(id, icon, label, t, tool.as_ref(), cx);
        let list = Popover::new("pdf-more-sub").menu().submenu().w(px(crate::design::menu_w::SM));
        let list = match k {
            More::Shapes => list
                .child(row(0, "shape-square", tr("矩形", "Rectangle"), Tool::Box(Outline::Rectangle), cx))
                .child(row(1, "shape-circle", tr("椭圆", "Oval"), Tool::Box(Outline::Oval), cx))
                .child(row(2, "shape-line", tr("直线", "Line"), Tool::Line { arrow: false }, cx))
                .child(row(3, "excalidraw/arrow", tr("箭头", "Arrow"), Tool::Line { arrow: true }, cx))
                .child(row(4, "pdf-callout", tr("引线标注", "Callout"), Tool::Callout, cx))
                .child(MenuSeparator::new())
                .child(row(5, "check", tr("对勾", "Check mark"), Tool::Tick(Tick::Check), cx))
                .child(row(6, "x", tr("叉", "Cross"), Tool::Tick(Tick::Cross), cx))
                .child(row(7, "circle-filled", tr("圆点", "Dot"), Tool::Tick(Tick::Dot), cx)),
            More::Stamps => stamps().into_iter().enumerate().fold(list, |l, (i, s)| l.child(row(i, "pdf-stamp", s, Tool::Stamp(s.into()), cx)))
                .child(MenuSeparator::new())
                .child(MenuItem::new("pdf-stamp-other").icon("plus").label(tr("自定义文字", "Custom text")).on_click(cx.listener(|v, _, window, cx| v.own_stamp(window, cx)))),
            More::File => super::side::file_rows(list, cx),
        };
        Some(deferred(crate::design::beside_row(at, false).child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(list))).with_priority(crate::design::layer::MENU).into_any_element())
    }

    fn own_stamp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let f = cx.new(|cx| { let mut f = TextField::new(tr("图章文字", "Stamp text"), cx); f.max_len = Some(40); f });
        let sub = cx.subscribe_in(&f, window, |v, f, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => {
                let t = f.read(cx).text.trim().to_string();
                v.stamp_words = None;
                window.focus(&v.focus, cx);
                if !t.is_empty() { v.take_tool(Some(Tool::Stamp(t)), cx) } else { v.edit.menu = None; cx.notify() }
            }
            TextFieldEvent::Cancel => { v.stamp_words = None; v.edit.menu = None; window.focus(&v.focus, cx); cx.notify() }
            _ => cx.notify(),
        });
        window.focus(&f.focus_handle(cx), cx);
        self.stamp_words = Some((f, sub));
        // in the menu's place
        let at = self.spots.borrow().get(&Menu::More).copied();
        if let Some(at) = at { self.spots.borrow_mut().insert(Menu::Stamps, at); }
        (self.edit.menu, self.edit.sub) = (Some(Menu::Stamps), None);
        cx.notify();
    }

    /// A picture, or any file, to put on a page: chosen, then a click says where.
    pub(super) fn pick_file(&mut self, to: Pick, cx: &mut Context<Self>) {
        let picture = to != Pick::File;
        self.edit.menu = None;
        let picked = crate::devtools::take_pick();
        let extensions = picture.then(|| ["png", "jpg", "jpeg"].map(SharedString::from).to_vec());
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(tr("选择", "Choose").into()), extensions }));
        cx.spawn(async move |this, cx| {
            let Some(p) = (match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked }).and_then(|p| p.into_iter().next()) else { return };
            let read = cx.background_executor().spawn(async move {
                // an attachment is kept in the file whole: past this it is a mistake
                if std::fs::metadata(&p).ok()?.len() > 200 << 20 { return None }
                let b = std::fs::read(&p).ok()?;
                let name = p.file_name()?.to_string_lossy().into_owned();
                if picture { edit::Carried::read(b, name) } else { Some(edit::Carried { bytes: Arc::new(b), name, tall: 1., im: None }) }
            }).await;
            let _ = this.update(cx, |v, cx| match read {
                Some(c) if to == Pick::OnPage => { (v.content.tool, v.content.picked, v.content.crop) = (Some(super::content::New::Picture(c.bytes, c.tall, c.im)), None, None); cx.notify() }
                Some(c) if to == Pick::Instead => v.replace_picture(c, cx),
                Some(r) => { v.take_tool(Some(if picture { Tool::Picture } else { Tool::File }), cx); v.edit.carry = Some(r); cx.notify() }
                None => v.say(tr("这个文件读不出来，或者太大了", "This file can’t be read, or is too large"), cx),
            });
        }).detach();
        cx.notify();
    }

    // ---- a signature drawn

    fn start_signing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.menu = None;
        let mut focus = crate::design::DialogFocus::new(cx);
        focus.sync(true, window, cx);
        self.edit.signing = Some(Signing { strokes: vec![], down: false, pad: Default::default(), focus });
        cx.notify();
    }

    fn end_signing(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut s) = self.edit.signing.take() else { return };
        s.focus.sync(false, window, cx);
        window.focus(&self.focus, cx);
        cx.notify();
        if !keep { return }
        // cut to the ink, in a unit of its own width
        let all: Vec<Pt> = s.strokes.iter().flatten().copied().collect();
        let (x0, y0, x1) = all.iter().fold((f32::MAX, f32::MAX, f32::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0)));
        if x1 - x0 < 8. { return }
        let strokes: Vec<Vec<Pt>> = s.strokes.iter().map(|l| l.iter().map(|p| ((p.0 - x0) / (x1 - x0), (p.1 - y0) / (x1 - x0))).collect()).collect();
        let mut kept = kept::all();
        kept.insert(0, strokes.clone());
        kept.truncate(SIGNS);
        kept::set(&kept);
        self.take_tool(Some(Tool::Sign(strokes)), cx);
    }

    pub(super) fn signing_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.edit.signing.as_ref()?;
        let (strokes, pad, ready) = (s.strokes.clone(), s.pad.clone(), !s.strokes.is_empty());
        let at = |s: &Signing, p: Point<Pixels>| { let q = p - s.pad.get().origin; (f32::from(q.x).clamp(0., PAD.0), f32::from(q.y).clamp(0., PAD.1)) };
        let area = div().id("pdf-pad").relative().w(px(PAD.0)).max_w_full().h(px(PAD.1)).rounded(px(crate::design::R)).bg(gpui::white()).border_1().border_color(color::border()).cursor(CursorStyle::Crosshair)
            .child(div().absolute().left(px(32.)).right(px(32.)).bottom(px(44.)).h(px(1.)).bg(rgb(0xe5e5e5)))
            .child(canvas(move |b, _, _| pad.set(b), move |b, _, window, _| ink(&strokes, |p| b.origin + point(px(p.0), px(p.1)), 2.5, hsla(INKS[0]), window)).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &MouseDownEvent, _, cx| if let Some(s) = &mut v.edit.signing { let p = at(s, ev.position); s.strokes.push(vec![p]); s.down = true; cx.notify() }))
            .on_mouse_move(cx.listener(move |v, ev: &MouseMoveEvent, _, cx| if let Some(s) = &mut v.edit.signing && s.down {
                if ev.pressed_button != Some(MouseButton::Left) { s.down = false; return }
                let p = at(s, ev.position);
                if let Some(l) = s.strokes.last_mut() && l.last().is_none_or(|q| (q.0 - p.0).hypot(q.1 - p.1) > 1.) { l.push(p); cx.notify() }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| if let Some(s) = &mut v.edit.signing { s.down = false }));
        let me = cx.entity().downgrade();
        let dialog = Dialog::new("pdf-signing").title(tr("手写签名", "Draw a signature")).description(tr("用鼠标或触控板写下签名。签名只保存在这台设备上。", "Sign with the mouse or trackpad. Signatures are kept on this device only."))
            .w(px(PAD.0 + 48.)).max_w_full()
            .keys(&s.focus, move |window, cx| { let _ = me.update(cx, |v, cx| v.end_signing(false, window, cx)); }, None::<fn(&mut Window, &mut App)>)
            .closable(cx.listener(|v, _, window, cx| v.end_signing(false, window, cx)))
            .child(area)
            .footer(crate::design::dialog::footer_buttons(window, false, [
                Button::outline("pdf-sign-clear").label(tr("重写", "Clear")).disabled(!ready).on_click(cx.listener(|v, _, _, cx| { if let Some(s) = &mut v.edit.signing { s.strokes.clear() } cx.notify() })).into_any_element(),
                Button::primary("pdf-sign-done").label(tr("完成", "Done")).disabled(!ready).on_click(cx.listener(|v, _, window, cx| v.end_signing(true, window, cx))).into_any_element(),
            ]));
        Some(crate::design::dialog::scrim().child(dialog).into_any_element())
    }

    // ---- a comment

    pub(super) fn in_window(&self, page: usize, r: &Rect) -> Option<Bounds<Pixels>> { self.in_pane(page, r).map(|b| b + self.area.get().origin) }
    /// Where a rectangle of a page is in the pane.
    pub(super) fn in_pane(&self, page: usize, r: &Rect) -> Option<Bounds<Pixels>> {
        let s = self.sheets.all.get(page)?;
        let (vx, vy, ..) = self.window_on();
        Some(Bounds::new(point(px(s.x + r.x0 * s.k - vx), px(s.y + r.y0 * s.k - vy)), size(px((r.x1 - r.x0) * s.k), px((r.y1 - r.y0) * s.k))))
    }

    pub(super) fn card_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        const W: f32 = 280.;
        // beside the pages, with the others (`notes`)
        if self.notes_shown() { return None }
        let c = self.edit.card.as_ref()?;
        let (page, r) = match c.of { Of::New(n, p) => (n, Rect { x0: p.0, y0: p.1, x1: p.0 + 20., y1: p.1 + 20. }), Of::Mark(at) => (at.0, self.mark(at)?.rect) };
        let b = self.in_pane(page, &r)?;
        let (_, _, vw, vh) = self.window_on();
        if b.bottom() < px(0.) || b.top() > px(vh) { return None }
        let (l, r, t) = (f32::from(b.left()), f32::from(b.right()), f32::from(b.top()));
        let x = if r + 12. + W <= vw - 8. { r + 12. } else if l - 12. - W >= 8. { l - 12. - W } else { ((l + r - W) / 2.).clamp(8., (vw - W - 8.).max(8.)) };
        let y = t.clamp(8., (vh - 240.).max(8.));
        let mut talk: Vec<AnyElement> = vec![];
        if let Of::Mark(at) = c.of && let Some(all) = &self.edit.marks {
            if let Some(m) = self.mark(at).filter(|m| m.text.is_some() && !c.again) { talk.push(self.said(m, true, cx)) }
            for m in all.iter().filter(|m| m.reply_to.is_some_and(|to| thread(all, to) == at)) { talk.push(self.said(m, false, cx)) }
        }
        let focused = c.field.read(cx).focus_handle(cx).is_focused(window);
        let empty = c.field.read(cx).text.trim().is_empty();
        Some(div().absolute().left(px(x)).top(px(y)).child(Popover::new("pdf-card").still().occlude().w(px(W)).p(px(12.)).flex().flex_col().gap(px(10.)).cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!talk.is_empty(), |d| d.child(div().id("pdf-talk").flex().flex_col().gap(px(8.)).max_h(px(240.)).overflow_y_scroll().children(talk)))
            .child(Textarea::new("pdf-card-field").focused(focused).min_h(px(34.)).child(c.field.clone()))
            .when(!empty, |d| d.child(div().flex().justify_end().child(Button::primary("pdf-card-send").sized(ButtonSize::Sm).label(if c.again { text("保存") } else { text("发送") })
                .on_click(cx.listener(|v, _, window, cx| v.send_card(window, cx)))))))
            .into_any_element())
    }

    /// The words being typed, where they will be.
    pub(super) fn words_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.edit.words.as_ref().and_then(|w| self.words_box(w, true, cx))
    }
    /// The words typed and not on the page yet.
    pub(super) fn worded(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all: Vec<_> = self.edit.ghosts.iter().filter_map(|g| if let Seen::Worded(w) = &g.what { Some(w.clone()) } else { None }).collect();
        all.iter().filter_map(|w| self.words_box(w, false, cx)).collect()
    }
    fn words_box(&self, w: &edit::Words, live: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let k = self.sheets.all.get(w.page)?.k;
        let b = self.in_pane(w.page, &w.rect)?;
        // as the file has it: 2 points in, lines 1.2 apart
        w.field.update(cx, |f, _| (f.size, f.line_height, f.color, f.caret_color, f.hide_caret, f.metrics) = (w.size * k, w.size * k * 1.2, hsla(w.look.color), Some(hsla(w.look.color)), !live, Some((w.size * k * 0.9, w.size * k * 0.3))));
        Some(div().absolute().left(b.left()).top(b.top()).w(b.size.width).min_h(px((w.size * 1.2 + 4.) * k)).p(px(2. * k))
            .when(w.at.is_some(), |d| d.bg(gpui::white())).border_1().border_color(if live { color::ring() } else { gpui::transparent_black() }).m(px(-1.))
            .when(live, |d| d.occlude().cursor(CursorStyle::IBeam).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())).child(w.field.clone()).into_any_element())
    }

    /// The pointer over the pages, with a tool or over something picked.
    pub(super) fn edit_cursor(&self) -> Option<CursorStyle> {
        match &self.edit.act {
            Some(Act::Size { side, .. }) => return Some(side_cursor(*side)),
            Some(Act::Move { .. }) => return Some(CursorStyle::ClosedHand),
            Some(Act::End { .. }) => return Some(CursorStyle::Crosshair),
            _ => {}
        }
        match &self.edit.tool {
            Some(Tool::Mark(_)) => return Some(CursorStyle::IBeam),
            Some(_) => return Some(CursorStyle::Crosshair),
            None => {}
        }
        match self.edit.over { Over::Handle(edit::Handle::Side(s)) => Some(side_cursor(s)), Over::Handle(edit::Handle::End(_)) => Some(CursorStyle::Crosshair), Over::Mark => Some(CursorStyle::PointingHand), Over::None => None }
    }

    /// The pointer moved with no button down.
    pub(super) fn edit_hover(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Open) { return }
        let over = if self.edit.tool.is_some() { Over::None }
            else if let Some((_, h)) = self.handle_at(p) { Over::Handle(h) }
            else if self.mark_at(p).is_some_and(|m| !edit::is_markup(m)) { Over::Mark } else { Over::None };
        // what will be put down follows the pointer
        let carried = matches!(self.edit.tool, Some(Tool::Sign(_) | Tool::Stamp(_) | Tool::Picture | Tool::Eraser | Tool::Tick(_) | Tool::Note | Tool::File));
        let at = if carried { self.on_page(p).map(|(n, x, y)| (n, (x, y))) } else { None };
        if over != self.edit.over || at != self.edit.pointer { (self.edit.over, self.edit.pointer) = (over, at); cx.notify() }
    }

    /// What is held has left the place it was taken from.
    fn dragging(&self, n: usize) -> bool {
        match &self.edit.act {
            Some(Act::Move { at, by, .. }) => at.0 == n && *by != (0., 0.),
            Some(Act::Size { at, .. } | Act::End { at, .. }) => at.0 == n,
            _ => self.content_moved(n).is_some() || self.field_carried(n).is_some(),
        }
    }

    /// What of the changes goes over page `n`, whose scale is `k`.
    pub(super) fn overlay(&self, n: usize) -> Vec<Seen> {
        // what is in the hand again isn't where it was put as well
        let hand = self.in_hand().map(|l| l.id);
        let mut out: Vec<Seen> = self.edit.ghosts.iter().filter(|g| g.page == n && !matches!(&g.what, Seen::Lifted { it, .. } if Some(it.id) == hand && self.dragging(n))).map(|g| g.what.clone()).collect();
        out.extend(self.content_moved(n));
        out.extend(self.field_carried(n));
        if let Some((p, s, l)) = self.wet() && p == n { out.push(Seen::New(s, l)) }
        match &self.edit.act {
            Some(Act::Stroke { page, pts }) if *page == n => {
                let pen = self.edit.tool == Some(Tool::Pen);
                let mut l = edit::look(if pen { Style::Pen } else { Style::Light }).0;
                if !pen { l.opacity = 0.5 }
                out.push(Seen::New(if pen { Shape::Ink(vec![pts.clone()]) } else { Shape::Marker(vec![pts.clone()]) }, l));
            }
            Some(Act::Draw { page, from, to }) if *page == n => {
                let l = edit::look(Style::Shape).0;
                match &self.edit.tool {
                    Some(Tool::Box(o)) => out.push(Seen::New(Shape::Box(*o, edit::boxed(*from, *to)), l)),
                    Some(Tool::Line { arrow }) => out.push(Seen::New(Shape::Line { from: *from, to: *to, arrow: *arrow }, l)),
                    Some(Tool::Callout) => out.push(Seen::New(Shape::Line { from: *to, to: *from, arrow: true }, Look { width: 1., ..edit::look(Style::Words).0 })),
                    Some(Tool::Text) => out.push(Seen::New(Shape::Box(Outline::Rectangle, edit::boxed(*from, *to)), Look { color: INKS[5], width: 1., ..Look::default() })),
                    _ => {}
                }
            }
            Some(Act::Erase { page, path }) if *page == n => out.push(Seen::New(Shape::Marker(vec![path.clone()]), Look { color: [0.5; 3], width: 14. / self.sheets.all.get(n).map_or(1., |s| s.k), opacity: 0.25, fill: None })),
            Some(Act::Move { by, .. }) if let Some((page, all)) = self.several() => if let Some(r) = super::clip::around(&all) && page == n && *by != (0., 0.) { out.extend(self.carried(n, Kind::Group, r, super::lift::shifted(&r, *by))) },
            Some(Act::Move { at, by, .. }) if at.0 == n => if let Some(r) = self.mark(*at).map(|m| m.rect) && *by != (0., 0.) { out.extend(self.carried(n, Kind::Mark, r, super::lift::shifted(&r, *by))) },
            Some(Act::Size { at, to, .. }) if at.0 == n => if let Some(r) = self.mark(*at).map(|m| m.rect) { out.extend(self.trying(n).map(|t| Seen::Sheet(t.piece.clone())).or_else(|| self.carried(n, Kind::Mark, r, *to))) },
            Some(Act::End { at, points, .. }) if at.0 == n && self.mark(*at).is_some_and(|m| m.points != *points) => out.extend(self.trying(n).map(|t| Seen::Sheet(t.piece.clone())).or_else(|| self.line_seen(*at, points).map(|s| s.1))),
            _ => {}
        }
        if let Some((p, at)) = self.edit.pointer && p == n && self.edit.act.is_none() && let Some(s) = self.put_seen(n, at) { out.push(s) }
        else if let Some((p, at)) = self.edit.pointer && p == n && self.edit.act.is_none() {
            let thin = |l: Look| Look { opacity: 0.45, ..l };
            match &self.edit.tool {
                Some(Tool::Sign(s)) => out.push(Seen::New(Shape::Signature(edit::placed(s, at, edit::SIGN_W)), thin(edit::look(Style::Sign).0))),
                Some(Tool::Stamp(w)) => { let half = edit::STAMP_H * (0.4 + w.chars().map(|c| if c.is_ascii() { 0.2 } else { 0.28 }).sum::<f32>()); out.push(Seen::New(Shape::Box(Outline::Rectangle, Rect { x0: at.0 - half, y0: at.1 - edit::STAMP_H / 2., x1: at.0 + half, y1: at.1 + edit::STAMP_H / 2. }), thin(edit::look(Style::Stamp).0))) }
                Some(Tool::Picture) => if let Some(c) = &self.edit.carry { let at = self.picture_box(n, at, c.tall); if let Some(im) = &c.im { out.push(Seen::Sheet(super::lift::Piece { at, im: im.clone() })) } else { out.push(Seen::New(Shape::Box(Outline::Rectangle, at), Look { color: INKS[5], width: 1., fill: Some(INKS[5]), opacity: 0.25 })) } },
                Some(Tool::Eraser) => { let r = 7. / self.sheets.all.get(n).map_or(1., |s| s.k); out.push(Seen::New(Shape::Box(Outline::Oval, Rect { x0: at.0 - r, y0: at.1 - r, x1: at.0 + r, y1: at.1 + r }), Look { color: [0.45; 3], width: 1. * r / 7., ..Look::default() })) }
                _ => {}
            }
        }
        // a new note, before it has any words
        if let Some(c) = &self.edit.card && let Of::New(p, at) = c.of && p == n { out.push(self.put_seen(n, at).unwrap_or(Seen::New(Shape::Note(at), Look { color: INKS[3], ..Look::default() }))) }
        out
    }

    /// The box being drawn around annotations.
    pub(super) fn band(&self, n: usize) -> Option<(Rect, Option<Hsla>, Option<Hsla>)> {
        let Some(Act::Band { page, from, to, .. }) = &self.edit.act else { return None };
        let blue: Hsla = rgb(0x0090ff).into();
        (*page == n).then(|| (edit::boxed(*from, *to), Some(blue.opacity(0.08)), Some(blue)))
    }

    /// The words on page `n` whose mark is picked: the mark's own colour, a little deeper.
    pub(super) fn picked_words(&self, n: usize) -> Vec<(Rect, Option<Hsla>, Option<Hsla>)> {
        let Some(m) = self.edit.picked.filter(|at| at.0 == n).and_then(|at| self.mark(at)).filter(|m| edit::is_markup(m)) else { return vec![] };
        let c = m.color.unwrap_or(INKS[3]);
        // squared, so the bright part of it stays and the rest gives way: deeper, not dirtier
        let (c, by) = if m.kind == "Highlight" { (c.map(|v| v * v * 0.9), 0.24) } else { (c, 0.12) };
        m.quads.iter().map(|q| (*q, Some(hsla(c).opacity(by)), None)).collect()
    }

    /// The box around what is picked on page `n`, and its handles.
    pub(super) fn picked_frame(&self, n: usize) -> Option<Frame> {
        let at = self.edit.picked.filter(|at| at.0 == n && self.edit.words.is_none())?;
        let m = self.mark(at)?;
        if let Some((_, mut all)) = self.several() {
            if let Some(Act::Move { by, .. }) = &self.edit.act { for r in &mut all { *r = super::lift::shifted(r, *by) } }
            return Some(Frame { boxes: all, dots: vec![] })
        }
        // words marked have no frame: their mark is a little deeper (`picked_words`)
        if edit::is_markup(m) { return None }
        let mut f = Frame { boxes: vec![m.rect], dots: vec![] };
        match &self.edit.act {
            Some(Act::Move { by, .. }) => { let r = &mut f.boxes[0]; r.x0 += by.0; r.x1 += by.0; r.y0 += by.1; r.y1 += by.1; return Some(f) }
            Some(Act::Size { to, .. }) => { f.boxes[0] = *to; return Some(f) }
            Some(Act::End { points, .. }) => return Some(Frame { boxes: vec![], dots: points.clone() }),
            _ => {}
        }
        if edit::is_line(m) { f = Frame { boxes: vec![], dots: if m.locked { vec![] } else { m.points.clone() } } }
        else if edit::sizes(m) { f.dots = edit::handles(&m.rect).map(|h| h.1).to_vec() }
        Some(f)
    }
}

/// A tool's row in a menu: taken, or put down when it is the one in hand.
fn tool_row(id: usize, icon: &'static str, label: &str, t: Tool, now: Option<&Tool>, cx: &mut Context<PdfView>) -> MenuItem {
    let on = now == Some(&t);
    MenuItem::new(("pdf-tool", id)).icon(icon).label(label.to_string()).selected(on)
        .on_click(cx.listener(move |v, _, window, cx| { window.focus(&v.focus, cx); v.take_tool((!on).then(|| t.clone()), cx) }))
}

/// The one a chain of answers begins with.
pub(super) fn thread(all: &[Mark], mut at: (usize, usize)) -> (usize, usize) {
    for _ in 0..50 { match all.iter().find(|m| (m.page, m.index) == at).and_then(|m| m.reply_to) { Some(to) => at = to, None => break } }
    at
}

pub(super) fn side_cursor(s: (i8, i8)) -> CursorStyle {
    match s { (0, _) => CursorStyle::ResizeUpDown, (_, 0) => CursorStyle::ResizeLeftRight, (a, b) if a == b => CursorStyle::ResizeUpLeftDownRight, _ => CursorStyle::ResizeUpRightDownLeft }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) enum Over { #[default] None, Mark, Handle(edit::Handle) }

#[derive(Clone)]
pub(super) struct Frame { pub boxes: Vec<Rect>, pub dots: Vec<Pt> }

/// Strokes, each point where `at` puts it, in the curve the file draws.
fn ink(strokes: &[Vec<Pt>], at: impl Fn(&Pt) -> Point<Pixels>, width: f32, c: Hsla, window: &mut Window) {
    for s in strokes {
        let Some(first) = s.first() else { continue };
        let mut pb = PathBuilder::stroke(px(width));
        let start = at(first);
        pb.move_to(start);
        if s.len() == 1 { pb.line_to(start + point(px(0.1), px(0.))) }
        // through every point, as the file has it (`smooth_segments` in vendor/pdfcraft/annot): lifting the pen changes nothing
        let p = |i: usize| at(&s[i.min(s.len() - 1)]);
        for i in 0..s.len() - 1 {
            let (a, b, c, d) = (p(i.saturating_sub(1)), p(i), p(i + 1), p(i + 2));
            pb.cubic_bezier_to(c, b + (c - a) / 6., c - (d - b) / 6.);
        }
        if let Ok(p) = pb.build() { window.paint_path(p, c) }
    }
}

/// A signature fitted into `b`.
fn signature(s: &[Vec<Pt>], b: Bounds<Pixels>, pad: f32, window: &mut Window) {
    let h = s.iter().flatten().map(|p| p.1).fold(0.01, f32::max);
    let (w, room) = (f32::from(b.size.width) - 2. * pad, f32::from(b.size.height) - 2. * pad);
    let k = w.min(room / h);
    ink(s, |p| b.center() + point(px((p.0 - 0.5) * k), px((p.1 - h / 2.) * k)), 1.8, hsla(INKS[0]), window);
}

fn oval(b: Bounds<Pixels>, mut pb: PathBuilder) -> Option<gpui::Path> {
    let c = b.center();
    let (rx, ry) = (b.size.width / 2., b.size.height / 2.);
    for i in 0..=48 { let t = i as f32 / 48. * std::f32::consts::TAU; let p = point(c.x + rx * t.cos(), c.y + ry * t.sin()); if i == 0 { pb.move_to(p) } else { pb.line_to(p) } }
    pb.close();
    pb.build().ok()
}

/// `what` on a sheet at `at` whose points are `k` pixels; `pictures` is what the sheet shows.
pub(super) fn paint_seen(what: &Seen, at: Point<Pixels>, k: f32, pictures: &[(super::Box4, Arc<RenderImage>)], window: &mut Window, cx: &mut App) {
    let p = |q: &Pt| at + point(px(q.0 * k), px(q.1 * k));
    let b = |r: &Rect| Bounds::from_corners(p(&(r.x0, r.y0)), p(&(r.x1, r.y1)));
    match what {
        Seen::Black(all) => for r in all { window.paint_quad(fill(b(r), gpui::black())) },
        Seen::Lifted { it, to, clip } => it.paint(to.as_ref(), clip.as_ref(), b, window),
        Seen::Sheet(p) => { let _ = window.paint_image(b(&p.at), b(&p.at), Corners::default(), p.im.clone(), 0, false); }
        Seen::Moved { from, to, ground } => {
            // the page's own picture of it, there: the same pixels, whatever it is
            window.paint_quad(fill(b(from).dilate(px(1.)), hsla(*ground)));
            let (w, h) = ((from.x1 - from.x0).max(0.1), (from.y1 - from.y0).max(0.1));
            let (sx, sy) = ((to.x1 - to.x0) / w, (to.y1 - to.y0) / h);
            window.with_content_mask(Some(ContentMask { bounds: b(to) }), |window| for (pic, im) in pictures {
                let place = Bounds::new(p(&(to.x0 - from.x0 * sx, to.y0 - from.y0 * sy)) + point(px(pic.0 * sx), px(pic.1 * sy)), size(px(pic.2 * sx), px(pic.3 * sy)));
                let _ = window.paint_image(place, place, Corners::default(), im.clone(), 0, false);
            });
        }
        Seen::Typed(_) | Seen::Worded(_) => {}
        Seen::Words { rect, text, size: z, lines, align } => {
            let q = b(rect).inset(px(k));
            window.paint_quad(fill(q, gpui::white()));
            let (z, high) = (px(z * k), px(z * k * 1.15));
            let run = |t: &str| TextRun { len: t.len(), font: font(if cfg!(target_os = "linux") { "DejaVu Sans" } else { "Arial" }), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
            let pad = px(k);
            let Ok(shaped) = window.text_system().shape_text(text.clone().into(), z, &[run(text)], lines.then_some(q.size.width - pad * 2.), None) else { return };
            let mut y = if *lines { q.top() + pad } else { q.center().y - high / 2. };
            window.with_content_mask(Some(ContentMask { bounds: q }), |window| for l in shaped {
                let x = match align { 1 => q.center().x - l.width() / 2., 2 => q.right() - pad - l.width(), _ => q.left() + pad };
                let tall = l.size(high).height;
                let _ = l.paint(point(x, y), high, TextAlign::Left, None, window, cx);
                y += tall;
            });
        }
        Seen::New(shape, l) => {
            let c = hsla(l.color).opacity(l.opacity);
            let wide = px((l.width * k).max(0.75));
            match shape {
                Shape::Markup { kind, rects } => for r in rects {
                    let q = b(r);
                    // as the file's own (pdfcraft's `draw_markup`)
                    let line = px((r.height() * 0.07).clamp(0.5, 3.) * k);
                    let across = |up: f32| Bounds::new(point(q.left(), q.bottom() - q.size.height * up - line / 2.), size(q.size.width, line));
                    match kind {
                        Markup::Highlight => window.paint_quad(fill(q, c.opacity(0.45))),
                        Markup::StrikeOut => window.paint_quad(fill(across(0.42), c)),
                        _ => window.paint_quad(fill(across(0.08), c)),
                    }
                },
                Shape::Ink(s) | Shape::Signature(s) | Shape::Marker(s) => ink(s, p, f32::from(wide), c, window),
                Shape::Box(o, r) => {
                    let q = b(r);
                    let ground = l.fill.map(|f| hsla(f).opacity(l.opacity));
                    if *o == Outline::Rectangle {
                        if let Some(g) = ground { window.paint_quad(fill(q, g)) }
                        window.paint_quad(outline(q, c, BorderStyle::Solid).border_widths(wide));
                    } else {
                        if let Some(g) = ground && let Some(f) = oval(q, PathBuilder::fill()) { window.paint_path(f, g) }
                        if let Some(f) = oval(q.inset(wide / 2.), PathBuilder::stroke(wide)) { window.paint_path(f, c) }
                    }
                }
                Shape::Line { from, to, arrow } => {
                    let mut pb = PathBuilder::stroke(wide);
                    pb.move_to(p(from));
                    pb.line_to(p(to));
                    if *arrow {
                        let t = (from.1 - to.1).atan2(from.0 - to.0);
                        let len = 6. * l.width.max(1.);
                        for a in [t - 0.5, t + 0.5] { pb.move_to(p(to)); pb.line_to(p(&(to.0 + len * a.cos(), to.1 + len * a.sin()))) }
                    }
                    if let Ok(f) = pb.build() { window.paint_path(f, c) }
                }
                Shape::Note(q) => window.paint_quad(fill(b(&Rect { x0: q.0 + 1., y0: q.1 + 2., x1: q.0 + 19., y1: q.1 + 16. }), c).corner_radii(px(2. * k))),
                _ => {}
            }
        }
    }
}

pub(super) fn paint_frame(f: &Frame, at: Point<Pixels>, k: f32, window: &mut Window) {
    let p = |q: &Pt| at + point(px(q.0 * k), px(q.1 * k));
    let blue: Hsla = rgb(0x0090ff).into();
    for r in &f.boxes { window.paint_quad(outline(Bounds::from_corners(p(&(r.x0, r.y0)), p(&(r.x1, r.y1))).dilate(px(1.5)), blue, BorderStyle::Solid).border_widths(px(1.))) }
    for d in &f.dots {
        let b = Bounds::centered_at(p(d), size(px(HANDLE), px(HANDLE)));
        window.paint_quad(quad(b, px(2.), gpui::white(), px(1.), blue, BorderStyle::Solid));
    }
}
