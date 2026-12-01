//! The chrome around the view: the bar (the views, the actions), 表内搜索, the bar for ticked rows, and every menu
//! that is a plain list (field, cell, view, table, 统计, more). Forms and
//! panels are `fields` and `panels`; cell editors are `editors`.

use super::style::*;
use super::*;
use crate::ui::{ui_text, TipExt};

fn label(s: &str) -> String { crate::settings::label(s) }

/// A table or view's name being typed over, in place.
fn rename_box(v: &TableView, _cx: &Context<TableView>) -> Div {
    div().w(px(170.)).h(px(24.)).px(px(4.)).flex().items_center().rounded(px(4.)).border_1().border_color(line()).bg(Theme::bg_body()).child(v.aux.clone())
}

/// A square tool of the bar (`design::Button`, ghost, 28); `off` greys it out and makes it inert.
fn icon_button(id: &'static str, glyph: &'static str, off: bool) -> crate::design::Button { crate::design::Button::ghost(id).icon(glyph).disabled(off) }

/// 排序 in the page's action row: its count, and the multi-level list behind it.
fn sort_button(v: &TableView, t: &Table, cx: &Context<TableView>) -> crate::design::Button {
    let n = t.view(v.view).map_or(0, |view| view.opts.sorts.len());
    crate::design::Button::ghost("tb-sort-top").sized(crate::design::ButtonSize::Xs).icon("tb-sort").selected(n > 0)
        .label(if n > 0 { format!("{} {n}", crate::settings::label("排序")) } else { crate::settings::label("排序") })
        .relative().child(v.anchor("tb-sort-top"))
        .on_click(cx.listener(|v, _, window, cx| v.hang_popup("tb-sort-top", crate::design::Align::End, |v, pos| panels::open(v, panels::Kind::Sort, pos, window, cx))))
}

/// 分组 where 添加记录 was: the count, and its levels.
fn group_button(v: &TableView, t: &Table, cx: &Context<TableView>) -> crate::design::Button {
    let n = t.view(v.view).map_or(0, |view| view.opts.groups.len());
    crate::design::Button::ghost("tb-v-group").sized(crate::design::ButtonSize::Xs).icon("tb-group").selected(n > 0)
        .label(if n > 0 { format!("{} {n}", crate::settings::label("分组")) } else { crate::settings::label("分组") })
        .relative().child(v.anchor("tb-v-group"))
        .on_click(cx.listener(|v, _, window, cx| v.hang_popup("tb-v-group", crate::design::Align::End, |v, pos| panels::open(v, panels::Kind::Group, pos, window, cx))))
}

/// The pane's title line: 返回, the file and its table, the record count; then 撤销 / 重做 / 搜索 / 退出.
pub(crate) fn full_header(v: &TableView, t: &Table, cx: &Context<TableView>) -> AnyElement {
    let file = v.state.read(cx).path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let more_tables = v.state.read(cx).doc.base.tables.len() > 1;
    let (can_undo, can_redo) = { let d = &v.state.read(cx).doc; (d.can_undo(), d.can_redo()) };
    let n = t.records.len();
    let count = crate::localized_count!(n, "{n} 条记录", "{n} record", "{n} records");
    div().id("tb-full-head").flex_none().h(px(FULL_HEAD_H)).flex().items_center().gap(px(8.)).px(px(14.)).border_b_1().border_color(line())
        .when(!v.standalone, |d| d.child(crate::design::Button::ghost("tb-collapse").sized(crate::design::ButtonSize::Sm).icon("chevron-left").label(crate::settings::label("返回")).on_click(cx.listener(|_, _, _, cx| cx.emit(TableEvent::Close)))))
        .child(img("illus/kinds/datatable.svg").flex_none().size(px(16.)))
        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_size(px(14.)).child(ui_text(t.name.clone())))
        .when(more_tables, |d| d.child(icon_button("tb-tables", "chevron-down", false).relative().child(v.anchor("tb-tables")).on_click(cx.listener(|v, _, _, cx| v.hang_popup("tb-tables", crate::design::Align::End, |v, pos| v.open_popup(pos, Popup::Tables, cx))))))
        .when(!file.is_empty() && !v.standalone, |d| d.child(div().flex_none().text_size(px(text_xs())).text_color(Theme::text_placeholder()).child(ui_text(file))))
        .child(div().flex_none().text_size(px(text_xs())).text_color(Theme::text_caption()).child(count))
        .child(div().flex_1())
        .child(icon_button("tb-undo", "undo", !can_undo).on_click(cx.listener(|v, _, _, cx| v.undo(cx))))
        .child(icon_button("tb-redo", "redo", !can_redo).on_click(cx.listener(|v, _, _, cx| v.redo(cx))))
        .child(icon_button("tb-find", "search", false).on_click(cx.listener(|v, _, window, cx| v.open_find(window, cx))))
        .when(!v.standalone, |d| d.child(icon_button("tb-close", "x", false).tip_above(crate::settings::text("退出全屏"), None).on_click(cx.listener(|_, _, _, cx| cx.emit(TableEvent::Close)))))
        .into_any_element()
}

/// The view tabs, at the top of a table in a page and under the pane's title: each
/// shows its view's name, the current one reads as a tab; `＋` makes another.
/// Both carry 字段配置 / 分组 / 排序 / 筛选 / 行高 / 填色 / 「…」 in the same order; a page's line adds 打开 before 「…」.
pub(crate) fn view_tabs(v: &TableView, t: &Table, cx: &Context<TableView>) -> AnyElement {
    let active = v.view;
    let mut tabs = div().flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_hidden();
    for view in &t.views {
        let id = view.id;
        let on = id == active;
        let renaming = matches!(v.rename, Some(Rename::View(x)) if x == id);
        tabs = tabs.child(div().id(("tb-vtab", id as usize)).flex_none().h(px(26.)).px(px(8.)).flex().items_center().rounded(px(crate::design::geo().tool_r)).cursor_pointer()
            .when(on, |d| d.bg(Theme::fill_hover()).font_weight(FontWeight::MEDIUM))
            .when(!on, |d| d.text_color(Theme::text_caption()).hover(|s| s.bg(Theme::fill_hover()).text_color(Theme::text())))
            .child(if renaming { rename_box(v, cx).into_any_element() } else { div().max_w(px(180.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(view.name.clone())).into_any_element() })
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &MouseDownEvent, window, cx| {
                if ev.click_count >= 2 { v.begin_rename(Rename::View(id), window, cx); } else { v.set_view(id, cx); }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(move |v, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                v.open_popup(ev.position, Popup::ViewMenu(id), cx);
            })));
    }
    tabs = tabs.child(crate::design::Button::ghost("tb-vadd").sized(crate::design::ButtonSize::Xs).icon("plus").label(crate::settings::label("视图")).on_click(cx.listener(|v, _, _, cx| v.new_view(cx))));
    // 分组 where 添加记录 stood; the grid's last line already adds records
    let filters = t.view(v.view).map_or(0, |view| view.opts.filter.conds.len());
    let group = group_button(v, t, cx);
    let sort = sort_button(v, t, cx);
    let filter = crate::design::Button::ghost("tb-t-where").sized(crate::design::ButtonSize::Xs).icon("tb-filter").selected(filters > 0)
        .label(if filters > 0 { format!("{} {filters}", crate::settings::label("筛选")) } else { crate::settings::label("筛选") })
        .relative().child(v.anchor("tb-t-where"))
        .on_click(cx.listener(|v, _, window, cx| v.hang_popup("tb-t-where", crate::design::Align::End, |v, pos| panels::open(v, panels::Kind::Filter, pos, window, cx))));
    let fields = crate::design::Button::ghost("tb-t-fields").sized(crate::design::ButtonSize::Xs).icon("view-settings").label(crate::settings::label("字段配置"))
        .relative().child(v.anchor("tb-t-fields"))
        .on_click(cx.listener(|v, _, window, cx| v.hang_popup("tb-t-fields", crate::design::Align::End, |v, pos| panels::open(v, panels::Kind::Fields, pos, window, cx))));
    let colors = t.view(v.view).map_or(0, |view| view.opts.colors.len());
    let height = crate::design::Button::ghost("tb-t-height").sized(crate::design::ButtonSize::Xs).icon("list").label(crate::settings::label("行高"))
        .relative().child(v.anchor("tb-t-height"))
        .on_click(cx.listener(|v, _, window, cx| v.hang_popup("tb-t-height", crate::design::Align::End, |v, pos| panels::open(v, panels::Kind::RowHeight, pos, window, cx))));
    let color = crate::design::Button::ghost("tb-t-color").sized(crate::design::ButtonSize::Xs).icon("palette").selected(colors > 0).label(crate::settings::label("填色"))
        .relative().child(v.anchor("tb-t-color"))
        .on_click(cx.listener(|v, _, window, cx| v.hang_popup("tb-t-color", crate::design::Align::End, |v, pos| panels::open(v, panels::Kind::Color, pos, window, cx))));
    let open = crate::design::Button::ghost("tb-open-full").sized(crate::design::ButtonSize::Xs).icon("tb-open").label(crate::settings::label("打开")).on_click(cx.listener(|_, _, _, cx| cx.emit(TableEvent::Expand)));
    let more = icon_button("tb-in-more", "ellipsis", false).tip_above(crate::settings::text("更多"), None).relative().child(v.anchor("tb-in-more"))
        .on_click(cx.listener(|v, _, _, cx| v.hang_popup("tb-in-more", crate::design::Align::End, |v, pos| v.open_popup(pos, Popup::More, cx))));
    let right = div().flex_none().flex().items_center().gap(px(8.))
        .child(fields)
        .child(div().flex().items_center().gap(px(4.)).child(group).child(sort).child(filter))
        .child(div().flex().items_center().gap(px(4.)).child(height).child(color))
        .child(div().flex().items_center().gap(px(4.)).when(!v.full, |d| d.child(open)).child(more));
    div().id("tb-views").flex_none().h(px(if v.full { FULL_TABS_H } else { INLINE_VIEWS_H })).flex().items_center().gap(px(6.)).px(px(if v.full { 14. } else { 4. })).border_b_1().border_color(line())
        .child(tabs).child(right)
        .into_any_element()
}

/// A table in a page: its own title line, the view tabs and actions, then the grid.
pub(crate) fn inline_header(v: &TableView, t: &Table, cx: &Context<TableView>) -> AnyElement {
    let renaming = matches!(v.rename, Some(Rename::Table(id)) if id == t.id);
    let tid = t.id;
    let n = t.records.len();
    let count = crate::localized_count!(n, "{n} 条记录", "{n} record", "{n} records");
    let fields = format!("{} {}", t.fields.len(), crate::settings::label("个字段"));
    div().id("tb-inline-head").flex_none().h(px(INLINE_TITLE_H)).flex().items_center().gap(px(8.)).px(px(10.))
        .child(img("illus/kinds/datatable.svg").flex_none().size(px(16.)))
        .child(if renaming { rename_box(v, cx).into_any_element() } else {
            div().id("tb-inline-name").max_w(px(220.)).h(px(26.)).flex().items_center().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(FontWeight::MEDIUM).cursor_text()
                .child(ui_text(t.name.clone()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |v, ev: &MouseDownEvent, window, cx| if ev.click_count >= 2 { v.begin_rename(Rename::Table(tid), window, cx); }))
                .into_any_element()
        })
        .child(div().flex_none().text_size(px(text_xs())).text_color(Theme::text_placeholder()).child(count))
        .child(div().flex_none().text_size(px(text_xs())).text_color(Theme::text_placeholder()).child("·"))
        .child(div().flex_none().text_size(px(text_xs())).text_color(Theme::text_placeholder()).child(fields))
        .child(div().flex_1())
        .into_any_element()
}


/// 表内搜索: a box at the top right of the view, with the match count and ‹ ›.
pub(crate) fn find_bar(v: &TableView, cx: &Context<TableView>) -> Option<AnyElement> {
    let f = v.find.as_ref()?;
    let n = f.hits.len();
    let empty = v.find_input.read(cx).text.is_empty();
    let step = |id: &'static str, glyph: &'static str, by: i32| mini_btn(id, glyph).on_click(cx.listener(move |v, _, _, cx| v.find_step(by, cx)));
    Some(div().absolute().top(px(8.)).right(px(16.)).child(crate::design::Popover::new("tb-findbar").occlude().h(px(40.)).w(px(320.)).px(px(10.)).flex().items_center().gap(px(6.))
        .child(icon("search", 14., Theme::text_placeholder()))
        .child(div().flex_1().min_w_0().child(v.find_input.clone()))
        .child(div().flex_none().text_size(px(12.)).text_color(Theme::text_caption()).child(if empty { String::new() } else if n == 0 { label("无结果") } else { format!("{}/{n}", f.at + 1) }))
        .child(step("tb-find-prev", "chevron-left", -1)).child(step("tb-find-next", "chevron-right", 1))
        .child(mini_btn("tb-find-close", "x").on_click(cx.listener(|v, _, window, cx| v.close_find(window, cx))))).into_any_element())
}

/// Rows are ticked: how many, and what can be done with them.
pub(crate) fn selection_bar(v: &TableView, _t: &Table, cx: &Context<TableView>) -> Option<AnyElement> {
    let n = v.rows_sel.len();
    if n == 0 { return None; }
    let btn = |id: &'static str, glyph: &'static str, text: &str, danger: bool| ghost_btn(id, glyph, label(text)).variant(if danger { crate::design::ButtonVariant::Destructive } else { crate::design::ButtonVariant::Ghost });
    Some(div().absolute().bottom(px(16.)).left_0().right_0().flex().justify_center().child(crate::design::Popover::new("tb-selbar").occlude().h(px(44.)).px(px(12.)).flex().items_center().gap(px(8.))
        .child(div().text_color(Theme::text()).child(crate::localized_count!(n, "已选 {n} 条记录", "{n} record selected", "{n} records selected")))
        .child(div().w(px(1.)).h(px(16.)).bg(Theme::line_divider()))
        .child(btn("tb-sel-dup", "copy", "创建副本", false).on_click(cx.listener(|v, _, _, cx| { let (tid, ids) = (v.table, v.rows_sel.iter().copied().collect::<Vec<_>>()); v.edit(cx, |d| d.duplicate_records(tid, &ids)); })))
        .child(btn("tb-sel-del", "bin", "删除", true).on_click(cx.listener(|v, _, window, cx| delete_rows(v, window, cx))))
        .child(btn("tb-sel-none", "x", "取消选择", false).on_click(cx.listener(|v, _, _, cx| { v.rows_sel.clear(); cx.notify(); })))).into_any_element())
}

/// Delete the ticked rows, or else the rows of the selected cells.
pub(crate) fn delete_rows(v: &mut TableView, window: &mut Window, cx: &mut Context<TableView>) {
    let ids = target_rows(v, None, cx);
    notes::remove_records(v, ids, window, cx);
}

/// The rows an action is about: the ticked ones, else those of the cell range, else `rec`.
fn target_rows(v: &TableView, rec: Option<RecId>, cx: &App) -> Vec<RecId> {
    if !v.rows_sel.is_empty() && rec.is_none_or(|r| v.rows_sel.contains(&r)) { return v.rows_sel.iter().copied().collect(); }
    let st = v.state.read(cx);
    let from_range = st.doc.base.table(v.table).and_then(|t| t.view(v.view).map(|view| (t, v.cols(t, view)))).map(|(t, cols)| v.sel_cells(t, &cols).iter().filter_map(|row| row.first().map(|c| c.0)).collect::<Vec<_>>()).unwrap_or_default();
    match rec {
        Some(r) if !from_range.contains(&r) => vec![r],
        _ if from_range.is_empty() => rec.into_iter().collect(),
        _ => from_range,
    }
}

pub(crate) fn add_field(v: &mut TableView, at: Option<usize>, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<TableView>) {
    v.commit_edit(true, window, cx);
    let form = fields::FieldForm::add(v, at, window, cx);
    v.open_popup(pos, Popup::FieldForm(form), cx);
}

/// The field's settings, from its type's glyph in the header.
pub(crate) fn edit_field(v: &mut TableView, fid: FieldId, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<TableView>) {
    v.commit_edit(true, window, cx);
    let Some(form) = fields::FieldForm::edit(v, fid, window, cx) else { return };
    v.open_popup(pos, Popup::FieldForm(form), cx);
}

fn shell(id: &'static str, w: f32, room: f32, cx: &Context<TableView>) -> crate::design::Popover {
    crate::design::Popover::new(id).occlude().w(px(w)).py(px(4.)).fit(room).on_mouse_down_out(cx.listener(|v, _, window, cx| if v.dropdown.is_none() { v.close_popup(window, cx) }))
}

/// The open popup, hung at its position.
pub(crate) fn popup(v: &TableView, base: &Base, t: &Table, view: &View, _window: &mut Window, cx: &Context<TableView>) -> Option<AnyElement> {
    let (pos, p) = v.popup.as_ref()?;
    let el = match p {
        Popup::FieldMenu(f) => field_menu(v, t, view, *f, *pos, cx),
        Popup::FieldForm(form) => fields::render(v, base, t, form, cx),
        Popup::CellMenu(r) => cell_menu(v, t, view, *r, cx),
        Popup::Select { rec, field, editing, active } => editors::select_popup(v, t, *rec, *field, *editing, *active, cx),
        Popup::Date { rec, field, year, month } => editors::date_popup(v, t, *rec, *field, *year, *month, cx),
        Popup::Links { rec, field } => editors::links_popup(v, base, t, *rec, *field, cx),
        Popup::Files { rec, field } => editors::files_popup(v, t, *rec, *field, cx),
        Popup::NotePick { rec, field, new } => notes::pick_popup(v, *rec, *field, *new, cx),
        Popup::Panel(panel) => panels::render(v, base, t, view, panel, cx),
        Popup::FieldType(menu) => fields::type_menu(v, base, t, menu, cx),
        Popup::Stats(f) => stats_popup(v, base, t, *f, cx),
        Popup::More => more_menu(v, cx),
        Popup::ViewMenu(id) => view_menu(v, t, *id, cx),
        Popup::Tables => tables_menu(v, cx),
    };
    // the type list eases in where the field menu was, instead of blinking in its place
    let el = if matches!(p, Popup::FieldType(_)) {
        div().child(el).with_animation(("tb-field-types-open", 0u64), Animation::new(Duration::from_millis(120)), |d, t| d.opacity(t)).into_any_element()
    } else { el };
    // hung from its button by the corner `hang` gave; at the pointer, by its top left
    Some(deferred(anchored().anchor(v.popup_corner.unwrap_or(Anchor::TopLeft)).position(*pos).snap_to_window_with_margin(px(8.)).child(el)).with_priority(5).into_any_element())
}

/// The list on top of a popup (a form's select boxes).
pub(crate) fn dropdown(v: &TableView, cx: &Context<TableView>) -> Option<AnyElement> {
    let d = v.dropdown.as_ref()?;
    let mut list = crate::design::Popover::new("tb-dropdown").occlude().w(px(d.width)).fit(crate::design::room(d.pos, d.corner).min(320.)).py(px(4.))
        .on_mouse_down_out(cx.listener(|v, _, _, cx| { v.dropdown = None; cx.notify(); }));
    for (i, it) in d.items.iter().enumerate() {
        let pick = d.pick.clone();
        list = list.child(list_row(("tb-drop", i))
            .when_some(it.glyph, |d, g| d.child(icon(g, 15., Theme::icon())))
            .child(match it.tag { Some(slot) => div().flex_1().min_w_0().flex().child(tag(&it.label, slot)), None => div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().when(it.on, |d| d.text_color(crate::design::color::foreground())).child(it.label.clone()) })
            .when(it.on, |d| d.child(icon("check", 14., crate::design::color::foreground())))
            .on_click(cx.listener(move |v, _, window, cx| { v.dropdown = None; pick(v, i, window, cx); cx.notify(); })));
    }
    Some(deferred(anchored().anchor(d.corner).position(d.pos).snap_to_window_with_margin(px(8.)).child(list)).with_priority(6).into_any_element())
}

/// 飞书's column menu.
fn field_menu(v: &TableView, t: &Table, view: &View, fid: FieldId, pos: Point<Pixels>, cx: &Context<TableView>) -> AnyElement {
    let cols = v.cols(t, view);
    let col = cols.index(fid).unwrap_or(0);
    let title = t.fields.first().map(|f| f.id);
    let picked: Vec<FieldId> = if v.col_sel.len() > 1 && v.col_sel.contains(&fid) { v.col_sel.clone() } else { vec![fid] }.into_iter().filter(|f| Some(*f) != title).collect();
    let frozen_here = cols.frozen == col + 1;
    let tid = t.id;
    let close = |v: &mut TableView, window: &mut Window, cx: &mut Context<TableView>| v.close_popup(window, cx);
    let ty = t.field(fid).map_or("ft-text", |f| field_glyph(f.ty));
    shell("tb-field-menu", crate::design::menu_w::SM, v.popup_room(), cx)
        .child(menu_item("tb-fm-type", ty, label("更改字段类型"), false).on_click(cx.listener(move |v, _, window, cx| { v.popup = None; v.open_popup(pos, Popup::FieldType(fields::TypeMenu::new(fid, window, cx)), cx); })))
        .child(menu_item("tb-fm-dup", "copy", label("复制字段/列"), false).on_click(cx.listener(move |v, _, window, cx| { v.edit(cx, |d| d.duplicate_field(tid, fid)); close(v, window, cx); })))
        .child(menu_rule())
        .child(menu_item("tb-fm-freeze", "pin", label(if frozen_here { "取消冻结" } else { "冻结至此字段/列" }), false).on_click(cx.listener(move |v, _, window, cx| {
            v.edit_view(cx, |view| view.opts.frozen = if frozen_here { 0 } else { col + 1 });
            v.scroll.x = 0.;
            close(v, window, cx);
        })))
        .child(menu_rule())
        // the column's numbers, over the rows shown
        .child(menu_item("tb-fm-stats", "sigma", label("统计此列"), false).on_click(cx.listener(move |v, _, _, cx| v.swap_popup(pos, Popup::Stats(fid), cx))))
        // with several columns selected (this one among them) hide and delete act on all of them but the title;
        // the title alone: delete shows, dimmed, saying why
        .child(menu_rule())
        .when(picked.is_empty(), |d| d.child(menu_item("tb-fm-del", "bin", label("删除字段/列"), true).disabled(true).description(label("主字段作为记录标题保留"))))
        .when(!picked.is_empty(), |d| { let (n, hide, del) = (picked.len(), picked.clone(), picked.clone()); d
            .child(menu_item("tb-fm-hide", "eye", if n > 1 { crate::localized_format!("隐藏 {n} 个字段", "Hide {n} fields") } else { label("隐藏字段/列") }, false)
                .on_click(cx.listener(move |v, _, window, cx| { let ids = hide.clone(); v.edit_view(cx, |view| view.opts.hidden.extend(ids)); v.col_sel.clear(); close(v, window, cx); })))
            .child(menu_item("tb-fm-del", "bin", if n > 1 { crate::localized_format!("删除 {n} 个字段", "Delete {n} fields") } else { label("删除字段/列") }, true)
                .on_click(cx.listener(move |v, _, window, cx| { close(v, window, cx); notes::remove_fields(v, del.clone(), window, cx); }))) })
        .into_any_element()
}

/// The cell's (row's) right-click menu.
fn cell_menu(v: &TableView, t: &Table, _view: &View, rec: RecId, cx: &Context<TableView>) -> AnyElement {
    let tid = t.id;
    let n = target_rows(v, Some(rec), cx).len();
    shell("tb-cell-menu", crate::design::menu_w::SM, v.popup_room(), cx)
        .child(menu_item("tb-cm-open", "expand", label("查看详情"), false).on_click(cx.listener(move |v, _, window, cx| { v.popup = None; record::open(v, rec, window, cx); })))
        // on a 笔记 cell: point it at a note the library has
        .when_some(v.sel.map(|s| s.head).filter(|c| c.0 == rec && t.field(c.1).is_some_and(|f| f.ty == FieldType::Note) && notes::allowed(v, cx)), |d, cell| {
            let at = v.popup.as_ref().map(|p| p.0).unwrap_or_default();
            d.child(menu_item("tb-cm-note", "link", label("指向已有笔记"), false).on_click(cx.listener(move |v, _, window, cx| notes::open_pick(v, cell, at, false, window, cx))))
        })
        .child(menu_item("tb-cm-copy", "copy", label("复制"), false).on_click(cx.listener(|v, _, window, cx| { keys::copy(v, false, cx); v.close_popup(window, cx); })))
        .child(menu_item("tb-cm-paste", "file-text", label("粘贴"), false).on_click(cx.listener(|v, _, window, cx| { keys::paste(v, cx); v.close_popup(window, cx); })))
        .child(menu_item("tb-cm-dup", "copy", label("创建副本"), false).on_click(cx.listener(move |v, _, window, cx| { let ids = target_rows(v, Some(rec), cx); v.edit(cx, |d| d.duplicate_records(tid, &ids)); v.close_popup(window, cx); })))
        .child(menu_rule())
        .child(menu_item("tb-cm-del", "bin", if n > 1 { crate::localized_format!("删除 {n} 条记录", "Delete {n} records") } else { label("删除记录") }, true).on_click(cx.listener(move |v, _, window, cx| {
            let ids = target_rows(v, Some(rec), cx);
            v.close_popup(window, cx);
            notes::remove_records(v, ids, window, cx);
        })))
        .into_any_element()
}

/// 统计: a column's figures over the rows this block shows (the view's filter and the block's own),
/// the ones its type offers, in 飞书's order. A quiet list, not a footer.
fn stats_popup(v: &TableView, base: &Base, t: &Table, fid: FieldId, cx: &Context<TableView>) -> AnyElement {
    let Some(f) = t.field(fid) else { return div().into_any_element() };
    let mut list = shell("tb-stats", crate::design::menu_w::SM, v.popup_room(), cx)
        .child(menu_title(label(f.name.as_str())));
    for s in query::stats_for(f.ty) {
        let n = query::stat(base, t, f, &v.result.records, *s);
        list = list.child(div().flex().items_center().justify_between().gap(px(24.)).px(px(10.)).h(px(28.))
            .child(div().text_size(px(12.)).text_color(Theme::text_caption()).child(label(s.label())))
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(n)));
    }
    list.into_any_element()
}

fn more_menu(v: &TableView, cx: &Context<TableView>) -> AnyElement {
    // a table made inside a page goes by its own name, renamed here; a library file by its file (the sidebar)
    let own = v.state.read(cx).path.components().any(|c| c.as_os_str() == ".assets");
    let rename = own && !v.standalone;
    let clear = v.filter.is_some();
    let mut menu = shell("tb-more-menu", crate::design::menu_w::SM, v.popup_room(), cx);
    if rename {
        let tid = v.table;
        menu = menu.child(menu_item("tb-mm-rename", "pen-line", label("重命名表格"), false).on_click(cx.listener(move |v, _, window, cx| { v.close_popup(window, cx); v.begin_rename(Rename::Table(tid), window, cx); })));
    }
    if clear {
        menu = menu.child(menu_item("tb-mm-clear-page", "x", label("清除页面筛选"), false).on_click(cx.listener(|v, _, window, cx| { v.set_block_filter(None, cx); v.close_popup(window, cx); })));
    }
    if rename || clear { menu = menu.child(menu_rule()); }
    menu
        .child(menu_item("tb-mm-export", "export", label("导出为 CSV"), false).on_click(cx.listener(|v, _, window, cx| { v.close_popup(window, cx); keys::export_csv(v, window, cx); })))
        .child(menu_item("tb-mm-md", "copy", label("复制为 Markdown 表格"), false).on_click(cx.listener(|v, _, window, cx| { keys::copy(v, true, cx); v.close_popup(window, cx); })))
        .into_any_element()
}

/// The tables of this base, to switch the pane to.
fn tables_menu(v: &TableView, cx: &Context<TableView>) -> AnyElement {
    let tables: Vec<(TableId, String, usize)> = v.state.read(cx).doc.base.tables.iter().map(|t| (t.id, t.name.clone(), t.records.len())).collect();
    let mut menu = shell("tb-tables-menu", crate::design::menu_w::SM, v.popup_room(), cx);
    for (id, name, n) in tables {
        menu = menu.child(menu_item(format!("tb-tb-{id}"), "table", format!("{name}  {n}"), false).on_click(cx.listener(move |v, _, _, cx| { v.pick_table(id, cx); v.popup = None; cx.notify(); })));
    }
    menu.into_any_element()
}

/// A view tab's menu: 复制视图 makes another with its settings; 删除视图 leaves the
/// table's last one.
fn view_menu(v: &TableView, t: &Table, vid: ViewId, cx: &Context<TableView>) -> AnyElement {
    let last = t.views.len() <= 1;
    shell("tb-view-menu", crate::design::menu_w::SM, v.popup_room(), cx)
        .child(menu_item("tb-vm-rename", "pen-line", label("重命名视图"), false).on_click(cx.listener(move |v, _, window, cx| { v.close_popup(window, cx); v.begin_rename(Rename::View(vid), window, cx); })))
        .child(menu_item("tb-vm-dup", "copy", label("复制视图"), false).on_click(cx.listener(move |v, _, _, cx| { v.duplicate_view(vid, cx); v.popup = None; cx.notify(); })))
        .child(menu_item("tb-vm-del", "bin", label("删除视图"), true).disabled(last).on_click(cx.listener(move |v, _, _, cx| { v.remove_view(vid, cx); v.popup = None; cx.notify(); })))
        .into_any_element()
}
