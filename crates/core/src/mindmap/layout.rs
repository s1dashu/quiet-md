//! Automatic tree layout engine for mind maps:
//! balanced mind map (`MindMap`), rightward/leftward logic charts (`LogicRight`/`LogicLeft`),
//! top-down organization chart (`OrgDown`), fishbone (`Fishbone`), timeline (`Timeline`),
//! plus independent floating topics (`FloatingTopic`).

use super::model::{
    CardBodyLine, CardBulletKind, ImageDisplayMode, LayoutKind, MindMap, MindNode, NodeId, NodeImage, NodeShape,
    NodeTable, NodeTableCell, Side, TableAlign, parse_card_body,
};
use std::collections::HashMap;

/// Font metrics provider so `fdl_core` stays GPUI-free while the app can supply exact GPUI text sizing.
pub trait TextMeasure {
    /// Measure wrapped text `(width, height)` in scene pixels.
    fn measure(&self, text: &str, font_size: f32, bold: bool, max_width: f32) -> (f32, f32);
}

/// Pure-core fallback measurer using `unicode_width` (for tests, thumbnails, and export).
pub struct ApproxMeasure;

impl TextMeasure for ApproxMeasure {
    fn measure(&self, text: &str, font_size: f32, _bold: bool, max_width: f32) -> (f32, f32) {
        let line_h = (font_size * LINE_HEIGHT_RATIO).ceil();
        let display = if text.is_empty() { " " } else { text };
        let mut max_w: f32 = 0.;
        let mut lines: usize = 0;
        for raw_line in display.split('\n') {
            let mut w: f32 = 0.;
            let mut line_count = 1usize;
            for ch in raw_line.chars() {
                let cw = if unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1) >= 2 { 1.0 } else { 0.56 } * font_size;
                if w > 0. && w + cw > max_width {
                    max_w = max_w.max(w);
                    w = cw;
                    line_count += 1;
                } else {
                    w += cw;
                }
            }
            max_w = max_w.max(w);
            lines += line_count;
        }
        (max_w.max(font_size * 2.), (lines.max(1) as f32) * line_h)
    }
}

/// Visual typography & spacing constants by depth.
#[derive(Clone, Copy, Debug)]
pub struct NodeMetrics {
    pub font_size: f32,
    pub bold: bool,
    pub pad_x: f32,
    pub pad_y: f32,
    pub min_w: f32,
    pub max_text_w: f32,
    pub radius: f32,
}

/// Built-in default maximum text wrap width (px) for branch and child nodes when neither
/// the map nor the individual node overrides it.
pub const DEFAULT_NODE_MAX_WIDTH: u16 = 280;

pub fn node_metrics(depth: usize) -> NodeMetrics {
    match depth {
        0 => NodeMetrics { font_size: 18., bold: true, pad_x: 22., pad_y: 14., min_w: 112., max_text_w: 360., radius: 10. },
        1 => NodeMetrics { font_size: 14.5, bold: true, pad_x: 16., pad_y: 10., min_w: 88., max_text_w: DEFAULT_NODE_MAX_WIDTH as f32, radius: 8. },
        _ => NodeMetrics { font_size: 13.5, bold: false, pad_x: 13., pad_y: 8., min_w: 64., max_text_w: DEFAULT_NODE_MAX_WIDTH as f32, radius: 6. },
    }
}

/// Effective maximum text wrap width (px) for a node: per-node `max_width` takes priority,
/// then the map-wide `default_node_width`, then the built-in `node_metrics(depth).max_text_w`.
pub fn effective_max_text_w(depth: usize, map_default: Option<u16>, node_override: Option<u16>) -> f32 {
    if let Some(w) = node_override {
        return (w as f32).clamp(100., 960.);
    }
    match map_default {
        Some(w) => {
            let base = (w as f32).clamp(120., 960.);
            if depth == 0 { (base + 40.).min(960.) } else { base }
        }
        None => node_metrics(depth).max_text_w,
    }
}

pub const LINE_HEIGHT_RATIO: f32 = 1.45;
pub const TEXT_W_SLACK: f32 = 8.;

const GAP_X_ROOT: f32 = 64.;
const GAP_X_CHILD: f32 = 44.;
const GAP_Y_BRANCH: f32 = 22.;
const GAP_Y_CHILD: f32 = 12.;

const ORG_GAP_Y_ROOT: f32 = 56.;
const ORG_GAP_Y_CHILD: f32 = 44.;
const ORG_GAP_X: f32 = 20.;

pub const CHECKBOX_SIZE: f32 = 14.;
pub const CHECKBOX_GAP: f32 = 7.;
pub const PRIORITY_W: f32 = 22.;
pub const ICON_W: f32 = 22.;
pub const LINK_W: f32 = 20.;
pub const IMAGE_BADGE_W: f32 = 20.;
pub const PROGRESS_W: f32 = 38.;
pub const NOTE_INDICATOR_W: f32 = 16.;
pub const NOTE_FONT_SIZE: f32 = 11.5;
pub const NOTE_LINE_HEIGHT_RATIO: f32 = 1.42;
pub const NOTE_GAP: f32 = 5.;
pub const NOTE_MAX_LINES: usize = 4;
pub const IMAGE_GAP: f32 = 8.;
pub const TAG_ROW_H: f32 = 20.;
pub const TAG_ROW_GAP: f32 = 5.;
pub const ATTACH_ROW_H: f32 = 20.;
pub const ATTACH_ROW_GAP: f32 = 5.;
pub const TABLE_GAP: f32 = 8.;
pub const TABLE_FONT_SIZE: f32 = 12.;
pub const TABLE_CELL_PX: f32 = 8.;
pub const TABLE_CELL_PY: f32 = 5.;
pub const TABLE_MIN_COL_W: f32 = 64.;
pub const TABLE_MAX_COL_W: f32 = 220.;
pub const TABLE_MIN_ROW_H: f32 = 26.;

pub const CARD_MIN_W: f32 = 280.;
pub const CARD_DEFAULT_W: f32 = 420.;
pub const CARD_HEADER_PAD_X: f32 = 14.;
pub const CARD_HEADER_PAD_Y: f32 = 10.;
pub const CARD_BODY_PAD_X: f32 = 14.;
pub const CARD_BODY_PAD_Y: f32 = 10.;
pub const CARD_BODY_FONT_SIZE: f32 = 12.5;
pub const CARD_BODY_LINE_RATIO: f32 = 1.52;
pub const CARD_LINE_GAP: f32 = 4.;
pub const CARD_BULLET_W: f32 = 16.;
pub const CARD_INDENT_W: f32 = 14.;
pub const CARD_TOGGLE_W: f32 = 44.;

/// Computed visual geometry for a node's embedded table (in scene coordinates relative to `table_rect`).
#[derive(Clone, Debug, PartialEq)]
pub struct TableLayout {
    pub rows: Vec<Vec<NodeTableCell>>,
    pub header_row: bool,
    pub header_col: bool,
    pub aligns: Vec<TableAlign>,
    pub col_widths: Vec<f32>,
    pub row_heights: Vec<f32>,
    pub w: f32,
    pub h: f32,
}

impl TableLayout {
    pub fn nrows(&self) -> usize { self.row_heights.len() }
    pub fn ncols(&self) -> usize { self.col_widths.len() }

    pub fn align_of(&self, col: usize) -> TableAlign {
        self.aligns.get(col).copied().unwrap_or_default()
    }

    /// Resolve the visible origin cell `(or, oc)` covering slot `(r, c)`.
    pub fn origin(&self, r: usize, c: usize) -> (usize, usize) {
        if r >= self.rows.len() || c >= self.rows[r].len() { return (r, c); }
        if !self.rows[r][c].is_covered() { return (r, c); }
        for or in (0..=r).rev() {
            for oc in (0..=c).rev() {
                let cell = &self.rows[or][oc];
                if !cell.is_covered()
                    && or + cell.rowspan.max(1) as usize > r
                    && oc + cell.colspan.max(1) as usize > c
                {
                    return (or, oc);
                }
            }
        }
        (r, c)
    }

    /// Spanned cell rectangle `[x, y, w, h]` relative to the table's top-left corner.
    pub fn cell_rect(&self, r: usize, c: usize) -> Option<[f32; 4]> {
        if r >= self.row_heights.len() || c >= self.col_widths.len() { return None; }
        let (or, oc) = self.origin(r, c);
        let cell = self.rows.get(or)?.get(oc)?;
        let rs = (cell.rowspan.max(1) as usize).min(self.row_heights.len() - or);
        let cs = (cell.colspan.max(1) as usize).min(self.col_widths.len() - oc);
        let x: f32 = self.col_widths[..oc].iter().sum();
        let y: f32 = self.row_heights[..or].iter().sum();
        let w: f32 = self.col_widths[oc..oc + cs].iter().sum();
        let h: f32 = self.row_heights[or..or + rs].iter().sum();
        Some([x, y, w, h])
    }

    /// Bounding rectangle `[x, y, w, h]` of a cell range `(r0..=r1, c0..=c1)` relative to table top-left.
    pub fn range_rect(&self, r0: usize, c0: usize, r1: usize, c1: usize) -> Option<[f32; 4]> {
        let r_end = r1.min(self.row_heights.len().saturating_sub(1));
        let c_end = c1.min(self.col_widths.len().saturating_sub(1));
        if r0 > r_end || c0 > c_end { return None; }
        let x: f32 = self.col_widths[..c0].iter().sum();
        let y: f32 = self.row_heights[..r0].iter().sum();
        let w: f32 = self.col_widths[c0..=c_end].iter().sum();
        let h: f32 = self.row_heights[r0..=r_end].iter().sum();
        Some([x, y, w, h])
    }

    /// Hit-test a table-local point `(lx, ly)` to the visible origin `(row, col)`.
    pub fn hit_cell(&self, lx: f32, ly: f32) -> Option<(usize, usize)> {
        if lx < 0. || ly < 0. || lx > self.w || ly > self.h { return None; }
        let mut cy = 0.;
        let mut hit_r = None;
        for (r, &rh) in self.row_heights.iter().enumerate() {
            if ly <= cy + rh { hit_r = Some(r); break; }
            cy += rh;
        }
        let mut cx = 0.;
        let mut hit_c = None;
        for (c, &cw) in self.col_widths.iter().enumerate() {
            if lx <= cx + cw { hit_c = Some(c); break; }
            cx += cw;
        }
        Some(self.origin(hit_r?, hit_c?))
    }

    /// Hit-test a table-local point `(lx, ly)` against any column's right border for drag-resizing.
    pub fn hit_col_border(&self, lx: f32, ly: f32) -> Option<usize> {
        if ly < 0. || ly > self.h { return None; }
        let mut cx = 0.;
        for (c, &cw) in self.col_widths.iter().enumerate() {
            cx += cw;
            if (lx - cx).abs() <= 4.5 {
                return Some(c);
            }
        }
        None
    }
}

pub const BADGE_RADIUS: f32 = 9.;
pub const BADGE_OFFSET: f32 = 12.;

/// Pre-measured compact attachment pill attached to a node (`📎 filename · P.12` or `📄 note`).
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentPill {
    pub attachment_id: String,
    pub page: Option<u32>,
    pub label: String,
    pub is_library_note: bool,
    pub w: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodeBox {
    pub id: NodeId,
    pub parent_id: Option<NodeId>,
    pub text: String,
    pub depth: usize,
    pub branch_index: usize,
    pub side: Side,
    pub vertical: bool,
    pub is_floating_root: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub collapsed: bool,
    pub has_children: bool,
    pub hidden_count: usize,
    pub todo: Option<bool>,
    pub todo_progress: Option<(usize, usize)>,
    pub has_note: bool,
    pub note_preview: Option<String>,
    pub note_h: f32,
    pub link: Option<String>,
    pub priority: Option<u8>,
    pub color: Option<String>,
    pub fill_color: Option<String>,
    pub text_color: Option<String>,
    pub icon: Option<String>,
    pub shape: NodeShape,
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: bool,
    pub font_size: f32,
    pub image: Option<NodeImage>,
    pub image_mode: ImageDisplayMode,
    pub table: Option<TableLayout>,
    pub tags: Vec<String>,
    pub number: Option<String>,
    pub number_w: f32,
    pub cloze: bool,
    pub card_collapsed: bool,
    pub card_header_h: f32,
    pub card_body_h: f32,
    pub card_body_lines: Vec<CardBodyLine>,
    pub attachments: Vec<AttachmentPill>,
    /// Starting node-wide cloze indices for `note`/card body, `table` cells, `callout`, `boundary`, and `summary`.
    pub note_cloze_base: usize,
    pub table_cloze_base: usize,
    pub callout_cloze_base: usize,
    pub boundary_cloze_base: usize,
    pub summary_cloze_base: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalloutBox {
    pub node_id: NodeId,
    pub branch_index: usize,
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub anchor: [f32; 2],
    pub cloze_base: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoundaryBox {
    pub node_id: NodeId,
    pub branch_index: usize,
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub cloze_base: usize,
}

impl BoundaryBox {
    /// Interactive label pill rectangle at the top-left of the boundary frame.
    pub fn label_rect(&self) -> [f32; 4] {
        let clean = super::model::strip_inline_formatting(&self.label);
        let w = (clean.chars().count().max(3) as f32 * 10. + 22.).clamp(52., 180.);
        [self.x + 12., self.y - 10., w, 20.]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SummaryBox {
    pub node_id: NodeId,
    /// Owning parent node whose `children[start_idx..=end_idx]` are summarized (same as `node_id` for legacy summaries).
    pub owner_id: NodeId,
    pub start_idx: usize,
    pub end_idx: usize,
    pub branch_index: usize,
    pub side: Side,
    pub vertical: bool,
    pub label: String,
    pub span: [f32; 2],
    pub anchor: f32,
    /// Horizontal (or vertical for OrgDown) sweep depth of the summary bracket so its
    /// S-curve mirrors the parent-to-child branch curves on the opposite side.
    pub brace_depth: f32,
    pub box_rect: [f32; 4],
    pub cloze_base: usize,
    /// When `true`, only the curly brace is drawn because the summary topic itself is a first-class `NodeBox`.
    pub brace_only: bool,
}

impl SummaryBox {
    /// Scene coordinates of the two draggable curly-brace endpoints `(start_handle, end_handle)`.
    pub fn handle_positions(&self) -> ([f32; 2], [f32; 2]) {
        if self.vertical {
            ([self.span[0], self.anchor], [self.span[1], self.anchor])
        } else {
            ([self.anchor, self.span[0]], [self.anchor, self.span[1]])
        }
    }
}

impl NodeBox {
    pub fn cx(&self) -> f32 { self.x + self.w * 0.5 }
    pub fn cy(&self) -> f32 { self.y + self.h * 0.5 }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }

    pub fn contains_point(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn is_card(&self) -> bool {
        self.shape == NodeShape::Card
    }

    /// Scene rectangle `[x, y, w, h]` of a Card node's tinted header band.
    pub fn card_header_rect(&self) -> Option<[f32; 4]> {
        if !self.is_card() { return None; }
        Some([self.x, self.y, self.w, self.card_header_h])
    }

    /// Scene rectangle `[x, y, w, h]` of the clickable `>` / `⌄` fold chevron in a Card header's top-right corner.
    pub fn card_toggle_rect(&self) -> Option<[f32; 4]> {
        if !self.is_card() { return None; }
        Some([self.right() - CARD_HEADER_PAD_X - 18., self.y + CARD_HEADER_PAD_Y + 1., 18., 18.])
    }

    /// Scene rectangle `[x, y, w, h]` of the clickable Markdown rich-editor drawer icon beside the fold chevron.
    pub fn card_edit_rect(&self) -> Option<[f32; 4]> {
        if !self.is_card() { return None; }
        Some([self.right() - CARD_HEADER_PAD_X - 40., self.y + CARD_HEADER_PAD_Y + 1., 18., 18.])
    }

    /// Scene rectangle `[x, y, w, h]` of a Card node's white body band below the header divider.
    pub fn card_body_rect(&self) -> Option<[f32; 4]> {
        if !self.is_card() || self.card_collapsed { return None; }
        let bh = (self.h - self.card_header_h).max(0.);
        (bh > 1.).then_some([self.x, self.y + self.card_header_h, self.w, bh])
    }

    /// Scene rectangle `[x, y, w, h]` of the text area inside an expanded Card node's body.
    pub fn card_body_text_rect(&self) -> Option<[f32; 4]> {
        if !self.is_card() || self.card_collapsed || self.card_body_h <= 0. { return None; }
        Some([
            self.x + CARD_BODY_PAD_X,
            self.y + self.card_header_h + CARD_BODY_PAD_Y,
            (self.w - CARD_BODY_PAD_X * 2.).max(40.),
            self.card_body_h,
        ])
    }

    /// Top y coordinate where the text row begins (below optional embedded image for standard nodes,
    /// or inside the header band for Card nodes).
    pub fn text_top(&self) -> f32 {
        if self.is_card() {
            return self.y + CARD_HEADER_PAD_Y;
        }
        let met = node_metrics(self.depth);
        let img_offset = self.image_rect().map_or(0., |r| r[3] + IMAGE_GAP);
        self.y + met.pad_y + img_offset
    }

    /// Scene rectangle `[x, y, w, h]` of the embedded image, if visibly shown (`Normal` or `Compact`).
    pub fn image_rect(&self) -> Option<[f32; 4]> {
        if self.image_mode == ImageDisplayMode::Hidden { return None; }
        if self.is_card() && self.card_collapsed { return None; }
        let im = self.image.as_ref()?;
        let (iw, ih) = im.display_size_for(self.image_mode);
        if iw <= 0. || ih <= 0. { return None; }
        if self.is_card() {
            let body_top = self.y + self.card_header_h + CARD_BODY_PAD_Y
                + if self.card_body_h > 0. { self.card_body_h + IMAGE_GAP } else { 0. };
            return Some([self.x + (self.w - iw) * 0.5, body_top, iw, ih]);
        }
        let met = node_metrics(self.depth);
        Some([self.x + (self.w - iw) * 0.5, self.y + met.pad_y, iw, ih])
    }

    /// Scene rectangle `[x, y, w, h]` of the compact image indicator badge when `image_mode == Hidden`.
    pub fn image_badge_rect(&self) -> Option<[f32; 4]> {
        if self.image_mode != ImageDisplayMode::Hidden || self.image.is_none() { return None; }
        let pad_x = if self.is_card() { CARD_HEADER_PAD_X } else { node_metrics(self.depth).pad_x };
        let line_h = (self.font_size * LINE_HEIGHT_RATIO).ceil();
        let right_used = if self.is_card() { CARD_TOGGLE_W } else { 0. }
            + if !self.is_card() && self.has_note && self.note_preview.is_none() { NOTE_INDICATOR_W } else { 0. }
            + if self.todo_progress.is_some() { PROGRESS_W } else { 0. }
            + if self.link.is_some() { LINK_W } else { 0. };
        let bx = self.right() - pad_x - right_used - 16.;
        let by = self.text_top() + (line_h - 16.) * 0.5;
        Some([bx, by, 16., 16.])
    }

    /// Vertical height reserved at the bottom of the node for attachment pills (`0.` when empty or folded card).
    pub fn attach_space(&self) -> f32 {
        if self.attachments.is_empty() || (self.is_card() && self.card_collapsed) {
            0.
        } else {
            ATTACH_ROW_H + ATTACH_ROW_GAP
        }
    }

    /// Scene rectangles `[x, y, w, h]` for each clickable attachment pill at the bottom of the node.
    pub fn attachment_rects(&self) -> Vec<(&AttachmentPill, [f32; 4])> {
        if self.attachments.is_empty() || (self.is_card() && self.card_collapsed) {
            return vec![];
        }
        let (pad_x, pad_y) = if self.is_card() {
            (CARD_BODY_PAD_X, CARD_BODY_PAD_Y)
        } else {
            let met = node_metrics(self.depth);
            (met.pad_x, met.pad_y)
        };
        let py = self.bottom() - pad_y - ATTACH_ROW_H;
        let max_right = self.right() - pad_x;
        let mut px = self.x + pad_x;
        let mut out = Vec::with_capacity(self.attachments.len());
        for pill in &self.attachments {
            let avail = (max_right - px).max(0.);
            if avail < 24. { break; }
            let pw = pill.w.min(avail);
            out.push((pill, [px, py, pw, ATTACH_ROW_H]));
            px += pw + 5.;
        }
        out
    }

    /// Scene rectangle `[x, y, w, h]` of the inline note subtitle below the title, when `show_notes` is active.
    pub fn note_rect(&self) -> Option<[f32; 4]> {
        if self.is_card() || self.note_preview.is_none() || self.note_h <= 0. { return None; }
        let met = node_metrics(self.depth);
        let attach_space = self.attach_space();
        let tags_space = if self.tags.is_empty() { 0. } else { TAG_ROW_H + TAG_ROW_GAP };
        let table_space = self.table.as_ref().map_or(0., |t| t.h + TABLE_GAP);
        let ny = self.bottom() - met.pad_y - attach_space - tags_space - table_space - self.note_h;
        Some([self.x + met.pad_x, ny, (self.w - met.pad_x * 2.).max(24.), self.note_h])
    }

    /// Scene rectangle `[x, y, w, h]` of the embedded table inside this node, if present.
    pub fn table_rect(&self) -> Option<[f32; 4]> {
        if self.is_card() && self.card_collapsed { return None; }
        let tbl = self.table.as_ref()?;
        let (pad_x, pad_y) = if self.is_card() {
            (CARD_BODY_PAD_X, CARD_BODY_PAD_Y)
        } else {
            let met = node_metrics(self.depth);
            (met.pad_x, met.pad_y)
        };
        let attach_space = self.attach_space();
        let tags_space = if self.tags.is_empty() { 0. } else { TAG_ROW_H + TAG_ROW_GAP };
        let ty = self.bottom() - pad_y - attach_space - tags_space - tbl.h;
        Some([self.x + pad_x, ty, tbl.w, tbl.h])
    }

    /// Scene rectangle `[x, y, w, h]` of cell `(row, col)` inside this node's embedded table.
    pub fn table_cell_rect(&self, row: usize, col: usize) -> Option<[f32; 4]> {
        let [tx, ty, _, _] = self.table_rect()?;
        let [cx, cy, cw, ch] = self.table.as_ref()?.cell_rect(row, col)?;
        Some([tx + cx, ty + cy, cw, ch])
    }

    /// Scene rectangle `[x, y, w, h]` of the node's checkbox, aligned with the first line of text.
    pub fn checkbox_rect(&self) -> Option<[f32; 4]> {
        self.todo?;
        let pad_x = if self.is_card() { CARD_HEADER_PAD_X } else { node_metrics(self.depth).pad_x };
        let line_h = (self.font_size * LINE_HEIGHT_RATIO).ceil();
        let cx = self.x + pad_x;
        let cy = self.text_top() + (line_h - CHECKBOX_SIZE) * 0.5;
        Some([cx, cy, CHECKBOX_SIZE, CHECKBOX_SIZE])
    }

    /// Left x coordinate where the priority badge begins (if present).
    pub fn priority_x(&self) -> f32 {
        let pad_x = if self.is_card() { CARD_HEADER_PAD_X } else { node_metrics(self.depth).pad_x };
        self.x + pad_x + if self.todo.is_some() { CHECKBOX_SIZE + CHECKBOX_GAP } else { 0. }
    }

    /// Left x coordinate where the node's automatic number label begins (if present).
    pub fn number_x(&self) -> f32 {
        self.priority_x() + if self.priority.is_some() { PRIORITY_W } else { 0. }
    }

    /// Left x coordinate where the node's emoji icon begins (if present).
    pub fn icon_x(&self) -> f32 {
        self.number_x() + self.number_w
    }

    /// Left x coordinate where the node's text begins.
    pub fn text_x(&self) -> f32 {
        self.icon_x() + if self.icon.is_some() { ICON_W } else { 0. }
    }

    /// Scene rectangle `[x, y, w, h]` of the clickable hyperlink badge on the right, if present.
    pub fn link_rect(&self) -> Option<[f32; 4]> {
        self.link.as_ref()?;
        let pad_x = if self.is_card() { CARD_HEADER_PAD_X } else { node_metrics(self.depth).pad_x };
        let line_h = (self.font_size * LINE_HEIGHT_RATIO).ceil();
        let right_used = if self.is_card() { CARD_TOGGLE_W } else { 0. }
            + if !self.is_card() && self.has_note && self.note_preview.is_none() { NOTE_INDICATOR_W } else { 0. }
            + if self.todo_progress.is_some() { PROGRESS_W } else { 0. };
        let lx = self.right() - pad_x - right_used - 16.;
        let ly = self.text_top() + (line_h - 16.) * 0.5;
        Some([lx, ly, 16., 16.])
    }

    /// Available width for text inside the node box (or inside the header band for Card nodes).
    pub fn text_max_w(&self) -> f32 {
        let pad_x = if self.is_card() { CARD_HEADER_PAD_X } else { node_metrics(self.depth).pad_x };
        let extra_left = if self.todo.is_some() { CHECKBOX_SIZE + CHECKBOX_GAP } else { 0. }
            + if self.priority.is_some() { PRIORITY_W } else { 0. }
            + self.number_w
            + if self.icon.is_some() { ICON_W } else { 0. };
        let extra_right = if self.is_card() { CARD_TOGGLE_W } else { 0. }
            + if self.image.is_some() && self.image_mode == ImageDisplayMode::Hidden { IMAGE_BADGE_W } else { 0. }
            + if self.link.is_some() { LINK_W } else { 0. }
            + if self.todo_progress.is_some() { PROGRESS_W } else { 0. }
            + if !self.is_card() && self.has_note && self.note_preview.is_none() { NOTE_INDICATOR_W } else { 0. };
        (self.w - pad_x * 2. - extra_left - extra_right).max(24.)
    }

    /// Center of the collapse/expand badge in scene coordinates, if this node has children.
    pub fn badge_center(&self) -> Option<[f32; 2]> {
        if !self.has_children { return None; }
        if self.vertical {
            return Some([self.cx(), self.bottom() + BADGE_OFFSET]);
        }
        let bx = match self.side {
            Side::Right => self.right() + BADGE_OFFSET,
            Side::Left => self.x - BADGE_OFFSET,
        };
        Some([bx, self.cy()])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EdgeLayout {
    pub from_id: NodeId,
    pub to_id: NodeId,
    pub depth: usize,
    pub branch_index: usize,
    pub start: [f32; 2],
    pub ctrl1: [f32; 2],
    pub ctrl2: [f32; 2],
    pub end: [f32; 2],
    /// L-shaped indented tree connector (for `LayoutKind::Tree`).
    pub tree_elbow: bool,
    /// Curly-brace connector (for `LayoutKind::Brace`).
    pub brace: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPosition { Into, Before, After }

#[derive(Clone, Debug, PartialEq)]
pub struct DropTarget {
    pub target_id: NodeId,
    pub position: DropPosition,
    pub side: Option<Side>,
    pub indicator: Option<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir { Up, Down, Left, Right }

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub nodes: Vec<NodeBox>,
    pub edges: Vec<EdgeLayout>,
    pub boundaries: Vec<BoundaryBox>,
    pub summaries: Vec<SummaryBox>,
    pub callouts: Vec<CalloutBox>,
    pub matrix_dividers: Vec<[f32; 4]>,
    pub bounds: [f32; 4],
    by_id: HashMap<NodeId, usize>,
}

impl Layout {
    pub fn node(&self, id: &str) -> Option<&NodeBox> {
        self.by_id.get(id).and_then(|&i| self.nodes.get(i))
    }

    pub fn hit_node(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| n.contains_point(x, y))
    }

    pub fn hit_checkbox(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.checkbox_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx - 3. && x <= rx + rw + 3. && y >= ry - 3. && y <= ry + rh + 3.
            })
        })
    }

    pub fn hit_link(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.link_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx - 3. && x <= rx + rw + 3. && y >= ry - 3. && y <= ry + rh + 3.
            })
        })
    }

    pub fn hit_attachment(&self, x: f32, y: f32) -> Option<(&NodeBox, &AttachmentPill)> {
        for n in self.nodes.iter().rev() {
            for (pill, [rx, ry, rw, rh]) in n.attachment_rects() {
                if x >= rx - 2. && x <= rx + rw + 2. && y >= ry - 2. && y <= ry + rh + 2. {
                    return Some((n, pill));
                }
            }
        }
        None
    }

    pub fn hit_badge(&self, x: f32, y: f32) -> Option<&NodeBox> {
        let r2 = (BADGE_RADIUS + 4.).powi(2);
        self.nodes.iter().rev().find(|n| {
            n.badge_center().is_some_and(|[bx, by]| (x - bx).powi(2) + (y - by).powi(2) <= r2)
        })
    }

    pub fn hit_summary(&self, x: f32, y: f32) -> Option<&SummaryBox> {
        self.summaries.iter().rev().find(|s| {
            if s.brace_only { return false; }
            let [rx, ry, rw, rh] = s.box_rect;
            x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
        })
    }

    /// Hit-test the draggable top/bottom (or left/right) endpoint handles of an XMind summary brace.
    /// Returns `(summary, is_start_handle)`.
    pub fn hit_summary_handle(&self, x: f32, y: f32) -> Option<(&SummaryBox, bool)> {
        let r2 = 12.0f32 * 12.0;
        for sm in self.summaries.iter().rev() {
            if !sm.brace_only { continue; }
            let (s_pt, e_pt) = sm.handle_positions();
            if (x - s_pt[0]).powi(2) + (y - s_pt[1]).powi(2) <= r2 {
                return Some((sm, true));
            }
            if (x - e_pt[0]).powi(2) + (y - e_pt[1]).powi(2) <= r2 {
                return Some((sm, false));
            }
        }
        None
    }

    pub fn hit_boundary_label(&self, x: f32, y: f32) -> Option<&BoundaryBox> {
        self.boundaries.iter().rev().find(|bd| {
            let [rx, ry, rw, rh] = bd.label_rect();
            x >= rx - 4. && x <= rx + rw + 4. && y >= ry - 4. && y <= ry + rh + 4.
        })
    }

    pub fn hit_callout(&self, x: f32, y: f32) -> Option<&CalloutBox> {
        self.callouts.iter().rev().find(|co| {
            x >= co.x && x <= co.x + co.w && y >= co.y && y <= co.y + co.h
        })
    }

    pub fn hit_image(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.image_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
            }) || n.image_badge_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx - 3. && x <= rx + rw + 3. && y >= ry - 3. && y <= ry + rh + 3.
            })
        })
    }

    pub fn hit_note(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.note_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx && x <= rx + rw && y >= ry && y <= ry + rh
            })
        })
    }

    /// Hit-test the top-right `>` / `⌄` fold chevron inside a MarginNote-style Card node's header.
    pub fn hit_card_toggle(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.card_toggle_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx - 3. && x <= rx + rw + 4. && y >= ry - 4. && y <= ry + rh + 4.
            })
        })
    }

    /// Hit-test the top-right Markdown-editor drawer button inside a MarginNote-style Card node's header.
    pub fn hit_card_edit(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.card_edit_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx - 3. && x <= rx + rw + 3. && y >= ry - 4. && y <= ry + rh + 4.
            })
        })
    }

    /// Hit-test the body section of an expanded MarginNote-style Card node (excluding tables & images).
    pub fn hit_card_body(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            n.card_body_text_rect().is_some_and(|[rx, ry, rw, rh]| {
                x >= rx - CARD_BODY_PAD_X && x <= rx + rw + CARD_BODY_PAD_X
                    && y >= ry - CARD_BODY_PAD_Y && y <= ry + rh + CARD_BODY_PAD_Y
            })
        })
    }

    /// Hit-test a scene point against any node's embedded table, returning `(node, row, col)`.
    pub fn hit_table_cell(&self, x: f32, y: f32) -> Option<(&NodeBox, usize, usize)> {
        self.nodes.iter().rev().find_map(|n| {
            let [tx, ty, tw, th] = n.table_rect()?;
            if x < tx || x > tx + tw || y < ty || y > ty + th { return None; }
            let (r, c) = n.table.as_ref()?.hit_cell(x - tx, y - ty)?;
            Some((n, r, c))
        })
    }

    /// Hit-test a scene point against any embedded table's vertical column divider for drag-resize.
    pub fn hit_table_col_border(&self, x: f32, y: f32) -> Option<(&NodeBox, usize)> {
        self.nodes.iter().rev().find_map(|n| {
            let [tx, ty, tw, th] = n.table_rect()?;
            if x < tx - 5. || x > tx + tw + 5. || y < ty || y > ty + th { return None; }
            let col = n.table.as_ref()?.hit_col_border(x - tx, y - ty)?;
            Some((n, col))
        })
    }

    /// Hit-test the right resize edge of any node (within `±6px` horizontally) for manual wrap-width drag.
    pub fn hit_node_resize_edge(&self, x: f32, y: f32) -> Option<&NodeBox> {
        self.nodes.iter().rev().find(|n| {
            (x - n.right()).abs() <= 6. && y >= n.y + 3. && y <= n.bottom() - 3.
        })
    }

    /// Clip a ray starting at `nb`'s center toward `toward` onto `nb`'s outer border (expanded by `pad`).
    fn clip_ray_to_box(nb: &NodeBox, toward: [f32; 2], pad: f32) -> [f32; 2] {
        let (cx, cy) = (nb.cx(), nb.cy());
        let dx = toward[0] - cx;
        let dy = toward[1] - cy;
        if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
            return [cx, cy];
        }
        let hw = nb.w * 0.5 + pad;
        let hh = nb.h * 0.5 + pad;
        let tx = if dx.abs() > 1e-4 { hw / dx.abs() } else { f32::INFINITY };
        let ty = if dy.abs() > 1e-4 { hh / dy.abs() } else { f32::INFINITY };
        let t = tx.min(ty).min(1.0);
        [cx + dx * t, cy + dy * t]
    }

    /// Compute the automatic obstacle-avoiding quadratic Bezier control point for a relationship
    /// between `from_id` and `to_id`, bowing around any intermediate nodes on either side.
    fn auto_relationship_control_point(&self, from_id: &str, to_id: &str) -> Option<[f32; 2]> {
        let (a, b) = (self.node(from_id)?, self.node(to_id)?);
        let (ax, ay, bx, by) = (a.cx(), a.cy(), b.cx(), b.cy());
        let dx = bx - ax;
        let dy = by - ay;
        let len = (dx * dx + dy * dy).sqrt().max(1.);
        let (mx, my) = ((ax + bx) * 0.5, (ay + by) * 0.5);
        let (nx, ny) = (-dy / len, dx / len);
        let base_bend = (len * 0.18).clamp(26., 80.);

        // Collect all other node boxes (expanded slightly) as curve obstacles.
        const PAD: f32 = 8.0;
        let obstacles: Vec<[f32; 4]> = self
            .nodes
            .iter()
            .filter(|n| n.id != from_id && n.id != to_id)
            .map(|n| [n.x - PAD, n.y - PAD, n.right() + PAD, n.bottom() + PAD])
            .collect();

        let eval_candidate = |ctrl: [f32; 2]| -> usize {
            let s = Self::clip_ray_to_box(a, ctrl, 3.);
            let e = Self::clip_ray_to_box(b, ctrl, 3.);
            let mut hits = 0usize;
            for step in 1..24 {
                let t = step as f32 / 24.0;
                let u = 1.0 - t;
                let px = u * u * s[0] + 2. * u * t * ctrl[0] + t * t * e[0];
                let py = u * u * s[1] + 2. * u * t * ctrl[1] + t * t * e[1];
                if obstacles.iter().any(|ob| px >= ob[0] && px <= ob[2] && py >= ob[1] && py <= ob[3]) {
                    hits += 1;
                }
            }
            hits
        };

        let mut best_ctrl = [mx + nx * base_bend, my + ny * base_bend];
        let mut best_hits = eval_candidate(best_ctrl);
        let mut best_bend = base_bend;
        if best_hits == 0 {
            return Some(best_ctrl);
        }

        let bends = [
            base_bend,
            base_bend + 52.,
            base_bend + 112.,
            base_bend + 180.,
            base_bend + 260.,
            base_bend + 350.,
            base_bend + 460.,
            base_bend + 580.,
        ];
        for &bend in &bends {
            for sign in [1.0f32, -1.0f32] {
                let ctrl = [mx + nx * bend * sign, my + ny * bend * sign];
                let hits = eval_candidate(ctrl);
                if hits < best_hits || (hits == best_hits && bend < best_bend) {
                    best_hits = hits;
                    best_bend = bend;
                    best_ctrl = ctrl;
                }
            }
            if best_hits == 0 {
                break;
            }
        }
        Some(best_ctrl)
    }

    pub fn relationship_control_point(&self, rel: &super::model::Relationship) -> Option<[f32; 2]> {
        let base = self.auto_relationship_control_point(&rel.from, &rel.to)?;
        let off = rel.ctrl_offset.unwrap_or([0., 0.]);
        Some([base[0] + off[0], base[1] + off[1]])
    }

    /// Return `(start_anchor, end_anchor, control_point)` for `rel`, clipped cleanly to the
    /// outer borders of `rel.from` and `rel.to` so arrowheads never stab into node text.
    pub fn relationship_geometry(&self, rel: &super::model::Relationship) -> Option<([f32; 2], [f32; 2], [f32; 2])> {
        let (a, b) = (self.node(&rel.from)?, self.node(&rel.to)?);
        let ctrl = self.relationship_control_point(rel)?;
        let start = Self::clip_ray_to_box(a, ctrl, 3.);
        let end = Self::clip_ray_to_box(b, ctrl, 3.);
        Some((start, end, ctrl))
    }

    pub fn relationship_midpoint(&self, rel: &super::model::Relationship) -> Option<[f32; 2]> {
        let (s, e, ctrl) = self.relationship_geometry(rel)?;
        Some([0.25 * s[0] + 0.5 * ctrl[0] + 0.25 * e[0], 0.25 * s[1] + 0.5 * ctrl[1] + 0.25 * e[1]])
    }

    pub fn hit_relationship<'a>(&self, map: &'a MindMap, x: f32, y: f32) -> Option<&'a super::model::Relationship> {
        map.relationships.iter().rev().find(|r| {
            self.relationship_midpoint(r).is_some_and(|[mx, my]| {
                (x - mx).abs() <= 44. && (y - my).abs() <= 18.
            })
        })
    }

    pub fn nodes_in_rect(&self, rect: [f32; 4]) -> Vec<NodeId> {
        let (x1, x2) = (rect[0].min(rect[2]), rect[0].max(rect[2]));
        let (y1, y2) = (rect[1].min(rect[3]), rect[1].max(rect[3]));
        self.nodes.iter()
            .filter(|n| n.x <= x2 && n.right() >= x1 && n.y <= y2 && n.bottom() >= y1)
            .map(|n| n.id.clone())
            .collect()
    }

    /// Magnetic drag-and-drop target (`Into`, `Before`, `After`) within 110px of any valid node.
    pub fn compute_drop_target(&self, map: &MindMap, dragged_id: &str, pt: [f32; 2]) -> Option<DropTarget> {
        let dragged = map.find(dragged_id)?;
        // Never fall through to the 110px magnetic snap when the pointer is directly over the
        // dragged node itself or any of its own descendants (prevents hijacking nearby branches).
        if self.nodes.iter().rev().any(|n| {
            (n.id == dragged_id || dragged.contains(&n.id))
                && pt[0] >= n.x - 6. && pt[0] <= n.right() + 6.
                && pt[1] >= n.y - 6. && pt[1] <= n.bottom() + 6.
        }) {
            return None;
        }
        let valid = |n: &&NodeBox| n.id != dragged_id && !dragged.contains(&n.id);

        if let Some(hit) = self.nodes.iter().rev().filter(valid).find(|n| {
            pt[0] >= n.x - 6. && pt[0] <= n.right() + 6. && pt[1] >= n.y - 6. && pt[1] <= n.bottom() + 6.
        }) {
            return Some(self.classify_drop(map, hit, pt, true));
        }

        const SNAP_RADIUS: f32 = 110.;
        let dist_to_box = |n: &NodeBox| -> f32 {
            let dx = if pt[0] < n.x { n.x - pt[0] } else if pt[0] > n.right() { pt[0] - n.right() } else { 0. };
            let dy = if pt[1] < n.y { n.y - pt[1] } else if pt[1] > n.bottom() { pt[1] - n.bottom() } else { 0. };
            (dx * dx + dy * dy).sqrt()
        };
        let nearest = self.nodes.iter().filter(valid)
            .map(|n| (n, dist_to_box(n)))
            .filter(|&(_, d)| d <= SNAP_RADIUS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(n, _)| n)?;

        Some(self.classify_drop(map, nearest, pt, false))
    }

    fn classify_drop(&self, map: &MindMap, hit: &NodeBox, pt: [f32; 2], direct: bool) -> DropTarget {
        if hit.depth == 0 || hit.is_floating_root {
            let side = (hit.depth == 0 && map.layout == LayoutKind::MindMap)
                .then(|| if pt[0] < hit.cx() { Side::Left } else { Side::Right });
            return DropTarget { target_id: hit.id.clone(), position: DropPosition::Into, side, indicator: None };
        }

        if hit.vertical {
            if !direct && pt[1] > hit.bottom() - 4. && (pt[0] - hit.cx()).abs() <= hit.w * 0.75 + 24. {
                return DropTarget { target_id: hit.id.clone(), position: DropPosition::Into, side: None, indicator: None };
            }
            let rel_x = (pt[0] - hit.x) / hit.w.max(1.);
            let (before_th, after_th) = if direct { (0.26, 0.74) } else { (0.5, 0.5) };
            if rel_x < before_th {
                let lx = hit.x - 10.;
                return DropTarget { target_id: hit.id.clone(), position: DropPosition::Before, side: None, indicator: Some([lx, hit.y, lx, hit.bottom()]) };
            } else if rel_x > after_th {
                let rx = hit.right() + 10.;
                return DropTarget { target_id: hit.id.clone(), position: DropPosition::After, side: None, indicator: Some([rx, hit.y, rx, hit.bottom()]) };
            }
            return DropTarget { target_id: hit.id.clone(), position: DropPosition::Into, side: None, indicator: None };
        }

        let on_child_side = match hit.side {
            Side::Right => pt[0] > hit.right() - 4.,
            Side::Left => pt[0] < hit.x + 4.,
        };
        if !direct && on_child_side && (pt[1] - hit.cy()).abs() <= hit.h * 0.75 + 26. {
            return DropTarget { target_id: hit.id.clone(), position: DropPosition::Into, side: None, indicator: None };
        }

        let rel_y = (pt[1] - hit.y) / hit.h.max(1.);
        let (before_th, after_th) = if direct { (0.26, 0.74) } else { (0.5, 0.5) };
        if rel_y < before_th {
            let ty = hit.y - 6.;
            return DropTarget { target_id: hit.id.clone(), position: DropPosition::Before, side: Some(hit.side), indicator: Some([hit.x, ty, hit.right(), ty]) };
        } else if rel_y > after_th {
            let by = hit.bottom() + 6.;
            return DropTarget { target_id: hit.id.clone(), position: DropPosition::After, side: Some(hit.side), indicator: Some([hit.x, by, hit.right(), by]) };
        }

        DropTarget { target_id: hit.id.clone(), position: DropPosition::Into, side: None, indicator: None }
    }

    fn summary_for_node(&self, map: &MindMap, id: &str) -> Option<NodeId> {
        let path = map.ancestor_path(id);
        for d in (0..path.len().saturating_sub(1)).rev() {
            let owner = map.find(&path[d])?;
            let child_id = &path[d + 1];
            if let Some(ci) = owner.children.iter().position(|c| &c.id == child_id)
                && let Some(sm) = owner.summaries.iter().find(|s| ci >= s.start && ci <= s.end)
            {
                return Some(sm.topic.id.clone());
            }
        }
        None
    }

    fn summary_back_target(&self, map: &MindMap, summary_id: &str) -> Option<NodeId> {
        let sm = self.summaries.iter().find(|s| s.brace_only && s.node_id == summary_id)?;
        let owner = map.find(&sm.owner_id)?;
        owner.children.get(sm.start_idx).or_else(|| owner.children.first()).map(|c| c.id.clone())
    }

    pub fn navigate(&self, map: &MindMap, from_id: &str, dir: NavDir) -> Option<NodeId> {
        let cur = self.node(from_id)?;
        if cur.vertical {
            return match dir {
                NavDir::Up => cur.parent_id.clone().or_else(|| self.summary_back_target(map, from_id)),
                NavDir::Down => self.closest_child_x(from_id, cur.cx()).or_else(|| self.summary_for_node(map, from_id)),
                NavDir::Left | NavDir::Right => {
                    if cur.depth == 0 { return None; }
                    if let Some((parent, idx)) = map.parent_of(from_id) {
                        let next_idx = if dir == NavDir::Left { idx.checked_sub(1) } else { (idx + 1 < parent.children.len()).then_some(idx + 1) };
                        if let Some(ni) = next_idx { return Some(parent.children[ni].id.clone()); }
                    }
                    let want_left = dir == NavDir::Left;
                    self.nodes.iter()
                        .filter(|n| n.id != from_id && n.depth > 0)
                        .filter(|n| if want_left { n.cx() < cur.cx() - 1. } else { n.cx() > cur.cx() + 1. })
                        .min_by(|a, b| {
                            let da = (a.cx() - cur.cx()).abs() + (a.cy() - cur.cy()).abs() * 0.35;
                            let db = (b.cx() - cur.cx()).abs() + (b.cy() - cur.cy()).abs() * 0.35;
                            da.total_cmp(&db)
                        })
                        .map(|n| n.id.clone())
                }
            };
        }
        match dir {
            NavDir::Right => {
                if cur.depth == 0 {
                    self.closest_child(from_id, Some(Side::Right), cur.cy())
                } else if cur.side == Side::Right {
                    self.closest_child(from_id, None, cur.cy()).or_else(|| self.summary_for_node(map, from_id))
                } else {
                    cur.parent_id.clone().or_else(|| self.summary_back_target(map, from_id))
                }
            }
            NavDir::Left => {
                if cur.depth == 0 {
                    self.closest_child(from_id, Some(Side::Left), cur.cy())
                } else if cur.side == Side::Left {
                    self.closest_child(from_id, None, cur.cy()).or_else(|| self.summary_for_node(map, from_id))
                } else {
                    cur.parent_id.clone().or_else(|| self.summary_back_target(map, from_id))
                }
            }
            NavDir::Up | NavDir::Down => {
                if cur.depth == 0 { return None; }
                if let Some((parent, _)) = map.parent_of(from_id) {
                    let same_side: Vec<&str> = parent.children.iter()
                        .filter(|c| self.node(&c.id).is_some_and(|b| b.side == cur.side))
                        .map(|c| c.id.as_str())
                        .collect();
                    if let Some(pos) = same_side.iter().position(|&id| id == from_id) {
                        let next_pos = if dir == NavDir::Up { pos.checked_sub(1) } else { (pos + 1 < same_side.len()).then_some(pos + 1) };
                        if let Some(np) = next_pos { return Some(same_side[np].to_string()); }
                    }
                }
                let want_up = dir == NavDir::Up;
                self.nodes.iter()
                    .filter(|n| n.id != from_id && n.depth > 0 && n.side == cur.side)
                    .filter(|n| if want_up { n.cy() < cur.cy() - 1. } else { n.cy() > cur.cy() + 1. })
                    .min_by(|a, b| {
                        let da = (a.cy() - cur.cy()).abs() + (a.cx() - cur.cx()).abs() * 0.35;
                        let db = (b.cy() - cur.cy()).abs() + (b.cx() - cur.cx()).abs() * 0.35;
                        da.total_cmp(&db)
                    })
                    .map(|n| n.id.clone())
            }
        }
    }

    fn closest_child(&self, parent_id: &str, side: Option<Side>, ref_y: f32) -> Option<NodeId> {
        self.nodes.iter()
            .filter(|n| n.parent_id.as_deref() == Some(parent_id) && side.is_none_or(|s| n.side == s))
            .min_by(|a, b| (a.cy() - ref_y).abs().total_cmp(&(b.cy() - ref_y).abs()))
            .map(|n| n.id.clone())
    }

    fn closest_child_x(&self, parent_id: &str, ref_x: f32) -> Option<NodeId> {
        self.nodes.iter()
            .filter(|n| n.parent_id.as_deref() == Some(parent_id))
            .min_by(|a, b| (a.cx() - ref_x).abs().total_cmp(&(b.cx() - ref_x).abs()))
            .map(|n| n.id.clone())
    }
}

struct Measured {
    w: f32,
    h: f32,
    callout_h: f32,
    subtree_span: f32,
    children: Vec<Measured>,
    /// Extra `(top, bottom)` padding per child slot when a range summary's subtree is taller than the summarized children.
    child_pads: Vec<(f32, f32)>,
}

type NumberMap = HashMap<NodeId, (String, f32)>;
type NoteMap = HashMap<NodeId, (String, f32, f32)>; // (preview_text, measured_w, clamped_h)
type TableMap = HashMap<NodeId, TableLayout>;
/// Pre-parsed and pre-measured geometry for MarginNote-style Card nodes:
/// `(final_card_w, header_h, body_text_h, parsed_lines)`.
type CardBodyMap = HashMap<NodeId, (f32, f32, f32, Vec<CardBodyLine>)>;

type AttachmentPillMap = HashMap<NodeId, Vec<AttachmentPill>>;

struct LayoutCtx {
    nums: NumberMap,
    notes: NoteMap,
    tables: TableMap,
    cards: CardBodyMap,
    attachments: AttachmentPillMap,
    image_display: ImageDisplayMode,
    default_node_width: Option<u16>,
    raw_text_id: Option<NodeId>,
}

fn compute_attachment_pills(map: &MindMap, m: &dyn TextMeasure) -> AttachmentPillMap {
    let mut out = HashMap::new();
    if map.attachments.is_empty() { return out; }
    fn short_name(s: &str, max_chars: usize) -> String {
        let count = s.chars().count();
        if count <= max_chars {
            s.to_string()
        } else {
            let mut cut: String = s.chars().take(max_chars.saturating_sub(1)).collect();
            cut.push('…');
            cut
        }
    }
    fn walk(map: &MindMap, node: &MindNode, m: &dyn TextMeasure, out: &mut AttachmentPillMap) {
        if !node.attachments.is_empty() {
            let mut pills = Vec::with_capacity(node.attachments.len());
            for r in &node.attachments {
                let Some(att) = map.attachment(&r.attachment_id) else { continue };
                let base = r.label.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    .map(|s| short_name(s, 18))
                    .unwrap_or_else(|| short_name(&att.name, 16));
                let label = match r.page {
                    Some(p) => format!("{base} · P.{p}"),
                    None => base,
                };
                let (tw, _) = m.measure(&label, 10.5, false, 180.);
                let w = (tw + 26.).clamp(48., 196.).ceil();
                pills.push(AttachmentPill {
                    attachment_id: att.id.clone(),
                    page: r.page,
                    label,
                    is_library_note: att.kind == super::model::MapAttachmentKind::LibraryNote,
                    w,
                });
            }
            if !pills.is_empty() {
                out.insert(node.id.clone(), pills);
            }
        }
        if !node.collapsed {
            for c in &node.children { walk(map, c, m, out); }
            for sm in &node.summaries { walk(map, &sm.topic, m, out); }
        }
    }
    walk(map, &map.root, m, &mut out);
    for f in &map.floating { walk(map, &f.root, m, &mut out); }
    out
}

fn measure_table(tbl: &NodeTable, min_total_w: f32, m: &dyn TextMeasure) -> TableLayout {
    let mut norm = tbl.clone();
    norm.normalize();
    let nrows = norm.nrows().max(1);
    let ncols = norm.ncols().max(1);

    let max_inner_w = TABLE_MAX_COL_W - TABLE_CELL_PX * 2.;
    let mut col_widths = vec![TABLE_MIN_COL_W; ncols];
    // Apply manual column widths first
    let mut manual = vec![false; ncols];
    for c_idx in 0..ncols {
        if let Some(mw) = norm.manual_col_width(c_idx) {
            col_widths[c_idx] = mw;
            manual[c_idx] = true;
        }
    }
    // Pass 1: auto-size non-manual columns from single-column cells
    for (r_idx, row) in norm.rows.iter().enumerate() {
        for (c_idx, cell) in row.iter().enumerate() {
            if cell.is_covered() || cell.colspan > 1 || manual[c_idx] || cell.text.is_empty() { continue; }
            let bold = (norm.header_row && r_idx == 0) || (norm.header_col && c_idx == 0);
            let clean = super::model::strip_inline_formatting(&cell.text);
            if !clean.is_empty() {
                let (tw, _) = m.measure(&clean, TABLE_FONT_SIZE, bold, max_inner_w);
                let cw = (tw + TABLE_CELL_PX * 2. + 6.).clamp(TABLE_MIN_COL_W, TABLE_MAX_COL_W).ceil();
                col_widths[c_idx] = col_widths[c_idx].max(cw);
            }
        }
    }
    // Pass 2: ensure multi-column merged cells fit across their spanned columns
    for (r_idx, row) in norm.rows.iter().enumerate() {
        for (c_idx, cell) in row.iter().enumerate() {
            if cell.is_covered() || cell.colspan <= 1 || cell.text.is_empty() { continue; }
            let cs = (cell.colspan as usize).min(ncols - c_idx);
            let cur_span: f32 = col_widths[c_idx..c_idx + cs].iter().sum();
            let bold = (norm.header_row && r_idx == 0) || (norm.header_col && c_idx == 0);
            let clean = super::model::strip_inline_formatting(&cell.text);
            let cap = (TABLE_MAX_COL_W * cs as f32).min(480.);
            let (tw, _) = m.measure(&clean, TABLE_FONT_SIZE, bold, (cap - TABLE_CELL_PX * 2.).max(40.));
            let needed = (tw + TABLE_CELL_PX * 2. + 6.).min(cap).ceil();
            if needed > cur_span {
                let auto_cols: Vec<usize> = (c_idx..c_idx + cs).filter(|&i| !manual[i]).collect();
                if !auto_cols.is_empty() {
                    let add = ((needed - cur_span) / auto_cols.len() as f32).ceil();
                    for i in auto_cols { col_widths[i] += add; }
                }
            }
        }
    }
    // Pass 2b: when the host node is wider (long title / manual max_width), expand auto columns
    // proportionally so the embedded table fills the node cleanly without awkward right-side whitespace.
    let cur_total: f32 = col_widths.iter().sum();
    if min_total_w > cur_total + 1. {
        let auto_cols: Vec<usize> = (0..ncols).filter(|&i| !manual[i]).collect();
        if !auto_cols.is_empty() {
            let extra = (min_total_w - cur_total).floor();
            let auto_sum: f32 = auto_cols.iter().map(|&i| col_widths[i]).sum::<f32>().max(1.);
            let mut distributed = 0.0f32;
            for (k, &ci) in auto_cols.iter().enumerate() {
                let add = if k + 1 == auto_cols.len() {
                    (extra - distributed).max(0.)
                } else {
                    (extra * (col_widths[ci] / auto_sum)).floor()
                };
                col_widths[ci] += add;
                distributed += add;
            }
        }
    }

    // Pass 3: measure single-row cells for row heights
    let mut row_heights = vec![TABLE_MIN_ROW_H; nrows];
    for (r_idx, row) in norm.rows.iter().enumerate() {
        let mut rh = TABLE_MIN_ROW_H;
        for (c_idx, cell) in row.iter().enumerate() {
            if cell.is_covered() || cell.rowspan > 1 || cell.text.is_empty() { continue; }
            let cs = (cell.colspan.max(1) as usize).min(ncols - c_idx);
            let span_w: f32 = col_widths[c_idx..c_idx + cs].iter().sum();
            let inner_w = (span_w - TABLE_CELL_PX * 2.).max(24.);
            let bold = (norm.header_row && r_idx == 0) || (norm.header_col && c_idx == 0);
            let clean = super::model::strip_inline_formatting(&cell.text);
            if !clean.is_empty() {
                let (_, th) = m.measure(&clean, TABLE_FONT_SIZE, bold, inner_w);
                rh = rh.max((th + TABLE_CELL_PY * 2.).ceil());
            }
        }
        row_heights[r_idx] = rh;
    }
    // Pass 4: ensure multi-row merged cells fit across their spanned rows
    for (r_idx, row) in norm.rows.iter().enumerate() {
        for (c_idx, cell) in row.iter().enumerate() {
            if cell.is_covered() || cell.rowspan <= 1 || cell.text.is_empty() { continue; }
            let rs = (cell.rowspan as usize).min(nrows - r_idx);
            let cs = (cell.colspan.max(1) as usize).min(ncols - c_idx);
            let span_w: f32 = col_widths[c_idx..c_idx + cs].iter().sum();
            let cur_h: f32 = row_heights[r_idx..r_idx + rs].iter().sum();
            let bold = (norm.header_row && r_idx == 0) || (norm.header_col && c_idx == 0);
            let clean = super::model::strip_inline_formatting(&cell.text);
            let (_, th) = m.measure(&clean, TABLE_FONT_SIZE, bold, (span_w - TABLE_CELL_PX * 2.).max(24.));
            let needed = (th + TABLE_CELL_PY * 2.).ceil();
            if needed > cur_h {
                row_heights[r_idx + rs - 1] += needed - cur_h;
            }
        }
    }

    let w: f32 = col_widths.iter().sum();
    let h: f32 = row_heights.iter().sum();
    TableLayout {
        rows: norm.rows,
        header_row: norm.header_row,
        header_col: norm.header_col,
        aligns: norm.aligns,
        col_widths,
        row_heights,
        w,
        h,
    }
}

fn compute_tables(
    map: &MindMap,
    nums: &NumberMap,
    notes: &NoteMap,
    image_display: ImageDisplayMode,
    raw_text_id: Option<&str>,
    m: &dyn TextMeasure,
) -> TableMap {
    let mut out = HashMap::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(
        n: &MindNode,
        depth: usize,
        nums: &NumberMap,
        notes: &NoteMap,
        image_display: ImageDisplayMode,
        default_node_width: Option<u16>,
        raw_text_id: Option<&str>,
        m: &dyn TextMeasure,
        out: &mut TableMap,
    ) {
        if let Some(tbl) = &n.table {
            let met = node_metrics(depth);
            let is_editing = raw_text_id == Some(n.id.as_str());
            let bold = if is_editing { false } else { n.bold.unwrap_or(met.bold) };
            let font_size = met.font_size * n.font_size.unwrap_or_default().scale();
            let max_text_w = effective_max_text_w(depth, default_node_width, n.max_width);
            let clean = if is_editing { n.text.clone() } else { super::model::strip_inline_formatting(&n.text) };
            let label = if clean.is_empty() { "主题" } else { clean.as_str() };
            let (tw, _) = m.measure(label, font_size, bold, max_text_w);
            let num_w = nums.get(&n.id).map_or(0., |(_, w)| *w);
            let note_info = notes.get(&n.id);
            let has_note_dot = n.note.as_ref().is_some_and(|s| !s.trim().is_empty()) && note_info.is_none();
            let has_img_badge = n.image.is_some() && image_display == ImageDisplayMode::Hidden;
            let extra_left = if n.todo.is_some() { CHECKBOX_SIZE + CHECKBOX_GAP } else { 0. }
                + if n.priority.is_some() { PRIORITY_W } else { 0. }
                + num_w
                + if n.icon.is_some() { ICON_W } else { 0. };
            let extra_right = if has_img_badge { IMAGE_BADGE_W } else { 0. }
                + if n.link.is_some() { LINK_W } else { 0. }
                + if n.child_todo_progress().is_some() { PROGRESS_W } else { 0. }
                + if has_note_dot { NOTE_INDICATOR_W } else { 0. };
            let img_w = if image_display == ImageDisplayMode::Hidden {
                0.
            } else {
                n.image.as_ref().map_or(0., |im| im.display_size_for(image_display).0)
            };
            let note_w = note_info.map_or(0., |(_, nw, _)| *nw + TEXT_W_SLACK);
            let explicit_w = n.max_width.map_or(0., |mw| (mw as f32).clamp(100., 960.) + extra_left + extra_right);
            let host_inner_w = (tw + TEXT_W_SLACK + extra_left + extra_right)
                .max(img_w)
                .max(note_w)
                .max(explicit_w)
                .max(met.min_w - met.pad_x * 2.);
            out.insert(n.id.clone(), measure_table(tbl, host_inner_w, m));
        }
        if !n.collapsed {
            for c in &n.children { walk(c, depth + 1, nums, notes, image_display, default_node_width, raw_text_id, m, out); }
            for sm in &n.summaries { walk(&sm.topic, depth + 1, nums, notes, image_display, default_node_width, raw_text_id, m, out); }
        }
    }
    walk(&map.root, 0, nums, notes, image_display, map.default_node_width, raw_text_id, m, &mut out);
    for ft in &map.floating { walk(&ft.root, 1, nums, notes, image_display, map.default_node_width, raw_text_id, m, &mut out); }
    out
}

fn format_note_preview(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return None; }
    let mut lines: Vec<&str> = trimmed.lines().map(str::trim).filter(|l| !l.is_empty()).take(NOTE_MAX_LINES).collect();
    if lines.is_empty() { return None; }
    let truncated_lines = trimmed.lines().filter(|l| !l.trim().is_empty()).count() > NOTE_MAX_LINES;
    let joined = lines.join("\n");
    let char_count = joined.chars().count();
    let max_chars = 200usize;
    if char_count > max_chars {
        let mut s: String = joined.chars().take(max_chars).collect();
        s.push('…');
        Some(s)
    } else if truncated_lines {
        let mut s = joined;
        s.push('…');
        Some(s)
    } else {
        let _ = &mut lines;
        Some(joined)
    }
}

fn compute_notes(map: &MindMap, m: &dyn TextMeasure) -> NoteMap {
    let mut out = HashMap::new();
    if !map.show_notes { return out; }
    let max_h = (NOTE_FONT_SIZE * NOTE_LINE_HEIGHT_RATIO).ceil() * (NOTE_MAX_LINES as f32);
    fn walk(n: &MindNode, depth: usize, default_node_width: Option<u16>, max_h: f32, m: &dyn TextMeasure, out: &mut NoteMap) {
        // Card nodes render `node.note` natively in their full white body band, not as a 3-line subtitle.
        if n.shape != Some(NodeShape::Card)
            && let Some(raw) = n.note.as_deref()
            && let Some(preview) = format_note_preview(raw)
        {
            let max_w = effective_max_text_w(depth, default_node_width, n.max_width).max(180.);
            let clean = super::model::strip_inline_formatting(&preview);
            let (nw, nh) = m.measure(if clean.is_empty() { &preview } else { &clean }, NOTE_FONT_SIZE, false, max_w);
            out.insert(n.id.clone(), (preview, nw, nh.min(max_h).ceil()));
        }
        if !n.collapsed {
            for c in &n.children { walk(c, depth + 1, default_node_width, max_h, m, out); }
            for sm in &n.summaries { walk(&sm.topic, depth + 1, default_node_width, max_h, m, out); }
        }
    }
    walk(&map.root, 0, map.default_node_width, max_h, m, &mut out);
    for ft in &map.floating { walk(&ft.root, 1, map.default_node_width, max_h, m, &mut out); }
    out
}

fn measure_card_body_lines(parsed_lines: &[CardBodyLine], inner_w: f32, m: &dyn TextMeasure) -> (f32, f32) {
    let line_h = (CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil();
    let mut max_w = 0.0f32;
    let mut total_h = 0.0f32;
    for (idx, bl) in parsed_lines.iter().enumerate() {
        if idx > 0 {
            total_h += if matches!(bl.bullet, CardBulletKind::Heading(_)) {
                CARD_LINE_GAP + 4.
            } else if matches!(bl.bullet, CardBulletKind::Code)
                && matches!(parsed_lines[idx - 1].bullet, CardBulletKind::Code)
            {
                0.
            } else {
                CARD_LINE_GAP
            };
        }
        if bl.bullet == CardBulletKind::Divider {
            max_w = max_w.max(120.);
            total_h += 10.;
            continue;
        }
        let nested_indent = (bl.indent_level as f32) * CARD_INDENT_W;
        let marker_w = match bl.bullet {
            CardBulletKind::None | CardBulletKind::Heading(_) | CardBulletKind::Divider => 0.,
            CardBulletKind::Dot | CardBulletKind::Diamond => CARD_BULLET_W,
            CardBulletKind::Ordered(_) => 20.,
            CardBulletKind::Todo(_) => 18.,
            CardBulletKind::Quote => 12.,
            CardBulletKind::Code => 8.,
        };
        let indent = nested_indent + marker_w;
        let code_pad = if bl.bullet == CardBulletKind::Code { 6. } else { 0. };
        let (fs, is_bold, lh_this) = match bl.bullet {
            CardBulletKind::Heading(1) => (15.0, true, (15.0 * 1.42_f32).ceil()),
            CardBulletKind::Heading(2) => (14.0, true, (14.0 * 1.42_f32).ceil()),
            CardBulletKind::Heading(_) => (13.2, true, (13.2 * 1.42_f32).ceil()),
            CardBulletKind::Code => (11.5, false, (11.5 * 1.48_f32).ceil()),
            _ => (CARD_BODY_FONT_SIZE, false, line_h),
        };
        let avail = (inner_w - indent - code_pad).max(80.);
        let text = if bl.parsed.plain.is_empty() { " " } else { bl.parsed.plain.as_str() };
        let (lw, lh) = m.measure(text, fs, is_bold, avail);
        let base_lh = (fs * LINE_HEIGHT_RATIO).ceil().max(1.);
        let rows = (lh / base_lh).round().max(1.);
        max_w = max_w.max(lw + indent + code_pad);
        total_h += rows * lh_this + if bl.bullet == CardBulletKind::Code { 2. } else { 0. };
    }
    (max_w.ceil(), total_h.max(line_h).ceil())
}

fn compute_card_bodies(
    map: &MindMap,
    nums: &NumberMap,
    tables: &TableMap,
    attachments: &AttachmentPillMap,
    raw_text_id: Option<&str>,
    raw_body_id: Option<&str>,
    m: &dyn TextMeasure,
) -> CardBodyMap {
    let mut out = HashMap::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(
        n: &MindNode,
        depth: usize,
        image_display: ImageDisplayMode,
        nums: &NumberMap,
        tables: &TableMap,
        attachments: &AttachmentPillMap,
        raw_text_id: Option<&str>,
        raw_body_id: Option<&str>,
        m: &dyn TextMeasure,
        out: &mut CardBodyMap,
    ) {
        if n.shape == Some(NodeShape::Card) {
            let met = node_metrics(depth);
            let is_editing_title = raw_text_id == Some(n.id.as_str());
            let is_editing_body = raw_body_id == Some(n.id.as_str());
            let title_fs = (met.font_size + 2.0) * n.font_size.unwrap_or_default().scale();
            let title_bold = if is_editing_title { false } else { n.bold.unwrap_or(true) };
            let min_inner_w = CARD_MIN_W - CARD_HEADER_PAD_X * 2.;
            let target_inner_w = n.max_width.map_or(CARD_DEFAULT_W, |w| (w as f32).clamp(min_inner_w, 960.));
            let num_w = nums.get(&n.id).map_or(0., |(_, w)| *w);
            let extra_left = if n.todo.is_some() { CHECKBOX_SIZE + CHECKBOX_GAP } else { 0. }
                + if n.priority.is_some() { PRIORITY_W } else { 0. }
                + num_w
                + if n.icon.is_some() { ICON_W } else { 0. };
            let extra_right = CARD_TOGGLE_W
                + if n.image.is_some() && image_display == ImageDisplayMode::Hidden { IMAGE_BADGE_W } else { 0. }
                + if n.link.is_some() { LINK_W } else { 0. }
                + if n.child_todo_progress().is_some() { PROGRESS_W } else { 0. };
            let title_max_w = (target_inner_w - extra_left - extra_right).max(120.);
            let clean_title = if is_editing_title {
                n.text.clone()
            } else {
                super::model::strip_inline_formatting(&n.text)
            };
            let title_lbl = if clean_title.is_empty() { "卡片标题" } else { clean_title.as_str() };
            let (tw, th) = m.measure(title_lbl, title_fs, title_bold, title_max_w);
            let mut header_h = (th.max(22.) + CARD_HEADER_PAD_Y * 2.).ceil();

            let (body_w, mut body_h, lines) = if n.card_collapsed {
                (0., 0., vec![])
            } else if is_editing_body {
                let raw = n.note.as_deref().unwrap_or("");
                let sample = if raw.is_empty() { " " } else { raw };
                let (bw, bh) = m.measure(sample, CARD_BODY_FONT_SIZE, false, target_inner_w);
                let line_h = (CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil();
                // Extra breathing room for raw markup and trailing newline while typing
                let padded_h = (bh * (CARD_BODY_LINE_RATIO / LINE_HEIGHT_RATIO) + line_h * 0.5).max(line_h * 1.4).ceil();
                (bw.max(target_inner_w), padded_h, vec![])
            } else if let Some(raw) = n.note.as_deref().filter(|s| !s.trim().is_empty()) {
                let parsed_lines = parse_card_body(raw);
                let (mw, mh) = measure_card_body_lines(&parsed_lines, target_inner_w, m);
                (mw, mh, parsed_lines)
            } else if n.image.is_none() && n.table.is_none() {
                // Subtle clickable placeholder area when Card has no content yet
                (160., (CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil(), vec![])
            } else {
                (0., 0., vec![])
            };

            let img_w = if image_display == ImageDisplayMode::Hidden {
                0.
            } else {
                n.image.as_ref().map_or(0., |im| im.display_size_for(image_display).0.max(0.))
            };
            let table_w = if n.card_collapsed { 0. } else { tables.get(&n.id).map_or(0., |t| t.w) };
            let tags_w: f32 = if n.tags.is_empty() {
                0.
            } else {
                n.tags.iter().map(|t| m.measure(t, 10.5, true, 120.).0 + 12.).sum::<f32>()
                    + 4. * (n.tags.len().saturating_sub(1) as f32)
            };
            let pills_w: f32 = attachments.get(&n.id).map_or(0., |ps| {
                ps.iter().map(|p| p.w).sum::<f32>() + 5. * (ps.len().saturating_sub(1) as f32)
            });
            let header_content_w = tw + TEXT_W_SLACK + extra_left + extra_right;
            let body_inner_w = if n.card_collapsed {
                0.
            } else {
                (body_w + TEXT_W_SLACK).max(img_w).max(table_w).max(tags_w).max(pills_w)
            };
            let content_w = header_content_w.max(body_inner_w);
            let final_w = (content_w + CARD_HEADER_PAD_X * 2.).max(CARD_MIN_W).ceil();
            let actual_inner_w = (final_w - CARD_BODY_PAD_X * 2.).max(40.);

            // Re-measure wrapped heights at the exact final rendered inner width (`actual_inner_w`)
            // so `CARD_MIN_W`, `TEXT_W_SLACK`, headers, images, or tables never cause extra blank lines at the bottom.
            if (actual_inner_w - target_inner_w).abs() > 0.5 {
                let actual_title_max_w = (actual_inner_w - extra_left - extra_right).max(120.);
                let (_, exact_th) = m.measure(title_lbl, title_fs, title_bold, actual_title_max_w);
                header_h = (exact_th.max(22.) + CARD_HEADER_PAD_Y * 2.).ceil();
                if !n.card_collapsed && !is_editing_body && !lines.is_empty() {
                    body_h = measure_card_body_lines(&lines, actual_inner_w, m).1;
                }
            }

            out.insert(n.id.clone(), (final_w, header_h, body_h, lines));
        }
        if !n.collapsed {
            for c in &n.children {
                walk(c, depth + 1, image_display, nums, tables, attachments, raw_text_id, raw_body_id, m, out);
            }
            for sm in &n.summaries {
                walk(&sm.topic, depth + 1, image_display, nums, tables, attachments, raw_text_id, raw_body_id, m, out);
            }
        }
    }
    walk(&map.root, 0, map.image_display, nums, tables, attachments, raw_text_id, raw_body_id, m, &mut out);
    for ft in &map.floating {
        walk(&ft.root, 1, map.image_display, nums, tables, attachments, raw_text_id, raw_body_id, m, &mut out);
    }
    out
}

fn prune_completed(map: &MindMap) -> MindMap {
    fn filter_children(children: &[MindNode]) -> Vec<MindNode> {
        children.iter()
            .filter(|c| c.todo != Some(true))
            .map(|c| {
                let mut cloned = c.clone();
                cloned.children = filter_children(&c.children);
                cloned
            })
            .collect()
    }
    let mut out = map.clone();
    out.root.children = filter_children(&map.root.children);
    out.floating = map.floating.iter()
        .filter(|ft| ft.root.todo != Some(true))
        .map(|ft| {
            let mut f = ft.clone();
            f.root.children = filter_children(&ft.root.children);
            f
        })
        .collect();
    out
}

fn compute_numbers(map: &MindMap, m: &dyn TextMeasure) -> NumberMap {
    let mut out = HashMap::new();
    fn walk(
        children: &[MindNode],
        depth: usize,
        parent_path: &[usize],
        active_kind: super::model::NumberingKind,
        m: &dyn TextMeasure,
        out: &mut NumberMap,
    ) {
        let met = node_metrics(depth);
        let mut seq = 0usize;
        let mut cur_kind = active_kind;
        let mut cur_prefix: Option<&[usize]> = None;
        for child in children {
            match child.number_mode {
                super::model::NodeNumberingMode::Off => {
                    if !child.collapsed && !child.children.is_empty() {
                        let next_kind = child.numbering.unwrap_or(cur_kind);
                        let sub_path: Vec<usize> = if child.numbering.is_some() || cur_kind == super::model::NumberingKind::Decimal {
                            vec![]
                        } else {
                            parent_path.to_vec()
                        };
                        walk(&child.children, depth + 1, &sub_path, next_kind, m, out);
                    }
                }
                super::model::NodeNumberingMode::Restart | super::model::NodeNumberingMode::Auto => {
                    if let Some(k) = child.number_kind && k != cur_kind {
                        cur_kind = k;
                        cur_prefix = None;
                    }
                    if cur_kind == super::model::NumberingKind::Decimal
                        && let Some(ref pfx) = child.number_prefix
                    {
                        cur_prefix = Some(pfx.as_slice());
                    }
                    if let Some(start) = child.number_start.filter(|&s| s >= 1) {
                        seq = start;
                    } else if child.number_mode == super::model::NodeNumberingMode::Restart {
                        seq = 1;
                    } else {
                        seq += 1;
                    }
                    let base = if cur_kind == super::model::NumberingKind::Decimal {
                        cur_prefix.unwrap_or(parent_path)
                    } else {
                        parent_path
                    };
                    let mut my_path = Vec::with_capacity(base.len() + 1);
                    my_path.extend_from_slice(base);
                    my_path.push(seq);
                    if let Some(lbl) = cur_kind.format(&my_path) {
                        let fs = met.font_size * child.font_size.unwrap_or_default().scale();
                        let w = (m.measure(&lbl, fs, true, 140.).0 + 6.).ceil();
                        out.insert(child.id.clone(), (lbl, w));
                    }
                    if !child.collapsed && !child.children.is_empty() {
                        // Per-branch numbering override applies to this node's descendants.
                        // Keep ancestor `my_path` intact when activating `Decimal` (`1.` -> `1.1` -> `1.1.1`).
                        let next_kind = child.numbering.unwrap_or(cur_kind);
                        let child_parent: &[usize] = if child.numbering.is_some() && next_kind != super::model::NumberingKind::Decimal {
                            &[]
                        } else {
                            &my_path
                        };
                        walk(&child.children, depth + 1, child_parent, next_kind, m, out);
                    }
                }
            }
        }
    }
    if !map.root.collapsed {
        let root_kind = map.root.numbering.unwrap_or(map.numbering);
        walk(&map.root.children, 1, &[], root_kind, m, &mut out);
    }
    for ft in &map.floating {
        if !ft.root.collapsed {
            let fk = ft.root.numbering.unwrap_or(map.numbering);
            walk(&ft.root.children, 2, &[], fk, m, &mut out);
        }
    }
    out
}

fn measure_box(node: &MindNode, depth: usize, m: &dyn TextMeasure, ctx: &LayoutCtx) -> (f32, f32) {
    let met = node_metrics(depth);
    let is_editing = ctx.raw_text_id.as_deref() == Some(node.id.as_str());
    let has_progress = node.child_todo_progress().is_some();
    let num_w = ctx.nums.get(&node.id).map_or(0., |(_, w)| *w);
    let extra_left = if node.todo.is_some() { CHECKBOX_SIZE + CHECKBOX_GAP } else { 0. }
        + if node.priority.is_some() { PRIORITY_W } else { 0. }
        + num_w
        + if node.icon.is_some() { ICON_W } else { 0. };
    let tags_w: f32 = if node.tags.is_empty() {
        0.
    } else {
        node.tags.iter().map(|t| m.measure(t, 10.5, true, 120.).0 + 12.).sum::<f32>()
            + 4. * (node.tags.len().saturating_sub(1) as f32)
    };
    let pills = ctx.attachments.get(&node.id);
    let has_pills = pills.is_some_and(|v| !v.is_empty());
    let pills_w: f32 = pills.map_or(0., |ps| {
        ps.iter().map(|p| p.w).sum::<f32>() + 5. * (ps.len().saturating_sub(1) as f32)
    });
    let (img_w, img_h_raw) = if ctx.image_display == ImageDisplayMode::Hidden {
        (0., 0.)
    } else {
        node.image.as_ref().map_or((0., 0.), |im| {
            let (iw, ih) = im.display_size_for(ctx.image_display);
            if iw > 0. && ih > 0. { (iw, ih) } else { (0., 0.) }
        })
    };

    // MarginNote-style two-tone knowledge card layout
    if node.shape == Some(NodeShape::Card) {
        let title_fs = (met.font_size + 2.0) * node.font_size.unwrap_or_default().scale();
        let (w, header_h, body_h) = ctx.cards.get(&node.id)
            .map(|(cw, hh, bh, _)| (*cw, *hh, *bh))
            .unwrap_or((CARD_MIN_W, (title_fs * LINE_HEIGHT_RATIO).ceil() + CARD_HEADER_PAD_Y * 2., 0.));
        let table_h = if node.card_collapsed {
            0.
        } else {
            ctx.tables.get(&node.id).map_or(0., |t| t.h)
        };
        if node.card_collapsed {
            return (w, header_h);
        }
        let mut body_stack = 0.0f32;
        if body_h > 0. {
            body_stack += body_h;
        }
        if img_h_raw > 0. {
            if body_stack > 0. { body_stack += IMAGE_GAP; }
            body_stack += img_h_raw;
        }
        if table_h > 0. {
            if body_stack > 0. { body_stack += TABLE_GAP; }
            body_stack += table_h;
        }
        if !node.tags.is_empty() {
            if body_stack > 0. { body_stack += TAG_ROW_GAP; }
            body_stack += TAG_ROW_H;
        }
        if has_pills {
            if body_stack > 0. { body_stack += ATTACH_ROW_GAP; }
            body_stack += ATTACH_ROW_H;
        }
        let h = (header_h + CARD_BODY_PAD_Y * 2. + body_stack).ceil();
        return (w, h);
    }

    let bold = if is_editing { false } else { node.bold.unwrap_or(met.bold) };
    let font_size = met.font_size * node.font_size.unwrap_or_default().scale();
    let max_text_w = effective_max_text_w(depth, ctx.default_node_width, node.max_width);
    let clean = if is_editing { node.text.clone() } else { super::model::strip_inline_formatting(&node.text) };
    let label = if clean.is_empty() { "主题" } else { clean.as_str() };
    let (tw, mut th) = m.measure(label, font_size, bold, max_text_w);
    let note_info = ctx.notes.get(&node.id);
    let has_note_dot = node.note.as_ref().is_some_and(|s| !s.trim().is_empty()) && note_info.is_none();
    let has_img_badge = node.image.is_some() && ctx.image_display == ImageDisplayMode::Hidden;
    let extra_right = if has_img_badge { IMAGE_BADGE_W } else { 0. }
        + if node.link.is_some() { LINK_W } else { 0. }
        + if has_progress { PROGRESS_W } else { 0. }
        + if has_note_dot { NOTE_INDICATOR_W } else { 0. };
    let img_h = if img_h_raw > 0. { img_h_raw + IMAGE_GAP } else { 0. };
    let (note_w, note_h_total) = note_info.map_or((0., 0.), |(_, nw, nh)| (*nw + TEXT_W_SLACK, *nh + NOTE_GAP));
    let (table_w, table_h_total) = ctx.tables.get(&node.id).map_or((0., 0.), |t| (t.w, t.h + TABLE_GAP));
    // `max_width` is strictly a wrap ceiling, never a minimum floor: short text always hugs its
    // real width without leaving trailing blank space inside the node box.
    let single_line_h = (font_size * LINE_HEIGHT_RATIO).ceil();
    let text_col_w = if th > single_line_h + 0.5 {
        (tw + 2.).min(max_text_w)
    } else {
        tw + TEXT_W_SLACK
    };
    let content_w = (text_col_w + extra_left + extra_right).max(tags_w).max(pills_w).max(img_w).max(note_w).max(table_w);
    let w = (content_w + met.pad_x * 2.).max(met.min_w).ceil();
    // Re-measure wrapped text height against the actual inner text width (`n.text_max_w()`)
    // so slack, `min_w`, tags, or images never leave empty lines above/below wrapped paragraphs.
    let actual_text_w = (w - met.pad_x * 2. - extra_left - extra_right).max(24.);
    if (actual_text_w - max_text_w).abs() > 0.5 && th > single_line_h + 0.5 {
        th = m.measure(label, font_size, bold, actual_text_w).1;
    }
    let tags_h = if node.tags.is_empty() { 0. } else { TAG_ROW_H + TAG_ROW_GAP };
    let pills_h = if has_pills { ATTACH_ROW_H + ATTACH_ROW_GAP } else { 0. };
    let h = (img_h + th.max(if node.todo.is_some() { CHECKBOX_SIZE } else { 0. }) + note_h_total + table_h_total + tags_h + pills_h + met.pad_y * 2.).ceil();
    (w, h)
}

fn measure_callout_headroom(node: &MindNode, m: &dyn TextMeasure) -> f32 {
    let Some(co) = node.callout.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { return 0.; };
    let clean = super::model::strip_inline_formatting(co);
    let (_, th) = m.measure(if clean.is_empty() { co } else { &clean }, 11.5, false, 180.);
    (th + 10.).max(24.) + 16.
}

/// Extra `(top, bottom)` vertical clearance needed around summarized child ranges whenever a
/// summary's own subtree (topic + `Tab` children) is taller than the summarized children.
fn summary_padding_for_children(
    child_spans: &[f32],
    gap_y: f32,
    summaries: &[super::model::NodeSummary],
    topic_depth: usize,
    m: &dyn TextMeasure,
    ctx: &LayoutCtx,
) -> Vec<(f32, f32)> {
    if summaries.is_empty() || child_spans.is_empty() {
        return vec![];
    }
    let mut pads = vec![(0.0f32, 0.0f32); child_spans.len()];
    for sm in summaries {
        if sm.start > sm.end || sm.start >= child_spans.len() { continue; }
        let s = sm.start;
        let e = sm.end.min(child_spans.len() - 1);
        let range_h: f32 = child_spans[s..=e].iter().sum::<f32>() + gap_y * ((e - s) as f32);
        let sm_h = measure_horizontal(&sm.topic, topic_depth, m, ctx).subtree_span;
        if sm_h > range_h {
            let half = (sm_h - range_h) * 0.5;
            pads[s].0 = pads[s].0.max(half);
            pads[e].1 = pads[e].1.max(half);
        }
    }
    pads
}

fn measure_horizontal(node: &MindNode, depth: usize, m: &dyn TextMeasure, ctx: &LayoutCtx) -> Measured {
    let (w, h) = measure_box(node, depth, m, ctx);
    let callout_h = measure_callout_headroom(node, m);
    let self_h = h + callout_h;
    if node.collapsed || node.children.is_empty() {
        return Measured { w, h, callout_h, subtree_span: self_h, children: vec![], child_pads: vec![] };
    }
    let gap_y = if depth == 0 { GAP_Y_BRANCH } else { GAP_Y_CHILD };
    let children: Vec<Measured> = node.children.iter().map(|c| measure_horizontal(c, depth + 1, m, ctx)).collect();
    let spans: Vec<f32> = children.iter().map(|c| c.subtree_span).collect();
    let child_pads = summary_padding_for_children(&spans, gap_y, &node.summaries, depth + 1, m, ctx);
    let pad_sum: f32 = child_pads.iter().map(|(t, b)| t + b).sum();
    let sum_h: f32 = spans.iter().sum::<f32>() + pad_sum + gap_y * (children.len().saturating_sub(1) as f32);
    Measured { w, h, callout_h, subtree_span: self_h.max(sum_h), children, child_pads }
}

fn measure_vertical(node: &MindNode, depth: usize, m: &dyn TextMeasure, ctx: &LayoutCtx) -> Measured {
    let (w, h) = measure_box(node, depth, m, ctx);
    if node.collapsed || node.children.is_empty() {
        return Measured { w, h, callout_h: 0., subtree_span: w, children: vec![], child_pads: vec![] };
    }
    let children: Vec<Measured> = node.children.iter().map(|c| measure_vertical(c, depth + 1, m, ctx)).collect();
    let sum_w: f32 = children.iter().map(|c| c.subtree_span).sum::<f32>() + ORG_GAP_X * (children.len().saturating_sub(1) as f32);
    Measured { w, h, callout_h: 0., subtree_span: w.max(sum_w), children, child_pads: vec![] }
}

fn assign_root_sides(map: &MindMap) -> Vec<Side> {
    let n = map.root.children.len();
    if map.layout == LayoutKind::LogicRight { return vec![Side::Right; n]; }
    if map.layout == LayoutKind::LogicLeft { return vec![Side::Left; n]; }
    let right_quota = n.div_ceil(2);
    map.root.children.iter().enumerate().map(|(i, c)| {
        c.side.unwrap_or(if i < right_quota { Side::Right } else { Side::Left })
    }).collect()
}

fn make_box(
    node: &MindNode,
    parent_id: Option<String>,
    depth: usize,
    branch_index: usize,
    side: Side,
    vertical: bool,
    is_floating_root: bool,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    ctx: &LayoutCtx,
) -> NodeBox {
    let met = node_metrics(depth);
    let has_children = !node.children.is_empty();
    let hidden_count = if node.collapsed { node.descendant_count() } else { 0 };
    let (number, number_w) = ctx.nums.get(&node.id).map_or((None, 0.), |(s, w)| (Some(s.clone()), *w));
    let (note_preview, note_h) = ctx.notes.get(&node.id).map_or((None, 0.), |(s, _, nh)| (Some(s.clone()), *nh));
    let is_card = node.shape == Some(NodeShape::Card);
    let (card_header_h, card_body_h, card_body_lines) = ctx.cards.get(&node.id)
        .map(|(_, hh, bh, lines)| (*hh, *bh, lines.clone()))
        .unwrap_or((0., 0., vec![]));
    let base_fs = if is_card { met.font_size + 2.0 } else { met.font_size };
    let note_cloze_base = node.text_cloze_count();
    let note_clozes = if is_card {
        super::model::card_body_cloze_count(&card_body_lines)
    } else {
        node.note_cloze_count()
    };
    let table_cloze_base = note_cloze_base + note_clozes;
    let callout_cloze_base = table_cloze_base + node.table_cloze_count();
    let boundary_cloze_base = callout_cloze_base + node.callout_cloze_count();
    let summary_cloze_base = boundary_cloze_base + node.boundary_cloze_count();
    NodeBox {
        id: node.id.clone(),
        parent_id,
        text: node.text.clone(),
        depth,
        branch_index,
        side,
        vertical,
        is_floating_root,
        x,
        y,
        w,
        h,
        collapsed: node.collapsed,
        has_children,
        hidden_count,
        todo: node.todo,
        todo_progress: node.child_todo_progress(),
        has_note: node.note.as_ref().is_some_and(|s| !s.trim().is_empty()),
        note_preview,
        note_h,
        link: node.link.clone(),
        priority: node.priority,
        color: node.color.clone(),
        fill_color: node.fill_color.clone(),
        text_color: node.text_color.clone(),
        icon: node.icon.clone(),
        shape: node.shape.unwrap_or(NodeShape::Rounded),
        bold: node.bold.unwrap_or(if is_card { true } else { met.bold }),
        italic: node.italic,
        strikethrough: node.strikethrough,
        font_size: base_fs * node.font_size.unwrap_or_default().scale(),
        image: node.image.clone(),
        image_mode: ctx.image_display,
        table: ctx.tables.get(&node.id).cloned(),
        tags: node.tags.clone(),
        number,
        number_w,
        cloze: node.cloze,
        card_collapsed: node.card_collapsed,
        card_header_h,
        card_body_h,
        card_body_lines,
        attachments: ctx.attachments.get(&node.id).cloned().unwrap_or_default(),
        note_cloze_base,
        table_cloze_base,
        callout_cloze_base,
        boundary_cloze_base,
        summary_cloze_base,
    }
}

fn place_horizontal(
    node: &MindNode,
    meas: &Measured,
    parent_id: &str,
    parent_anchor: [f32; 2],
    depth: usize,
    branch_index: usize,
    side: Side,
    x_edge: f32,
    top_y: f32,
    ctx: &LayoutCtx,
    nodes: &mut Vec<NodeBox>,
    edges: &mut Vec<EdgeLayout>,
) {
    let x = match side { Side::Right => x_edge, Side::Left => x_edge - meas.w };
    let y = top_y + meas.callout_h + (meas.subtree_span - meas.callout_h - meas.h) * 0.5;
    let cy = y + meas.h * 0.5;
    let end = match side { Side::Right => [x, cy], Side::Left => [x + meas.w, cy] };
    let dx = (end[0] - parent_anchor[0]).abs();
    let ctrl_off = (dx * 0.48).max(16.);
    let (ctrl1, ctrl2) = match side {
        Side::Right => ([parent_anchor[0] + ctrl_off, parent_anchor[1]], [end[0] - ctrl_off, end[1]]),
        Side::Left => ([parent_anchor[0] - ctrl_off, parent_anchor[1]], [end[0] + ctrl_off, end[1]]),
    };
    edges.push(EdgeLayout { from_id: parent_id.to_string(), to_id: node.id.clone(), depth, branch_index, start: parent_anchor, ctrl1, ctrl2, end, tree_elbow: false, brace: false });
    nodes.push(make_box(node, Some(parent_id.to_string()), depth, branch_index, side, false, false, x, y, meas.w, meas.h, ctx));

    if node.collapsed || node.children.is_empty() { return; }

    let pad_sum: f32 = meas.child_pads.iter().map(|(t, b)| t + b).sum();
    let total_children_h: f32 = meas.children.iter().map(|c| c.subtree_span).sum::<f32>()
        + pad_sum
        + GAP_Y_CHILD * (meas.children.len().saturating_sub(1) as f32);
    let mut cur_y = top_y + (meas.subtree_span - total_children_h) * 0.5;
    let next_anchor = match side { Side::Right => [x + meas.w, cy], Side::Left => [x, cy] };
    let next_x_edge = match side { Side::Right => x + meas.w + GAP_X_CHILD, Side::Left => x - GAP_X_CHILD };

    for (ci, (child, cmeas)) in node.children.iter().zip(meas.children.iter()).enumerate() {
        let (pt, pb) = meas.child_pads.get(ci).copied().unwrap_or((0., 0.));
        cur_y += pt;
        place_horizontal(child, cmeas, &node.id, next_anchor, depth + 1, branch_index, side, next_x_edge, cur_y, ctx, nodes, edges);
        cur_y += cmeas.subtree_span + pb + GAP_Y_CHILD;
    }
}

fn place_vertical(
    node: &MindNode,
    meas: &Measured,
    parent_id: Option<&str>,
    parent_anchor: Option<[f32; 2]>,
    depth: usize,
    branch_index: usize,
    left_x: f32,
    top_y: f32,
    ctx: &LayoutCtx,
    nodes: &mut Vec<NodeBox>,
    edges: &mut Vec<EdgeLayout>,
) {
    let x = left_x + (meas.subtree_span - meas.w) * 0.5;
    let y = top_y;
    let cx = x + meas.w * 0.5;
    if let (Some(pid), Some(start)) = (parent_id, parent_anchor) {
        let end = [cx, y];
        let dy = (end[1] - start[1]).abs();
        let ctrl_off = (dy * 0.5).max(16.);
        edges.push(EdgeLayout {
            from_id: pid.to_string(),
            to_id: node.id.clone(),
            depth,
            branch_index,
            start,
            ctrl1: [start[0], start[1] + ctrl_off],
            ctrl2: [end[0], end[1] - ctrl_off],
            end,
            tree_elbow: false,
            brace: false,
        });
    }
    nodes.push(make_box(node, parent_id.map(str::to_string), depth, branch_index, Side::Right, true, false, x, y, meas.w, meas.h, ctx));

    if node.collapsed || node.children.is_empty() { return; }

    let total_w: f32 = meas.children.iter().map(|c| c.subtree_span).sum::<f32>()
        + ORG_GAP_X * (meas.children.len().saturating_sub(1) as f32);
    let mut cur_x = left_x + (meas.subtree_span - total_w) * 0.5;
    let gap_y = if depth == 0 { ORG_GAP_Y_ROOT } else { ORG_GAP_Y_CHILD };
    let next_y = y + meas.h + gap_y;
    let next_anchor = [cx, y + meas.h];

    for (i, (child, cmeas)) in node.children.iter().zip(meas.children.iter()).enumerate() {
        let bidx = if depth == 0 { i } else { branch_index };
        place_vertical(child, cmeas, Some(&node.id), Some(next_anchor), depth + 1, bidx, cur_x, next_y, ctx, nodes, edges);
        cur_x += cmeas.subtree_span + ORG_GAP_X;
    }
}

fn subtree_width(node: &MindNode, depth: usize, m: &dyn TextMeasure, ctx: &LayoutCtx) -> f32 {
    let (w, _) = measure_box(node, depth, m, ctx);
    if node.collapsed || node.children.is_empty() { return w; }
    let child_max = node.children.iter().map(|c| subtree_width(c, depth + 1, m, ctx)).fold(0.0f32, f32::max);
    w + GAP_X_CHILD + child_max
}

fn place_fishbone(map: &MindMap, m: &dyn TextMeasure, ctx: &LayoutCtx, nodes: &mut Vec<NodeBox>, edges: &mut Vec<EdgeLayout>) {
    let (rw, rh) = measure_box(&map.root, 0, m, ctx);
    let rx = -rw * 0.5;
    let ry = -rh * 0.5;
    nodes.push(make_box(&map.root, None, 0, 0, Side::Left, false, false, rx, ry, rw, rh, ctx));
    if map.root.collapsed || map.root.children.is_empty() { return; }

    let spine_gap_y = 44.;
    let rib_gap_x = 36.;
    let mut top_right_x = rx - 56.;
    let mut bot_right_x = rx - 84.;

    for (i, child) in map.root.children.iter().enumerate() {
        let is_top = i % 2 == 0;
        let meas = measure_horizontal(child, 1, m, ctx);
        let sw = subtree_width(child, 1, m, ctx);
        let right_edge = if is_top { top_right_x } else { bot_right_x };
        let spine_attach = [right_edge + 24., 0.];
        let bx = right_edge - meas.w;
        let by = if is_top { -spine_gap_y - meas.subtree_span } else { spine_gap_y };
        let node_y = by + (meas.subtree_span - meas.h) * 0.5;
        let node_cy = node_y + meas.h * 0.5;

        edges.push(EdgeLayout {
            from_id: map.root.id.clone(),
            to_id: child.id.clone(),
            depth: 1,
            branch_index: i,
            start: [rx, 0.],
            ctrl1: spine_attach,
            ctrl2: spine_attach,
            end: [bx + meas.w, node_cy],
            tree_elbow: false,
            brace: false,
        });
        nodes.push(make_box(child, Some(map.root.id.clone()), 1, i, Side::Left, false, false, bx, node_y, meas.w, meas.h, ctx));

        if !child.collapsed && !child.children.is_empty() {
            let total_h: f32 = meas.children.iter().map(|c| c.subtree_span).sum::<f32>()
                + GAP_Y_CHILD * (meas.children.len().saturating_sub(1) as f32);
            let mut cur_y = by + (meas.subtree_span - total_h) * 0.5;
            let next_anchor = [bx, node_cy];
            let next_x_edge = bx - GAP_X_CHILD;
            for (sub, smeas) in child.children.iter().zip(meas.children.iter()) {
                place_horizontal(sub, smeas, &child.id, next_anchor, 2, i, Side::Left, next_x_edge, cur_y, ctx, nodes, edges);
                cur_y += smeas.subtree_span + GAP_Y_CHILD;
            }
        }
        if is_top { top_right_x -= sw + rib_gap_x; } else { bot_right_x -= sw + rib_gap_x; }
    }
}

/// Horizontal timeline: root on the left at `y = 0`, main axis extending right,
/// primary milestones alternating above and below the axis with clean non-overlapping columns.
fn place_timeline(map: &MindMap, m: &dyn TextMeasure, ctx: &LayoutCtx, nodes: &mut Vec<NodeBox>, edges: &mut Vec<EdgeLayout>) {
    let (rw, rh) = measure_box(&map.root, 0, m, ctx);
    let rx = -rw * 0.5;
    let ry = -rh * 0.5;
    nodes.push(make_box(&map.root, None, 0, 0, Side::Right, false, false, rx, ry, rw, rh, ctx));
    if map.root.collapsed || map.root.children.is_empty() { return; }

    let axis_gap_y = 40.;
    let col_gap_x = 34.;
    let mut top_left_x = rx + rw + 56.;
    let mut bot_left_x = rx + rw + 86.;

    for (i, child) in map.root.children.iter().enumerate() {
        let is_top = i % 2 == 0;
        let meas = measure_horizontal(child, 1, m, ctx);
        let sw = subtree_width(child, 1, m, ctx);
        let left_x = if is_top { top_left_x } else { bot_left_x };
        let bx = left_x;
        let by = if is_top { -axis_gap_y - meas.subtree_span } else { axis_gap_y };
        let node_y = by + (meas.subtree_span - meas.h) * 0.5;
        let node_cy = node_y + meas.h * 0.5;
        let axis_pt = [bx + meas.w * 0.5, 0.];
        let stem_end = if is_top { [axis_pt[0], node_y + meas.h] } else { [axis_pt[0], node_y] };

        edges.push(EdgeLayout {
            from_id: map.root.id.clone(),
            to_id: child.id.clone(),
            depth: 1,
            branch_index: i,
            start: [rx + rw, 0.],
            ctrl1: axis_pt,
            ctrl2: axis_pt,
            end: stem_end,
            tree_elbow: false,
            brace: false,
        });
        nodes.push(make_box(child, Some(map.root.id.clone()), 1, i, Side::Right, false, false, bx, node_y, meas.w, meas.h, ctx));

        if !child.collapsed && !child.children.is_empty() {
            let total_h: f32 = meas.children.iter().map(|c| c.subtree_span).sum::<f32>()
                + GAP_Y_CHILD * (meas.children.len().saturating_sub(1) as f32);
            let mut cur_y = by + (meas.subtree_span - total_h) * 0.5;
            let next_anchor = [bx + meas.w, node_cy];
            let next_x_edge = bx + meas.w + GAP_X_CHILD;
            for (sub, smeas) in child.children.iter().zip(meas.children.iter()) {
                place_horizontal(sub, smeas, &child.id, next_anchor, 2, i, Side::Right, next_x_edge, cur_y, ctx, nodes, edges);
                cur_y += smeas.subtree_span + GAP_Y_CHILD;
            }
        }
        if is_top { top_left_x += sw + col_gap_x; } else { bot_left_x += sw + col_gap_x; }
    }
}

/// Indented directory tree layout: root at top-left, children stacked vertically below
/// their parent with clean rightward indentation and L-shaped connectors.
fn place_tree(map: &MindMap, m: &dyn TextMeasure, ctx: &LayoutCtx, nodes: &mut Vec<NodeBox>, edges: &mut Vec<EdgeLayout>) {
    let indent_x = 38.;
    let row_gap = 12.;
    fn walk(
        node: &MindNode,
        parent_id: Option<&str>,
        parent_elbow_x: Option<f32>,
        parent_bottom_y: Option<f32>,
        depth: usize,
        branch_index: usize,
        x: f32,
        cur_y: &mut f32,
        indent_x: f32,
        row_gap: f32,
        m: &dyn TextMeasure,
        ctx: &LayoutCtx,
        nodes: &mut Vec<NodeBox>,
        edges: &mut Vec<EdgeLayout>,
    ) {
        let (w, h) = measure_box(node, depth, m, ctx);
        let callout_h = measure_callout_headroom(node, m);
        let y = *cur_y + callout_h;
        *cur_y += callout_h + h + row_gap;
        if let (Some(pid), Some(ex), Some(py)) = (parent_id, parent_elbow_x, parent_bottom_y) {
            let cy = y + h * 0.5;
            edges.push(EdgeLayout {
                from_id: pid.to_string(),
                to_id: node.id.clone(),
                depth,
                branch_index,
                start: [ex, py],
                ctrl1: [ex, cy],
                ctrl2: [ex, cy],
                end: [x, cy],
                tree_elbow: true,
                brace: false,
            });
        }
        nodes.push(make_box(node, parent_id.map(str::to_string), depth, branch_index, Side::Right, false, false, x, y, w, h, ctx));
        if node.collapsed || node.children.is_empty() { return; }
        let child_elbow_x = x + 16.;
        let child_x = x + indent_x;
        let p_bot = y + h;
        for (i, c) in node.children.iter().enumerate() {
            let bidx = if depth == 0 { i } else { branch_index };
            walk(c, Some(&node.id), Some(child_elbow_x), Some(p_bot), depth + 1, bidx, child_x, cur_y, indent_x, row_gap, m, ctx, nodes, edges);
        }
    }
    let mut cur_y = 0.;
    walk(&map.root, None, None, None, 0, 0, 0., &mut cur_y, indent_x, row_gap, m, ctx, nodes, edges);
}

/// Curly brace map: rightward hierarchy where each parent fans out to its children with `{` brace curves.
fn place_brace(map: &MindMap, m: &dyn TextMeasure, ctx: &LayoutCtx, nodes: &mut Vec<NodeBox>, edges: &mut Vec<EdgeLayout>) {
    let meas = measure_horizontal(&map.root, 0, m, ctx);
    let rx = -meas.w * 0.5;
    let ry = -meas.h * 0.5;
    nodes.push(make_box(&map.root, None, 0, 0, Side::Right, false, false, rx, ry, meas.w, meas.h, ctx));
    if map.root.collapsed || map.root.children.is_empty() { return; }

    fn walk_brace(
        children: &[MindNode],
        cmeas_list: &[Measured],
        parent_id: &str,
        parent_anchor: [f32; 2],
        depth: usize,
        parent_bidx: usize,
        x_edge: f32,
        center_y: f32,
        ctx: &LayoutCtx,
        nodes: &mut Vec<NodeBox>,
        edges: &mut Vec<EdgeLayout>,
    ) {
        let gap_y = if depth == 1 { GAP_Y_BRANCH } else { GAP_Y_CHILD };
        let total_h: f32 = cmeas_list.iter().map(|c| c.subtree_span).sum::<f32>()
            + gap_y * (cmeas_list.len().saturating_sub(1) as f32);
        let mut cur_y = center_y - total_h * 0.5;
        let brace_mid_x = (parent_anchor[0] + x_edge) * 0.5;
        for (i, (child, cm)) in children.iter().zip(cmeas_list.iter()).enumerate() {
            let bidx = if depth == 1 { i } else { parent_bidx };
            let y = cur_y + cm.callout_h + (cm.subtree_span - cm.callout_h - cm.h) * 0.5;
            let cy = y + cm.h * 0.5;
            edges.push(EdgeLayout {
                from_id: parent_id.to_string(),
                to_id: child.id.clone(),
                depth,
                branch_index: bidx,
                start: parent_anchor,
                ctrl1: [brace_mid_x, parent_anchor[1]],
                ctrl2: [brace_mid_x, cy],
                end: [x_edge, cy],
                tree_elbow: false,
                brace: true,
            });
            nodes.push(make_box(child, Some(parent_id.to_string()), depth, bidx, Side::Right, false, false, x_edge, y, cm.w, cm.h, ctx));
            if !child.collapsed && !child.children.is_empty() {
                walk_brace(&child.children, &cm.children, &child.id, [x_edge + cm.w, cy], depth + 1, bidx, x_edge + cm.w + 54., cy, ctx, nodes, edges);
            }
            cur_y += cm.subtree_span + gap_y;
        }
    }
    walk_brace(&map.root.children, &meas.children, &map.root.id, [rx + meas.w, 0.], 1, 0, rx + meas.w + 62., 0., ctx, nodes, edges);
}

/// Matrix / table tree layout: root spans the top, primary branches align cleanly in a left column
/// as structured rows, and each branch's descendants expand horizontally inside its row band.
fn place_matrix(
    map: &MindMap,
    m: &dyn TextMeasure,
    ctx: &LayoutCtx,
    nodes: &mut Vec<NodeBox>,
    edges: &mut Vec<EdgeLayout>,
    dividers: &mut Vec<[f32; 4]>,
) {
    let (rw, rh) = measure_box(&map.root, 0, m, ctx);
    if map.root.collapsed || map.root.children.is_empty() {
        nodes.push(make_box(&map.root, None, 0, 0, Side::Right, true, false, -rw * 0.5, -rh * 0.5, rw, rh, ctx));
        return;
    }
    let row_meas: Vec<Measured> = map.root.children.iter().map(|c| measure_horizontal(c, 1, m, ctx)).collect();
    let col0_w = row_meas.iter().map(|cm| cm.w).fold(120.0f32, f32::max);
    let max_sub_w = map.root.children.iter().map(|c| subtree_width(c, 1, m, ctx)).fold(col0_w, f32::max);
    let total_w = max_sub_w.max(rw);
    let col0_x = -total_w * 0.5;
    let row_pad = 16.;
    let root_x = col0_x + (total_w - rw) * 0.5;
    let root_y = 0.;
    nodes.push(make_box(&map.root, None, 0, 0, Side::Right, true, false, root_x, root_y, rw, rh, ctx));

    let mut cur_y = root_y + rh + 40.;
    let child_start_x = col0_x + col0_w + GAP_X_CHILD;

    for (i, (child, cm)) in map.root.children.iter().zip(row_meas.iter()).enumerate() {
        if i > 0 {
            dividers.push([col0_x - 10., cur_y - row_pad * 0.5, col0_x + total_w + 10., cur_y - row_pad * 0.5]);
        }
        let by = cur_y + (cm.subtree_span - cm.h) * 0.5;
        let cy = by + cm.h * 0.5;
        edges.push(EdgeLayout {
            from_id: map.root.id.clone(),
            to_id: child.id.clone(),
            depth: 1,
            branch_index: i,
            start: [col0_x - 18., root_y + rh * 0.5],
            ctrl1: [col0_x - 18., cy],
            ctrl2: [col0_x - 18., cy],
            end: [col0_x, cy],
            tree_elbow: true,
            brace: false,
        });
        nodes.push(make_box(child, Some(map.root.id.clone()), 1, i, Side::Right, false, false, col0_x, by, cm.w, cm.h, ctx));
        if !child.collapsed && !child.children.is_empty() {
            let total_h: f32 = cm.children.iter().map(|c| c.subtree_span).sum::<f32>()
                + GAP_Y_CHILD * (cm.children.len().saturating_sub(1) as f32);
            let mut sub_y = cur_y + (cm.subtree_span - total_h) * 0.5;
            let anchor = [col0_x + cm.w, cy];
            for (sub, sm) in child.children.iter().zip(cm.children.iter()) {
                place_horizontal(sub, sm, &child.id, anchor, 2, i, Side::Right, child_start_x, sub_y, ctx, nodes, edges);
                sub_y += sm.subtree_span + GAP_Y_CHILD;
            }
        }
        cur_y += cm.subtree_span + row_pad;
    }
}

/// Compute the visual layout of `map`, optionally drilled down to `root_id` as the temporary center topic.
pub fn compute_from(map: &MindMap, root_id: Option<&str>, m: &dyn TextMeasure) -> Layout {
    compute_editing(map, root_id, None, m)
}

/// Like [`compute_from`], but measures `editing_id` using its raw unstripped text and normal weight
/// so the live inline editor box never under-measures while typing.
pub fn compute_editing(map: &MindMap, root_id: Option<&str>, editing_id: Option<&str>, m: &dyn TextMeasure) -> Layout {
    compute_editing_ext(map, root_id, editing_id, None, m)
}

/// Like [`compute_editing`], additionally supporting live raw measurement of a Card node's body (`editing_body_id`).
pub fn compute_editing_ext(
    map: &MindMap,
    root_id: Option<&str>,
    editing_id: Option<&str>,
    editing_body_id: Option<&str>,
    m: &dyn TextMeasure,
) -> Layout {
    if let Some(id) = root_id
        && id != map.root.id
        && let Some(sub) = map.find(id)
    {
        let mut drilled_root = sub.clone();
        drilled_root.collapsed = false;
        let view_map = MindMap {
            version: map.version,
            layout: map.layout,
            theme: map.theme,
            edge_style: map.edge_style,
            numbering: map.numbering,
            canvas_bg: map.canvas_bg,
            grid_style: map.grid_style,
            show_notes: map.show_notes,
            hide_completed: map.hide_completed,
            image_display: map.image_display,
            default_node_width: map.default_node_width,
            root: drilled_root,
            floating: vec![],
            relationships: vec![],
            attachments: map.attachments.clone(),
            weak_clozes: map.weak_clozes.clone(),
        };
        return compute_inner(&view_map, editing_id, editing_body_id, m);
    }
    compute_inner(map, editing_id, editing_body_id, m)
}

/// Compute the full visual layout of `map` (main tree + all floating topics).
pub fn compute(map: &MindMap, m: &dyn TextMeasure) -> Layout {
    compute_inner(map, None, None, m)
}

fn compute_inner(map: &MindMap, raw_text_id: Option<&str>, raw_body_id: Option<&str>, m: &dyn TextMeasure) -> Layout {
    let pruned_storage;
    let map = if map.hide_completed && map.completed_todo_count() > 0 {
        pruned_storage = prune_completed(map);
        &pruned_storage
    } else {
        map
    };
    let nums = compute_numbers(map, m);
    let notes = compute_notes(map, m);
    let tables = compute_tables(map, &nums, &notes, map.image_display, raw_text_id, m);
    let attachments = compute_attachment_pills(map, m);
    let cards = compute_card_bodies(map, &nums, &tables, &attachments, raw_text_id, raw_body_id, m);
    let ctx = LayoutCtx {
        nums,
        notes,
        tables,
        cards,
        attachments,
        image_display: map.image_display,
        default_node_width: map.default_node_width,
        raw_text_id: raw_text_id.map(str::to_string),
    };
    let mut nodes = Vec::with_capacity(map.node_count());
    let mut edges = Vec::with_capacity(map.node_count());
    let mut matrix_dividers = vec![];

    match map.layout {
        LayoutKind::OrgDown => {
            let meas = measure_vertical(&map.root, 0, m, &ctx);
            place_vertical(&map.root, &meas, None, None, 0, 0, -meas.subtree_span * 0.5, -meas.h * 0.5, &ctx, &mut nodes, &mut edges);
        }
        LayoutKind::Fishbone => place_fishbone(map, m, &ctx, &mut nodes, &mut edges),
        LayoutKind::Timeline => place_timeline(map, m, &ctx, &mut nodes, &mut edges),
        LayoutKind::Tree => place_tree(map, m, &ctx, &mut nodes, &mut edges),
        LayoutKind::Brace => place_brace(map, m, &ctx, &mut nodes, &mut edges),
        LayoutKind::Matrix => place_matrix(map, m, &ctx, &mut nodes, &mut edges, &mut matrix_dividers),
        LayoutKind::MindMap | LayoutKind::LogicRight | LayoutKind::LogicLeft => {
            let (rw, rh) = measure_box(&map.root, 0, m, &ctx);
            let rx = -rw * 0.5;
            let ry = -rh * 0.5;
            let root_side = if map.layout == LayoutKind::LogicLeft { Side::Left } else { Side::Right };
            nodes.push(make_box(&map.root, None, 0, 0, root_side, false, false, rx, ry, rw, rh, &ctx));

            if !map.root.collapsed && !map.root.children.is_empty() {
                let sides = assign_root_sides(map);
                let mut right_items = vec![];
                let mut left_items = vec![];
                for (i, (child, side)) in map.root.children.iter().zip(sides).enumerate() {
                    let meas = measure_horizontal(child, 1, m, &ctx);
                    match side {
                        Side::Right => right_items.push((i, child, meas)),
                        Side::Left => left_items.push((i, child, meas)),
                    }
                }
                let place_group = |items: Vec<(usize, &MindNode, Measured)>, side: Side, nodes: &mut Vec<NodeBox>, edges: &mut Vec<EdgeLayout>| {
                    if items.is_empty() { return; }
                    // Map root summary ranges onto this side's group slots so tall summaries push adjacent branches cleanly.
                    let group_spans: Vec<f32> = items.iter().map(|(_, _, cm)| cm.subtree_span).collect();
                    let mut group_pads = vec![(0.0f32, 0.0f32); items.len()];
                    for sm in &map.root.summaries {
                        let first_pos = items.iter().position(|(bi, _, _)| *bi >= sm.start && *bi <= sm.end);
                        let last_pos = items.iter().rposition(|(bi, _, _)| *bi >= sm.start && *bi <= sm.end);
                        if let (Some(fs), Some(fe)) = (first_pos, last_pos) {
                            let range_h: f32 = group_spans[fs..=fe].iter().sum::<f32>() + GAP_Y_BRANCH * ((fe - fs) as f32);
                            let sm_h = measure_horizontal(&sm.topic, 1, m, &ctx).subtree_span;
                            if sm_h > range_h {
                                let half = (sm_h - range_h) * 0.5;
                                group_pads[fs].0 = group_pads[fs].0.max(half);
                                group_pads[fe].1 = group_pads[fe].1.max(half);
                            }
                        }
                    }
                    let pad_sum: f32 = group_pads.iter().map(|(t, b)| t + b).sum();
                    let total_h: f32 = group_spans.iter().sum::<f32>()
                        + pad_sum
                        + GAP_Y_BRANCH * (items.len().saturating_sub(1) as f32);
                    let mut cur_y = -total_h * 0.5;
                    let anchor = match side { Side::Right => [rx + rw, 0.], Side::Left => [rx, 0.] };
                    let x_edge = match side { Side::Right => rx + rw + GAP_X_ROOT, Side::Left => rx - GAP_X_ROOT };
                    for (gi, (branch_idx, child, cmeas)) in items.into_iter().enumerate() {
                        let (pt, pb) = group_pads[gi];
                        cur_y += pt;
                        place_horizontal(child, &cmeas, &map.root.id, anchor, 1, branch_idx, side, x_edge, cur_y, &ctx, nodes, edges);
                        cur_y += cmeas.subtree_span + pb + GAP_Y_BRANCH;
                    }
                };
                place_group(right_items, Side::Right, &mut nodes, &mut edges);
                place_group(left_items, Side::Left, &mut nodes, &mut edges);
            }
        }
    }

    let mut by_id = HashMap::with_capacity(map.node_count());
    for (i, n) in nodes.iter().enumerate() { by_id.insert(n.id.clone(), i); }

    let mut boundaries = vec![];
    let mut summaries = vec![];
    let mut callouts = vec![];

    // Place XMind-style range summaries (each with a curly brace + first-class `MindNode` topic tree).
    #[allow(clippy::too_many_arguments)]
    fn place_node_summaries(
        node: &MindNode,
        m: &dyn TextMeasure,
        ctx: &LayoutCtx,
        nodes: &mut Vec<NodeBox>,
        edges: &mut Vec<EdgeLayout>,
        by_id: &mut HashMap<NodeId, usize>,
        summaries: &mut Vec<SummaryBox>,
    ) {
        if node.collapsed { return; }
        for c in &node.children {
            place_node_summaries(c, m, ctx, nodes, edges, by_id, summaries);
        }
        if node.summaries.is_empty() || node.children.is_empty() { return; }

        fn expand_subtree_bounds(n: &MindNode, nodes: &[NodeBox], by_id: &HashMap<NodeId, usize>, b: &mut [f32; 4]) {
            if let Some(&i) = by_id.get(&n.id) {
                let bx = &nodes[i];
                b[0] = b[0].min(bx.x);
                b[1] = b[1].min(bx.y);
                b[2] = b[2].max(bx.right());
                b[3] = b[3].max(bx.bottom());
            }
            if !n.collapsed {
                for c in &n.children { expand_subtree_bounds(c, nodes, by_id, b); }
                for sm in &n.summaries { expand_subtree_bounds(&sm.topic, nodes, by_id, b); }
            }
        }

        // Track already-placed summary spans on this parent so overlapping ranges stagger outward cleanly.
        let mut placed: Vec<(usize, usize, Side, bool, f32)> = vec![];
        for sm in &node.summaries {
            if sm.start > sm.end || sm.start >= node.children.len() { continue; }
            let s = sm.start;
            let e = sm.end.min(node.children.len() - 1);
            let Some(first_nb) = (s..=e).find_map(|i| by_id.get(&node.children[i].id).map(|&idx| nodes[idx].clone())) else {
                continue;
            };
            let side = first_nb.side;
            let vertical = first_nb.vertical;
            let branch_index = first_nb.branch_index;
            let topic_depth = first_nb.depth.max(1);

            let mut cb = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
            for child in &node.children[s..=e] {
                expand_subtree_bounds(child, nodes, by_id, &mut cb);
            }
            if !cb[0].is_finite() { continue; }

            let brace_gap = 14.;
            // Match the left-side branch connector sweep (`GAP_X_ROOT` / `GAP_X_CHILD` or
            // `ORG_GAP_Y_*`) so the summary bracket mirrors the root/branch S-curves symmetrically.
            let brace_depth = if vertical {
                if topic_depth <= 1 { ORG_GAP_Y_ROOT } else { ORG_GAP_Y_CHILD }
            } else if topic_depth <= 1 {
                GAP_X_ROOT
            } else {
                GAP_X_CHILD
            };
            let tip_gap = 0.;
            let start_nodes_len = nodes.len();

            if vertical {
                let mut anchor = cb[3] + brace_gap;
                for &(ps, pe, pside, pvert, pouter) in &placed {
                    if pvert && pside == side && ps <= e && s <= pe {
                        anchor = anchor.max(pouter + brace_gap);
                    }
                }
                let span = if cb[2] - cb[0] >= 48. { [cb[0] + 16., cb[2] - 16.] } else { [cb[0], cb[2]] };
                let mid_x = (span[0] + span[1]) * 0.5;
                let meas = measure_vertical(&sm.topic, topic_depth, m, ctx);
                let topic_y = anchor + brace_depth + tip_gap;
                place_vertical(&sm.topic, &meas, None, None, topic_depth, branch_index, mid_x - meas.subtree_span * 0.5, topic_y, ctx, nodes, edges);
                for (i, nb) in nodes.iter().enumerate().skip(start_nodes_len) {
                    by_id.insert(nb.id.clone(), i);
                }
                let mut outer = topic_y + meas.h;
                for nb in nodes.iter().skip(start_nodes_len) { outer = outer.max(nb.bottom()); }
                placed.push((s, e, side, true, outer));
                summaries.push(SummaryBox {
                    node_id: sm.topic.id.clone(),
                    owner_id: node.id.clone(),
                    start_idx: s,
                    end_idx: e,
                    branch_index,
                    side,
                    vertical: true,
                    label: String::new(),
                    span,
                    anchor,
                    brace_depth,
                    box_rect: [mid_x - meas.w * 0.5, topic_y, meas.w, meas.h],
                    cloze_base: 0,
                    brace_only: true,
                });
            } else {
                let mut anchor = match side {
                    Side::Right => cb[2] + brace_gap,
                    Side::Left => cb[0] - brace_gap,
                };
                for &(ps, pe, pside, pvert, pouter) in &placed {
                    if !pvert && pside == side && ps <= e && s <= pe {
                        anchor = match side {
                            Side::Right => anchor.max(pouter + brace_gap),
                            Side::Left => anchor.min(pouter - brace_gap),
                        };
                    }
                }
                let span = if cb[3] - cb[1] >= 48. { [cb[1] + 18., cb[3] - 18.] } else { [cb[1], cb[3]] };
                let mid_y = (span[0] + span[1]) * 0.5;
                let meas = measure_horizontal(&sm.topic, topic_depth, m, ctx);
                let topic_x = match side {
                    Side::Right => anchor + brace_depth + tip_gap,
                    Side::Left => anchor - brace_depth - tip_gap - meas.w,
                };
                let topic_y = mid_y - meas.h * 0.5;
                nodes.push(make_box(&sm.topic, None, topic_depth, branch_index, side, false, false, topic_x, topic_y, meas.w, meas.h, ctx));
                if !sm.topic.collapsed && !sm.topic.children.is_empty() {
                    let total_h: f32 = meas.children.iter().map(|c| c.subtree_span).sum::<f32>()
                        + GAP_Y_CHILD * (meas.children.len().saturating_sub(1) as f32);
                    let mut cur_y = mid_y - total_h * 0.5;
                    let c_anchor = match side { Side::Right => [topic_x + meas.w, mid_y], Side::Left => [topic_x, mid_y] };
                    let next_x = match side { Side::Right => topic_x + meas.w + GAP_X_CHILD, Side::Left => topic_x - GAP_X_CHILD };
                    for (child, cmeas) in sm.topic.children.iter().zip(meas.children.iter()) {
                        place_horizontal(child, cmeas, &sm.topic.id, c_anchor, topic_depth + 1, branch_index, side, next_x, cur_y, ctx, nodes, edges);
                        cur_y += cmeas.subtree_span + GAP_Y_CHILD;
                    }
                }
                for (i, nb) in nodes.iter().enumerate().skip(start_nodes_len) {
                    by_id.insert(nb.id.clone(), i);
                }
                let mut outer = match side { Side::Right => topic_x + meas.w, Side::Left => topic_x };
                for nb in nodes.iter().skip(start_nodes_len) {
                    outer = match side { Side::Right => outer.max(nb.right()), Side::Left => outer.min(nb.x) };
                }
                placed.push((s, e, side, false, outer));
                summaries.push(SummaryBox {
                    node_id: sm.topic.id.clone(),
                    owner_id: node.id.clone(),
                    start_idx: s,
                    end_idx: e,
                    branch_index,
                    side,
                    vertical: false,
                    label: String::new(),
                    span,
                    anchor,
                    brace_depth,
                    box_rect: [topic_x, topic_y, meas.w, meas.h],
                    cloze_base: 0,
                    brace_only: true,
                });
            }
            place_node_summaries(&sm.topic, m, ctx, nodes, edges, by_id, summaries);
        }
    }
    place_node_summaries(&map.root, m, &ctx, &mut nodes, &mut edges, &mut by_id, &mut summaries);
    fn collect_extras(
        node: &MindNode,
        nodes: &[NodeBox],
        by_id: &HashMap<NodeId, usize>,
        m: &dyn TextMeasure,
        boundaries: &mut Vec<BoundaryBox>,
        summaries: &mut Vec<SummaryBox>,
        callouts: &mut Vec<CalloutBox>,
    ) {
        let Some(&idx) = by_id.get(&node.id) else { return };
        let nb = &nodes[idx];
        if let Some(co) = node.callout.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let clean = super::model::strip_inline_formatting(co);
            let (tw, th) = m.measure(if clean.is_empty() { co } else { &clean }, 11.5, false, 180.);
            let cw = (tw + 18.).max(52.);
            let ch = (th + 10.).max(24.);
            let cx = nb.x + (nb.w - cw).max(0.) * 0.5;
            let cy = nb.y - ch - 12.;
            callouts.push(CalloutBox {
                node_id: node.id.clone(),
                branch_index: nb.branch_index,
                text: co.to_string(),
                x: cx,
                y: cy,
                w: cw,
                h: ch,
                anchor: [nb.cx().clamp(cx + 12., cx + cw - 12.), nb.y],
                cloze_base: nb.callout_cloze_base,
            });
        }
        if let Some(label) = &node.boundary {
            let mut b = [nb.x, nb.y, nb.right(), nb.bottom()];
            fn expand(n: &MindNode, nodes: &[NodeBox], by_id: &HashMap<NodeId, usize>, b: &mut [f32; 4]) {
                if let Some(&i) = by_id.get(&n.id) {
                    let bx = &nodes[i];
                    b[0] = b[0].min(bx.x);
                    b[1] = b[1].min(bx.y);
                    b[2] = b[2].max(bx.right());
                    b[3] = b[3].max(bx.bottom());
                }
                if !n.collapsed { for c in &n.children { expand(c, nodes, by_id, b); } }
            }
            expand(node, nodes, by_id, &mut b);
            let pad = 12.;
            let top_extra = if label.is_empty() { 4. } else { 14. };
            boundaries.push(BoundaryBox {
                node_id: node.id.clone(),
                branch_index: nb.branch_index,
                label: label.clone(),
                x: b[0] - pad,
                y: b[1] - pad - top_extra,
                w: (b[2] - b[0]) + pad * 2.,
                h: (b[3] - b[1]) + pad * 2. + top_extra,
                cloze_base: nb.boundary_cloze_base,
            });
        }

        if let Some(label) = &node.summary && !node.collapsed && !node.children.is_empty() {
            let mut cb = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
            fn expand_children(n: &MindNode, nodes: &[NodeBox], by_id: &HashMap<NodeId, usize>, b: &mut [f32; 4]) {
                if let Some(&i) = by_id.get(&n.id) {
                    let bx = &nodes[i];
                    b[0] = b[0].min(bx.x);
                    b[1] = b[1].min(bx.y);
                    b[2] = b[2].max(bx.right());
                    b[3] = b[3].max(bx.bottom());
                }
                if !n.collapsed { for c in &n.children { expand_children(c, nodes, by_id, b); } }
            }
            for c in &node.children { expand_children(c, nodes, by_id, &mut cb); }
            if cb[0].is_finite() {
                let text = if label.is_empty() { "概要" } else { label.as_str() };
                let clean = super::model::strip_inline_formatting(text);
                let (tw, th) = m.measure(if clean.is_empty() { text } else { &clean }, 12.5, true, 180.);
                let sw = (tw + 20.).max(56.);
                let sh = (th + 10.).max(26.);
                let brace_gap = 14.;
                let brace_depth = if nb.vertical {
                    if nb.depth == 0 { ORG_GAP_Y_ROOT } else { ORG_GAP_Y_CHILD }
                } else if nb.depth == 0 {
                    GAP_X_ROOT
                } else {
                    GAP_X_CHILD
                };
                if nb.vertical {
                    let anchor = cb[3] + brace_gap;
                    let span = if cb[2] - cb[0] >= 48. { [cb[0] + 16., cb[2] - 16.] } else { [cb[0], cb[2]] };
                    let mid_x = (span[0] + span[1]) * 0.5;
                    summaries.push(SummaryBox {
                        node_id: node.id.clone(), owner_id: node.id.clone(), start_idx: 0, end_idx: node.children.len().saturating_sub(1),
                        branch_index: nb.branch_index, side: nb.side, vertical: true,
                        label: text.to_string(), span, anchor, brace_depth,
                        box_rect: [mid_x - sw * 0.5, anchor + brace_depth, sw, sh],
                        cloze_base: nb.summary_cloze_base,
                        brace_only: false,
                    });
                } else {
                    let span = if cb[3] - cb[1] >= 48. { [cb[1] + 18., cb[3] - 18.] } else { [cb[1], cb[3]] };
                    let mid_y = (span[0] + span[1]) * 0.5;
                    let (anchor, bx) = match nb.side {
                        Side::Right => (cb[2] + brace_gap, cb[2] + brace_gap + brace_depth),
                        Side::Left => (cb[0] - brace_gap, cb[0] - brace_gap - brace_depth - sw),
                    };
                    summaries.push(SummaryBox {
                        node_id: node.id.clone(), owner_id: node.id.clone(), start_idx: 0, end_idx: node.children.len().saturating_sub(1),
                        branch_index: nb.branch_index, side: nb.side, vertical: false,
                        label: text.to_string(), span, anchor, brace_depth,
                        box_rect: [bx, mid_y - sh * 0.5, sw, sh],
                        cloze_base: nb.summary_cloze_base,
                        brace_only: false,
                    });
                }
            }
        }
        if !node.collapsed {
            for c in &node.children { collect_extras(c, nodes, by_id, m, boundaries, summaries, callouts); }
            for sm in &node.summaries { collect_extras(&sm.topic, nodes, by_id, m, boundaries, summaries, callouts); }
        }
    }
    collect_extras(&map.root, &nodes, &by_id, m, &mut boundaries, &mut summaries, &mut callouts);

    // Place independent floating topics and their subtrees, adaptively shifting any floating
    // subtree out of collision with main-tree nodes/boundaries/summaries or earlier floating topics.
    if !map.floating.is_empty() {
        const FLOAT_CLEARANCE: f32 = 24.0;
        let mut obstacles: Vec<[f32; 4]> = Vec::with_capacity(nodes.len() + boundaries.len() + summaries.len() + callouts.len());
        for n in &nodes { obstacles.push([n.x, n.y, n.right(), n.bottom()]); }
        for bd in &boundaries { obstacles.push([bd.x, bd.y, bd.x + bd.w, bd.y + bd.h]); }
        for sm in &summaries { obstacles.push([sm.box_rect[0], sm.box_rect[1], sm.box_rect[0] + sm.box_rect[2], sm.box_rect[1] + sm.box_rect[3]]); }
        for co in &callouts { obstacles.push([co.x, co.y, co.x + co.w, co.y + co.h]); }

        fn resolve_floating_shift(ft_nodes: &[NodeBox], obstacles: &[[f32; 4]], clearance: f32) -> (f32, f32) {
            let collides = |dx: f32, dy: f32| -> bool {
                ft_nodes.iter().any(|n| {
                    let (nx0, ny0, nx1, ny1) = (n.x + dx, n.y + dy, n.right() + dx, n.bottom() + dy);
                    obstacles.iter().any(|ob| {
                        nx0 < ob[2] + clearance && nx1 > ob[0] - clearance && ny0 < ob[3] + clearance && ny1 > ob[1] - clearance
                    })
                })
            };
            if !collides(0., 0.) { return (0., 0.); }
            let mut best: Option<(f32, f32, f32)> = None;
            for dir in 0..4u8 {
                let (mut dx, mut dy) = (0.0f32, 0.0f32);
                let mut solved = false;
                for _ in 0..32 {
                    let mut step_delta = 0.0f32;
                    let mut hit = false;
                    for n in ft_nodes {
                        let (nx0, ny0, nx1, ny1) = (n.x + dx, n.y + dy, n.right() + dx, n.bottom() + dy);
                        for ob in obstacles {
                            if nx0 < ob[2] + clearance && nx1 > ob[0] - clearance && ny0 < ob[3] + clearance && ny1 > ob[1] - clearance {
                                hit = true;
                                let need = match dir {
                                    0 => (ob[0] - clearance) - nx1, // Left
                                    1 => (ob[2] + clearance) - nx0, // Right
                                    2 => (ob[1] - clearance) - ny1, // Up
                                    _ => (ob[3] + clearance) - ny0, // Down
                                };
                                if matches!(dir, 0 | 2) {
                                    step_delta = step_delta.min(need);
                                } else {
                                    step_delta = step_delta.max(need);
                                }
                            }
                        }
                    }
                    if !hit {
                        solved = true;
                        break;
                    }
                    match dir {
                        0 | 1 => dx += step_delta,
                        _ => dy += step_delta,
                    }
                }
                if solved && !collides(dx, dy) {
                    let dist2 = dx * dx + dy * dy;
                    if best.is_none_or(|(_, _, bd)| dist2 < bd) {
                        best = Some((dx, dy, dist2));
                    }
                }
            }
            best.map_or((0., 0.), |(dx, dy, _)| (dx, dy))
        }

        for (fi, ft) in map.floating.iter().enumerate() {
            let meas = measure_horizontal(&ft.root, 1, m, &ctx);
            let fx = ft.x - meas.w * 0.5;
            let fy = ft.y - meas.h * 0.5;
            let bidx = map.root.children.len() + fi;
            let mut ft_nodes = Vec::new();
            let mut ft_edges = Vec::new();
            ft_nodes.push(make_box(&ft.root, None, 1, bidx, Side::Right, false, true, fx, fy, meas.w, meas.h, &ctx));
            if !ft.root.collapsed && !ft.root.children.is_empty() {
                let total_h: f32 = meas.children.iter().map(|c| c.subtree_span).sum::<f32>()
                    + GAP_Y_CHILD * (meas.children.len().saturating_sub(1) as f32);
                let mut cur_y = ft.y - total_h * 0.5;
                let anchor = [fx + meas.w, ft.y];
                let next_x = fx + meas.w + GAP_X_CHILD;
                for (child, cmeas) in ft.root.children.iter().zip(meas.children.iter()) {
                    place_horizontal(child, cmeas, &ft.root.id, anchor, 2, bidx, Side::Right, next_x, cur_y, &ctx, &mut ft_nodes, &mut ft_edges);
                    cur_y += cmeas.subtree_span + GAP_Y_CHILD;
                }
            }
            let (dx, dy) = resolve_floating_shift(&ft_nodes, &obstacles, FLOAT_CLEARANCE);
            if dx != 0. || dy != 0. {
                for n in &mut ft_nodes { n.x += dx; n.y += dy; }
                for e in &mut ft_edges {
                    e.start[0] += dx; e.start[1] += dy;
                    e.ctrl1[0] += dx; e.ctrl1[1] += dy;
                    e.ctrl2[0] += dx; e.ctrl2[1] += dy;
                    e.end[0] += dx; e.end[1] += dy;
                }
            }
            let base_n = nodes.len();
            let base_bd = boundaries.len();
            let base_sm = summaries.len();
            let base_co = callouts.len();
            for (off, nb) in ft_nodes.iter().enumerate() {
                by_id.insert(nb.id.clone(), base_n + off);
            }
            nodes.extend(ft_nodes);
            edges.extend(ft_edges);
            place_node_summaries(&ft.root, m, &ctx, &mut nodes, &mut edges, &mut by_id, &mut summaries);
            collect_extras(&ft.root, &nodes, &by_id, m, &mut boundaries, &mut summaries, &mut callouts);
            for n in &nodes[base_n..] { obstacles.push([n.x, n.y, n.right(), n.bottom()]); }
            for bd in &boundaries[base_bd..] { obstacles.push([bd.x, bd.y, bd.x + bd.w, bd.y + bd.h]); }
            for sm in &summaries[base_sm..] { obstacles.push([sm.box_rect[0], sm.box_rect[1], sm.box_rect[0] + sm.box_rect[2], sm.box_rect[1] + sm.box_rect[3]]); }
            for co in &callouts[base_co..] { obstacles.push([co.x, co.y, co.x + co.w, co.y + co.h]); }
        }
    }

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for n in &nodes {
        min_x = min_x.min(n.x - if !n.vertical && n.has_children && n.side == Side::Left { BADGE_OFFSET + BADGE_RADIUS } else { 0. });
        min_y = min_y.min(n.y);
        max_x = max_x.max(n.right() + if !n.vertical && n.has_children && n.side == Side::Right { BADGE_OFFSET + BADGE_RADIUS } else { 0. });
        max_y = max_y.max(n.bottom() + if n.vertical && n.has_children { BADGE_OFFSET + BADGE_RADIUS } else { 0. });
    }
    for bd in &boundaries {
        min_x = min_x.min(bd.x);
        min_y = min_y.min(bd.y - 12.);
        max_x = max_x.max(bd.x + bd.w);
        max_y = max_y.max(bd.y + bd.h);
    }
    for sm in &summaries {
        min_x = min_x.min(sm.box_rect[0]);
        min_y = min_y.min(sm.box_rect[1]);
        max_x = max_x.max(sm.box_rect[0] + sm.box_rect[2]);
        max_y = max_y.max(sm.box_rect[1] + sm.box_rect[3]);
    }
    for co in &callouts {
        min_x = min_x.min(co.x);
        min_y = min_y.min(co.y);
        max_x = max_x.max(co.x + co.w);
        max_y = max_y.max(co.y + co.h);
    }
    if !min_x.is_finite() { min_x = 0.; min_y = 0.; max_x = 0.; max_y = 0.; }

    Layout { nodes, edges, boundaries, summaries, callouts, matrix_dividers, bounds: [min_x, min_y, max_x, max_y], by_id }
}
