//! 表格 (table blocks) on screen: the row and column bars with their insert
//! pins, column resizing and moving lines. The operations themselves are
//! `table_ops.rs`.

pub use super::table_ops::{CellSel, CellSelKind, first_row_text};
use super::core::Selection;
use super::render::{Env, R, Reveal};
use super::table_rows::{LONG, Near, Rows};
use super::view::Editor;
use crate::model::*;
use crate::editor_theme::{self as theme, Theme};
use crate::editor_ui::TipExt;
use gpui::{prelude::FluentBuilder, *};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;
use crate::design::Pointer;

/// Width of the row bar / height of the column bar.
const BAR: f32 = 10.;
/// How far into a cell from its left border a press selects the cell: its
/// left padding (8 in the Feishu style, 10 otherwise), so never on text.
const CELL_EDGE: f32 = 8.;
/// Outer corner radius of the cell grid.
/// `top: 26px` for the pinned header row.
const STICKY_TOP: f32 = 26.;

/// Window bounds of every bar segment (last frame), keyed by (table,
/// column bar?, index).
pub type Geo = Rc<RefCell<HashMap<(BlockId, bool, usize), Bounds<Pixels>>>>;

#[derive(Default)]
pub struct TableUi {
    /// The hovered insert point: (table, between columns?, boundary).
    pub insert: Option<(BlockId, bool, usize)>,
    pub drag: Option<Drag>,
    /// Lines being moved, as carried with the pointer (worked out as it moves: the bars' places
    /// are cleared before the table is drawn).
    pub lift: Option<Lift>,
    /// A table whose empty 表注 was asked for (表格菜单 › 添加标题), and whether its field has had the
    /// caret yet: the line shows till the caret has been in it and left (render.rs).
    pub caption_open: Option<(BlockId, bool)>,
    /// The pointer is on the toolbar's delete button: what would go turns red.
    pub danger: bool,
    pub filled: Option<Filled>,
    pub geo: Geo,
    /// Header rows pinned below the page top this frame, by table.
    pub stuck: Stuck,
    /// When a moving drag last scrolled the page (it runs while the pointer
    /// stays near the page's top or bottom edge).
    pub scrolled: Option<Instant>,
    /// Long tables' rows (table_rows.rs), and for them: the page's scroll and height this frame, what it
    /// shows of the list row being drawn, and where that row's top came out.
    pub rows: Rc<RefCell<HashMap<BlockId, Rows>>>,
    pub page: (ListOffset, f32),
    pub near: Option<Near>,
    pub row_top: Rc<Cell<Option<Pixels>>>,
    /// Each table's sideways scroll and its scrollbar.
    pub hscroll: RefCell<HashMap<BlockId, (ScrollHandle, Rc<super::scrollbar::Scrollbar>)>>,
}

impl TableUi {
    /// List row `ix` is drawn next: what the page can show of it, a page more each way (the list may
    /// still move by as much before it draws).
    pub(super) fn row_at(&mut self, ix: usize) {
        let (top, h) = self.page;
        let off = f32::from(top.offset_in_item);
        self.near = Some(if ix == top.item_ix { Near::Span(off - h, off + 2. * h) } else if ix > top.item_ix { Near::Span(-h, 2. * h) } else { Near::End(2. * h) });
    }
}

pub type Stuck = Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>;

pub enum Drag {
    /// Dragging the right border of column `col`, the table drawn in a text column `avail` wide.
    Resize { table: BlockId, col: usize, x0: f32, w0: f32, live: f32, avail: f32 },
    /// Extending a row / column selection along its bar.
    Bars { table: BlockId, cols: bool },
    /// Moving the selected lines `a..=b`, pressed on line `line`. It starts
    /// once the pointer is more than 2px from `from`; a press that never
    /// moves selects just `line`.
    Move { table: BlockId, cols: bool, line: usize, a: usize, b: usize, from: Point<Pixels>, at: Point<Pixels>, started: bool, drop: Option<TableDrop> },
    /// 填充柄 (#599): the selected range's corner dragged; `to` the slot the cells would carry on to
    /// (down or up first, else right or left; None while the pointer is still over the range).
    Fill { table: BlockId, to: Option<(usize, usize)> },
}

/// The last 填充柄 drop, while nothing has changed since: its options button fills the same cells the other way.
#[derive(Clone, Copy)]
pub struct Filled {
    pub before: CellSel,
    pub to: (usize, usize),
    pub mode: fdl_core::table::fill::Fill,
    pub generation: u64,
    /// Its menu (复制单元格 / 填充序列) is open.
    pub menu: bool,
}

/// Lines `a..=b` of `table` carried `off` along it with the pointer; `lo..hi` is where they are
/// at rest, from the grid's corner (across the columns or down the rows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lift {
    pub table: BlockId,
    pub cols: bool,
    pub a: usize,
    pub b: usize,
    pub off: Pixels,
    pub lo: Pixels,
    pub hi: Pixels,
}

/// Where moving lines would go: before line boundary `to`, with the 2px
/// indicator `off` px from the grid's left (columns) or top (rows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableDrop {
    pub to: usize,
    pub off: Pixels,
}

impl Drag {
    pub fn table(&self) -> BlockId {
        match self {
            Drag::Resize { table, .. } | Drag::Bars { table, .. } | Drag::Move { table, .. } | Drag::Fill { table, .. } => *table,
        }
    }
}

impl Editor {
    /// Column widths a table is drawn with in a text column `avail` wide (`Table::widths_in`;
    /// live while one is dragged).
    pub(super) fn table_widths(&self, id: BlockId, t: &Table, avail: f32) -> Vec<f32> {
        let mut w = t.widths_in(avail);
        if let Some(Drag::Resize { table, col, live, .. }) = &self.tables.drag
            && *table == id
            && let Some(x) = w.get_mut(*col)
        {
            *x = *live;
        }
        w
    }

    /// A table drawn with a live width, re-measured every frame it changes.
    pub(super) fn table_override(&self) -> Option<(BlockId, u64)> {
        match &self.tables.drag {
            Some(Drag::Resize { table, live, .. }) => Some((*table, live.to_bits() as u64 | 1)),
            _ => None,
        }
    }

    /// The grid slot under `p`: `clamp` maps points outside the table to the
    /// nearest edge slot instead of None.
    pub(super) fn slot_at(&self, table: BlockId, p: Point<Pixels>, clamp: bool) -> Option<(usize, usize)> {
        let geo = self.tables.geo.borrow();
        let find = |cols: bool, v: Pixels| -> Option<usize> {
            let span = |b: &Bounds<Pixels>| if cols { (b.left(), b.right()) } else { (b.top(), b.bottom()) };
            let segs: Vec<(Pixels, Pixels)> = (0..).map_while(|i| geo.get(&(table, cols, i)).map(span)).collect();
            if let Some(i) = segs.iter().position(|&(a, z)| v >= a && v < z) {
                return Some(i);
            }
            if !clamp || segs.is_empty() {
                return None;
            }
            Some(if v < segs[0].0 { 0 } else { segs.len() - 1 })
        };
        Some((find(false, p.y)?, find(true, p.x)?))
    }

    /// The cell whose left edge is under `p`, from the cell holding block
    /// `id` outwards (a table inside a cell is checked before the outer one):
    /// a press within `CELL_EDGE` of a cell's left border, in its padding,
    /// selects that one cell, as in Feishu. The column resizer keeps the
    /// border's own 3px.
    pub(super) fn cell_edge_at(&self, id: BlockId, p: Point<Pixels>) -> Option<CellSel> {
        let mut at = self.core.cell_of(id);
        while let Some((table, _, _)) = at {
            if let Some((r, c)) = self.slot_at(table, p, false)
                && let Some(t) = self.core.table(table)
            {
                let (r, c) = t.origin(r, c);
                let left = self.tables.geo.borrow().get(&(table, true, c)).map(|b| b.left());
                if left.is_some_and(|l| p.x >= l && p.x < l + px(CELL_EDGE)) {
                    return Some(CellSel { table, anchor: (r, c), head: (r, c), kind: CellSelKind::Range });
                }
            }
            at = self.core.cell_of(table);
        }
        None
    }

    /// A text drag that reaches another cell of its table selects cells
    /// instead; back in the first cell it is a text selection again. True
    /// while cells are selected.
    pub(super) fn cell_drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some((table, ar, ac)) = self.core.cell_of(self.core.sel.anchor.block) else { return false };
        let ours = self.core.cell_sel.is_some_and(|s| s.table == table);
        let Some((r, c)) = self.slot_at(table, p, ours) else { return false };
        let Some(t) = self.core.table(table) else { return false };
        let head = t.origin(r, c);
        if head == (ar, ac) {
            if ours {
                self.core.cell_sel = None;
                cx.notify();
            }
            return false;
        }
        let s = CellSel { table, anchor: (ar, ac), head, kind: CellSelKind::Range };
        if self.core.cell_sel != Some(s) {
            self.core.sel = Selection::caret(self.core.sel.anchor);
            self.core.block_sel = None;
            self.core.cell_sel = Some(s);
            self.menu = None;
            cx.notify();
        }
        true
    }

    /// Mouse down on segment `i` of a bar: select that row / column (shift
    /// extends) and follow the pointer along the bar. On an already selected
    /// segment it picks the selected lines up to move them instead.
    fn bar_down(&mut self, table: BlockId, cols: bool, i: usize, p: Point<Pixels>, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.menu = None;
        self.slash = None;
        self.toolbar_hidden = false;
        self.tables.danger = false;
        self.tables.insert = None;
        let kind = if cols { CellSelKind::Cols } else { CellSelKind::Rows };
        let head = if cols { (0, i) } else { (i, 0) };
        if !shift
            && self.core.cell_sel.is_some_and(|s| s.kind == kind)
            && let Some((t, r)) = self.core.cell_range()
            && t == table
        {
            let (a, b) = if cols { (r.left, r.right) } else { (r.top, r.bottom) };
            if (a..=b).contains(&i) {
                self.tables.drag = Some(Drag::Move { table, cols, line: i, a, b, from: p, at: p, started: false, drop: None });
                cx.notify();
                return;
            }
        }
        let anchor = match self.core.cell_sel {
            Some(s) if shift && s.table == table && s.kind == kind => s.anchor,
            _ => head,
        };
        self.core.select_cells(CellSel { table, anchor, head, kind });
        self.tables.drag = Some(Drag::Bars { table, cols });
        cx.notify();
    }

    /// Mouse down on a line's grip (shown on its bar segment while hovered, as the 数据表's row
    /// handle and Feishu's): that line (or the selected lines it is one of) is picked up at once to
    /// move; a press that never moves just selects it.
    fn grip_down(&mut self, table: BlockId, cols: bool, i: usize, p: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.menu = None;
        self.slash = None;
        self.tables.danger = false;
        self.tables.insert = None;
        let kind = if cols { CellSelKind::Cols } else { CellSelKind::Rows };
        let held = self.core.cell_sel.is_some_and(|s| s.kind == kind)
            && self.core.cell_range().is_some_and(|(t, r)| t == table && if cols { (r.left..=r.right).contains(&i) } else { (r.top..=r.bottom).contains(&i) });
        if !held {
            let head = if cols { (0, i) } else { (i, 0) };
            self.core.select_cells(CellSel { table, anchor: head, head, kind });
        }
        let Some((_, r)) = self.core.cell_range() else { return };
        let (a, b) = if cols { (r.left, r.right) } else { (r.top, r.bottom) };
        self.tables.drag = Some(Drag::Move { table, cols, line: i, a, b, from: p, at: p, started: false, drop: None });
        cx.notify();
    }

    /// While lines move, how far they are carried with the pointer (along the table only, kept
    /// within it), from last frame's bar segments.
    fn table_lift(&self) -> Option<Lift> {
        let &Some(Drag::Move { table, cols, a, b, from, at, started: true, .. }) = &self.tables.drag else { return None };
        let geo = self.tables.geo.borrow();
        let n = (0..).take_while(|i| geo.contains_key(&(table, cols, *i))).count();
        let (first, last) = (geo.get(&(table, cols, 0))?, geo.get(&(table, cols, n.checked_sub(1)?))?);
        let (sa, sb) = (geo.get(&(table, cols, a))?, geo.get(&(table, cols, b))?);
        let o = point(geo.get(&(table, false, 0))?.left(), geo.get(&(table, true, 0))?.top());
        let d = if cols { at.x - from.x } else { at.y - from.y };
        let (min, max) = if cols { (first.left() - sa.left(), last.right() - sb.right()) } else { (first.top() - sa.top(), last.bottom() - sb.bottom()) };
        let (lo, hi) = if cols { (sa.left() - o.x, sb.right() - o.x) } else { (sa.top() - o.y, sb.bottom() - o.y) };
        Some(Lift { table, cols, a, b, off: d.max(min).min(max), lo, hi })
    }

    pub(super) fn table_drag_move(&mut self, p: Point<Pixels>, pressed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !pressed {
            return self.end_table_drag(window, cx);
        }
        if let Some(Drag::Resize { x0, w0, live, .. }) = &mut self.tables.drag {
            *live = (*w0 + f32::from(p.x) - *x0).max(Table::MIN_WIDTH);
            cx.notify();
        } else if let Some(Drag::Bars { table, cols }) = self.tables.drag
            && let Some((r, c)) = self.slot_at(table, p, true)
            && let Some(s) = &mut self.core.cell_sel
            && s.table == table
        {
            let head = if cols { (0, c) } else { (r, 0) };
            if s.head != head {
                s.head = head;
                cx.notify();
            }
        } else if let Some(Drag::Fill { table, .. }) = self.tables.drag {
            let to = self.fill_target(table, p);
            if let Some(Drag::Fill { to: t, .. }) = &mut self.tables.drag && *t != to {
                *t = to;
                cx.notify();
            }
        } else if let Some(Drag::Move { from, at, started, .. }) = &mut self.tables.drag {
            *at = p;
            if !*started && ((p.x - from.x).abs() > px(2.) || (p.y - from.y).abs() > px(2.)) {
                *started = true;
                self.toolbar_hidden = true;
            }
            self.update_table_drop();
            cx.notify();
        }
    }

    /// Where a 填充柄 drag over `p` would fill to: the axis the pointer has gone further out along
    /// (rows first on a tie), the far edge of the range kept on the other.
    fn fill_target(&self, table: BlockId, p: Point<Pixels>) -> Option<(usize, usize)> {
        let (_, g) = self.core.cell_range().filter(|(t, _)| *t == table)?;
        let (r, c) = self.slot_at(table, p, true)?;
        let dr = if r > g.bottom { r - g.bottom } else { g.top.saturating_sub(r) };
        let dc = if c > g.right { c - g.right } else { g.left.saturating_sub(c) };
        if dr == 0 && dc == 0 { return None }
        Some(if dr >= dc { (r, g.right) } else { (g.bottom, c) })
    }

    /// The cells a 填充柄 drag to `to` would write, beside the range `g`.
    pub(super) fn fill_region(g: CellRange, to: (usize, usize)) -> Option<CellRange> {
        let (r, c) = to;
        Some(if r > g.bottom { CellRange { top: g.bottom + 1, bottom: r, ..g } } else if r < g.top { CellRange { top: r, bottom: g.top - 1, ..g } }
            else if c > g.right { CellRange { left: g.right + 1, right: c, ..g } } else if c < g.left { CellRange { left: c, right: g.left - 1, ..g } } else { return None })
    }

    /// Fill the selected cells to `to` (`Core::table_fill`), keeping what the options button needs.
    fn table_fill(&mut self, to: (usize, usize), mode: fdl_core::table::fill::Fill, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = self.core.cell_sel else { return };
        if !self.core.table_fill(to, mode) { return }
        self.changed(window, cx);
        self.tables.filled = Some(Filled { before, to, mode, generation: self.core.generation, menu: false });
    }

    /// The options button's choice: the last fill undone and done again the other way.
    pub(super) fn table_refill(&mut self, mode: fdl_core::table::fill::Fill, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.tables.filled.take() else { return };
        if f.mode == mode || f.generation != self.core.generation { return }
        self.core.undo();
        self.core.select_cells(f.before);
        self.table_fill(f.to, mode, window, cx);
    }

    fn update_table_drop(&mut self) {
        if let Some(l) = self.table_lift() { self.tables.lift = Some(l) }
        let Some(Drag::Move { table, cols, a, b, at, started: true, .. }) = self.tables.drag else { return };
        let d = self.table_drop_at(table, cols, a, b, at);
        if let Some(Drag::Move { drop, .. }) = &mut self.tables.drag {
            *drop = d;
        }
    }

    /// Where lines `a..=b` would go with the pointer at `p`, from last
    /// frame's bar segments.
    fn table_drop_at(&self, table: BlockId, cols: bool, a: usize, b: usize, p: Point<Pixels>) -> Option<TableDrop> {
        let hot = px(20.);
        let t = self.core.table(table)?;
        let geo = self.tables.geo.borrow();
        let segs = |c: bool| (0..).map_while(|i| geo.get(&(table, c, i)).copied()).collect::<Vec<_>>();
        let (cs, rs) = (segs(true), segs(false));
        let (c0, r0) = (*cs.first()?, *rs.first()?);
        let (left, right, top, bottom) = (c0.left(), cs.last()?.right(), r0.top(), rs.last()?.bottom());
        let view = self.list.viewport_bounds();
        if p.x < left - hot || p.x > right.min(view.right()) || p.y < top - hot || p.y > bottom + hot {
            return None;
        }
        let lines = if cols { &cs } else { &rs };
        let n = lines.len();
        let edge = |m: usize, after: bool| {
            let s = lines[m];
            let off = match (cols, after) {
                (true, false) => s.left() - c0.left() + px(BAR - 1.),
                (true, true) => s.right() - c0.left() + px(BAR),
                (false, false) => s.top() - r0.top() + px(BAR - 1.),
                (false, true) => s.bottom() - r0.top() + px(BAR),
            };
            TableDrop { to: m + after as usize, off }
        };
        // Next to the moving lines themselves: no move.
        let stays = |d: &TableDrop| (a..=b + 1).contains(&d.to);
        // Within 20px of the table's start / end edge: the first / last line
        // (the right edge counts from 20px inside the table).
        let (v, lo, hi) = if cols { (p.x, left, right - hot) } else { (p.y, top, bottom) };
        let zone = if (v - lo).abs() <= hot {
            Some(edge(0, false))
        } else if (hi - v).abs() <= hot {
            Some(edge(n - 1, true))
        } else {
            None
        };
        if let Some(d) = zone.filter(|d| !stays(d)) {
            return Some(d);
        }
        // Otherwise within 20px of a side of the cell under the pointer; up
        // to 26px above / left of the table counts as its first row / column.
        let fix = |v: Pixels, o: Pixels| if v < o && v >= o - px(26.) { o } else { v };
        let (x, y) = (fix(p.x, left), fix(p.y, top));
        let r = rs.iter().position(|s| y >= s.top() && y < s.bottom())?;
        let c = cs.iter().position(|s| x >= s.left() && x < s.right())?;
        let (or, oc) = t.origin(r, c);
        let cell = &t.rows[or][oc];
        let (i, span) = if cols { (oc, cell.colspan) } else { (or, cell.rowspan) };
        let last = (i + span.max(1) as usize - 1).min(n - 1);
        let (lo, hi) = if cols { (lines[i].left(), lines[last].right()) } else { (lines[i].top(), lines[last].bottom()) };
        let d = if (v - lo).abs() <= hot {
            edge(i, false)
        } else if (hi - v).abs() <= hot {
            edge(last, true)
        } else {
            return None;
        };
        // `checkCanDrop`: lines can't go into the middle of a merged cell.
        let e = d.to;
        let across = if cols { t.rows.len() } else { t.ncols() };
        let splits = e > 0 && e < n && (0..across).any(|k| if cols { t.origin(k, e).1 != e } else { t.origin(e, k).0 != e });
        (!splits && !stays(&d)).then_some(d)
    }

    /// While lines are moved with the pointer within 20px of the page's top
    /// or bottom edge, the page scrolls 6px every 10ms.
    pub(super) fn table_autoscroll(&mut self, window: &mut Window) {
        self.update_table_drop();
        let dir = match &self.tables.drag {
            Some(Drag::Move { started: true, at, .. }) => {
                let v = self.list.viewport_bounds();
                if at.y < v.top() + px(20.) {
                    -1.
                } else if at.y > v.bottom() - px(20.) {
                    1.
                } else {
                    0.
                }
            }
            _ => 0.,
        };
        if dir == 0. {
            self.tables.scrolled = None;
            return;
        }
        let now = Instant::now();
        let dt = self.tables.scrolled.map_or(0., |t| (now - t).as_secs_f32().min(0.05));
        self.tables.scrolled = Some(now);
        self.list.scroll_by(px(dir * 600. * dt));
        window.request_animation_frame();
    }

    pub(super) fn end_table_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.tables.drag.take() else { return };
        self.tables.scrolled = None;
        self.tables.lift = None;
        match d {
            Drag::Resize { table, col, live, avail, .. } if self.core.table_set_width(table, col, live, avail) => {
                self.changed_preserving_viewport(window, cx);
                self.hold_long_table(table);
            }
            Drag::Move { table, cols, started: true, drop, .. } => {
                self.toolbar_hidden = false;
                if let Some(d) = drop
                    && self.core.table_move_selected(d.to)
                {
                    self.changed_preserving_viewport(window, cx);
                    if cols {
                        self.hold_long_table(table);
                    }
                }
            }
            Drag::Fill { to: Some(to), .. } => self.table_fill(to, fdl_core::table::fill::Fill::Series, window, cx),
            // A click on a selected segment selects just its line.
            Drag::Move { table, cols, line, .. } => {
                let head = if cols { (0, line) } else { (line, 0) };
                let kind = if cols { CellSelKind::Cols } else { CellSelKind::Rows };
                self.core.select_cells(CellSel { table, anchor: head, head, kind });
            }
            _ => {}
        }
        cx.notify();
    }

    /// A long table's rows above the page are about to be measured again: the row at its top stays there.
    fn hold_long_table(&mut self, table: BlockId) {
        if !self.tables.rows.borrow().contains_key(&table) { return }
        let top = self.list.viewport_bounds().top();
        let geo = self.tables.geo.borrow();
        let at = (0..).map_while(|r| geo.get(&(table, false, r)).map(|b| (r, *b))).find(|(_, b)| b.bottom() > top);
        let hold = at.filter(|(r, b)| *r > 0 && b.top() <= top + px(200.)).and_then(|(r, _)| {
            let id = self.core.table(table)?.rows.get(r)?.iter().find_map(|c| c.blocks.first())?.id;
            Some((id, f32::from(self.block_bounds.borrow().get(&id)?.top() - top)))
        });
        drop(geo);
        if let Some((id, y)) = hold { self.reveal = Some((Reveal::Keep(id, 0., y), 0)); }
    }

    /// While a column is resized or lines are moved, a layer over the page keeps the cursor.
    pub(super) fn table_drag_overlay(&self) -> Option<AnyElement> {
        let layer = |c: CursorStyle| div().id("table-drag-overlay").absolute().inset_0().occlude().cursor(c);
        let el = match &self.tables.drag {
            Some(Drag::Resize { .. }) => layer(CursorStyle::ResizeLeftRight),
            Some(Drag::Move { started: true, .. }) => layer(CursorStyle::ClosedHand),
            Some(Drag::Fill { .. }) => layer(CursorStyle::Crosshair),
            _ => return None,
        };
        Some(deferred(el).with_priority(crate::design::layer::LIFT).into_any_element())
    }

    fn table_insert_at(&mut self, table: BlockId, cols: bool, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.core.block_sel = None;
        self.core.table_insert(table, cols, at);
        self.tables.insert = None;
        window.focus(&self.focus, cx);
        self.changed(window, cx);
    }
}

/// 填充柄: the small square on the selected cells' bottom right corner (the crosshair over it),
/// over the cells round it; after a drop, its options button beside it and, open, its menu.
fn fill_knob(table: BlockId, filled: Option<Filled>, cx: &mut Context<Editor>) -> AnyElement {
    use fdl_core::table::fill::Fill;
    let size = 8.;
    let knob = div().id(("table-fill", table.0)).absolute().right(px(-size / 2. - 0.5)).bottom(px(-size / 2. - 0.5)).size(px(size)).rounded(px(1.))
        .bg(Theme::primary()).border_1().border_color(Theme::bg_body()).cursor(CursorStyle::Crosshair)
        .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, window, cx| {
            cx.stop_propagation();
            window.prevent_default();
            e.tables.filled = None;
            e.tables.drag = Some(Drag::Fill { table, to: None });
            cx.notify();
        }));
    let opts = filled.map(|f| {
        let item = |id: &'static str, glyph: &'static str, name: &str, mode: Fill| crate::design::MenuItem::new(id).icon(glyph.to_string()).label(crate::l10n::label(name)).checked(f.mode == mode)
            .on_click(cx.listener(move |e, _, window, cx| e.table_refill(mode, window, cx)));
        div().absolute().right(px(-30.)).bottom(px(-28.)).size(px(22.))
            .child(div().id(("table-fill-opts", table.0)).size_full().rounded(px(crate::design::geo().tool_r)).flex().items_center().justify_center()
                .bg(Theme::bg_body()).shadow(crate::design::shadow::popover()).cursor_pointer().hover(|s| s.bg(Theme::fill_hover()))
                .child(crate::ui::icon("copy", 13., Theme::icon())).tip(&crate::l10n::label("填充选项"), None)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|e, _, _, cx| { if let Some(f) = &mut e.tables.filled { f.menu = !f.menu; } cx.notify(); })))
            .when(f.menu, |d| d.child(deferred(anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(crate::design::menu::margin()).offset(point(px(0.), px(26.)))
                .child(crate::design::Popover::new("table-fill-menu").occlude().w(px(crate::design::menu_w::SM)).py(px(4.))
                    .on_mouse_down_out(cx.listener(|e, _, _, cx| { if let Some(f) = &mut e.tables.filled { f.menu = false; } cx.notify(); }))
                    .child(item("table-fill-copy", "copy", "复制单元格", Fill::Copy))
                    .child(item("table-fill-series", "list-ordered", "填充序列", Fill::Series)))).with_priority(crate::design::layer::PAGE_MENU)))
    });
    // over the cells after this one, which paint later; under the page's toolbars and menus (priority 1 up, #753)
    deferred(div().absolute().inset_0().child(knob).children(opts)).with_priority(crate::design::layer::GROUND).into_any_element()
}

/// Places a child of a row-bar segment `top` px below its top edge, or, for
/// the boundary under the last row, the same distance from its bottom edge.
fn place(d: Stateful<Div>, top: f32, h: f32, at_bottom: bool) -> Stateful<Div> {
    if at_bottom { d.bottom(px(-(top + h))).h(px(h)) } else { d.top(px(top)).h(px(h)) }
}

/// Column-insert hot zone `(left, top, w, h)` relative to a column-bar segment
/// (`y = 0..BAR`) at boundary `bx`. Extends flush to `y = BAR` where the column
/// resizer begins (no dead zone, no overlap), centered on `bx`, and stays within
/// the 16px band above the column bar (`pt(16)` / `STICKY_TOP - BAR`).
fn col_insert_zone(bx: f32, hovered: bool) -> (f32, f32, f32, f32) {
    let w = if hovered { 22. } else { 16. };
    (bx - w / 2., -16., w, 16. + BAR)
}

/// A line's grip, centred on its bar segment: a small card of six dots (three along the bar, two
/// across), shown while the segment is hovered or its line selected; pressed, it picks the line up.
fn grip(cols: bool, on: bool, group: SharedString, id: (&'static str, u64)) -> Stateful<Div> {
    let dots = |n: usize| div().flex().gap(px(2.)).when(!cols, |d| d.flex_col()).children((0..n).map(|_| div().size(px(2.)).rounded_full().bg(Theme::text_placeholder())));
    let (w, h) = if cols { (20., 12.) } else { (12., 20.) };
    let card = div().id(id).flex().items_center().justify_center().gap(px(2.)).when(cols, |d| d.flex_col()).w(px(w)).h(px(h))
        .rounded(px(3.)).bg(Theme::bg_body()).border_1().border_color(Theme::table_line()).cursor(CursorStyle::OpenHand)
        .child(dots(3)).child(dots(3))
        .when(!on, |d| d.invisible().group_hover(group, |s| s.visible()));
    // its own row: across the bar, the card's middle on the bar's
    div().id((id.0, id.1 ^ 1)).absolute().flex().items_center().justify_center()
        .map(|d| if cols { d.left_0().right_0().top(px((BAR - h) / 2.)).h(px(h)) } else { d.top_0().bottom_0().left(px((BAR - w) / 2.)).w(px(w)) })
        .child(card)
}

/// Shared by the pinned parts of one table during a frame.
#[derive(Default)]
struct StickyState {
    grid: Cell<Bounds<Pixels>>,
    dy: Cell<Pixels>,
}

/// Moves its child down by however far the header row has to go to stay
/// `STICKY_TOP` below the visible top, up to the table's bottom. The lead
/// (first header cell) works the offset out, records the pinned row and
/// paints the page-coloured band above it (from 10.5px above the table);
/// the rest follow it.
struct Sticky {
    child: AnyElement,
    st: Rc<StickyState>,
    lead: Option<(BlockId, Stuck)>,
}

impl Element for Sticky {
    type RequestLayoutState = ();
    type PrepaintState = Option<Bounds<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let mut mask = None;
        if let Some((table, stuck)) = &self.lead {
            let g = self.st.grid.get();
            let max = (g.bottom() - bounds.bottom()).max(px(0.));
            let dy = (window.content_mask().bounds.top() + px(STICKY_TOP) - bounds.top()).clamp(px(0.), max);
            self.st.dy.set(dy);
            if dy > px(0.) {
                let top = bounds.top() + dy;
                stuck.borrow_mut().insert(*table, Bounds::from_corners(point(g.left() + px(BAR), top), point(g.right(), top + bounds.size.height)));
                mask = Some(Bounds::from_corners(point(g.left() - px(16.), (top - px(STICKY_TOP + 0.5)).max(bounds.top() - px(10.5))), point(g.right(), top)));
            }
        }
        window.with_element_offset(point(px(0.), self.st.dy.get()), |window| self.child.prepaint(window, cx));
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(m) = *mask {
            window.paint_quad(fill(m, Theme::bg_body()));
        }
        self.child.paint(window, cx);
    }
}

/// Visible vertical clip for table overlays (column resizers, insert/drop lines):
/// starts `top_inset` below the pinned header offset `dy` and ends at the table's
/// bottom, keeping horizontal bounds from `viewport` so outer resizers aren't cut.
fn sticky_clip_bounds(grid: Bounds<Pixels>, viewport: Bounds<Pixels>, dy: Pixels, top_inset: f32) -> Bounds<Pixels> {
    let top = (grid.top() + px(top_inset) + dy).min(grid.bottom());
    Bounds::from_corners(point(viewport.left(), top), point(viewport.right(), grid.bottom()))
}

/// Clips its child's hitboxes and painting to the table below `st.dy`, so column
/// resizers and vertical indicator lines never extend above a pinned header row
/// over the column bar and its insert buttons.
struct StickyClip {
    child: AnyElement,
    st: Rc<StickyState>,
    top_inset: f32,
}

impl Element for StickyClip {
    type RequestLayoutState = ();
    type PrepaintState = Bounds<Pixels>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Bounds<Pixels> {
        let clip = sticky_clip_bounds(bounds, window.content_mask().bounds, self.st.dy.get(), self.top_inset);
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| self.child.prepaint(window, cx));
        clip
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), clip: &mut Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds: *clip }), |window| self.child.paint(window, cx));
    }
}

impl R<'_> {
    /// Table `t` in a text column `avail` wide.
    pub(super) fn table(&self, b: &Block, t: &Table, root: bool, avail: f32, cx: &mut Context<Editor>) -> AnyElement {
        let ed = self.ed;
        let id = b.id;
        let env = Env { depth: 0, cell: true, color: None, in_callout: false, root: false, column: false, row: false, quote: false, width: 0., nowrap: false };
        let widths = ed.table_widths(id, t, avail);
        let n = widths.len();
        let nrows = t.rows.len();
        let total: f32 = widths.iter().sum();
        let sel = ed.core.cell_sel.filter(|s| s.table == id);
        let range = sel.map(|s| t.expand(s.raw(t)));
        let bar_sel = sel.map(|s| s.kind).filter(|k| *k != CellSelKind::Range);
        let danger = ed.tables.danger && bar_sel.is_some();
        let insert = ed.tables.insert.filter(|i| i.0 == id);
        let busy = ed.tables.drag.as_ref().is_some_and(|d| d.table() == id);
        let moving = match &ed.tables.drag {
            Some(Drag::Move { table, cols, started: true, drop, .. }) if *table == id => Some((*cols, *drop)),
            _ => None,
        };
        // 填充柄: the cells a drag of the range's corner would fill, framed dashed round them all
        let filling = match (&ed.tables.drag, range) { (Some(Drag::Fill { table, to: Some(to) }), Some(g)) if *table == id => Editor::fill_region(g, *to), _ => None };
        let corner = range.filter(|_| !ed.read_only && self.focused && !danger && moving.is_none() && sel.is_some_and(|s| s.kind == CellSelKind::Range))
            .filter(|_| ed.tables.drag.as_ref().is_none_or(|d| matches!(d, Drag::Fill { .. })))
            .map(|g| (g.bottom, g.right));
        // Only cells selected as cells have it (one cell too: Esc in a cell, #705): never the cell the
        // caret types in, which read as a stray blue dot (user report 2026-12-14, as 飞书). The 数据表
        // keeps its own on the selected cell.
        let filled = ed.tables.filled.filter(|f| f.before.table == id && f.generation == ed.core.generation && ed.tables.drag.is_none());
        let caret_in = !ed.core.in_block_mode() && ed.core.cell_of(ed.core.sel.head.block).is_some_and(|c| c.0 == id);
        // The whole table selected as a block (or inside a text range).
        let whole = self.selected.contains(&id)
            || (!ed.core.in_block_mode() && !ed.core.sel.is_collapsed() && ed.core.atomic_selected_by(id, || self.units()));
        let active = !ed.read_only && (whole || (self.focused && caret_in) || sel.is_some() || busy || insert.is_some() || (ed.hover == Some(id) && !ed.dragging));
        let key = |kind: u64, i: usize| id.0.wrapping_mul(1 << 24).wrapping_add(kind * (1 << 20) + i as u64);
        let x_of = |c: usize| widths[..c].iter().sum::<f32>();

        // A long one draws the rows near the page, gaps for the rest (table_rows.rs). The rows the caret, a
        // selection's ends, moving lines and what is scrolled to are in are always there to be found.
        let long = (nrows >= LONG).then(|| {
            let head = |s: super::core::BlockSel| [s.anchor, s.head];
            let mut held: Vec<usize> = [ed.core.sel.anchor.block, ed.core.sel.head.block].into_iter().chain(ed.core.block_sel.into_iter().flat_map(head))
                .filter_map(|b| ed.core.cell_in(id, b)).map(|c| c.0).collect();
            held.sort_unstable(); held.dedup();
            let mut keep: Vec<usize> = held.iter().flat_map(|&r| [r.saturating_sub(1), r, r + 1]).collect();
            keep.extend(sel.iter().flat_map(|s| [s.anchor.0, s.head.0]).chain(range.into_iter().flat_map(|g| [g.top, g.bottom])));
            keep.extend(ed.reveal_block().and_then(|b| ed.core.cell_in(id, b)).map(|c| c.0));
            if let Some(Drag::Move { table, cols: false, a, b, .. }) = ed.tables.drag && table == id { keep.extend(a..=b) }
            let seed = {
                use std::hash::{Hash, Hasher};
                let mut h = rustc_hash::FxHasher::default();
                widths.iter().for_each(|w| w.to_bits().hash(&mut h));
                (t.header_rows, t.header_col, &t.nowrap, crate::prefs::feishu(), ed.height_seed()).hash(&mut h);
                h.finish()
            };
            let mut all = ed.tables.rows.borrow_mut();
            let rows = all.entry(id).or_default();
            // While a column is dragged the rows out of sight keep the height they had: measured again once it is let go.
            let live = matches!(ed.tables.drag, Some(Drag::Resize { table, .. }) if table == id);
            let seed = if live { rows.seed().unwrap_or(seed) } else { seed };
            let keys = rows.sync(t, seed, ed.core.generation, &held);
            let known = rows.known(&keys);
            let near = if self.ghost { Near::Span(0., 2. * ed.tables.page.1) } else { ed.tables.near.unwrap_or(Near::Span(0., 2. * ed.tables.page.1)) };
            let plan = rows.plan(t, &known, near, &keep);
            (Rc::new(plan), if live { vec![] } else { keys }, known)
        });
        let plan = long.as_ref().map(|l| l.0.clone());
        let line = |r: usize| plan.as_ref().map_or(r, |p| p.line[r.min(nrows)]);

        let mut cols_tpl = vec![BAR];
        cols_tpl.extend(&widths);
        let mut grid = div().relative().grid().grid_col_widths(cols_tpl).w(px(BAR + total));

        // A header row whose cells all end in it stays in view while the
        // table scrolls under it; painted after the body so it covers it.
        // (a card has no page top to pin its header to)
        let sticky = ed.card.is_none() && t.header_rows > 0 && t.cells().all(|(r, _, c)| r > 0 || c.rowspan <= 1);
        let st = Rc::new(StickyState::default());
        let pin_el = |el: AnyElement, lead: bool| Sticky { child: el, st: st.clone(), lead: lead.then(|| (id, ed.tables.stuck.clone())) }.into_any_element();
        let mut head: Vec<AnyElement> = vec![];
        if sticky {
            let st = st.clone();
            grid = grid.child(canvas(move |b, _, _| st.grid.set(b), |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        }

        // Lines being moved ride the pointer over the rest (as the 数据表's rows and columns do): drawn
        // last, carried along the table, opaque (the pinned header row's would show through), with a shadow under them.
        let lift = ed.tables.lift.filter(|l| l.table == id && ed.tables.drag.is_some());
        let (mut lifted, mut head_lifted): (Vec<AnyElement>, Vec<AnyElement>) = (vec![], vec![]);
        for (r, c, cell) in t.cells() {
            let (rs, cs) = (cell.rowspan.max(1) as usize, cell.colspan.max(1) as usize);
            if plan.as_ref().is_some_and(|p| !p.any(r, r + rs)) { continue }
            let carried = lift.filter(|l| if l.cols { c >= l.a && c + cs - 1 <= l.b } else { r >= l.a && r + rs - 1 <= l.b }).map(|l| (l.cols, l.off));
            let w: f32 = widths[c..(c + cs).min(n)].iter().sum();
            let header = r < t.header_rows || (t.header_col && c == 0);
            let selected = range.is_some_and(|g| g.contains(r, c));
            let bg = if selected && danger {
                Some(Theme::danger_cell())
            } else {
                cell.bg.as_ref().and_then(|x| theme::block_bg(&x.0)).or(header.then(Theme::table_header))
            };
            let table_r = theme::style().num("table.radius");
            // 自动换行 off and not being typed in: the whole text on hover once the ellipsis cut it
            let nowrap = cs == 1 && t.nowrap(c) && !(caret_in && ed.core.cell_of(ed.core.sel.head.block).is_some_and(|x| x.1 == r && x.2 == c));
            let cut_tip = nowrap.then(|| {
                fn walk(bs: &[Block], ids: &mut Vec<BlockId>, text: &mut Vec<String>) { for b in bs { ids.push(b.id); if !b.text.is_empty() { text.push(b.text.text.replace('\n', " ")); } walk(&b.children, ids, text); } }
                let (mut ids, mut text) = (vec![], vec![]);
                walk(&cell.blocks, &mut ids, &mut text);
                (ids, text.join("\n"))
            });
            let el = div()
                    .id(("table-cell", (id.0 << 36) ^ (r as u64) << 12 ^ c as u64))
                    .map(|d| match cut_tip { Some((ids, text)) => crate::ui::tip_cut_text(d, text.into(), move || ids.iter().any(|b| crate::rich_text::text::was_cut(*b))), None => d })
                    .relative()
                    // (`row_span` / `col_span` would reset the start line.)
                    .row_start(line(r) as i16 + 2)
                    .row_end(line(r + rs) as i16 + 2)
                    .col_start(c as i16 + 2)
                    .col_end((c + cs) as i16 + 2)
                    .w(px(w))
                    .flex()
                    .flex_col()
                    .map(|d| match cell.valign.as_deref() {
                        Some("middle") => d.justify_center(),
                        Some("bottom") => d.justify_end(),
                        _ => d,
                    })
                    // The table: 14 / 20 text, 9 / 10 padding, hairline grid,
                    // the outer corners rounded.
                    .px(px(if crate::prefs::feishu() { 8. } else { 10. }))
                    .pt(px(if crate::prefs::feishu() { 8. } else { 9. })).pb(px(9.))
                    .when(r == 0, |d| d.border_t_1())
                    .when(c == 0, |d| d.border_l_1())
                    .border_r_1()
                    .border_b_1()
                    .border_color(Theme::table_line())
                    .when(r == 0 && c == 0, |d| d.rounded_tl(px(table_r)))
                    .when(r == 0 && c + cs >= n, |d| d.rounded_tr(px(table_r)))
                    .when(r + rs >= t.rows.len() && c == 0, |d| d.rounded_bl(px(table_r)))
                    .when(r + rs >= t.rows.len() && c + cs >= n, |d| d.rounded_br(px(table_r)))
                    .when_some(bg, |d, c| d.bg(c))
                    .when(selected && moving.is_some() && carried.is_none(), |d| d.opacity(0.8))
                    .when_some(carried, |d, (cols, off)| d.map(|d| if cols { d.left(off) } else { d.top(off) }).bg(bg.unwrap_or_else(Theme::bg_body)))
                    // 自动换行 off: one row a line, cut with an ellipsis; the cell being typed in wraps, so all of it can be edited
                    .child(self.blocks(&cell.blocks, Env { width: w - if crate::prefs::feishu() { 17. } else { 21. }, nowrap, ..env }, cx))
                    .when(selected && !danger, |d| d.child(div().absolute().inset_0().bg(Theme::selection())))
                    .when_some(filling.filter(|g| g.contains(r, c)), |d, g| d.child(div().absolute().inset_0().border_dashed().border_color(Theme::primary())
                        .when(r == g.top, |d| d.border_t_2()).when(r + rs - 1 == g.bottom, |d| d.border_b_2())
                        .when(c == g.left, |d| d.border_l_2()).when(c + cs - 1 == g.right, |d| d.border_r_2())))
                    .when(corner == Some((r + rs - 1, c + cs - 1)), |d| d.child(fill_knob(id, filled, cx)));
            if carried.is_some() && sticky && r == 0 {
                // (over the pinned header row, painted with it)
                head_lifted.push(pin_el(el.into_any_element(), false));
            } else if carried.is_some() {
                lifted.push(el.into_any_element());
            } else if sticky && r == 0 {
                head.push(pin_el(el.into_any_element(), head.is_empty()));
            } else {
                grid = grid.child(el);
            }
        }

        let geo = |cols: bool, i: usize| {
            let g = ed.tables.geo.clone();
            canvas(
                move |bounds, _, _| {
                    g.borrow_mut().insert((id, cols, i), bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let set_insert = move |cols: bool, k: usize| {
            move |e: &mut Editor, hovered: &bool, _: &mut Window, cx: &mut Context<Editor>| {
                let me = (id, cols, k);
                if *hovered {
                    e.tables.insert = Some(me);
                } else if e.tables.insert == Some(me) {
                    e.tables.insert = None;
                } else {
                    return;
                }
                cx.notify();
            }
        };
        let do_insert = move |cols: bool, k: usize| {
            move |e: &mut Editor, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Editor>| {
                cx.stop_propagation();
                e.table_insert_at(id, cols, k, window, cx);
            }
        };
        // Only where the pointer is: a round "+" centred at (cx, cy) of its zone, growing from its centre
        // (scale 0 → 1, 0.15s), as 飞书's table does. Nothing marks the other insert points.
        let plus = |cx0: f32, cy0: f32, k: u64| {
            const D: f32 = 16.;
            div().absolute().rounded_full().bg(Theme::primary_500()).flex().items_center().justify_center()
                .child(crate::ui::icon("plus", 11., gpui::white()))
                .with_animation(("table-plus", k), Animation::new(Duration::from_millis(150)), move |d, t| {
                    d.left(px(cx0 - D / 2. * t)).top(px(cy0 - D / 2. * t)).size(px(D * t))
                })
        };
        let segment_color = |on: bool| {
            if whole {
                Theme::table_bar_selected()
            } else if on && danger {
                Theme::danger_bar()
            } else if on {
                Theme::primary()
            } else {
                Theme::handle_active()
            }
        };

        // Column bar: one segment per column; insert points on its boundaries.
        let mut col_segs: Vec<AnyElement> = vec![];
        for c in 0..n {
            let on = bar_sel == Some(CellSelKind::Cols) && range.is_some_and(|g| (g.left..=g.right).contains(&c));
            let gname = SharedString::from(format!("tcol-g-{}", key(0, c)));
            let mut seg = div()
                .id(("tcol", key(0, c)))
                .group(gname.clone())
                .relative()
                .row_start(1)
                .col_start(c as i16 + 2)
                .h(px(BAR))
                .child(geo(true, c));
            if active {
                seg = seg
                    .when(c == 0, |d| d.rounded_tl(px(4.)))
                    .when(c + 1 == n, |d| d.rounded_tr(px(4.)))
                    .bg(segment_color(on))
                    .when(!on, |d| d.hover(|s| s.bg(Theme::table_bar_hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.bar_down(id, true, c, ev.position, ev.modifiers.shift, window, cx);
                        }),
                    )
                    .when(moving.is_none(), |d| d.child(grip(true, on, gname, ("tcol-grip", key(6, c))).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.grip_down(id, true, c, ev.position, window, cx);
                        }),
                    )));
                if moving.is_none() {
                    let ks: &[usize] = if c + 1 == n { &[c, c + 1] } else { &[c] };
                    for &k in ks {
                        let bx = if k == c { 0. } else { widths[c] };
                        let hovered = insert == Some((id, true, k));
                        let (l, t, w, h) = col_insert_zone(bx, hovered);
                        let zone = div().id(("tcol-ins", key(1, k))).absolute().left(px(l)).top(px(t)).w(px(w)).h(px(h)).cursor_control()
                            .when(hovered, |d| d.child(plus(w / 2., 9., key(1, k))));
                        seg = seg.child(
                            zone.tip_above(crate::l10n::text("插入列"), None)
                                .on_hover(cx.listener(set_insert(true, k)))
                                .on_mouse_down(MouseButton::Left, cx.listener(do_insert(true, k))),
                        );
                    }
                }
            }
            col_segs.push(if sticky { pin_el(seg.into_any_element(), false) } else { seg.into_any_element() });
        }

        // Row bar.
        for r in 0..nrows {
            if plan.as_ref().is_some_and(|p| !p.drawn[r]) { continue }
            let on = bar_sel == Some(CellSelKind::Rows) && range.is_some_and(|g| (g.top..=g.bottom).contains(&r));
            let gname = SharedString::from(format!("trow-g-{}", key(2, r)));
            let mut seg = div().id(("trow", key(2, r))).group(gname.clone()).relative().col_start(1).row_start(line(r) as i16 + 2).child(geo(false, r))
                .when_some(plan.as_ref().map(|p| p.least[r]).filter(|h| *h > 0.), |d, h| d.min_h(px(h)));
            if active {
                seg = seg
                    .when(r == 0, |d| d.rounded_tl(px(4.)))
                    .when(r + 1 == nrows, |d| d.rounded_bl(px(4.)))
                    .bg(segment_color(on))
                    .when(!on, |d| d.hover(|s| s.bg(Theme::table_bar_hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.bar_down(id, false, r, ev.position, ev.modifiers.shift, window, cx);
                        }),
                    )
                    .when(moving.is_none(), |d| d.child(grip(false, on, gname, ("trow-grip", key(7, r))).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.grip_down(id, false, r, ev.position, window, cx);
                        }),
                    )));
                let ks: &[usize] = if r + 1 == nrows { &[r, r + 1] } else { &[r] };
                // a card's edge is nearer than a page's: the "+" keeps inside it
                let left = if ed.card.is_some() { -7. } else { -15.5 };
                for &k in ks {
                    let below = k > r;
                    let hovered = insert == Some((id, false, k));
                    let zone = div().id(("trow-ins", key(3, k))).absolute().cursor_control();
                    // An unmarked zone 19 × 15 left of the bar on the boundary; hovered, 24 × 22 with
                    // the round "+" on the boundary.
                    let zone = if hovered {
                        place(zone.left(px(left)).w(px(24.)), -11.5, 22., below).child(plus(9., 11.5, key(3, k)))
                    } else {
                        place(zone.left(px(left)).w(px(19.)), -8., 15., below)
                    };
                    seg = seg.child(
                        zone.tip_above(crate::l10n::text("插入行"), None)
                            .on_hover(cx.listener(set_insert(false, k)))
                            .on_mouse_down(MouseButton::Left, cx.listener(do_insert(false, k))),
                    );
                    if hovered {
                        seg = seg.child(place(div().id(("trow-line", key(4, k))).absolute().left(px(BAR + 1.)).w(px(total - 1.)), -1., 2., below).bg(Theme::primary_500()));
                    }
                }
            }
            grid = grid.child(seg);
        }
        // The rows not drawn: as tall as they are, their places worked out from the drawn ones'.
        if let Some((plan, keys, known)) = long {
            grid = grid.children(plan.gaps.iter().map(|&(l, h)| div().col_start(1).row_start(l as i16 + 2).h(px(h))));
            let (geo, rows, top, ghost) = (ed.tables.geo.clone(), ed.tables.rows.clone(), ed.tables.row_top.clone(), self.ghost);
            grid = grid.child(canvas(move |b, _, _| {
                if ghost { return }
                let (mut geo, mut rows) = (geo.borrow_mut(), rows.borrow_mut());
                let Some(rows) = rows.get_mut(&id) else { return };
                if let Some(top) = top.get() { rows.lead = f32::from(b.top() - top) + BAR; }
                let mut y = b.top() + px(BAR);
                for r in 0..plan.drawn.len() {
                    if let Some(at) = geo.get(&(id, false, r)).filter(|_| plan.drawn[r]) {
                        if let Some(k) = keys.get(r) { rows.keep(*k, f32::from(at.size.height)); }
                        y = at.bottom();
                    } else if let Some(h) = known[r] {
                        geo.insert((id, false, r), Bounds::new(point(b.left(), y), size(px(BAR), px(h))));
                        y += px(h);
                    }
                }
            }, |_, _, _, _| {}).absolute().top_0().left_0().size_full());
        }
        // Under the lines being moved: the place they left, shaded, and their shadow where they are.
        if let Some(Lift { cols, off, lo, hi, .. }) = lift {
            let rect = |d: Pixels| if cols { div().absolute().top(px(BAR)).bottom_0().left(lo + d).w(hi - lo) } else { div().absolute().left(px(BAR)).w(px(total)).top(lo + d).h(hi - lo) };
            grid = grid.child(rect(px(0.)).bg(Theme::fill_hover())).child(rect(off).bg(Theme::bg_body()).shadow(crate::design::shadow::toast()));
        }
        grid = grid.children(lifted).children(head).children(head_lifted).children(col_segs);

        // Column-insert indicator and column resizers: clipped to the cell grid
        // below any pinned header row so blue lines and resize hitboxes never
        // spill above the table over the column bar and "+" insert buttons.
        let mut cell_overlays = div().absolute().inset_0();
        if let Some((_, true, k)) = insert {
            cell_overlays = cell_overlays.child(div().absolute().left(px(BAR + x_of(k.min(n)) - 1.)).top(px(BAR + 1.)).bottom_0().w(px(2.)).bg(Theme::primary_500()));
        }

        if whole {
            grid = grid.child(div().absolute().left(px(BAR)).top(px(BAR)).right_0().bottom_0().bg(Theme::block_hover()));
        }

        // Column resizers: 10px hot zones whose right edge is 3px past each border.
        let resizing = match &ed.tables.drag {
            Some(Drag::Resize { table, col, .. }) if *table == id => Some(*col),
            _ => None,
        };
        for c in 0..n {
            let bx = BAR + x_of(c + 1);
            let group = SharedString::from(format!("tres-{}", key(5, c)));
            let w0 = widths[c];
            cell_overlays = cell_overlays.child(
                div()
                    .id(("tres", key(5, c)))
                    .absolute()
                    .left(px(bx - 7.))
                    .top(px(BAR))
                    .bottom_0()
                    .w(px(10.))
                    .group(group.clone())
                    .cursor(CursorStyle::ResizeLeftRight)
                    .child(
                        div()
                            .ml(px(5.))
                            .w(px(2.))
                            .h_full()
                            .when(resizing == Some(c), |d| d.bg(Theme::primary_500()))
                            .when(ed.tables.drag.is_none() && !ed.dragging && insert.is_none(), |d| d.group_hover(group, |s| s.bg(Theme::primary_500()))),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            e.tables.insert = None;
                            e.tables.drag = Some(Drag::Resize { table: id, col: c, x0: f32::from(ev.position.x), w0, live: w0, avail });
                            cx.notify();
                        }),
                    ),
            );
        }
        grid = grid.child(StickyClip { child: cell_overlays.into_any_element(), st: st.clone(), top_inset: BAR });

        // Where moving lines would go: a 2px line from the bar's outer edge.
        if let Some((cols, Some(d))) = moving {
            let line = div().absolute().bg(Theme::primary_500());
            if cols {
                let wrap = div().absolute().inset_0().child(line.left(d.off).top_0().bottom_0().w(px(2.)));
                grid = grid.child(StickyClip { child: wrap.into_any_element(), st: st.clone(), top_inset: 0. });
            } else {
                grid = grid.child(line.top(d.off).left_0().right_0().h(px(2.)));
            }
        }

        // The scroller's padding leaves room for the bars and pins (its clip
        // would cut them off); negative margins keep the block's bounds on
        // the table itself. A page-level table may also use the side margins
        // (Feishu): it starts at the text column, runs on to the right one,
        // and scrolling sideways slides it over the left one.
        // Each reach also holds a pin: the row-insert one (L−25.5) needs 26
        // on the left, the last column's insert one 12 on the right. With
        // more to bleed into, the clip sits on the page margin.
        let (bl, br) = if root { ed.bleed() } else { (0., 0.) };
        let (reach, reach_r) = (bl.max(26.), br.max(12.));
        // Where the cells are drawn this frame (scroll included): a side the
        // clip cuts gets a closing line and a shade inward, as in Feishu
        // (measured there: a border-coloured line, then black 5% → 0 over 10px).
        let cells_at = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let c = cells_at.clone();
        grid = grid.child(canvas(move |b, _, _| c.set(Some(b)), |_, _, _, _| {}).absolute().left(px(BAR)).top(px(BAR)).right_0().bottom_0());
        let edges = canvas(|_, _, _| (), move |b, _, window, _| {
            let Some(t) = cells_at.get() else { return };
            let (top, bottom) = (t.top().max(b.top()), t.bottom().min(b.bottom()));
            if bottom <= top { return }
            let h = bottom - top;
            // the edge shade deepens in the dark, as the other shadows do (5% black is lost on the dark page)
            let edge = if crate::theme::dark() { 0.35 } else { 0.05 };
            let shade = |deg| linear_gradient(deg, linear_color_stop(theme::rgbaf(0, 0, 0, edge), 0.), linear_color_stop(theme::rgbaf(0, 0, 0, 0.), 1.));
            if t.left() < b.left() - px(0.5) {
                window.paint_quad(fill(Bounds::new(point(b.left() + px(1.), top), size(px(10.), h)), shade(90.)));
                window.paint_quad(fill(Bounds::new(point(b.left(), top), size(px(1.), h)), Theme::table_line()));
            }
            if t.right() > b.right() + px(0.5) {
                window.paint_quad(fill(Bounds::new(point(b.right() - px(11.), top), size(px(10.), h)), shade(270.)));
                window.paint_quad(fill(Bounds::new(point(b.right() - px(1.), top), size(px(1.), h)), Theme::table_line()));
            }
        });
        let (scroll, bar) = ed.tables.hscroll.borrow_mut().entry(id).or_insert_with(|| (ScrollHandle::new(), Default::default())).clone();
        // 表注: one centred line above the table, as wide as the grid, like an
        // image description under its image. Inline formulas render unless the
        // field is being typed in. An empty one takes no room: clicking into the
        // table or picking its rows moves nothing (as 飞书, Notion and Google Docs,
        // user report 2026-12-14); 表格菜单 › 添加标题 opens it, and it stays
        // while its field has the caret.
        let caption_text = t.caption.as_deref().unwrap_or_default();
        let caption_active = !ed.read_only && (ed.caption_is_editing(id) || ed.tables.caption_open.is_some_and(|(o, _)| o == id));
        let show_caption = root && (!caption_text.trim().is_empty() || caption_active);
        let caption_row = (show_caption && !self.ghost)
            .then(|| ed.caption_field(id))
            .flatten()
            .map(|_| {
                div()
                    .id(("table-caption", id.0))
                    .w_full()
                    .flex()
                    .mb(px(6.))
                    .font_family(theme::DOC_UI_FONT)
                    .child(ed.caption_view(id, super::caption::CaptionKind::Table, BAR + total, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|e, _, _, cx| {
                            cx.stop_propagation();
                            e.core.clear_block_sel();
                            e.menu = None;
                            cx.notify();
                        }),
                    )
            });
        div()
            .flex()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .ml(px(-reach))
                    .mt(px(-26.))
                    .mr(px(-reach_r))
                    .mb(px(-12.))
                    .child(
                        div()
                            .id(("table", id.0))
                            .w_full()
                            .pl(px(reach - BAR))
                            .pt(px(16.))
                            .pr(px(reach_r - br))
                            .pb(px(12.))
                            .overflow_x_scroll()
                            .track_scroll(&scroll)
                            .child(div().flex().flex_col().w(px(BAR + total)).when_some(caption_row, |d, c| d.child(c)).child(grid)),
                    )
                    .child(edges.absolute().top_0().left_0().size_full())
                    // In the 12 below the cells, under the text column.
                    .child(super::scrollbar::table_scrollbar(scroll, bar).absolute().left(px(reach)).right(px(reach_r)).bottom_0().h(px(12.))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{BAR, STICKY_TOP, col_insert_zone, sticky_clip_bounds};
    use crate::model::Table;
    use gpui::{Bounds, point, px};

    /// ⇧ + a mouse wheel over a wide table scrolls it sideways, the page not up or down (user report,
    /// 2026-12-20: the platform reports the wheel as vertical, so neither the table's scroller nor the
    /// page took it as sideways); a trackpad's swipe and a plain wheel stay as they were.
    #[test]
    fn shift_and_a_mouse_wheel_scroll_sideways() {
        use gpui::{Modifiers, ScrollDelta, ScrollEvent};
        let ev = |delta, shift| ScrollEvent { delta, modifiers: Modifiers { shift, ..Default::default() }, ..Default::default() };
        let lines = |d: ScrollDelta| match d { ScrollDelta::Lines(p) => Some((p.x, p.y)), _ => None };
        assert_eq!(lines(ev(ScrollDelta::Lines(point(0., -3.)), true).scroll_delta()), Some((-3., 0.)));
        assert_eq!(lines(ev(ScrollDelta::Lines(point(0., -3.)), false).scroll_delta()), Some((0., -3.)));
        // a mouse that scrolls sideways itself (or a platform that turned it) is left alone
        assert_eq!(lines(ev(ScrollDelta::Lines(point(-3., 0.)), true).scroll_delta()), Some((-3., 0.)));
        assert!(matches!(ev(ScrollDelta::Pixels(point(px(0.), px(-40.))), true).scroll_delta(), ScrollDelta::Pixels(p) if p.x == px(0.) && p.y == px(-40.)));
    }

    /// The pointer over a table's edges: its insert points draw, and light up there (user report,
    /// 2026-12-26: a card with a table in it stopped a debug build).
    #[gpui::test]
    fn the_pointer_over_a_tables_edge_finds_an_insert_point(cx: &mut gpui::TestAppContext) {
        use crate::model::{Block, BlockKind, Document, RichText, TableCell};
        use gpui::AppContext;
        let table = Table { col_widths: vec![100., 100.], header_rows: 0, header_col: false, caption: None, rows: vec![vec![TableCell::empty(), TableCell::empty()]; 2], nowrap: vec![] };
        let doc = Document { blocks: vec![Block::new(BlockKind::Table(table), RichText::default())], ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| super::Editor::new(doc, 0, None, window, cx)));
        vcx.simulate_resize(gpui::size(px(1000.), px(500.)));
        vcx.run_until_parked();
        let id = vcx.update(|_, cx| editor.read(cx).core.doc.blocks[0].id);
        let draw = |vcx: &mut gpui::VisualTestContext| for _ in 0..2 { vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); }) };
        for cols in [true, false] {
            draw(&mut vcx);
            let seg = vcx.update(|_, cx| editor.read(cx).tables.geo.borrow().get(&(id, cols, 0)).copied()).expect("the table's bars are placed");
            // over the first boundary, a little outside the bar
            let p = if cols { point(seg.left(), seg.top() - px(6.)) } else { point(seg.left() - px(6.), seg.top()) };
            for p in [seg.center() + point(px(30.), px(30.)), p, p + point(px(1.), px(0.))] {
                vcx.simulate_mouse_move(p, None, gpui::Modifiers::default());
                vcx.run_until_parked();
                draw(&mut vcx);
            }
            assert_eq!(vcx.update(|_, cx| editor.read(cx).tables.insert), Some((id, cols, 0)), "at {p:?}, the bar at {seg:?}");
        }
    }

    #[test]
    fn sticky_clip_bounds_keeps_lines_within_visible_table() {
        let grid = Bounds::from_corners(point(px(100.), px(-400.)), point(px(500.), px(600.)));
        let view = Bounds::from_corners(point(px(0.), px(0.)), point(px(800.), px(700.)));
        // Scrolled into the middle: sticky header sits at y = 26 (dy = 416).
        let c = sticky_clip_bounds(grid, view, px(416.), BAR);
        assert_eq!(c.top(), px(26.));
        assert_eq!(c.bottom(), px(600.));
        assert_eq!(c.left(), view.left());
        assert_eq!(c.right(), view.right());

        // Column-move drop indicator starts at the pinned column bar (y = 16).
        let m = sticky_clip_bounds(grid, view, px(416.), 0.);
        assert_eq!(m.top(), px(16.));
        assert_eq!(m.bottom(), px(600.));

        // Unscrolled: starts at grid.top() + BAR.
        let top_grid = Bounds::from_corners(point(px(100.), px(50.)), point(px(500.), px(250.)));
        let u = sticky_clip_bounds(top_grid, view, px(0.), BAR);
        assert_eq!(u.top(), px(60.));
        assert_eq!(u.bottom(), px(250.));

        // Never inverted even if dy exceeds grid height.
        let past = sticky_clip_bounds(top_grid, view, px(500.), BAR);
        assert_eq!(past.top(), past.bottom());
    }

    #[test]
    fn col_insert_zone_meets_resizer_without_gap_or_overlap() {
        for hovered in [false, true] {
            let (l, t, w, h) = col_insert_zone(120., hovered);
            // Symmetrically centered on the column boundary.
            assert_eq!(l + w / 2., 120.);
            // Fits inside the 16px band above the column bar (STICKY_TOP - BAR).
            assert!(t >= -(STICKY_TOP - BAR));
            // Ends flush at BAR where the column resizer begins: zero dead zone, zero overlap.
            assert_eq!(t + h, BAR);
        }
        // The 16px "+" circle (cy = 9 inside zone) stays clear of the blue line at y >= BAR.
        let (_, t, _, _) = col_insert_zone(0., true);
        let plus_bottom = t + 9. + 8.;
        assert!(plus_bottom < BAR);
        // Even at Table::MIN_WIDTH, hovered insert zones leave room for the 20px centered grip.
        let (l0, _, w0, _) = col_insert_zone(0., true);
        let (l1, _, _, _) = col_insert_zone(Table::MIN_WIDTH, true);
        let grip_left = (Table::MIN_WIDTH - 20.) / 2.;
        let grip_right = (Table::MIN_WIDTH + 20.) / 2.;
        assert!(l0 + w0 < grip_left);
        assert!(grip_right < l1);
    }
}
