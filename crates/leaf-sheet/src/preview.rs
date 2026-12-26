//! A static, non-interactive thumbnail of a sheet.
//!
//! Hosts embed it in pages (a note's 电子表格 block) instead of a live [`SheetState`](crate::SheetState):
//! no entity, no input handler, no per-cell elements — one `canvas` paints the first rows and
//! columns that fit. Clicking the preview is the host's cue to open the full editor.

use std::rc::Rc;

use gpui_kit::*;

use crate::engine::{Calc, HAlign, Pos, Sheet, Value, col_name};
use crate::sheet::now_serial;
use crate::theme::{self, Theme};

const ROW_H: f32 = 24.0;
const HEAD_H: f32 = 20.0;
const GUTTER: f32 = 34.0;
const PAD: f32 = 6.0;
const FONT_SIZE: f32 = 12.0;
const MAX_COLS: u32 = 64;
const MAX_ROWS: u32 = 64;

/// A sheet and its computed values, ready to be drawn by [`SheetPreview`]. Rebuild it when the
/// sheet changes; keep it in a host's cache alongside the block.
pub struct SheetPreviewData {
    sheet: Sheet,
    calc: Calc,
}

impl SheetPreviewData {
    pub fn new(sheet: Sheet) -> Self {
        let mut calc = Calc::default();
        calc.run(&sheet, now_serial());
        Self { sheet, calc }
    }
}

/// The static thumbnail element for a [`SheetPreviewData`].
#[derive(IntoElement, Clone)]
pub struct SheetPreview {
    data: Rc<SheetPreviewData>,
}

impl SheetPreview {
    pub fn new(data: &Rc<SheetPreviewData>) -> Self {
        Self { data: data.clone() }
    }
}

impl RenderOnce for SheetPreview {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let t = theme::theme(dark);
        let data = self.data;
        canvas(|_, _, _| {}, move |bounds, _, window, cx| paint(&data, &t, bounds, window, cx)).size_full()
    }
}

fn text_font(bold: bool, italic: bool) -> Font {
    Font {
        family: ".SystemUIFont".into(),
        weight: FontWeight(if bold { 600.0 } else { 400.0 }),
        style: if italic { FontStyle::Italic } else { FontStyle::Normal },
        ..Default::default()
    }
}

fn shape(text: &str, font: Font, color: Hsla, window: &Window) -> ShapedLine {
    let run = TextRun { len: text.len(), font, color, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(SharedString::from(text.to_string()), px(FONT_SIZE), &[run], None)
}

#[allow(dead_code)]
fn paint_text(text: &str, x: Pixels, y: Pixels, w: Pixels, align: TextAlign, font: Font, color: Hsla, window: &mut Window, cx: &mut App) {
    if text.is_empty() {
        return;
    }
    let line = shape(text, font, color, window);
    let x = match align {
        TextAlign::Left => x + px(PAD),
        TextAlign::Center => x + (w - line.width) / 2.,
        TextAlign::Right => x + w - px(PAD) - line.width,
    };
    let _ = line.paint(point(x, y), px(ROW_H), TextAlign::Left, None, window, cx);
}

fn fit(text: &str, bold: bool, room: f32) -> String {
    if text.is_empty() || room <= 0. {
        return String::new();
    }
    let est = |s: &str| theme::text_width(s, bold) * FONT_SIZE / 13.0;
    if est(text) <= room {
        return text.to_string();
    }
    let mut cut = text.chars().collect::<String>();
    while cut.chars().count() > 1 && est(&format!("{cut}…")) > room {
        cut.pop();
    }
    format!("{cut}…")
}

fn paint(data: &SheetPreviewData, t: &Theme, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let (sheet, calc) = (&data.sheet, &data.calc);
    window.paint_quad(fill(bounds, t.bg));
    let header = Bounds::new(bounds.origin, size(bounds.size.width, px(HEAD_H)));
    window.paint_quad(fill(header, t.header));
    window.paint_quad(fill(Bounds::new(bounds.origin, size(px(GUTTER), bounds.size.height)), t.header));
    let (grid_left, grid_top) = (bounds.left() + px(GUTTER), bounds.top() + px(HEAD_H));
    // Columns and rows that fit the preview.
    let mut cols: Vec<(u32, Pixels, Pixels)> = vec![];
    let mut x = grid_left;
    let mut col = 0;
    while col < sheet.cols() && x < bounds.right() && col < MAX_COLS {
        let w = px(sheet.width(col));
        cols.push((col, x, w));
        x += w;
        col += 1;
    }
    let mut rows: Vec<(u32, Pixels)> = vec![];
    let mut y = grid_top;
    let mut row = 0;
    while row < sheet.rows() && y < bounds.bottom() && row < MAX_ROWS {
        rows.push((row, y));
        y += px(ROW_H);
        row += 1;
    }
    let ui = text_font(false, false);
    // Column letters and row numbers.
    for &(c, cx0, w) in &cols {
        let label = col_name(c);
        let line = shape(&label, ui.clone(), t.muted, window);
        let _ = line.paint(point(cx0 + (w - line.width) / 2., bounds.top()), px(HEAD_H), TextAlign::Left, None, window, cx);
    }
    for &(r, y0) in &rows {
        let label = (r + 1).to_string();
        let line = shape(&label, ui.clone(), t.muted, window);
        let _ = line.paint(point(bounds.left() + (px(GUTTER) - line.width) / 2., y0), px(ROW_H), TextAlign::Left, None, window, cx);
    }
    // Cells: fills, then text.
    for &(r, y0) in &rows {
        for &(c, x0, w) in &cols {
            let p = Pos::new(c, r);
            let style = sheet.style(p);
            let cell = Bounds::new(point(x0, y0), size(w, px(ROW_H)));
            if let Some(tint) = style.fill {
                window.paint_quad(fill(cell, t.fill(tint)));
            }
            let value = calc.value(p);
            let shown = calc.display(sheet, p);
            if shown.is_empty() {
                continue;
            }
            let ink = match (&value, style.color) {
                (Value::Err(_), _) => t.danger,
                (_, Some(tint)) => t.ink(tint),
                _ => t.text_on(style.fill),
            };
            let align = style.align.unwrap_or(match value {
                Value::Num(_) => HAlign::Right,
                Value::Bool(_) | Value::Err(_) => HAlign::Center,
                _ => HAlign::Left,
            });
            let room = f32::from(w) - 2. * PAD;
            let shown = fit(&shown.replace('\n', " "), style.bold, room);
            let line = shape(&shown, text_font(style.bold, style.italic), ink, window);
            let tx = match align {
                HAlign::Left => x0 + px(PAD),
                HAlign::Center => x0 + (w - line.width) / 2.,
                HAlign::Right => x0 + w - px(PAD) - line.width,
            };
            let _ = line.paint(point(tx, y0), px(ROW_H), TextAlign::Left, None, window, cx);
        }
    }
    // Ruling: one hairline per column and row, then the header edges.
    let line = t.line;
    let grid = Bounds::from_corners(point(grid_left, grid_top), bounds.bottom_right());
    for &(_, x0, w) in &cols {
        window.paint_quad(fill(Bounds::new(point(x0 + w - px(1.), grid_top), size(px(1.), grid.size.height)), line));
    }
    for &(_, y0) in &rows {
        window.paint_quad(fill(Bounds::new(point(grid_left, y0 + px(ROW_H - 1.)), size(grid.size.width, px(1.))), line));
    }
    window.paint_quad(fill(Bounds::new(point(bounds.left(), bounds.top() + px(HEAD_H - 1.)), size(bounds.size.width, px(1.))), t.edge));
    window.paint_quad(fill(Bounds::new(point(bounds.left() + px(GUTTER - 1.), bounds.top()), size(px(1.), bounds.size.height)), t.edge));
    let _ = HAlign::Left;
}
