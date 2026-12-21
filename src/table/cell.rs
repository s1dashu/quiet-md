//! What a cell shows, by field type: tags, people, stars, a progress bar,
//! link chips, plain text. `value_view` is the still picture (cards, 记录详情
//! reuse it); `content` adds what can be clicked in the grid itself.

use super::style::*;
use super::*;
use crate::ui::ui_text;

/// `s` on one line: each line break (`\r\n`, `\n`, `\r`, U+2028/9) a space, as a one-line row shows a
/// cell typed with ⇧⏎ (#840: a single-line layout given the `\n` drew its lines over one another).
pub(crate) fn one_line(s: &str) -> String {
    if !s.contains(['\n', '\r', '\u{2028}', '\u{2029}']) { return s.to_string() }
    s.replace("\r\n", "\n").replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ")
}

/// One line of text that ends in an ellipsis (telling `cut` whether it cut it), or (in a tall row) wraps.
fn text_line(s: String, color: Hsla, wrap: bool, cut: Option<Rc<std::cell::Cell<bool>>>) -> Div {
    let rtl = crate::bidi::rtl_line(s.split('\n').next().unwrap_or(""));
    if wrap { div().w_full().text_color(color).line_height(px(20.)).overflow_hidden().when(rtl, |d| d.text_align(TextAlign::Right)).child(SharedString::from(s)) }
    // the in-place editor's line height (`TextField`: 20), so typing and the finished cell put the text at the same place
    else { div().w_full().when(rtl, |d| d.flex().justify_end()).text_color(color).line_height(px(20.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(one_line(&s)).strut().map(|t| if rtl { t.end() } else { t }).map(|t| match cut { Some(c) => t.cut(c), None => t })) }
}

/// A value as shown, without anything to click. `wrap`: there is room for more than one line.
pub(crate) fn value_view(base: &Base, f: &Field, v: &Value, wrap: bool) -> AnyElement { value_view_cut(base, f, v, wrap, None) }

/// `value_view`, a one-line text telling `cut` whether its ellipsis cut it (`ui::tip_cut_text`).
fn value_view_cut(base: &Base, f: &Field, v: &Value, wrap: bool, cut: Option<Rc<std::cell::Cell<bool>>>) -> AnyElement {
    let chips = || div().w_full().flex().items_center().gap(px(4.)).overflow_hidden().when(wrap, |d| d.flex_wrap().gap_y(px(4.)));
    match v {
        Value::Empty => div().into_any_element(),
        Value::Error(e) => text_line(e.clone(), Theme::danger(), false, cut).into_any_element(),
        Value::Bool(b) => div().w_full().flex().justify_center().child(checkbox(*b)).into_any_element(),
        Value::Select(ids) => chips().children(ids.iter().filter_map(|id| f.option(*id)).map(|o| if f.ty == FieldType::Person { person(&o.name, o.color).into_any_element() } else { tag(&o.name, o.color).into_any_element() })).into_any_element(),
        Value::Links(ids) => {
            let other = f.opts.link_table.and_then(|t| base.table(t));
            chips().children(ids.iter().map(|id| {
                let title = other.and_then(|t| t.record(*id).map(|r| t.title(r))).unwrap_or_default();
                link_chip(&if title.is_empty() { crate::l10n::text("未命名记录").to_string() } else { one_line(&title) })
            })).into_any_element()
        }
        Value::Files(fs) => chips().children(fs.iter().map(|a| div().flex_none().h(px(22.)).max_w(px(160.)).px(px(6.)).rounded(px(4.)).border_1().border_color(line()).flex().items_center().gap(px(4.))
            .child(icon("paperclip", 12., Theme::text_caption()))
            .child(div().text_size(px(12.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(a.name.clone()))))).into_any_element(),
        Value::Number(n) if f.ty == FieldType::Rating => div().flex().items_center().gap(px(2.)).children((1..=f.stars()).map(|s| icon("star", 15., if (s as f64) <= *n { star() } else { crate::design::color::border() }))).into_any_element(),
        Value::Number(n) if f.ty == FieldType::Progress => div().w_full().flex().items_center().gap(px(8.))
            .child(div().flex_1().min_w(px(20.)).h(px(6.)).rounded(px(3.)).bg(crate::design::color::muted()).child(div().h_full().rounded(px(3.)).bg(Theme::primary()).w(relative(n.clamp(0., 1.) as f32))))
            .child(div().flex_none().text_color(Theme::text()).child(field::format_number(*n, f))).into_any_element(),
        Value::Number(n) => div().w_full().flex().justify_end().text_color(Theme::text()).line_height(px(20.)).whitespace_nowrap().child(ui_text(field::format_number(*n, f)).strut().end()).into_any_element(),
        Value::Text(s) if f.ty == FieldType::Url || f.ty == FieldType::Email => text_line(s.clone(), Theme::link(), false, cut).into_any_element(),
        Value::Text(s) => text_line(s.clone(), Theme::text(), wrap, cut).into_any_element(),
        Value::Date(_) | Value::List(_) => text_line(field::display_in(base, f, v), Theme::text(), wrap, cut).into_any_element(),
    }
}

/// A grid cell's content: `value_view`, with the checkbox and the stars taking clicks.
/// `wrap`: text wraps (a tall row, 自动换行 on); else it keeps to a line, telling `cut` whether it was cut.
pub(crate) fn content(v: &TableView, base: &Base, _t: &Table, f: &Field, r: &Record, wrap: bool, cut: Option<Rc<std::cell::Cell<bool>>>, cx: &Context<TableView>) -> AnyElement {
    let val = r.get(f.id);
    let cell: CellId = (r.id, f.id);
    match f.ty {
        FieldType::Checkbox => div().w_full().flex().justify_center().child(div().id(("tb-chk", r.id as usize)).cursor_control().p(px(4.)).child(checkbox(matches!(val, Value::Bool(true))))
            .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, window, cx| {
                cx.stop_propagation();
                v.commit_edit(true, window, cx);
                v.sel = Some(Sel { anchor: cell, head: cell });
                v.toggle_check(cell, cx);
            }))).into_any_element(),
        FieldType::Rating => {
            let n = val.as_number().unwrap_or(0.);
            div().group("tb-stars").flex().items_center().gap(px(2.)).children((1..=f.stars()).map(|s| {
                let on = (s as f64) <= n;
                div().id(("tb-star", (r.id as usize) << 4 | s as usize)).cursor_control().when(!on, |d| d.invisible().group_hover("tb-row", |s| s.visible()))
                    .child(icon("star", 15., if on { star() } else { crate::design::color::border() }))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, window, cx| {
                        cx.stop_propagation();
                        v.commit_edit(true, window, cx);
                        v.sel = Some(Sel { anchor: cell, head: cell });
                        let tid = v.table;
                        // the same star again clears it
                        v.edit(cx, |d| d.set_cells(tid, vec![(cell.0, cell.1, if s as f64 == n { Value::Empty } else { Value::Number(s as f64) })]));
                    }))
            })).into_any_element()
        }
        FieldType::Note => match val { Value::Text(href) => notes::cell_view(v, href), _ => div().into_any_element() },
        _ => value_view_cut(base, f, val, wrap, cut),
    }
}

#[cfg(test)]
mod tests {
    use super::one_line;

    // #840: a one-line row's text goes to a single-line layout, which draws each line of a `\n` over the last
    #[test]
    fn a_one_line_cell_has_no_line_breaks() {
        assert_eq!(one_line("123\n你好啊你好啊"), "123 你好啊你好啊");
        assert_eq!(one_line("a\r\nb\rc\u{2028}d\u{2029}e"), "a b c d e");
        assert_eq!(one_line("\n\n"), "  ");
        assert_eq!(one_line("plain"), "plain");
        for s in ["x\ny", "x\r\ny", "x\ry"] { assert!(!one_line(s).contains(['\n', '\r'])) }
    }
}
