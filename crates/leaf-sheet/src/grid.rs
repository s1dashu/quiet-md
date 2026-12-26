//! The grid: where cells are, what the pointer does to them, and how they draw.
//!
//! Only what's in view is built, and an empty cell builds nothing: the ruling is one set of lines
//! and the selection one box, however large the sheet.

use std::cell::Cell as StdCell;
use std::rc::Rc;

use gpui_kit::base::input::Input as BaseInput;
use gpui_kit::base::{Scrollbar, ScrollbarHandle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::sheet::{Hold, SheetState};
use crate::edit::Place;
use crate::engine::{Format, HAlign, Pos, Rect, Sheet, TextMode, Value, col_name, parse, value};
use crate::theme::{FontExt, Theme, cell_font, font, text_width, wrapped};

pub const ROW_H: f32 = 26.0;
/// One line of wrapped text, and the room above and below a wrapped cell's lines.
pub const LINE_H: f32 = 16.0;
const V_PAD: f32 = 5.0;
/// The strip of column letters.
pub const HEAD_H: f32 = 24.0;
/// The strip of row numbers.
pub const GUTTER: f32 = 44.0;
const PAD: f32 = 7.0;
/// Rows and columns drawn past each edge, so a small scroll rebuilds nothing.
const SPARE: u32 = 6;

/// A half-open range of rows and columns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Band {
    pub cols: (u32, u32),
    pub rows: (u32, u32),
}

fn col_x(sheet: &Sheet, col: u32) -> f32 {
    (0..col).map(|c| sheet.width(c)).sum()
}

fn col_at(sheet: &Sheet, x: f32) -> u32 {
    let mut edge = 0.0;
    for c in 0..sheet.cols() {
        edge += sheet.width(c);
        if x < edge {
            return c;
        }
    }
    sheet.cols() - 1
}

/// The first row that scrolls. A header row is drawn with the column letters instead.
fn first_row(sheet: &Sheet) -> u32 {
    u32::from(sheet.header)
}

fn strip_height(sheet: &Sheet) -> f32 {
    HEAD_H + first_row(sheet) as f32 * ROW_H
}

/// The top of each row in sheet coordinates: `row_top[r]` is the y of row `r`'s top, and the
/// list ends one past the last row. A row holding wrapped text is as tall as its lines need.
pub fn row_tops(app: &SheetState) -> Vec<f32> {
    let sheet = app.sheet();
    let rows = sheet.rows();
    let first = first_row(sheet);
    let mut lines: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for (p, cell) in sheet.cells() {
        if p.row < first || cell.style.mode != TextMode::Wrap {
            continue;
        }
        let shown = app.calc.display(sheet, *p);
        if shown.is_empty() {
            continue;
        }
        let room = (sheet.width(p.col) - 2.0 * PAD).max(1.0);
        let n = wrapped(&shown, room, cell.style.bold).len();
        if n > 1 {
            let at = lines.entry(p.row).or_insert(1);
            *at = (*at).max(n);
        }
    }
    let mut tops = Vec::with_capacity(rows as usize + 1);
    let mut y = 0.0f32;
    tops.push(0.0);
    for r in 0..rows {
        let h = match lines.get(&r) {
            Some(&n) => (n as f32 * LINE_H + 2.0 * V_PAD).max(ROW_H),
            None => ROW_H,
        };
        y += h;
        tops.push(y);
    }
    tops
}

/// The y of row `r`'s top below the strip, and how tall the row is.
fn row_y(app: &SheetState, r: u32) -> f32 {
    let sheet = app.sheet();
    let first = first_row(sheet);
    match (app.row_top.get(r as usize), app.row_top.get(first as usize)) {
        (Some(&y), Some(&base)) => y - base,
        _ => r.saturating_sub(first) as f32 * ROW_H,
    }
}

fn row_h(app: &SheetState, r: u32) -> f32 {
    match (app.row_top.get(r as usize), app.row_top.get(r as usize + 1)) {
        (Some(&a), Some(&b)) => b - a,
        _ => ROW_H,
    }
}

/// The height of every scrolling row together.
fn body_h(app: &SheetState) -> f32 {
    let sheet = app.sheet();
    let rows = sheet.rows();
    match (app.row_top.get(rows as usize), app.row_top.get(first_row(sheet) as usize)) {
        (Some(&end), Some(&base)) => end - base,
        _ => (rows - first_row(sheet)) as f32 * ROW_H,
    }
}

/// The row at `y`, measured from the top of the scrolling rows.
fn row_at(app: &SheetState, y: f32) -> u32 {
    let sheet = app.sheet();
    let first = first_row(sheet);
    let rows = sheet.rows();
    if app.row_top.len() == rows as usize + 1 && rows > 0 {
        let target = app.row_top[first as usize] + y.max(0.0);
        let (mut lo, mut hi) = (first as usize, rows as usize);
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if app.row_top[mid] <= target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        return (lo as u32).min(rows - 1);
    }
    ((y / ROW_H).floor().max(0.0) as u32 + first).min(rows - 1)
}

/// The rows and columns that fall in the viewport.
fn visible(app: &SheetState) -> Band {
    let sheet = app.sheet();
    let [sx, sy] = app.scroll;
    let [_, _, w, h] = app.viewport.get();
    Band {
        cols: (
            col_at(sheet, sx),
            col_at(sheet, sx + (w - GUTTER).max(0.0)) + 1,
        ),
        rows: (
            row_at(app, sy),
            row_at(app, sy + (h - strip_height(sheet)).max(0.0)) + 1,
        ),
    }
}

pub fn band(app: &SheetState) -> Band {
    let v = visible(app);
    let sheet = app.sheet();
    Band {
        cols: (
            v.cols.0.saturating_sub(SPARE / 2),
            (v.cols.1 + SPARE / 2).min(sheet.cols()),
        ),
        rows: (
            v.rows.0.saturating_sub(SPARE * 2).max(first_row(sheet)),
            (v.rows.1 + SPARE * 2).min(sheet.rows()),
        ),
    }
}

pub fn step(sheet: &Sheet, p: Pos, (dc, dr): (i32, i32)) -> Pos {
    let to =
        |at: u32, d: i32, n: u32| (i64::from(at) + i64::from(d)).clamp(0, i64::from(n) - 1) as u32;
    Pos::new(to(p.col, dc, sheet.cols()), to(p.row, dr, sheet.rows()))
}

/// Scrolls just far enough to show a cell.
pub fn reveal(app: &mut SheetState, p: Pos) {
    let sheet = app.sheet();
    let [sx, sy] = app.scroll;
    let [_, _, w, h] = app.viewport.get();
    let nudge = |at: f32, lo: f32, hi: f32, room: f32| {
        if lo < at || hi - lo > room {
            lo
        } else if hi > at + room {
            hi - room
        } else {
            at
        }
    };
    // Room past the cell for the fill handle, which hangs 6pt over its corner. The last row and
    // column have no handle, and nothing to scroll past.
    let hang = |at: u32, n: u32| if at + 1 < n { 6.0 } else { 0.0 };
    let x0 = col_x(sheet, p.col);
    let x = nudge(
        sx,
        x0,
        x0 + sheet.width(p.col) + hang(p.col, sheet.cols()),
        w - GUTTER,
    );
    let y = match p.row.checked_sub(first_row(sheet)) {
        Some(_) => nudge(
            sy,
            row_y(app, p.row),
            row_y(app, p.row) + row_h(app, p.row) + hang(p.row, sheet.rows()),
            h - strip_height(sheet),
        ),
        None => sy,
    };
    if [x, y] != [sx, sy] {
        app.scroll = [x.max(0.0), y.max(0.0)];
        publish(app);
    }
    app.band = band(app);
}

/// The furthest the grid can scroll in each direction for a viewport of `[w, h]`.
pub fn scroll_max(app: &SheetState, [w, h]: [f32; 2]) -> [f32; 2] {
    let sheet = app.sheet();
    let width = col_x(sheet, sheet.cols());
    let height = body_h(app);
    [
        (width - (w - GUTTER)).max(0.0),
        (height - (h - strip_height(sheet))).max(0.0),
    ]
}

/// Copies the grid's own scroll offset into the shared state the scrollbars read.
pub fn publish(app: &SheetState) {
    let [_, _, cw, ch] = app.scrollbar.get();
    app.scrollbar.set([app.scroll[0], app.scroll[1], cw, ch]);
}

/// Scrolls by `(dx, dy)` pixels, keeping the sheet's edge from passing the viewport's.
pub fn scroll_by(app: &mut SheetState, dx: f32, dy: f32) {
    let [_, _, w, h] = app.viewport.get();
    let [max_x, max_y] = scroll_max(app, [w, h]);
    app.scroll[0] = (app.scroll[0] + dx).clamp(0.0, max_x);
    app.scroll[1] = (app.scroll[1] + dy).clamp(0.0, max_y);
    publish(app);
    app.band = band(app);
}

/// The grid's scroll offset and range, shared with the overlay scrollbars.
#[derive(Clone)]
pub struct GridScroll {
    /// `[x, y, content_w, content_h]`: the offset the scrollbars see and the full scrollable size.
    state: Rc<StdCell<[f32; 4]>>,
    /// The grid's rect in the window: `[x, y, w, h]`.
    viewport: Rc<StdCell<[f32; 4]>>,
}

impl ScrollbarHandle for GridScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        let [x, y, w, h] = self.viewport.get();
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }

    fn offset(&self) -> Point<Pixels> {
        let [x, y, ..] = self.state.get();
        point(px(-x), px(-y))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let [_, _, cw, ch] = self.state.get();
        let [_, _, vw, vh] = self.viewport.get();
        self.state.set([
            (-f32::from(offset.x)).clamp(0.0, (cw - vw).max(0.0)),
            (-f32::from(offset.y)).clamp(0.0, (ch - vh).max(0.0)),
            cw,
            ch,
        ]);
    }

    fn content_size(&self) -> Size<Pixels> {
        let [_, _, cw, ch] = self.state.get();
        size(px(cw), px(ch))
    }
}

/// Where in the grid a press began, which decides what dragging does.
#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Body,
    /// The column letters, and the header row under them.
    Strip,
    Gutter,
    Corner,
}

/// The cell under a point in the window.
fn cell_at(app: &SheetState, x: f32, y: f32, from: Zone) -> Pos {
    let sheet = app.sheet();
    let [vx, vy, ..] = app.viewport.get();
    let [sx, sy] = app.scroll;
    let top = strip_height(sheet);
    let row = if sheet.header && y - vy < top && (from == Zone::Strip || sy == 0.0) {
        0
    } else {
        row_at(app, y - vy - top + sy)
    };
    Pos::new(col_at(sheet, x - vx - GUTTER + sx), row)
}

impl SheetState {
    fn press(
        &mut self,
        x: f32,
        y: f32,
        shift: bool,
        zone: Zone,
        window: &mut Window,
        cx: &mut Context<SheetState>,
    ) {
        let p = cell_at(self, x, y, zone);
        let (last_col, last_row) = (self.sheet().cols() - 1, self.sheet().rows() - 1);
        // Pressing a cell while a formula is being written names it there instead.
        if self.can_point(cx) && matches!(zone, Zone::Body | Zone::Gutter) {
            let (a, b) = match zone {
                Zone::Gutter => (Pos::new(0, p.row), Pos::new(last_col, p.row)),
                _ => (p, p),
            };
            self.hold = Some(Hold::Point(a));
            self.point_at(a, b, window, cx);
            return;
        }
        // Pressing anywhere else leaves whatever was being edited, keeping it.
        self.commit(window, cx);
        let letters = zone == Zone::Strip && y - self.viewport.get()[1] < HEAD_H;
        let from = self.sel().active;
        match zone {
            Zone::Corner => { self.select(Pos::new(0, 0), Pos::new(last_col, last_row)); }
            Zone::Gutter => {
                self.select(
                    Pos::new(0, if shift { from.row } else { p.row }),
                    Pos::new(last_col, p.row),
                );
                self.hold = Some(Hold::Rows);
            }
            Zone::Strip if letters => {
                self.select(
                    Pos::new(if shift { from.col } else { p.col }, 0),
                    Pos::new(p.col, last_row),
                );
                self.hold = Some(Hold::Columns);
            }
            _ => {
                self.select(if shift { from } else { p }, p);
                self.hold = Some(Hold::Select);
            }
        }
    }

    /// A right press in the grid: select what was pressed if it is outside the selection, then
    /// offer the cell menu there.
    fn context(
        &mut self,
        x: f32,
        y: f32,
        zone: Zone,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<SheetState>,
    ) {
        let p = cell_at(self, x, y, zone);
        let (last_col, last_row) = (self.sheet().cols() - 1, self.sheet().rows() - 1);
        if !self.sel().rect().contains(p) {
            match zone {
                Zone::Gutter => self.select(Pos::new(0, p.row), Pos::new(last_col, p.row)),
                Zone::Strip => self.select(Pos::new(p.col, 0), Pos::new(p.col, last_row)),
                _ => self.select(p, p),
            }
        }
        self.commit(window, cx);
        if !self.features.context_menu {
            return;
        }
        let r = self.sel().rect();
        let ways = crate::actions::sort_ways(self.sheet(), r, &self.calc);
        let image = self.features.images && self.active_image().is_some();
        self.popup(
            window,
            cx,
            at,
            crate::actions::cell_menu(r.rows() as usize, r.cols() as usize, ways, image),
        );
    }

    /// Ends a held drag: a fill lands, and a column width stays as one undoable change.
    fn release(&mut self, window: &mut Window, cx: &mut Context<SheetState>) {
        self.drag_pos = None;
        match self.hold.take() {
            Some(Hold::Fill(dst)) => {
                let src = self.sel().rect();
                if dst != src {
                    self.change(|s| s.fill(src, dst));
                    self.select(dst.min, dst.max);
                    cx.notify();
                }
            }
            Some(Hold::Resize { col, from, .. }) => {
                let to = self.sheet().width(col);
                if to != from {
                    self.sheet.set_width(col, from);
                    self.change(|s| s.set_width(col, to));
                    cx.notify();
                }
            }
            _ => {}
        }
        let _ = window;
    }

    /// Whether a press at window x is on the edge between two column letters.
    fn near_col_edge(&self, x: f32) -> bool {
        let sheet = self.sheet();
        let [vx, ..] = self.viewport.get();
        let at = x - vx - GUTTER + self.scroll[0];
        let mut edge = 0.0;
        for c in 0..sheet.cols() {
            edge += sheet.width(c);
            if (at - edge).abs() <= 5.0 {
                return true;
            }
        }
        false
    }

    /// The width a column needs to show the widest thing in it.
    fn fitted_width(&self, col: u32) -> f32 {
        let sheet = self.sheet();
        let all = Rect::new(Pos::new(col, 0), Pos::new(col, sheet.rows()));
        let widest = sheet
            .filled(all)
            .into_iter()
            .map(|p| text_width(&self.calc.display(sheet, p), sheet.style(p).bold))
            .fold(0.0, f32::max);
        if widest == 0.0 {
            crate::engine::sheet::DEFAULT_COL_WIDTH
        } else {
            widest + 2.0 * PAD + 4.0
        }
    }

    /// What a held drag does with the pointer at `(x, y)`.
    fn apply_drag(&mut self, x: f32, y: f32, window: &mut Window, cx: &mut Context<SheetState>) {
        if let Some(Hold::Resize {
            col,
            from,
            start_x,
        }) = self.hold
        {
            let to = (from + (x - start_x)).max(30.0);
            self.sheet.set_width(col, to);
            self.row_top = row_tops(self);
            self.band = band(self);
            return;
        }
        let (last_col, last_row) = (self.sheet().cols() - 1, self.sheet().rows() - 1);
        let active = self.sel().active;
        match self.hold {
            Some(Hold::Fill(_)) => {
                // The source is where the selection stayed while the handle moved.
                let src = self.sel().rect();
                let p = cell_at(self, x, y, Zone::Body);
                self.hold = Some(Hold::Fill(fill_target(src, p)));
            }
            Some(Hold::Point(a)) => {
                let p = cell_at(self, x, y, Zone::Body);
                if a != p || self.can_point(cx) {
                    self.point_at(a, p, window, cx);
                }
            }
            Some(Hold::Select) => {
                let p = cell_at(self, x, y, Zone::Body);
                self.select(active, p);
            }
            Some(Hold::Columns) => {
                let p = cell_at(self, x, y, Zone::Strip);
                self.select(Pos::new(active.col, 0), Pos::new(p.col, last_row));
            }
            Some(Hold::Rows) => {
                let p = cell_at(self, x, y, Zone::Gutter);
                self.select(Pos::new(0, active.row), Pos::new(last_col, p.row));
            }
            _ => {}
        }
    }

    /// The pointer moved while a button is held.
    fn pointer_move(&mut self, x: f32, y: f32, window: &mut Window, cx: &mut Context<SheetState>) {
        if self.hold.is_none() {
            return;
        }
        self.drag_pos = Some([x, y]);
        self.apply_drag(x, y, window, cx);
        if !matches!(self.hold, Some(Hold::Resize { .. })) {
            self.follow(x, y, window, cx);
        }
    }

    /// Whether `(x, y)` is past the edge of the grid body, and which way that pulls.
    fn edge_pull(&self, x: f32, y: f32) -> (f32, f32) {
        let [vx, vy, vw, vh] = self.viewport.get();
        let top = strip_height(self.sheet());
        let dx = if x > vx + vw {
            48.0
        } else if x < vx + GUTTER {
            -48.0
        } else {
            0.0
        };
        let dy = if y > vy + vh {
            ROW_H
        } else if y < vy + top {
            -ROW_H
        } else {
            0.0
        };
        (dx, dy)
    }

    /// Scrolls a held drag that has gone past the grid's edge, and keeps it scrolling while the
    /// pointer stays there.
    fn follow(&mut self, x: f32, y: f32, window: &mut Window, cx: &mut Context<SheetState>) {
        let (dx, dy) = self.edge_pull(x, y);
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        scroll_by(self, dx, dy);
        // What the pointer is over changed as the sheet moved under it.
        self.apply_drag(x, y, window, cx);
        if !self.drag_scroll {
            self.drag_scroll = true;
            let task = cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(40))
                        .await;
                    let keep = this.update_in(cx, |this, window, cx| {
                        if this.hold.is_none() || this.drag_pos.is_none() {
                            this.drag_scroll = false;
                            return false;
                        }
                        if let Some([x, y]) = this.drag_pos {
                            let (dx, dy) = this.edge_pull(x, y);
                            if dx != 0.0 || dy != 0.0 {
                                scroll_by(this, dx, dy);
                                this.apply_drag(x, y, window, cx);
                                cx.notify();
                            }
                        }
                        true
                    });
                    if !matches!(keep, Ok(true)) {
                        break;
                    }
                }
            });
            task.detach();
        }
    }
}

/// The block the fill handle would cover with the pointer over `p`: the source grown along
/// whichever axis the pointer is furthest along.
fn fill_target(src: Rect, p: Pos) -> Rect {
    let past = |at: u32, lo: u32, hi: u32| {
        if at < lo {
            lo - at
        } else {
            at.saturating_sub(hi)
        }
    };
    let down = past(p.row, src.min.row, src.max.row);
    let across = past(p.col, src.min.col, src.max.col);
    if down == 0 && across == 0 {
        src
    } else if down >= across {
        Rect::new(
            Pos::new(src.min.col, src.min.row.min(p.row)),
            Pos::new(src.max.col, src.max.row.max(p.row)),
        )
    } else {
        Rect::new(
            Pos::new(src.min.col.min(p.col), src.min.row),
            Pos::new(src.max.col.max(p.col), src.max.row),
        )
    }
}

fn fill_handle(t: &Theme, x: f32, y: f32) -> Div {
    boxed(x - 7.0, y - 7.0, 14.0, 14.0)
        .flex()
        .items_center()
        .justify_center()
        .cursor_crosshair()
        .child(
            div()
                .w(px(8.0))
                .h(px(8.0))
                .rounded(px(4.0))
                .bg(t.accent)
                .border_1()
                .border_color(t.bg),
        )
}

fn boxed(x: f32, y: f32, w: f32, h: f32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w))
        .h(px(h))
}

/// An absolutely positioned box whose size comes from its other edges or its children.
fn layer(l: f32, t: f32) -> Div {
    div().absolute().left(px(l)).top(px(t))
}

/// Fills, text, ruling, selection for the scrolling body (rows below a header row).
fn body(this: &SheetState, t: &Theme, hair: f32, cx: &mut Context<SheetState>) -> Vec<AnyElement> {
    let sheet = this.sheet();
    let Band { cols, rows } = this.band;
    let [sx, sy] = this.scroll;
    let first = first_row(sheet);
    let y_of = |r: u32| row_y(this, r);
    let (x0, x1) = (
        col_x(sheet, cols.0) - sx,
        col_x(sheet, cols.1) - sx,
    );
    let (y0, y1) = (
        if rows.0 <= first { 0.0 } else { y_of(rows.0) - sy },
        y_of(rows.1) - sy,
    );
    let mut out: Vec<AnyElement> = Vec::new();
    let editing = this.editing.as_ref().map(|e| e.pos);
    let preedit = !this.ime_preedit.is_empty();
    let active = this.sel().active;

    let mut texts: Vec<AnyElement> = Vec::new();
    let mut x = col_x(sheet, cols.0) - sx;
    for c in cols.0..cols.1 {
        let w = sheet.width(c);
        let lo = rows.0.max(first);
        for (p, cell) in sheet
            .cells()
            .range(Pos::new(c, lo)..Pos::new(c, rows.1))
        {
            let y = y_of(p.row) - sy;
            let rh = row_h(this, p.row);
            if let Some(tint) = cell.style.fill {
                out.push(
                    boxed(x - hair, y - hair, w + hair, rh + hair)
                        .bg(t.fill(tint))
                        .into_any_element(),
                );
            }
            if !cell.input.is_empty() && editing != Some(*p) && !(preedit && *p == active) {
                texts.push(cell_text(this, t, *p, x, y, w, rh).into_any_element());
            }
        }
        x += w;
    }
    // Over the fills, so a filled cell keeps its lines.
    for row in rows.0..rows.1 {
        out.push(
            boxed(x0, y_of(row + 1) - sy - hair, x1 - x0, hair)
                .bg(t.line)
                .into_any_element(),
        );
    }
    let mut x = col_x(sheet, cols.0) - sx;
    for c in cols.0..cols.1 {
        x += sheet.width(c);
        out.push(boxed(x - hair, y0, hair, y1 - y0).bg(t.line).into_any_element());
    }
    out.extend(texts);
    out.extend(marks(this, t, first, cx).into_iter().map(IntoElement::into_any_element));
    if let Some(e) = &this.editing
        && e.pos.row >= first
        && (rows.0..rows.1).contains(&e.pos.row)
    {
        let y = row_y(this, e.pos.row) - sy;
        out.push(editor(this, t, y, sx, cx));
        if e.place == Place::Cell {
            let ax = col_x(sheet, e.pos.col) - sx;
            let below = row_h(this, e.pos.row);
            if let Some(panel) = assist(this, t, ax, y + below + 4.0, cx) {
                out.push(panel.into_any_element());
            }
        }
    }
    if preedit && active.row >= first && (rows.0..rows.1).contains(&active.row) {
        let x = col_x(sheet, active.col) - sx;
        let y = row_y(this, active.row) - sy;
        out.push(
            preedit_text(
                t,
                &this.ime_preedit,
                x,
                y,
                sheet.width(active.col),
                row_h(this, active.row),
            )
            .into_any_element(),
        );
    }
    out
}

/// Text an input method is composing over the active cell: the accent colour, not yet in the cell.
fn preedit_text(t: &Theme, text: &str, x: f32, y: f32, w: f32, h: f32) -> Div {
    boxed(x, y, w, h)
        .px(px(PAD))
        .flex()
        .items_center()
        .overflow_hidden()
        .child(
            div()
                .font_spec(cell_font(false, false))
                .text_color(t.accent)
                .truncate()
                .child(text.to_string()),
        )
}

/// The function names that finish the word being typed, or the arguments the caret is among.
fn assist(this: &SheetState, t: &Theme, x: f32, y: f32, cx: &mut Context<SheetState>) -> Option<Div> {
    let options = this.completions(cx);
    let panel = |content: Div| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .bg(t.panel)
            .rounded(px(8.0))
            .border_1()
            .border_color(t.edge)
            .shadow_md()
            .child(content)
    };
    if options.is_empty() {
        let f = this.signature(cx)?;
        return Some(panel(
            div()
                .flex()
                .flex_row()
                .px(px(10.0))
                .py(px(7.0))
                .gap(px(2.0))
                .child(
                    div()
                        .font_spec(font(12.0, 600.0))
                        .text_color(t.text)
                        .child(f.name),
                )
                .child(
                    div()
                        .font_spec(font(12.0, 400.0))
                        .text_color(t.muted)
                        .child(format!("({})", f.args)),
                ),
        ));
    }
    let pick = this.editing.as_ref()?.pick.min(options.len() - 1);
    let rows = options.into_iter().enumerate().map(|(i, f)| {
        let on = i == pick;
        let (ink, sub) = if on {
            (t.on_accent, t.on_accent.opacity(0.8))
        } else {
            (t.text, t.muted)
        };
        let name = f.name;
        let help = f.help;
        div()
            .id(SharedString::from(format!("fn-{}", name)))
            .flex()
            .flex_row()
            .w_full()
            .h(px(26.0))
            .px(px(8.0))
            .gap(px(12.0))
            .items_center()
            .rounded(px(6.0))
            .when(on, |r| r.bg(t.accent))
            .when(!on, |r| r.hover(|s| s.bg(t.hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.complete(f, window, cx);
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .font_spec(font(12.0, 600.0))
                    .text_color(ink)
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .justify_end()
                    .font_spec(font(12.0, 400.0))
                    .text_color(sub)
                    .truncate()
                    .child(help),
            )
    });
    Some(panel(
        div()
            .w(px(340.0))
            .p(px(5.0))
            .flex()
            .flex_col()
            .children(rows),
    ))
}

/// The open cell: a text field over the cell that grows with its text, or for the formula bar
/// just the text it shows.
fn editor(this: &SheetState, t: &Theme, y: f32, sx: f32, cx: &mut Context<SheetState>) -> AnyElement {
    let Some(e) = &this.editing else {
        return div().into_any_element();
    };
    let p = e.pos;
    let sheet = this.sheet();
    let style = sheet.style(p);
    let x = col_x(sheet, p.col) - sx;
    let w0 = sheet.width(p.col);
    let rh = row_h(this, p.row);
    let shown = this.input_text(cx);
    if e.place == Place::Bar {
        let ink = style
            .color
            .map_or(t.text_on(style.fill), |c| t.ink(c));
        return boxed(x, y, w0, rh)
            .px(px(PAD))
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .font_spec(cell_font(style.bold, style.italic))
                    .text_color(ink)
                    .truncate()
                    .child(shown),
            )
            .into_any_element();
    }
    let ink = style.color.map_or(t.text_on(None), |c| t.ink(c));
    let edge = this.scroll[0] + this.viewport.get()[2] - GUTTER - 8.0;
    let want = text_width(&shown, style.bold) + 2.0 * PAD + 16.0;
    let w = want.min(edge - x).max(w0);
    div()
        .absolute()
        .left(px(x - 1.0))
        .top(px(y - 1.0))
        .w(px(w + 2.0))
        .h(px(rh + 2.0))
        .bg(t.bg)
        .border_2()
        .border_color(t.accent)
        .rounded(px(4.0))
        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if this.edit_key(ev, window, cx) {
                cx.stop_propagation();
            }
        }))
        .flex()
        .items_center()
        .child(crate::ui::observed(
            div()
                .id(Place::Cell.key())
                .flex_1()
                .min_w(px(0.0))
                .px(px(PAD))
                .font_spec(cell_font(style.bold, style.italic))
                .text_color(ink)
                .child(BaseInput::new(&this.input)),
        ))
        .into_any_element()
}

fn cell_text(this: &SheetState, t: &Theme, p: Pos, x: f32, y: f32, w: f32, h: f32) -> Div {
    let sheet = this.sheet();
    let style = sheet.style(p);
    // A picture fills its cell, fitted inside it with its shape kept.
    if this.features.images
        && let Some(key) = sheet.image(p)
    {
        if let Some(pic) = this.picture(key) {
            return boxed(x, y, w, h)
                .overflow_hidden()
                .px(px(1.0))
                .py(px(1.0))
                .flex()
                .items_center()
                .justify_center()
                .child(img(pic).w_full().h_full().object_fit(ObjectFit::Contain));
        }
        return boxed(x, y, w, h)
            .px(px(PAD))
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .font_spec(cell_font(style.bold, style.italic))
                    .text_color(t.muted)
                    .truncate()
                    .child(format!("Missing image · {}", sheet.input(p))),
            );
    }
    let computed = this.calc.values().get(&p);
    let value = computed.map_or(&Value::Empty, |c| &c.value);
    // A Spark value shows as the block characters `display` makes of it (▁▄▁█), as a spreadsheet
    // prints a trend in a cell; it falls through to the text below.
    let mut shown = this.calc.display(sheet, p);
    let align = style.align.unwrap_or(match value {
        Value::Num(_) => HAlign::Right,
        Value::Bool(_) | Value::Err(_) => HAlign::Center,
        _ => HAlign::Left,
    });
    let ink = match (value, style.color) {
        (Value::Err(_), _) => t.danger,
        (_, Some(tint)) => t.ink(tint),
        _ => t.text_on(style.fill),
    };
    // Wrapped text keeps to its column and breaks over as many lines as the row was made tall
    // for; the same lines the row height counted.
    if style.mode == TextMode::Wrap {
        let room = (w - 2.0 * PAD).max(1.0);
        let lines = wrapped(&shown, room, style.bold);
        let mut e = boxed(x, y, w, h)
            .px(px(PAD))
            .py(px(V_PAD))
            .flex()
            .flex_col()
            .overflow_hidden();
        e = match align {
            HAlign::Left => e.items_start(),
            HAlign::Center => e.items_center(),
            HAlign::Right => e.items_end(),
        };
        let rows = lines.into_iter().map(move |line| {
            let text = div()
                .min_w(px(0.0))
                .font_spec(cell_font(style.bold, style.italic))
                .text_color(ink)
                .truncate()
                .child(line);
            let row = div().w_full().h(px(LINE_H)).flex().items_center();
            match align {
                HAlign::Left => row.justify_start(),
                HAlign::Center => row.justify_center(),
                HAlign::Right => row.justify_end(),
            }
            .child(text)
        });
        return e.children(rows);
    }
    let need = text_width(&shown, style.bold);
    let room = w - 2.0 * PAD;
    let mut w = w;
    if let Value::Num(n) = value {
        if need > room {
            shown = squeeze(
                *n,
                computed.map_or(Format::Auto, |c| c.format),
                style.decimals,
                room,
                style.bold,
            );
        }
    } else if need > room && align != HAlign::Center && style.mode != TextMode::Clip {
        // Text runs on over empty neighbours unless the cell keeps to its column.
        let free = |c: u32| {
            let q = Pos::new(c, p.row);
            sheet.input(q).is_empty()
        };
        let mut c = p.col;
        while need > w - 2.0 * PAD {
            if align == HAlign::Right {
                if c == 0 || !free(c - 1) {
                    break;
                }
                c -= 1;
            } else {
                c += 1;
                if c >= sheet.cols() || !free(c) {
                    break;
                }
            }
            w += sheet.width(c);
        }
    }
    let mut e = boxed(x, y, w, h).px(px(PAD)).flex().items_center().overflow_hidden();
    e = match align {
        HAlign::Left => e.justify_start(),
        HAlign::Center => e.justify_center(),
        HAlign::Right => e.justify_end(),
    };
    e.child(
        div()
            .font_spec(cell_font(style.bold, style.italic))
            .text_color(ink)
            .truncate()
            .child(shown),
    )
}

/// A number too wide for its column, with fewer decimals until it fits, or `###`.
fn squeeze(n: f64, format: Format, decimals: Option<u8>, room: f32, bold: bool) -> String {
    if format == Format::Auto && decimals.is_none() {
        for digits in (1..10).rev() {
            let s = value::general(n, digits);
            let whole = s
                .trim_start_matches('-')
                .split('.')
                .next()
                .map_or(0, str::len);
            if whole > digits {
                break;
            }
            if text_width(&s, bold) <= room {
                return s;
            }
        }
    }
    let shown = value::display(&Value::Num(n), format, decimals);
    // The width is an estimate, so allow a little over before giving up on the number.
    if text_width(&shown, bold) <= room + 5.0 {
        shown
    } else {
        "###".into()
    }
}

fn rect_box(r: Rect, app: &SheetState, first: u32, sx: f32, sy: f32) -> (f32, f32, f32, f32) {
    let sheet = app.sheet();
    let top = r.min.row.max(first);
    let x = col_x(sheet, r.min.col) - sx;
    let w = col_x(sheet, r.max.col + 1) - col_x(sheet, r.min.col);
    let y = row_y(app, top) - sy;
    let h = row_y(app, r.max.row + 1) - row_y(app, top);
    (x, y, w, h)
}

/// The selection, the copied block, and references in the open formula.
fn marks(this: &SheetState, t: &Theme, first: u32, cx: &mut Context<SheetState>) -> Vec<Div> {
    let mut out = Vec::new();
    let sheet = this.sheet();
    let sel = this.sel();
    let r = sel.rect();
    let [sx, sy] = this.scroll;

    // Cells copied or cut, outlined until something else is copied.
    if let Some(c) = &this.clip
        && c.rect.max.row >= first
    {
        let (x, y, w, h) = rect_box(c.rect, this, first, sx, sy);
        out.push(
            boxed(x, y, w, h)
                .border_1()
                .border_color(t.accent.opacity(0.55))
                .rounded(px(2.0)),
        );
    }

    if let Some(e) = &this.editing {
        // Cells a formula being written names, each in its own colour.
        let text = this.input_text(cx);
        if text.starts_with('=') {
            for (i, (reference, _)) in parse::references(&text).iter().enumerate() {
                let rr = clamp_rect(sheet, reference.rect());
                if rr.max.row < first {
                    continue;
                }
                let (x, y, w, h) = rect_box(rr, this, first, sx, sy);
                let c = t.reference(i);
                out.push(
                    boxed(x, y, w, h)
                        .bg(c.opacity(0.08))
                        .border_1()
                        .border_color(c)
                        .rounded(px(2.0)),
                );
            }
        }
        // Writing in the formula bar keeps the cell in view under a border.
        if e.place == Place::Bar && e.pos.row >= first {
            let (x, y, w, h) = rect_box(Rect::cell(e.pos), this, first, sx, sy);
            out.push(
                boxed(x, y, w, h)
                    .border_2()
                    .border_color(t.accent)
                    .rounded(px(2.0)),
            );
        }
        return out;
    }

    if r.max.row < first {
        return out;
    }
    let (x, y, w, h) = rect_box(r, this, first, sx, sy);
    if !r.is_single() {
        out.push(
            boxed(x, y, w, h).bg(t.accent.opacity(if t.dark { 0.16 } else { 0.09 })),
        );
        if sel.active.row >= first {
            let (ax, ay, aw, ah) = rect_box(Rect::cell(sel.active), this, first, sx, sy);
            out.push(boxed(ax, ay, aw, ah).border_1().border_color(t.accent.opacity(0.6)));
        }
    }
    out.push(
        boxed(x, y, w, h)
            .border_2()
            .border_color(t.accent)
            .rounded(px(2.0)),
    );
    // The fill handle hangs over the selection's bottom-right corner.
    let whole = r.max.row + 1 == sheet.rows() || r.max.col + 1 == sheet.cols();
    if !whole && r.max.row >= first {
        let hx = col_x(sheet, r.max.col + 1) - sx;
        let hy = row_y(this, r.max.row + 1) - sy;
        let src = r;
        out.push(
            fill_handle(t, hx, hy).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.hold = Some(Hold::Fill(src));
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            ),
        );
    }
    if let Some(Hold::Fill(dst)) = this.hold
        && dst.max.row >= first
    {
        let top = dst.min.row.max(first);
        let dx = col_x(sheet, dst.min.col) - sx;
        let dy = row_y(this, top) - sy;
        let dw = col_x(sheet, dst.max.col + 1) - col_x(sheet, dst.min.col);
        let dh = row_y(this, dst.max.row + 1) - row_y(this, top);
        out.push(
            boxed(dx, dy, dw, dh)
                .bg(t.accent.opacity(0.06))
                .border_1()
                .border_color(t.accent)
                .rounded(px(2.0)),
        );
    }
    out
}

/// `r` cut to what lies on the sheet.
fn clamp_rect(sheet: &Sheet, r: Rect) -> Rect {
    let last = Pos::new(sheet.cols() - 1, sheet.rows() - 1);
    let cut = |p: Pos| Pos::new(p.col.min(last.col), p.row.min(last.row));
    Rect {
        min: cut(r.min),
        max: cut(r.max),
    }
}

fn heading(t: &Theme, on: bool, label: String) -> Div {
    let (ink, weight) = if on {
        (t.accent, 600.0)
    } else {
        (t.muted, 500.0)
    };
    let e = div()
        .flex()
        .items_center()
        .justify_center()
        .font_spec(font(11.0, weight))
        .text_color(ink)
        .child(label);
    if on {
        e.bg(t.accent.opacity(if t.dark { 0.18 } else { 0.10 }))
    } else {
        e
    }
}

/// The whole grid, filling the space left under the formula bar.
pub fn view(
    this: &SheetState,
    t: &Theme,
    cx: &mut Context<SheetState>,
    entity: Entity<SheetState>,
) -> impl IntoElement {
    let sheet = this.sheet();
    let [sx, sy] = this.scroll;
    let band = this.band;
    let sel = this.sel().rect();
    let hair = 1.0;
    let top = strip_height(sheet);
    let first = first_row(sheet);

    // Column letters.
    let mut letters = Vec::new();
    let mut x = col_x(sheet, band.cols.0) - sx;
    for c in band.cols.0..band.cols.1 {
        let w = sheet.width(c);
        let on = (sel.min.col..=sel.max.col).contains(&c);
        letters.push(
            heading(t, on, col_name(c))
                .absolute()
                .left(px(x))
                .top(px(0.0))
                .w(px(w))
                .h(px(HEAD_H)),
        );
        letters.push(
            boxed(x + w - 5.0, 0.0, 9.0, HEAD_H)
                .group("col-resize")
                .cursor_col_resize()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(2.0))
                        .h(px(HEAD_H - 8.0))
                        .rounded(px(1.0))
                        .bg(t.accent)
                        .opacity(0.0)
                        .group_hover("col-resize", |s| s.opacity(1.0)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        let from = this.sheet().width(c);
                        if ev.click_count == 2 {
                            let to = this.fitted_width(c);
                            this.change(|s| s.set_width(c, to));
                        } else {
                            this.hold = Some(Hold::Resize {
                                col: c,
                                from,
                                start_x: f32::from(ev.position.x),
                            });
                        }
                        cx.notify();
                    }),
                ),
        );
        x += w;
    }

    // The header row, when the sheet keeps one, under the letters and fixed in place.
    let mut head_cells: Vec<AnyElement> = Vec::new();
    if sheet.header {
        let editing = this.editing.as_ref().map(|e| e.pos);
        let preedit = !this.ime_preedit.is_empty();
        let active = this.sel().active;
        let mut x = col_x(sheet, band.cols.0) - sx;
        for c in band.cols.0..band.cols.1 {
            let w = sheet.width(c);
            let p = Pos::new(c, 0);
            if let Some(tint) = sheet.style(p).fill {
                head_cells.push(
                    boxed(x - hair, -hair, w + hair, ROW_H + hair)
                        .bg(t.fill(tint))
                        .into_any_element(),
                );
            }
            if !sheet.input(p).is_empty()
                && editing != Some(p)
                && !(preedit && active == p)
            {
                head_cells.push(cell_text(this, t, p, x, 0.0, w, ROW_H).into_any_element());
            }
            x += w;
        }
        if preedit && active.row == 0 {
            head_cells.push(
                preedit_text(
                    t,
                    &this.ime_preedit,
                    col_x(sheet, active.col) - sx,
                    0.0,
                    sheet.width(active.col),
                    ROW_H,
                )
                .into_any_element(),
            );
        }
        if editing.is_some_and(|p| p.row == 0) {
            head_cells.push(editor(this, t, 0.0, sx, cx));
        }
        // The selection's part in the kept first row.
        let sel = this.sel();
        let r = sel.rect();
        if r.min.row == 0 {
            let x = col_x(sheet, r.min.col) - sx;
            let w = col_x(sheet, r.max.col + 1) - col_x(sheet, r.min.col);
            if !r.is_single() && sel.active.row == 0 {
                let ax = col_x(sheet, sel.active.col) - sx;
                let aw = sheet.width(sel.active.col);
                head_cells.push(
                    boxed(ax, 0.0, aw, ROW_H)
                        .border_1()
                        .border_color(t.accent.opacity(0.6))
                        .into_any_element(),
                );
            }
            if this.editing.is_none() {
                head_cells.push(
                    boxed(x, 0.0, w, ROW_H)
                        .border_2()
                        .border_color(t.accent)
                        .rounded(px(2.0))
                        .into_any_element(),
                );
            }
        }
    }

    // Row numbers.
    let mut numbers = Vec::new();
    for r in band.rows.0..band.rows.1 {
        if r < first {
            continue;
        }
        let y = row_y(this, r) - sy;
        let on = (sel.min.row..=sel.max.row).contains(&r);
        numbers.push(
            heading(t, on, (r + 1).to_string())
                .absolute()
                .left(px(0.0))
                .top(px(y))
                .w(px(GUTTER))
                .h(px(row_h(this, r))),
        );
    }

    let body_cells = body(this, t, hair, cx);
    let corner_row = sheet.header;

    div()
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_hidden()
        .bg(t.bg)
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
            let (dx, dy) = match ev.delta {
                ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
                ScrollDelta::Lines(l) => (l.x * 16.0, l.y * 30.0),
            };
            scroll_by(this, -dx, -dy);
            cx.notify();
        }))
        // Body cells
        .child(
            layer(GUTTER, top)
                .right(px(0.0))
                .bottom(px(0.0))
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        // The press owns where focus goes (the grid, or the cell's editor on a
                        // double click), so the root's track-focus must not take it back.
                        window.prevent_default();
                        this.press(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            ev.modifiers.shift,
                            Zone::Body,
                            window,
                            cx,
                        );
                        let pointing = matches!(this.hold, Some(Hold::Point(_)));
                        if !pointing {
                            window.focus(&this.focus, cx);
                        }
                        if ev.click_count == 2 && !pointing {
                            // A picture opens in a preview; any other cell starts editing.
                            if !this.open_image_preview(cx) {
                                this.begin_edit(Place::Cell, None, window, cx);
                            }
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.context(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            Zone::Body,
                            ev.position,
                            window,
                            cx,
                        );
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) && this.hold.is_some() {
                        this.pointer_move(f32::from(ev.position.x), f32::from(ev.position.y), window, cx);
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                        this.release(window, cx);
                    }),
                )
                .children(body_cells),
        )
        // The frozen strips on top: column letters, header row, row numbers and corner.
        .child(
            layer(GUTTER, 0.0)
                .right(px(0.0))
                .h(px(HEAD_H))
                .overflow_hidden()
                .bg(t.header)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        // A press on a column's edge resizes it; the handle owns that press.
                        if this.near_col_edge(f32::from(ev.position.x)) {
                            return;
                        }
                        this.press(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            ev.modifiers.shift,
                            Zone::Strip,
                            window,
                            cx,
                        );
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.context(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            Zone::Strip,
                            ev.position,
                            window,
                            cx,
                        );
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) && this.hold.is_some() {
                        this.pointer_move(f32::from(ev.position.x), f32::from(ev.position.y), window, cx);
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                        this.release(window, cx);
                    }),
                )
                .children(letters),
        )
        .when(corner_row, |el| {
            el.child(
                layer(GUTTER, HEAD_H)
                    .right(px(0.0))
                    .h(px(ROW_H))
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            this.press(
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                                ev.modifiers.shift,
                                Zone::Strip,
                                window,
                                cx,
                            );
                            window.focus(&this.focus, cx);
                            // Double-clicking the kept first row's cells edits them too.
                            let on_letters = f32::from(ev.position.y) - this.viewport.get()[1] < HEAD_H;
                            if ev.click_count == 2 && !on_letters && !this.open_image_preview(cx) {
                                this.begin_edit(Place::Cell, None, window, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            this.context(
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                                Zone::Strip,
                                ev.position,
                                window,
                                cx,
                            );
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                        if ev.pressed_button == Some(MouseButton::Left) && this.hold.is_some() {
                            this.pointer_move(f32::from(ev.position.x), f32::from(ev.position.y), window, cx);
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                            this.release(window, cx);
                        }),
                    )
                    .children(head_cells),
            )
        })
        .child(
            layer(0.0, top)
                .bottom(px(0.0))
                .w(px(GUTTER))
                .overflow_hidden()
                .bg(t.header)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.press(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            ev.modifiers.shift,
                            Zone::Gutter,
                            window,
                            cx,
                        );
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.context(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            Zone::Gutter,
                            ev.position,
                            window,
                            cx,
                        );
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) && this.hold.is_some() {
                        this.pointer_move(f32::from(ev.position.x), f32::from(ev.position.y), window, cx);
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                        this.release(window, cx);
                    }),
                )
                .children(numbers),
        )
        .child(
            boxed(0.0, 0.0, GUTTER, top)
                .bg(t.header)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        this.press(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            ev.modifiers.shift,
                            Zone::Corner,
                            window,
                            cx,
                        );
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                        this.release(window, cx);
                    }),
                )
                .when(sheet.header, |el| {
                    el.child(
                        heading(t, sel.min.row == 0, "1".into())
                            .absolute()
                            .left(px(0.0))
                            .top(px(HEAD_H))
                            .w(px(GUTTER))
                            .h(px(ROW_H)),
                    )
                })
                .when(sheet.header, |el| {
                    el.child(boxed(0.0, HEAD_H - hair, GUTTER, hair).bg(t.edge))
                })
                .child(boxed(GUTTER - hair, 0.0, hair, top).bg(t.edge)),
        )
        .child(
            layer(GUTTER - hair, top - hair)
                .right(px(0.0))
                .h(px(hair))
                .bg(t.edge),
        )
        .child(
            layer(GUTTER - hair, top)
                .bottom(px(0.0))
                .w(px(hair))
                .bg(t.edge),
        )
        .when_some(summary(this, t), |el, pill| el.child(pill))
        // Writing in the formula bar floats its completions and signature over the grid's top.
        .when_some(
            this.editing
                .as_ref()
                .filter(|e| e.place == Place::Bar)
                .and_then(|_| assist(this, t, GUTTER + 8.0, 6.0, cx)),
            |el, panel| el.child(panel),
        )
        // While the grid has the keyboard but no cell is being edited, the grid itself is the
        // window's input method owner. Registering here (inside paint) tells the platform where
        // the active cell is, so the system input method composes over it and places its
        // candidate window there.
        .child({
            let active = this.sel().active;
            let (ax, ay) = if sheet.header && active.row == 0 {
                (GUTTER + col_x(sheet, active.col) - sx, HEAD_H)
            } else {
                (
                    GUTTER + col_x(sheet, active.col) - sx,
                    top + row_y(this, active.row) - sy,
                )
            };
            let aw = sheet.width(active.col).max(1.0);
            let ah = if sheet.header && active.row == 0 {
                ROW_H
            } else {
                row_h(this, active.row)
            };
            let focus = this.focus.clone();
            let ime_entity = entity.clone();
            canvas(
                |_bounds, _window, _cx| (),
                move |bounds, _, window, cx| {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, ime_entity.clone()), cx);
                },
            )
            .absolute()
            .left(px(ax))
            .top(px(ay))
            .w(px(aw))
            .h(px(ah))
        })
        // The scrollbars float over the grid's right and bottom edges.
        .when(this.features.scrollbars, |el| {
            el.child(
                Scrollbar::new(&GridScroll {
                    state: this.scrollbar.clone(),
                    viewport: this.viewport.clone(),
                })
                .styles(|s| {
                    s.track(|tr| tr.bg(transparent_black()))
                        .thumb(|th| th.bg(t.muted.opacity(0.4)).radius(px(3.0)))
                        .thumb_hover(|th| th.bg(t.muted.opacity(0.6)).radius(px(4.0)))
                        .thumb_active(|th| th.bg(t.muted.opacity(0.75)).radius(px(4.0)))
                }),
            )
        })
        // The grid's own bounds in the window, wherever the host has placed it. They drive hit
        // testing and the visible band, so a move or resize re-renders once with the new rect.
        .child({
            let viewport = this.viewport.clone();
            let weak = entity.downgrade();
            canvas(
                move |bounds, _window, cx| {
                    let b = [
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                    ];
                    if viewport.get() != b {
                        viewport.set(b);
                        let _ = weak.update(cx, |this, cx| {
                            this.sync_scrollbar();
                            this.band = crate::grid::band(this);
                            cx.notify();
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .w_full()
            .h_full()
        })
}

/// What the selected numbers come to, floating at the grid's bottom right.
fn summary(this: &SheetState, t: &Theme) -> Option<Div> {
    if this.editing.is_some() {
        return None;
    }
    let r = this.sel().rect();
    if r.is_single() {
        return None;
    }
    let s = this.calc.summary(r);
    if s.filled < 2 {
        return None;
    }
    let shown = |n: f64| value::display(&Value::Num(n), s.format, None);
    let mut parts = Vec::new();
    if s.numbers > 1 && s.format != Format::Date {
        parts.push(("Sum".to_string(), shown(s.sum)));
        let mean = s.sum / s.numbers as f64;
        let mean = if s.format == Format::Auto {
            value::general(value::round_half_up(mean, 2), 12)
        } else {
            shown(mean)
        };
        parts.push(("Average".to_string(), mean));
    }
    parts.push(("Count".to_string(), s.filled.to_string()));
    let pairs = parts.into_iter().map(|(name, v)| {
        div()
            .flex()
            .flex_row()
            .gap(px(5.0))
            .child(
                div()
                    .font_spec(font(12.0, 400.0))
                    .text_color(t.muted)
                    .child(name),
            )
            .child(
                div()
                    .font_spec(font(12.0, 600.0))
                    .text_color(t.text)
                    .child(v),
            )
    });
    Some(
        div()
            .absolute()
            .right(px(18.0))
            .bottom(px(14.0))
            .h(px(32.0))
            .px(px(14.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(16.0))
            .rounded(px(16.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.edge)
            .children(pairs),
    )
}
