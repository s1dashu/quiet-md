//! Interactive GPUI view for `.mindmap` files (`MindMapView`).
//! Supports keyboard-first editing, right-click context menus, magnetic drag-and-drop,
//! multi-select batch ops, floating topics, embedded images, hyperlinks, priority badges,
//! custom tags, node shapes & bold & style brush, task checkboxes with automatic parent rollup,
//! node notes, titled boundaries, brace summaries, cross-branch relationships, 6 layouts
//! (MindMap / LogicRight / LogicLeft / OrgDown / Fishbone / Timeline), XMind & OPML import/export,
//! PNG & SVG export, in-canvas search (`⌘F`), Focus Mode (`⇧⌘F`), Minimap, and Shortcut Help (`?`).

pub mod keys;
pub mod render;
pub mod rich_field;

use crate::design::{self, Button, ButtonGroup, ButtonGroupSeparator, ButtonSize, Dialog, MenuItem, MenuLabel, MenuSeparator, Pointer, Popover, Segment, Segmented, Separator, Swatch, Switch, Toggle, ToggleGroup, Toolbar, scrim};
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::tr;
use crate::ui::{TipExt, TitleBarExt};
use fdl_core::mindmap::{
    CARD_BODY_FONT_SIZE, CARD_BODY_LINE_RATIO, CARD_HEADER_PAD_Y, CanvasBg, CopiedStyle, DEFAULT_NODE_MAX_WIDTH,
    DropTarget, EdgeStyle, FontSize, GridStyle, HighlightColor,
    ImageDisplayMode, InlineColor, LINE_HEIGHT_RATIO, Layout, LayoutKind, MindMap, MindMapEditor, MindNode,
    NOTE_GAP, NavDir, NodeId, NodeImage, NodeShape, NodeTable, NodeNumberingMode, NumberingKind, TABLE_CELL_PX,
    TABLE_CELL_PY, TABLE_FONT_SIZE, TABLE_GAP, TAG_ROW_GAP, TAG_ROW_H, TableAlign, TableVAlign, ThemeKind, compute,
    compute_from, from_freemind, from_opml, from_xmind_bytes, measure_plain_node_size, node_metrics, parse_numbering_trigger,
    strip_inline_formatting, to_markdown_doc_with_cloze, to_opml, to_xmind_bytes,
};
use fdl_core::mindmap_svg::{to_svg_subtree_with_cloze, to_svg_with_cloze};
use gpui::prelude::FluentBuilder;
use gpui::*;
use render::{DragPreview, GpuiTextMeasure, ImageCache, PaintState, TagHitMap, View};
use rich_field::{EditStyle, RichFieldEvent, RichTextField, RichToggle, apply_edit_style_all};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

pub use keys::bind_keys;

pub enum MindMapEvent {
    /// Emitted when the user presses Esc with nothing left to cancel (returns to folder).
    Close,
    /// Emitted whenever the mind map structure/text/layout changes so the app schedules save.
    Changed,
    /// Emitted when the user switches to Outline editing mode (`⇧⌘M`).
    SwitchToOutline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EditTarget {
    Node(NodeId),
    #[allow(dead_code)]
    CardBody(NodeId),
    TableCell(NodeId, usize, usize),
    Summary(NodeId),
    Boundary(NodeId),
    Callout(NodeId),
    Relationship(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextFormatPainter {
    style: EditStyle,
    locked: bool,
}

struct EditingNode {
    target: EditTarget,
    field: Entity<RichTextField>,
    _sub: Subscription,
    _obs: Option<Subscription>,
    suppress_format_bar: bool,
}

struct NodeDrag {
    id: NodeId,
    ids: Vec<NodeId>,
    collapse_on_click: bool,
    start_pos: Point<Pixels>,
    active: bool,
    cur_scene: [f32; 2],
    target: Option<DropTarget>,
}

struct MarqueeState {
    start_scene: [f32; 2],
    end_scene: [f32; 2],
    start_pos: Point<Pixels>,
    active: bool,
    additive: bool,
    base: Vec<NodeId>,
}

struct SearchBar {
    field: Entity<TextField>,
    _sub: Subscription,
    replace_field: Entity<TextField>,
    _rep_sub: Subscription,
    replace_open: bool,
    hits: Vec<NodeId>,
    index: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct NodeFilter {
    priority: Option<u8>,
    todo: Option<bool>,
    tag: Option<String>,
}

impl NodeFilter {
    fn is_active(&self) -> bool {
        self.priority.is_some() || self.todo.is_some() || self.tag.is_some()
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    fn matches(&self, node: &MindNode) -> bool {
        if let Some(p) = self.priority && node.priority != Some(p) { return false; }
        if let Some(done) = self.todo && node.todo != Some(done) { return false; }
        if let Some(tag) = &self.tag && !node.has_tag(tag) { return false; }
        true
    }
}

struct NoteEditor {
    id: NodeId,
    field: Entity<RichTextField>,
    _sub: Subscription,
}

struct LinkEditor {
    id: NodeId,
    field: Entity<TextField>,
    _sub: Subscription,
}

struct TagEditor {
    id: NodeId,
    batch: bool,
    field: Entity<TextField>,
    _sub: Subscription,
}

struct CameraAnim {
    from_pan: [f32; 2],
    from_zoom: f32,
    to_pan: [f32; 2],
    to_zoom: f32,
    started: web_time::Instant,
    duration_ms: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresentView {
    /// Full-window XMind Pitch / Keynote slide deck.
    Slides,
    /// Live interactive mind-map canvas walk / overview.
    Canvas,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresentTheme {
    Auto,
    Light,
    Dark,
}

struct PresentState {
    slides: Vec<NodeId>,
    index: usize,
    view: PresentView,
    progressive: bool,
    revealed_bullets: usize,
    overview: bool,
    outline_open: bool,
    notes_open: bool,
    theme: PresentTheme,
    saved_pan: [f32; 2],
    saved_zoom: f32,
    saved_collapsed: HashSet<NodeId>,
}

#[cfg(not(target_family = "wasm"))]
fn with_stage_scheme<R>(dark: bool, f: impl FnOnce() -> R) -> R {
    crate::theme::with_dark(dark, f)
}
#[cfg(target_family = "wasm")]
fn with_stage_scheme<R>(_dark: bool, f: impl FnOnce() -> R) -> R {
    f()
}

/// Runs `request_layout`, `prepaint`, and `paint` of a presentation overlay under an explicit
/// light/dark look so `design::{Toolbar, Button, Toggle}` match the chosen Pitch stage theme.
struct PitchScheme {
    dark: bool,
    child: AnyElement,
}
impl Element for PitchScheme {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (with_stage_scheme(self.dark, || self.child.request_layout(window, cx)), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        with_stage_scheme(self.dark, || { self.child.prepaint(window, cx); });
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        with_stage_scheme(self.dark, || self.child.paint(window, cx));
    }
}

#[derive(Clone, Debug)]
struct TableSelection {
    node_id: NodeId,
    anchor: (usize, usize),
    head: (usize, usize),
    dragging: bool,
}

enum ContextTarget {
    Node(NodeId),
    TableCell(NodeId, usize, usize),
    Relationship(String),
    Canvas([f32; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CtxSubmenu {
    Expand,
    Export,
    Insert,
    Clipboard,
    Numbering,
    TableRowCol,
    TableBg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InlineBarPop {
    Color,
    More,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeSlashKind {
    Todo,
    Note,
    Table,
    Image,
    Link,
}

struct NodeSlashItem {
    kind: NodeSlashKind,
    icon: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    cmd: &'static str,
    keywords: &'static [&'static str],
}

const NODE_SLASH_ITEMS: &[NodeSlashItem] = &[
    NodeSlashItem {
        kind: NodeSlashKind::Todo,
        icon: "ft-check",
        label_zh: "待办",
        label_en: "Todo",
        cmd: "/todo",
        keywords: &["todo", "task", "daiban", "db", "renwu", "rw", "待办", "任务"],
    },
    NodeSlashItem {
        kind: NodeSlashKind::Note,
        icon: "sticky-note",
        label_zh: "备注",
        label_en: "Note",
        cmd: "/note",
        keywords: &["note", "beizhu", "bz", "备注", "批注"],
    },
    NodeSlashItem {
        kind: NodeSlashKind::Table,
        icon: "doc-table",
        label_zh: "表格",
        label_en: "Table",
        cmd: "/table",
        keywords: &["table", "biaoge", "bg", "表格"],
    },
    NodeSlashItem {
        kind: NodeSlashKind::Image,
        icon: "image",
        label_zh: "图片",
        label_en: "Image",
        cmd: "/image",
        keywords: &["image", "img", "pic", "tupian", "tp", "图片"],
    },
    NodeSlashItem {
        kind: NodeSlashKind::Link,
        icon: "ft-link",
        label_zh: "链接",
        label_en: "Link",
        cmd: "/link",
        keywords: &["link", "url", "lianjie", "lj", "链接", "超链接"],
    },
];

/// Whether a node's embedded table contains no user-entered content (either completely blank
/// or still holding only the freshly-inserted `"列 1" / "列 2" / ...` header placeholders).
fn is_empty_or_default_table(t: &NodeTable, live_origin_cell: Option<&str>) -> bool {
    t.rows.iter().enumerate().all(|(r, row)| {
        row.iter().enumerate().all(|(c, cell)| {
            let raw = if r == 0 && c == 0 {
                live_origin_cell.unwrap_or(&cell.text)
            } else {
                &cell.text
            };
            let txt = raw.trim();
            txt.is_empty() || (r == 0 && txt == format!("列 {}", c + 1))
        })
    })
}

#[derive(Clone, Debug)]
struct NodeSlashMenu {
    slash_pos: usize,
    end_pos: usize,
    query: String,
    items: Vec<usize>,
    selected: usize,
}

/// Detect an active `/query` token at `caret` only when `/` sits at line start or right after whitespace
/// (never inside URLs like `https://...`, dates like `2026/12/01`, or words like `A/B`).
/// When `marked` is active (IME composition, e.g. macOS Pinyin `"dai ban"` / `"dai'ban"`), syllable
/// separators inside `marked` are stripped so the slash menu filters live while composing.
fn detect_node_slash_with_marked(text: &str, caret: usize, marked: Option<std::ops::Range<usize>>) -> Option<(usize, String)> {
    let mut end = caret.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = &before[line_start..];
    let rel = line.rfind(['/', '／'])?;
    let slash_pos = line_start + rel;
    if slash_pos > line_start {
        let prev = before[..slash_pos].chars().next_back()?;
        if !matches!(prev, ' ' | '\t' | '\u{3000}') {
            return None;
        }
    }
    let slash_len = before[slash_pos..].chars().next()?.len_utf8();
    let q_start = slash_pos + slash_len;
    let raw_query = &before[q_start..end];
    let mut query = String::with_capacity(raw_query.len());
    for (rel_b, ch) in raw_query.char_indices() {
        let abs_b = q_start + rel_b;
        let in_marked = marked.as_ref().is_some_and(|m| abs_b >= m.start && abs_b < m.end);
        if ch.is_whitespace() {
            if in_marked {
                continue;
            }
            return None;
        }
        if in_marked && ch == '\'' {
            continue;
        }
        query.push(ch);
    }
    if query.chars().count() > 20 {
        return None;
    }
    Some((slash_pos, query))
}

#[cfg(test)]
fn detect_node_slash(text: &str, caret: usize) -> Option<(usize, String)> {
    detect_node_slash_with_marked(text, caret, None)
}

fn filter_node_slash(query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..NODE_SLASH_ITEMS.len()).collect();
    }
    let mut hits: Vec<(u8, usize)> = Vec::new();
    for (i, item) in NODE_SLASH_ITEMS.iter().enumerate() {
        let mut best: Option<u8> = None;
        for &kw in item.keywords {
            let k = kw.to_lowercase();
            let rank = if k == q {
                Some(0)
            } else if k.starts_with(&q) {
                Some(1)
            } else if k.contains(&q) {
                Some(2)
            } else {
                None
            };
            if let Some(r) = rank {
                best = Some(best.map_or(r, |b| b.min(r)));
            }
        }
        if let Some(r) = best {
            hits.push((r, i));
        }
    }
    hits.sort_by_key(|&(r, i)| (r, i));
    hits.into_iter().map(|(_, i)| i).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MoreSubmenu {
    View,
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum StyleTab {
    #[default]
    Node,
    Canvas,
}

struct ContextMenu {
    /// Local position inside the canvas bounds.
    pos: [f32; 2],
    target: ContextTarget,
    submenu: Option<CtxSubmenu>,
}

#[derive(Clone, Copy)]
struct MinimapDrag {
    tf: render::MinimapTransform,
    start_pos: Point<Pixels>,
    start_pan: [f32; 2],
}

pub struct MindMapView {
    pub editor: MindMapEditor,
    pub layout: Rc<Layout>,
    measure: GpuiTextMeasure,
    image_cache: ImageCache,
    pub zoom: f32,
    /// Scene origin in canvas-local pixels (relative to `bounds.origin`).
    pub pan: [f32; 2],
    fitted: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    pan_drag: Option<(MouseButton, [f32; 2], Point<Pixels>)>,
    right_pan: Option<([f32; 2], Point<Pixels>, bool)>,
    marquee: Option<MarqueeState>,
    node_drag: Option<NodeDrag>,
    width_resize: Option<(NodeId, f32, Option<u16>, f32)>,
    table_col_resize: Option<(NodeId, usize, f32, Option<u16>, f32)>,
    table_sel: Option<TableSelection>,
    rel_drag: Option<(String, [f32; 2], [f32; 2])>,
    /// Active drag on a summary curly-brace endpoint handle: `(summary_topic_id, owner_id, is_start_handle, vertical, orig_start, orig_end)`.
    summary_drag: Option<(NodeId, NodeId, bool, bool, usize, usize)>,
    hover_id: Option<NodeId>,
    hover_resize: bool,
    hover_summary_handle: Option<(NodeId, bool, bool)>,
    lightbox_node: Option<NodeId>,
    editing: Option<EditingNode>,
    live_edit_dirty: bool,
    search: Option<SearchBar>,
    note_editor: Option<NoteEditor>,
    link_editor: Option<LinkEditor>,
    tag_editor: Option<TagEditor>,
    context_menu: Option<ContextMenu>,
    linking: Option<(NodeId, [f32; 2])>,
    copied_style: Option<CopiedStyle>,
    text_painter: Option<TextFormatPainter>,
    copied_text_style: Option<EditStyle>,
    inline_bar_pop: Option<InlineBarPop>,
    last_inline_color: (Option<InlineColor>, Option<HighlightColor>),
    /// Active `/` slash command menu while inline-editing a node title.
    node_slash: Option<NodeSlashMenu>,
    /// Slash byte offset explicitly dismissed with `Esc` so it won't immediately reopen.
    dismissed_slash_pos: Option<usize>,
    /// When true, no node is visually selected on canvas (e.g. after clicking/double-clicking blank canvas or pressing Esc).
    selection_cleared: bool,
    more_menu_open: bool,
    more_submenu: Option<MoreSubmenu>,
    style_open: bool,
    style_tab: StyleTab,
    help_open: bool,
    minimap_open: bool,
    minimap_drag: Option<MinimapDrag>,
    minimap_bounds: Rc<Cell<Bounds<Pixels>>>,
    focus_mode: bool,
    tag_hits: TagHitMap,
    drill_root: Option<NodeId>,
    filter_open: bool,
    filter: NodeFilter,
    present: Option<PresentState>,
    camera_anim: Option<CameraAnim>,
    pending_center: Option<NodeId>,
    pending_import: Option<(String, MindMap)>,
    external_read_only: bool,
    standalone_file: bool,
    pub focus: FocusHandle,
}

impl EventEmitter<MindMapEvent> for MindMapView {}

impl MindMapView {
    pub fn new(map: Arc<MindMap>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let measure = GpuiTextMeasure::new(window.text_system().clone());
        let editor = MindMapEditor::new((*map).clone());
        let layout = Rc::new(compute(&editor.map, &measure));
        Self {
            editor,
            layout,
            measure,
            image_cache: render::new_image_cache(),
            zoom: 1.0,
            pan: [0., 0.],
            fitted: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            pan_drag: None,
            right_pan: None,
            marquee: None,
            node_drag: None,
            width_resize: None,
            table_col_resize: None,
            table_sel: None,
            rel_drag: None,
            summary_drag: None,
            hover_id: None,
            hover_resize: false,
            hover_summary_handle: None,
            lightbox_node: None,
            editing: None,
            live_edit_dirty: false,
            search: None,
            note_editor: None,
            link_editor: None,
            tag_editor: None,
            context_menu: None,
            linking: None,
            copied_style: None,
            text_painter: None,
            copied_text_style: None,
            inline_bar_pop: None,
            last_inline_color: (Some(InlineColor::Red), Some(HighlightColor::Yellow)),
            node_slash: None,
            dismissed_slash_pos: None,
            selection_cleared: true,
            more_menu_open: false,
            more_submenu: None,
            style_open: false,
            style_tab: StyleTab::Node,
            help_open: false,
            minimap_open: false,
            minimap_drag: None,
            minimap_bounds: Rc::new(Cell::new(Bounds::default())),
            focus_mode: false,
            tag_hits: render::new_tag_hit_map(),
            drill_root: None,
            filter_open: false,
            filter: NodeFilter::default(),
            present: None,
            camera_anim: None,
            pending_center: None,
            pending_import: None,
            external_read_only: false,
            standalone_file: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn undo_if_not_presenting(&mut self, cx: &mut Context<Self>) {
        if self.present.is_none() { self.do_undo(cx); }
    }

    pub fn redo_if_not_presenting(&mut self, cx: &mut Context<Self>) {
        if self.present.is_none() { self.do_redo(cx); }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ed) = &self.editing {
            let f = ed.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else if let Some(ne) = &self.note_editor {
            let f = ne.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else if let Some(le) = &self.link_editor {
            let f = le.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else if let Some(te) = &self.tag_editor {
            let f = te.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else if let Some(sb) = &self.search {
            let f = sb.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    pub fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    pub fn open_search_external(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.present.is_none() {
            self.open_search(replace, window, cx);
        }
    }

    pub fn is_read_only(&self) -> bool { self.external_read_only || self.editor.is_read_only() }

    pub fn set_standalone_file(&mut self, standalone: bool) {
        self.standalone_file = standalone;
    }

    pub fn set_external_read_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.external_read_only == on { return; }
        self.external_read_only = on;
        if on {
            self.editing = None;
            self.live_edit_dirty = false;
            self.note_editor = None;
            self.link_editor = None;
            self.tag_editor = None;
            self.style_open = false;
            self.context_menu = None;
            self.linking = None;
            self.text_painter = None;
            self.pending_import = None;
            self.node_drag = None;
            self.width_resize = None;
            self.table_col_resize = None;
            self.rel_drag = None;
            self.summary_drag = None;
        }
        cx.notify();
    }

    pub fn history(&self) -> fdl_core::mindmap::MindMapHistory { self.editor.history() }

    pub fn restore_history(&mut self, history: fdl_core::mindmap::MindMapHistory) {
        self.editor.restore_history(history);
    }

    pub fn apply_outline_sync(&mut self, next: MindMap, focus: Option<&str>, cx: &mut Context<Self>) -> bool {
        let changed = self.editor.apply_outline_sync(next, focus);
        self.relayout();
        cx.notify();
        changed
    }

    pub fn mindmap(&self) -> Arc<MindMap> {
        Arc::new(self.editor.map.clone())
    }

    /// Return a snapshot of the mind map including any in-progress inline edit draft
    /// (card WYSIWYG body, node title, table cell, note, summary, boundary, callout, or relationship)
    /// without disturbing the active editor, caret, or undo stack — used by live auto-save & `flush()`.
    pub fn mindmap_with_draft(&self, cx: &App) -> Arc<MindMap> {
        let mut map = self.editor.map.clone();
        if let Some(ed) = &self.editing {
            let txt = ed.field.read(cx).to_markup();
            let trimmed = txt.trim().to_string();
            match &ed.target {
                EditTarget::Node(id) => {
                    if let Some(n) = map.find_mut(id) {
                        n.text = txt;
                    }
                }
                EditTarget::CardBody(id) => {
                    if let Some(n) = map.find_mut(id) {
                        n.note = (!trimmed.is_empty()).then_some(trimmed);
                    }
                }
                EditTarget::TableCell(id, r, c) => {
                    if let Some(tbl) = map.find_mut(id).and_then(|n| n.table.as_mut()) {
                        tbl.set_cell(*r, *c, txt);
                    }
                }
                EditTarget::Summary(id) => {
                    if let Some(n) = map.find_mut(id) {
                        n.summary = Some(trimmed);
                    }
                }
                EditTarget::Boundary(id) => {
                    if let Some(n) = map.find_mut(id) {
                        n.boundary = Some(trimmed);
                    }
                }
                EditTarget::Callout(id) => {
                    if let Some(n) = map.find_mut(id) {
                        n.callout = (!trimmed.is_empty()).then_some(trimmed);
                    }
                }
                EditTarget::Relationship(rid) => {
                    if let Some(r) = map.relationships.iter_mut().find(|r| r.id == *rid) {
                        r.label = (!trimmed.is_empty()).then_some(trimmed);
                    }
                }
            }
        }
        if let Some(ne) = &self.note_editor {
            let txt = ne.field.read(cx).to_markup();
            let trimmed = txt.trim().to_string();
            if let Some(n) = map.find_mut(&ne.id) {
                n.note = (!trimmed.is_empty()).then_some(trimmed);
            }
        }
        Arc::new(map)
    }

    pub fn selected_node_id(&self) -> NodeId {
        self.editor.selected.clone()
    }

    /// Reveal, select, and center the viewport on `id` (defers centering if canvas bounds aren't measured yet).
    pub fn focus_and_center_node(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.editor.map.find(id).is_none() { return; }
        if self.editor.focus_node(id) { self.relayout(); }
        self.selection_cleared = false;
        let b = self.bounds.get();
        if f32::from(b.size.width) > 1. {
            self.fitted = true;
            self.center_on_node(id);
            self.pending_center = None;
        } else {
            self.pending_center = Some(id.to_string());
        }
        cx.notify();
    }

    pub fn busy(&self) -> bool {
        self.editing.is_some()
            || self.note_editor.is_some()
            || self.link_editor.is_some()
            || self.tag_editor.is_some()
            || self.pan_drag.is_some()
            || self.node_drag.as_ref().is_some_and(|d| d.active)
    }

    #[allow(dead_code)]
    pub fn reload(&mut self, map: &MindMap, cx: &mut Context<Self>) {
        self.editing = None;
        self.note_editor = None;
        self.link_editor = None;
        self.tag_editor = None;
        self.node_drag = None;
        self.context_menu = None;
        self.editor.reload(map.clone());
        self.relayout();
        cx.notify();
    }

    pub fn finish_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.tag_editor.is_some() { self.close_tag_editor(window, cx); }
    }

    fn clear_canvas_selection(&mut self) {
        self.selection_cleared = true;
        self.editor.multi_selected.clear();
    }

    fn close_dropdowns(&mut self) {
        self.context_menu = None;
        self.more_menu_open = false;
        self.more_submenu = None;
        self.inline_bar_pop = None;
        self.node_slash = None;
        self.dismissed_slash_pos = None;
    }

    fn relayout(&mut self) {
        self.live_edit_dirty = false;
        if let Some(dr) = &self.drill_root && self.editor.map.find(dr).is_none() {
            self.drill_root = None;
        }
        self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
        // If hiding completed tasks hid the currently selected node, snap selection to nearest visible ancestor/root
        if self.editor.map.hide_completed && self.layout.node(&self.editor.selected).is_none() {
            let path = self.editor.map.ancestor_path(&self.editor.selected);
            let fallback = path.into_iter().rev()
                .find(|id| self.layout.node(id).is_some())
                .unwrap_or_else(|| self.editor.map.root.id.clone());
            self.editor.select(&fallback);
        }
    }

    fn relayout_live_edit(&mut self, node_id: &str, live_text: &str) {
        if let Some(old) = self.layout.node(node_id)
            && let Some((nw, nh)) = measure_plain_node_size(
                &self.editor.map,
                node_id,
                old.depth,
                live_text,
                old.todo_progress.is_some(),
                old.number_w,
                &self.measure,
            )
            && (nw - old.w).abs() < 0.5
            && (nh - old.h).abs() < 0.5
        {
            return;
        }
        let prev = self.editor.map.find_mut(node_id).map(|n| std::mem::replace(&mut n.text, live_text.to_string()));
        self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
        self.live_edit_dirty = true;
        if let Some(orig) = prev && let Some(n) = self.editor.map.find_mut(node_id) {
            n.text = orig;
        }
    }

    fn relayout_live_target(&mut self, target: &EditTarget, live_text: &str) {
        match target {
            EditTarget::Node(id) => self.relayout_live_edit(id, live_text),
            EditTarget::CardBody(id) => {
                self.live_edit_dirty = true;
                let prev = self.editor.map.find_mut(id).map(|n| {
                    let old_note = std::mem::replace(&mut n.note, (!live_text.is_empty()).then(|| live_text.to_string()));
                    let old_collapsed = std::mem::replace(&mut n.card_collapsed, false);
                    (old_note, old_collapsed)
                });
                self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
                if let Some((old_note, old_collapsed)) = prev && let Some(n) = self.editor.map.find_mut(id) {
                    n.note = old_note;
                    n.card_collapsed = old_collapsed;
                }
            }
            EditTarget::TableCell(id, r, c) => {
                self.live_edit_dirty = true;
                let prev = self.editor.map.find_mut(id)
                    .and_then(|n| n.table.as_mut())
                    .and_then(|t| t.rows.get(*r).and_then(|row| row.get(*c)).map(|cell| cell.text.clone()));
                if let Some(t) = self.editor.map.find_mut(id).and_then(|n| n.table.as_mut()) {
                    t.set_cell(*r, *c, live_text.to_string());
                }
                self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
                if let Some(orig) = prev && let Some(t) = self.editor.map.find_mut(id).and_then(|n| n.table.as_mut()) {
                    t.set_cell(*r, *c, orig);
                }
            }
            EditTarget::Summary(id) => {
                self.live_edit_dirty = true;
                let next = Some(if live_text.is_empty() { " ".into() } else { live_text.to_string() });
                let prev = self.editor.map.find_mut(id).map(|n| std::mem::replace(&mut n.summary, next));
                self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
                if let Some(orig) = prev && let Some(n) = self.editor.map.find_mut(id) {
                    n.summary = orig;
                }
            }
            EditTarget::Boundary(id) => {
                self.live_edit_dirty = true;
                let prev = self.editor.map.find_mut(id).and_then(|n| n.boundary.replace(live_text.to_string()));
                self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
                if let Some(n) = self.editor.map.find_mut(id) {
                    n.boundary = prev;
                }
            }
            EditTarget::Callout(id) => {
                self.live_edit_dirty = true;
                let next = Some(if live_text.is_empty() { " ".into() } else { live_text.to_string() });
                let prev = self.editor.map.find_mut(id).map(|n| std::mem::replace(&mut n.callout, next));
                self.layout = Rc::new(compute_from(&self.editor.map, self.drill_root.as_deref(), &self.measure));
                if let Some(orig) = prev && let Some(n) = self.editor.map.find_mut(id) {
                    n.callout = orig;
                }
            }
            EditTarget::Relationship(_) => {}
        }
    }

    fn view(&self) -> View {
        let b = self.bounds.get();
        View {
            zoom: self.zoom,
            origin: point(b.origin.x + px(self.pan[0]), b.origin.y + px(self.pan[1])),
        }
    }

    fn fit_to_view(&mut self) {
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return; }
        let [min_x, min_y, max_x, max_y] = self.layout.bounds;
        let sw = (max_x - min_x).max(1.);
        let sh = (max_y - min_y).max(1.);
        let pad_x = 84.;
        let pad_top = 56.;
        let pad_bottom = 64.;
        let avail_w = (bw - pad_x * 2.).max(100.);
        let avail_h = (bh - pad_top - pad_bottom).max(100.);
        self.zoom = (avail_w / sw).min(avail_h / sh).clamp(0.04, 1.15);
        let cx_scene = (min_x + max_x) * 0.5;
        let cy_scene = (min_y + max_y) * 0.5;
        self.pan = [
            bw * 0.5 - cx_scene * self.zoom,
            (pad_top + avail_h * 0.5) - cy_scene * self.zoom,
        ];
        self.fitted = true;
    }

    fn center_on_node(&mut self, id: &str) {
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return; }
        let Some(n) = self.layout.node(id) else { return };
        self.pan = [bw * 0.5 - n.cx() * self.zoom, bh * 0.5 - n.cy() * self.zoom];
    }

    fn ensure_selected_visible(&mut self) {
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return; }
        let Some(n) = self.layout.node(&self.editor.selected) else { return };
        let margin = 80.;
        let sx1 = self.pan[0] + n.x * self.zoom;
        let sy1 = self.pan[1] + n.y * self.zoom;
        let sx2 = self.pan[0] + n.right() * self.zoom;
        let sy2 = self.pan[1] + n.bottom() * self.zoom;
        if sx1 < margin { self.pan[0] += margin - sx1; }
        else if sx2 > bw - margin { self.pan[0] -= sx2 - (bw - margin); }
        if sy1 < margin + 40. { self.pan[1] += (margin + 40.) - sy1; }
        else if sy2 > bh - margin { self.pan[1] -= sy2 - (bh - margin); }
    }

    fn zoom_at(&mut self, factor: f32, anchor: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let local = anchor.map(|p| [f32::from(p.x - b.origin.x), f32::from(p.y - b.origin.y)])
            .unwrap_or([f32::from(b.size.width) * 0.5, f32::from(b.size.height) * 0.5]);
        let old_zoom = self.zoom;
        let new_zoom = (old_zoom * factor).clamp(0.04, 3.0);
        if (new_zoom - old_zoom).abs() < 1e-4 { return; }
        let ratio = new_zoom / old_zoom;
        self.pan[0] = local[0] - (local[0] - self.pan[0]) * ratio;
        self.pan[1] = local[1] - (local[1] - self.pan[1]) * ratio;
        self.zoom = new_zoom;
        self.sync_editing_font_scale(cx);
    }

    fn sync_editing_font_scale(&self, cx: &mut Context<Self>) {
        let Some(ed) = &self.editing else { return };
        let zoom = self.zoom;
        let (fs, lh) = match &ed.target {
            EditTarget::Node(id) => {
                let depth = self.layout.node(id).map(|n| n.depth).unwrap_or_else(|| self.editor.map.depth_of(id).unwrap_or(1));
                let met = node_metrics(depth);
                let is_card = self.editor.map.find(id).is_some_and(|n| n.shape == Some(NodeShape::Card));
                let scale = self.editor.map.find(id).and_then(|n| n.font_size).unwrap_or_default().scale();
                let f = (if is_card { met.font_size + 2.0 } else { met.font_size }) * scale;
                (f, (f * LINE_HEIGHT_RATIO).ceil())
            }
            EditTarget::CardBody(_) => (CARD_BODY_FONT_SIZE, (CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil()),
            EditTarget::TableCell(_, _, _) => (TABLE_FONT_SIZE, (TABLE_FONT_SIZE * LINE_HEIGHT_RATIO).ceil()),
            EditTarget::Summary(_) => (12., 16.),
            EditTarget::Boundary(_) | EditTarget::Callout(_) | EditTarget::Relationship(_) => (11.5, 16.),
        };
        ed.field.update(cx, |f, cx| {
            f.size = (fs * zoom).max(4.5);
            f.line_height = (lh * zoom).max(6.5);
            cx.notify();
        });
    }

    fn emit_changed(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.relayout();
        self.ensure_selected_visible();
        cx.emit(MindMapEvent::Changed);
        cx.notify();
    }

    /// Relayout & persist without yanking the camera back to `self.editor.selected`
    /// (used for direct pointer edits like dragging relationships, summaries, floating topics, or resizing).
    fn emit_changed_preserving_view(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.relayout();
        cx.emit(MindMapEvent::Changed);
        cx.notify();
    }

    fn sync_editing_painter_cursor(&self, cx: &mut Context<Self>) {
        let active = self.text_painter.is_some();
        if let Some(ed) = &self.editing {
            ed.field.update(cx, |f, cx| {
                if f.painter_active != active {
                    f.painter_active = active;
                    cx.notify();
                }
            });
        }
    }

    fn arm_text_painter(&mut self, style: EditStyle, locked: bool, cx: &mut Context<Self>) {
        self.copied_text_style = Some(style);
        self.text_painter = Some(TextFormatPainter { style, locked });
        self.sync_editing_painter_cursor(cx);
        cx.notify();
    }

    fn exit_text_painter(&mut self, cx: &mut Context<Self>) {
        if self.text_painter.take().is_some() {
            self.sync_editing_painter_cursor(cx);
            cx.notify();
        }
    }

    fn handle_rich_selection_finished(
        &mut self,
        field: &Entity<RichTextField>,
        target: &EditTarget,
        cx: &mut Context<Self>,
    ) {
        let Some(tp) = self.text_painter else { return };
        let applied = field.update(cx, |f, cx| f.apply_edit_style(tp.style, cx));
        if applied {
            let txt = field.read(cx).to_markup();
            self.relayout_live_target(target, &txt);
            if let Some(ed) = &mut self.editing {
                ed.suppress_format_bar = true;
            }
            if !tp.locked {
                self.text_painter = None;
                self.sync_editing_painter_cursor(cx);
            }
            cx.emit(MindMapEvent::Changed);
            cx.notify();
        }
    }

    fn apply_text_painter_to_selected_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tp) = self.text_painter else { return };
        if let Some(ed) = &self.editing {
            let field = ed.field.clone();
            let target = ed.target.clone();
            let applied = field.update(cx, |f, cx| {
                f.select_all_text(cx);
                f.apply_edit_style(tp.style, cx)
            });
            if applied {
                let txt = field.read(cx).to_markup();
                self.relayout_live_target(&target, &txt);
                if let Some(ed) = &mut self.editing {
                    ed.suppress_format_bar = true;
                }
                cx.emit(MindMapEvent::Changed);
            }
            let fh = field.read(cx).focus_handle(cx);
            window.focus(&fh, cx);
        } else {
            let ids = self.editor.selected_ids();
            let mut changed = false;
            for nid in ids {
                if let Some(raw) = self.editor.map.find(&nid).map(|n| n.text.clone()) {
                    let painted = apply_edit_style_all(&raw, tp.style);
                    if painted != raw && self.editor.set_text(&nid, painted) {
                        changed = true;
                    }
                }
            }
            if changed {
                self.emit_changed_preserving_view(cx);
            }
        }
        if !tp.locked {
            self.text_painter = None;
            self.sync_editing_painter_cursor(cx);
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- inline editing

    fn begin_edit(&mut self, id: &str, select_all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        self.tag_editor = None;
        if self.editing.as_ref().is_some_and(|e| e.target == EditTarget::Node(id.to_string())) { return; }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        self.selection_cleared = false;
        self.ensure_selected_visible();
        let Some(node) = self.editor.map.find(id) else { return };
        let depth = self.layout.node(id).map(|n| n.depth).unwrap_or_else(|| self.editor.map.depth_of(id).unwrap_or(1));
        let met = node_metrics(depth);
        let base_fs = if node.shape == Some(NodeShape::Card) { met.font_size + 2.0 } else { met.font_size };
        let font_size = base_fs * node.font_size.unwrap_or_default().scale();
        let original = node.text.clone();
        let zoom = self.zoom;
        let text_color = node.text_color.as_deref()
            .and_then(render::resolve_text_color)
            .unwrap_or_else(|| {
                if depth == 0 && node.fill_color.is_none() {
                    if node.color.is_some() { rgb(0xffffff).into() } else { design::color::primary_foreground() }
                } else {
                    design::color::foreground()
                }
            });

        let painter_active = self.text_painter.is_some();
        let field = cx.new(|cx| {
            let mut f = RichTextField::new("", cx);
            f.shift_newline = true;
            f.wrap = true;
            f.tab_events = true;
            f.painter_active = painter_active;
            f.font = Some(crate::theme::DOC_UI_FONT);
            f.size = (font_size * zoom).max(4.5);
            f.line_height = ((font_size * LINE_HEIGHT_RATIO).ceil() * zoom).max(6.5);
            f.color = text_color;
            f.set_markup(&original, cx);
            if select_all {
                f.select_all_text(cx);
            } else {
                let len = f.text.len();
                f.select_range(len..len, cx);
            }
            f
        });
        let edit_id = id.to_string();
        let sub_target = EditTarget::Node(id.to_string());
        let mut had_numbering_prefix = parse_numbering_trigger(&field.read(cx).text).is_some();
        let sub = cx.subscribe_in(&field, window, move |me, field, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit => {
                if let Some(menu) = &me.node_slash
                    && let Some(&idx) = menu.items.get(menu.selected)
                {
                    let kind = NODE_SLASH_ITEMS[idx].kind;
                    me.execute_node_slash(kind, window, cx);
                } else {
                    me.commit_edit(true, window, cx);
                }
            }
            RichFieldEvent::Tab => {
                if let Some(menu) = &me.node_slash
                    && let Some(&idx) = menu.items.get(menu.selected)
                {
                    let kind = NODE_SLASH_ITEMS[idx].kind;
                    me.execute_node_slash(kind, window, cx);
                } else {
                    me.do_add_child(window, cx);
                }
            }
            RichFieldEvent::ShiftTab => me.do_insert_parent(window, cx),
            RichFieldEvent::Up => {
                if let Some(menu) = &mut me.node_slash && !menu.items.is_empty() {
                    let len = menu.items.len();
                    menu.selected = (menu.selected + len - 1) % len;
                    cx.notify();
                }
            }
            RichFieldEvent::Down => {
                if let Some(menu) = &mut me.node_slash && !menu.items.is_empty() {
                    let len = menu.items.len();
                    menu.selected = (menu.selected + 1) % len;
                    cx.notify();
                }
            }
            RichFieldEvent::Cancel => {
                if let Some(menu) = me.node_slash.take() {
                    me.dismissed_slash_pos = Some(menu.slash_pos);
                    field.update(cx, |f, _| f.nav_events = false);
                    cx.notify();
                } else if me.inline_bar_pop.is_some() {
                    me.inline_bar_pop = None;
                    cx.notify();
                } else if me.text_painter.is_some() {
                    me.exit_text_painter(cx);
                } else {
                    me.commit_edit(false, window, cx);
                }
            }
            RichFieldEvent::SelectionFinished => me.handle_rich_selection_finished(field, &sub_target, cx),
            RichFieldEvent::Changed => {
                // Auto-trigger structured node numbering when typing "1. ", "1.1 ", "1.1.1 ", "1.1.1.1 ", "a. ", "一. ", "A. " at start
                // (guard against stripping a historical prefix when the user is only editing the end of existing text)
                let cur_has_prefix = parse_numbering_trigger(&field.read(cx).text).is_some();
                let trigger = if !me.editor.map.is_root(&edit_id)
                    && !me.editor.map.is_floating_root(&edit_id)
                    && !me.editor.map.is_summary_root(&edit_id)
                {
                    let f = field.read(cx);
                    let sel = f.selection();
                    if !f.has_marked_text() && sel.start == sel.end && sel.start > 0 {
                        parse_numbering_trigger(&f.text)
                            .filter(|t| sel.start == t.prefix_len || (!had_numbering_prefix && sel.start >= t.prefix_len))
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(trig) = trigger
                    && me.editor.trigger_node_numbering(&edit_id, &trig)
                {
                    field.update(cx, |f, cx| f.strip_leading_bytes(trig.prefix_len, cx));
                    had_numbering_prefix = false;
                } else {
                    had_numbering_prefix = cur_has_prefix;
                }
                me.sync_node_slash(field, cx);
                let txt = field.read(cx).to_markup();
                me.relayout_live_edit(&edit_id, &txt);
                me.ensure_selected_visible();
                cx.emit(MindMapEvent::Changed);
                cx.notify();
            }
            RichFieldEvent::BackspaceAtStart => {
                let restored = if me.layout.node(&edit_id).is_some_and(|n| n.number.is_some()) {
                    me.editor.set_node_numbering_mode(&edit_id, NodeNumberingMode::Off)
                } else if me.editor.clear_todo(&edit_id) {
                    true
                } else if me.editor.map.find(&edit_id).is_some_and(|n| {
                    n.shape == Some(NodeShape::Card)
                        && n.note.as_deref().is_none_or(|s| s.trim().is_empty())
                }) {
                    me.editor.set_node_shape(&edit_id, None)
                } else if me.editor.map.find(&edit_id).and_then(|n| n.table.as_ref()).is_some_and(|t| is_empty_or_default_table(t, None)) {
                    me.editor.set_node_table(&edit_id, None)
                } else {
                    false
                };
                if restored {
                    let txt = field.read(cx).to_markup();
                    me.relayout_live_edit(&edit_id, &txt);
                    cx.emit(MindMapEvent::Changed);
                    cx.notify();
                }
            }
        });
        let obs = cx.observe(&field, |me, f, cx| {
            if let Some(ed) = &mut me.editing {
                ed.suppress_format_bar = false;
            }
            me.sync_node_slash(&f, cx);
            cx.notify();
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.editing = Some(EditingNode {
            target: EditTarget::Node(id.to_string()),
            field,
            _sub: sub,
            _obs: Some(obs),
            suppress_format_bar: select_all,
        });
        self.relayout_live_edit(id, &original);
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn begin_edit_table_cell(&mut self, node_id: &str, row: usize, col: usize, select_all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.begin_edit_table_cell_inner(node_id, row, col, None, select_all, window, cx);
    }

    fn begin_edit_table_cell_inner(
        &mut self,
        node_id: &str,
        row: usize,
        col: usize,
        initial_override: Option<String>,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        let Some((or, oc, original, align, has_custom_bg)) = self.editor.map.find(node_id).and_then(|n| n.table.as_ref()).and_then(|tbl| {
            if row >= tbl.nrows() || col >= tbl.ncols() { return None; }
            let (or, oc) = tbl.origin(row, col);
            let align = match tbl.align_of(oc) {
                TableAlign::Left => fdl_core::model::Align::Left,
                TableAlign::Center => fdl_core::model::Align::Center,
                TableAlign::Right => fdl_core::model::Align::Right,
            };
            let has_custom_bg = tbl.cell_ref(or, oc).is_some_and(|c| c.bg.is_some());
            Some((or, oc, tbl.cell(or, oc).to_string(), align, has_custom_bg))
        }) else {
            return;
        };
        if initial_override.is_none()
            && self.editing.as_ref().is_some_and(|e| e.target == EditTarget::TableCell(node_id.to_string(), or, oc))
        {
            return;
        }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        self.table_sel = None;
        self.editor.select(node_id);
        let initial = initial_override.unwrap_or(original);
        let depth = self.layout.node(node_id).map(|n| n.depth).unwrap_or_else(|| self.editor.map.depth_of(node_id).unwrap_or(1));
        let zoom = self.zoom;
        let text_color = if depth == 0 && !has_custom_bg { design::color::primary_foreground() } else { design::color::foreground() };
        let painter_active = self.text_painter.is_some();
        let field = cx.new(|cx| {
            let mut f = RichTextField::new("", cx);
            f.shift_newline = true;
            f.wrap = true;
            f.painter_active = painter_active;
            f.tab_events = true;
            f.align = align;
            f.font = Some(crate::theme::DOC_UI_FONT);
            f.size = (TABLE_FONT_SIZE * zoom).max(4.5);
            f.line_height = ((TABLE_FONT_SIZE * LINE_HEIGHT_RATIO).ceil() * zoom).max(6.5);
            f.color = text_color;
            f.set_markup(&initial, cx);
            if select_all {
                f.select_all_text(cx);
            } else {
                let len = f.text.len();
                f.select_range(len..len, cx);
            }
            f
        });
        let target = EditTarget::TableCell(node_id.to_string(), or, oc);
        let sub_target = target.clone();
        let nid = node_id.to_string();
        let sub = cx.subscribe_in(&field, window, move |me, field, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit => {
                me.commit_edit(true, window, cx);
                let below = me.editor.map.find(&nid).and_then(|n| n.table.as_ref()).and_then(|t| t.cell_below(or, oc));
                if let Some((nr, nc)) = below {
                    me.begin_edit_table_cell(&nid, nr, nc, false, window, cx);
                }
            }
            RichFieldEvent::Tab => {
                me.commit_edit(true, window, cx);
                let next = me.editor.map.find(&nid).and_then(|n| n.table.as_ref()).and_then(|t| t.next_cell(or, oc));
                if let Some((nr, nc)) = next {
                    me.begin_edit_table_cell(&nid, nr, nc, true, window, cx);
                } else {
                    let last_r = me.editor.map.find(&nid).and_then(|n| n.table.as_ref()).map(|t| t.nrows().saturating_sub(1)).unwrap_or(0);
                    if me.editor.add_table_row(&nid, Some(last_r)) {
                        me.emit_changed(cx);
                        me.begin_edit_table_cell(&nid, last_r + 1, 0, false, window, cx);
                    }
                }
            }
            RichFieldEvent::ShiftTab => {
                me.commit_edit(true, window, cx);
                let prev = me.editor.map.find(&nid).and_then(|n| n.table.as_ref()).and_then(|t| t.prev_cell(or, oc));
                if let Some((pr, pc)) = prev {
                    me.begin_edit_table_cell(&nid, pr, pc, true, window, cx);
                }
            }
            RichFieldEvent::Cancel => {
                if me.inline_bar_pop.is_some() {
                    me.inline_bar_pop = None;
                    cx.notify();
                } else if me.text_painter.is_some() {
                    me.exit_text_painter(cx);
                } else {
                    me.commit_edit(false, window, cx);
                }
            }
            RichFieldEvent::SelectionFinished => me.handle_rich_selection_finished(field, &sub_target, cx),
            RichFieldEvent::Changed => {
                let txt = field.read(cx).to_markup();
                me.relayout_live_target(&sub_target, &txt);
                me.ensure_selected_visible();
                cx.emit(MindMapEvent::Changed);
                cx.notify();
            }
            RichFieldEvent::BackspaceAtStart => {
                if or == 0
                    && oc == 0
                    && field.read(cx).text.trim().is_empty()
                    && me.editor.map.find(&nid).and_then(|n| n.table.as_ref()).is_some_and(|t| is_empty_or_default_table(t, Some("")))
                {
                    me.editing = None;
                    me.inline_bar_pop = None;
                    if me.editor.set_node_table(&nid, None) {
                        me.emit_changed_preserving_view(cx);
                    }
                    me.begin_edit(&nid, false, window, cx);
                }
            }
            RichFieldEvent::Up | RichFieldEvent::Down => {}
        });
        let obs = cx.observe(&field, |me, _, cx| {
            if let Some(ed) = &mut me.editing {
                ed.suppress_format_bar = false;
            }
            cx.notify();
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.editing = Some(EditingNode {
            target: target.clone(),
            field,
            _sub: sub,
            _obs: Some(obs),
            suppress_format_bar: select_all,
        });
        self.relayout_live_target(&target, &initial);
        self.ensure_selected_visible();
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn do_insert_or_edit_table(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let has_tbl = self.editor.map.find(id).is_some_and(|n| n.table.is_some());
        if !has_tbl {
            if !self.editor.insert_default_table(id, 3, 3) { return; }
            self.emit_changed(cx);
        }
        self.begin_edit_table_cell(id, 0, 0, true, window, cx);
    }

    fn begin_edit_summary(&mut self, node_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let original = self.editor.map.find(node_id).and_then(|n| n.summary.clone()).unwrap_or_else(|| tr("概要", "Summary").to_string());
        let zoom = self.zoom;
        let field = cx.new(|cx| {
            let mut f = RichTextField::new("", cx);
            f.font = Some(crate::theme::DOC_UI_FONT);
            f.size = (12. * zoom).max(4.5);
            f.line_height = (16. * zoom).max(6.5);
            f.color = design::color::foreground();
            f.set_markup(&original, cx);
            f.select_all_text(cx);
            f
        });
        let target = EditTarget::Summary(node_id.to_string());
        let sub_target = target.clone();
        let sub = cx.subscribe_in(&field, window, move |me, field, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit => me.commit_edit(true, window, cx),
            RichFieldEvent::Cancel => {
                if me.text_painter.is_some() { me.exit_text_painter(cx); } else { me.commit_edit(false, window, cx); }
            }
            RichFieldEvent::SelectionFinished => me.handle_rich_selection_finished(field, &sub_target, cx),
            RichFieldEvent::Changed => {
                let txt = field.read(cx).to_markup();
                me.relayout_live_target(&sub_target, &txt);
                cx.notify();
            }
            _ => {}
        });
        let obs = cx.observe(&field, |me, _, cx| {
            if let Some(ed) = &mut me.editing { ed.suppress_format_bar = false; }
            cx.notify();
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.editing = Some(EditingNode { target, field, _sub: sub, _obs: Some(obs), suppress_format_bar: true });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn begin_edit_boundary(&mut self, node_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let original = self.editor.map.find(node_id).and_then(|n| n.boundary.clone()).unwrap_or_default();
        let zoom = self.zoom;
        let field = cx.new(|cx| {
            let mut f = RichTextField::new(tr("外框标题…", "Boundary title…"), cx);
            f.font = Some(crate::theme::DOC_UI_FONT);
            f.size = (11.5 * zoom).max(4.5);
            f.line_height = (16. * zoom).max(6.5);
            f.color = design::color::foreground();
            f.set_markup(&original, cx);
            f.select_all_text(cx);
            f
        });
        let target = EditTarget::Boundary(node_id.to_string());
        let sub_target = target.clone();
        let sub = cx.subscribe_in(&field, window, move |me, field, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit => me.commit_edit(true, window, cx),
            RichFieldEvent::Cancel => {
                if me.text_painter.is_some() { me.exit_text_painter(cx); } else { me.commit_edit(false, window, cx); }
            }
            RichFieldEvent::SelectionFinished => me.handle_rich_selection_finished(field, &sub_target, cx),
            RichFieldEvent::Changed => {
                let txt = field.read(cx).to_markup();
                me.relayout_live_target(&sub_target, &txt);
                cx.notify();
            }
            _ => {}
        });
        let obs = cx.observe(&field, |me, _, cx| {
            if let Some(ed) = &mut me.editing { ed.suppress_format_bar = false; }
            cx.notify();
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.editing = Some(EditingNode { target, field, _sub: sub, _obs: Some(obs), suppress_format_bar: true });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn begin_edit_callout(&mut self, node_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let original = self.editor.map.find(node_id).and_then(|n| n.callout.clone()).unwrap_or_else(|| tr("气泡标注", "Callout").to_string());
        let zoom = self.zoom;
        let field = cx.new(|cx| {
            let mut f = RichTextField::new(tr("输入标注…", "Callout…"), cx);
            f.font = Some(crate::theme::DOC_UI_FONT);
            f.size = (11.5 * zoom).max(4.5);
            f.line_height = (16. * zoom).max(6.5);
            f.color = design::color::foreground();
            f.set_markup(&original, cx);
            f.select_all_text(cx);
            f
        });
        let target = EditTarget::Callout(node_id.to_string());
        let sub_target = target.clone();
        let sub = cx.subscribe_in(&field, window, move |me, field, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit => me.commit_edit(true, window, cx),
            RichFieldEvent::Cancel => {
                if me.text_painter.is_some() { me.exit_text_painter(cx); } else { me.commit_edit(false, window, cx); }
            }
            RichFieldEvent::SelectionFinished => me.handle_rich_selection_finished(field, &sub_target, cx),
            RichFieldEvent::Changed => {
                let txt = field.read(cx).to_markup();
                me.relayout_live_target(&sub_target, &txt);
                cx.notify();
            }
            _ => {}
        });
        let obs = cx.observe(&field, |me, _, cx| {
            if let Some(ed) = &mut me.editing { ed.suppress_format_bar = false; }
            cx.notify();
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.editing = Some(EditingNode { target, field, _sub: sub, _obs: Some(obs), suppress_format_bar: true });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn begin_edit_relationship(&mut self, rel_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let original = self.editor.map.relationships.iter().find(|r| r.id == rel_id).and_then(|r| r.label.clone()).unwrap_or_default();
        let zoom = self.zoom;
        let field = cx.new(|cx| {
            let mut f = RichTextField::new(tr("联系说明…", "Label…"), cx);
            f.size = (11.5 * zoom).max(10.);
            f.line_height = (16. * zoom).max(14.);
            f.color = design::color::foreground();
            f.set_markup(&original, cx);
            f.select_all_text(cx);
            f
        });
        let target = EditTarget::Relationship(rel_id.to_string());
        let sub_target = target.clone();
        let sub = cx.subscribe_in(&field, window, move |me, field, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit => me.commit_edit(true, window, cx),
            RichFieldEvent::Cancel => {
                if me.text_painter.is_some() { me.exit_text_painter(cx); } else { me.commit_edit(false, window, cx); }
            }
            RichFieldEvent::SelectionFinished => me.handle_rich_selection_finished(field, &sub_target, cx),
            RichFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        let obs = cx.observe(&field, |me, _, cx| {
            if let Some(ed) = &mut me.editing { ed.suppress_format_bar = false; }
            cx.notify();
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.editing = Some(EditingNode { target, field, _sub: sub, _obs: Some(obs), suppress_format_bar: true });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn sync_node_slash(&mut self, field: &Entity<RichTextField>, cx: &mut Context<Self>) {
        if !self.editing.as_ref().is_some_and(|e| matches!(e.target, EditTarget::Node(_))) {
            self.node_slash = None;
            self.dismissed_slash_pos = None;
            field.update(cx, |f, _| f.nav_events = false);
            return;
        }
        let (sel, detected) = {
            let f = field.read(cx);
            let sel = f.selection();
            let det = if sel.start == sel.end {
                detect_node_slash_with_marked(&f.text, sel.start, f.marked_range())
            } else {
                None
            };
            (sel, det)
        };
        if sel.start != sel.end {
            self.node_slash = None;
            field.update(cx, |f, _| f.nav_events = false);
            return;
        }
        let Some((slash_pos, query)) = detected else {
            self.node_slash = None;
            self.dismissed_slash_pos = None;
            field.update(cx, |f, _| f.nav_events = false);
            return;
        };
        if self.dismissed_slash_pos == Some(slash_pos) {
            self.node_slash = None;
            field.update(cx, |f, _| f.nav_events = false);
            return;
        }
        let items = filter_node_slash(&query);
        if items.is_empty() {
            self.node_slash = None;
            field.update(cx, |f, _| f.nav_events = false);
            return;
        }
        let selected = match &self.node_slash {
            Some(prev) if prev.slash_pos == slash_pos && prev.query == query => {
                prev.selected.min(items.len().saturating_sub(1))
            }
            _ => 0,
        };
        self.node_slash = Some(NodeSlashMenu {
            slash_pos,
            end_pos: sel.start,
            query,
            items,
            selected,
        });
        field.update(cx, |f, _| f.nav_events = true);
    }

    fn execute_node_slash(&mut self, kind: NodeSlashKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.node_slash.take() else { return };
        self.dismissed_slash_pos = None;
        let Some((node_id, field)) = self.editing.as_ref().and_then(|ed| match &ed.target {
            EditTarget::Node(id) => Some((id.clone(), ed.field.clone())),
            _ => None,
        }) else {
            return;
        };
        // Strip the `/query` token (and a single dangling separator space before it if at end of line/text)
        let (remove_start, remove_end) = {
            let txt = &field.read(cx).text;
            let end = menu.end_pos.min(txt.len());
            let mut start = menu.slash_pos.min(end);
            let at_line_end = end == txt.len() || txt[end..].starts_with('\n');
            if at_line_end && start > 0
                && let Some(prev_ch) = txt[..start].chars().next_back()
                && matches!(prev_ch, ' ' | '\t' | '\u{3000}')
            {
                start -= prev_ch.len_utf8();
            }
            (start, end)
        };
        field.update(cx, |f, cx| {
            f.nav_events = false;
            f.remove_byte_range(remove_start..remove_end, cx);
        });
        let txt = field.read(cx).to_markup();
        self.relayout_live_edit(&node_id, &txt);
        match kind {
            NodeSlashKind::Todo => {
                if self.editor.map.find(&node_id).is_some_and(|n| n.todo.is_none())
                    && self.editor.cycle_todo(&node_id)
                {
                    let live = field.read(cx).to_markup();
                    self.relayout_live_edit(&node_id, &live);
                    cx.emit(MindMapEvent::Changed);
                }
                let fh = field.read(cx).focus_handle(cx);
                window.focus(&fh, cx);
                cx.notify();
            }
            NodeSlashKind::Note => {
                self.commit_edit(true, window, cx);
                self.open_note(&node_id, window, cx);
            }
            NodeSlashKind::Table => {
                self.commit_edit(true, window, cx);
                self.do_insert_or_edit_table(&node_id, window, cx);
            }
            NodeSlashKind::Image => {
                self.commit_edit(true, window, cx);
                self.editor.select(&node_id);
                self.do_pick_image(cx);
            }
            NodeSlashKind::Link => {
                self.commit_edit(true, window, cx);
                self.open_link_editor(&node_id, window, cx);
            }
        }
    }

    fn commit_edit(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.inline_bar_pop = None;
        self.node_slash = None;
        self.dismissed_slash_pos = None;
        let Some(ed) = self.editing.take() else { return };
        if save {
            let text = ed.field.read(cx).to_markup().trim_end_matches('\n').to_string();
            let preserve_view = matches!(
                ed.target,
                EditTarget::Summary(_) | EditTarget::Boundary(_) | EditTarget::Callout(_) | EditTarget::Relationship(_)
            );
            let changed = match ed.target {
                EditTarget::Node(id) => self.editor.set_text(&id, text),
                EditTarget::CardBody(id) => {
                    let val = if text.trim().is_empty() { None } else { Some(text) };
                    self.editor.set_note(&id, val)
                }
                EditTarget::TableCell(id, r, c) => self.editor.set_table_cell(&id, r, c, text),
                EditTarget::Summary(id) => {
                    let val = if text.trim().is_empty() { None } else { Some(text) };
                    self.editor.set_summary(&id, val)
                }
                EditTarget::Boundary(id) => self.editor.set_boundary_label(&id, Some(text)),
                EditTarget::Callout(id) => {
                    let val = if text.trim().is_empty() { None } else { Some(text) };
                    self.editor.set_callout(&id, val)
                }
                EditTarget::Relationship(rid) => {
                    let val = if text.trim().is_empty() { None } else { Some(text) };
                    self.editor.set_relationship_label(&rid, val)
                }
            };
            if changed {
                if preserve_view { self.emit_changed_preserving_view(cx); } else { self.emit_changed(cx); }
            } else if self.live_edit_dirty {
                self.relayout();
            }
        } else if self.live_edit_dirty {
            self.relayout();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------- note & link popovers

    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.tag_editor.is_some() { self.close_tag_editor(window, cx); }
        if self.note_editor.as_ref().is_some_and(|n| n.id == id) { return; }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        let existing = self.editor.map.find(id).and_then(|n| n.note.clone()).unwrap_or_default();
        let field = cx.new(|cx| {
            let mut f = RichTextField::new(tr("输入节点备注…", "Write a note…"), cx);
            f.multiline = true;
            f.wrap = true;
            f.size = 13.;
            f.line_height = 19.;
            f.color = design::color::foreground();
            f.set_markup(&existing, cx);
            let len = f.text.len();
            f.select_range(len..len, cx);
            f
        });
        let sub = cx.subscribe_in(&field, window, |me, _, ev: &RichFieldEvent, window, cx| match ev {
            RichFieldEvent::Submit | RichFieldEvent::Cancel => me.commit_note(true, window, cx),
            RichFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.note_editor = Some(NoteEditor { id: id.to_string(), field, _sub: sub });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn commit_note(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ne) = self.note_editor.take() else { return };
        if save {
            let text = ne.field.read(cx).to_markup();
            if self.editor.set_note(&ne.id, Some(text)) {
                self.emit_changed(cx);
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn open_link_editor(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.tag_editor.is_some() { self.close_tag_editor(window, cx); }
        if self.link_editor.as_ref().is_some_and(|l| l.id == id) { return; }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        let existing = self.editor.map.find(id).and_then(|n| n.link.clone()).unwrap_or_default();
        let field = cx.new(|cx| {
            let mut f = TextField::new("https://example.com", cx);
            f.size = 13.;
            f.line_height = 18.;
            f.color = design::color::foreground();
            f.set_text(&existing, cx);
            f.select_range(0..existing.len(), cx);
            f
        });
        let sub = cx.subscribe_in(&field, window, |me, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => me.commit_link(true, window, cx),
            TextFieldEvent::Cancel => me.commit_link(false, window, cx),
            TextFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.link_editor = Some(LinkEditor { id: id.to_string(), field, _sub: sub });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn commit_link(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(le) = self.link_editor.take() else { return };
        if save {
            let raw = le.field.read(cx).text.trim().to_string();
            let val = if raw.is_empty() { None } else { Some(raw) };
            if self.editor.set_link(&le.id, val) {
                self.emit_changed(cx);
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn open_tag_editor(&mut self, id: &str, batch: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        self.style_open = false;
        if self.search.is_some() { self.close_search(window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.tag_editor.as_ref().is_some_and(|t| t.id == id && t.batch == batch) {
            let f = self.tag_editor.as_ref().unwrap().field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
            return;
        }
        let field = cx.new(|cx| {
            let mut f = TextField::new(tr("输入标签，回车添加…", "Type a tag, press Enter…"), cx);
            f.size = 13.;
            f.line_height = 18.;
            f.color = design::color::foreground();
            f
        });
        let sub = cx.subscribe_in(&field, window, |me, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => me.submit_tag_input(cx),
            TextFieldEvent::Cancel => me.close_tag_editor(window, cx),
            TextFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.tag_editor = Some(TagEditor { id: id.to_string(), batch, field, _sub: sub });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn submit_tag_input(&mut self, cx: &mut Context<Self>) {
        let Some(te) = &self.tag_editor else { return };
        let raw = te.field.read(cx).text.trim().to_string();
        if raw.is_empty() { return; }
        let id = te.id.clone();
        let batch = te.batch;
        let field = te.field.clone();
        let changed = if batch && self.editor.has_multi_selection() {
            let all_have = self.editor.selected_ids().iter()
                .all(|sid| self.editor.map.find(sid).is_some_and(|n| n.tags.iter().any(|t| t == &raw)));
            if all_have { false } else { self.editor.toggle_selected_tag(&raw) }
        } else if self.editor.map.find(&id).is_some_and(|n| n.tags.iter().any(|t| t == &raw)) {
            false
        } else {
            self.editor.toggle_tag(&id, &raw)
        };
        field.update(cx, |f, cx| f.set_text("", cx));
        if changed {
            self.emit_changed_preserving_view(cx);
        } else {
            cx.notify();
        }
    }

    fn close_tag_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tag_editor.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn activate_link(&mut self, url: &str, cx: &mut Context<Self>) {
        let trimmed = url.trim();
        if trimmed.is_empty() { return; }
        if let Some(target_id) = trimmed.strip_prefix("#node:") {
            if self.editor.map.find(target_id).is_some() {
                if self.drill_root.is_some() && self.layout.node(target_id).is_none() {
                    self.drill_root = None;
                }
                if self.editor.focus_node(target_id) { self.relayout(); }
                self.animate_to_node(target_id, 1.05);
                cx.notify();
            }
            return;
        }
        if trimmed.contains("://") || trimmed.starts_with("mailto:") {
            cx.open_url(trimmed);
        } else {
            cx.open_url(&format!("https://{trimmed}"));
        }
    }

    // ---------------------------------------------------------------- search & replace

    fn open_search(&mut self, with_replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdowns();
        self.style_open = false;
        self.tag_editor = None;
        if let Some(sb) = &mut self.search {
            if with_replace { sb.replace_open = true; }
            let f = if with_replace { sb.replace_field.read(cx).focus_handle(cx) } else { sb.field.read(cx).focus_handle(cx) };
            window.focus(&f, cx);
            cx.notify();
            return;
        }
        let field = cx.new(|cx| {
            let mut f = TextField::new(tr("搜索节点…", "Find node…"), cx);
            f.size = 13.;
            f.line_height = 18.;
            f.color = design::color::foreground();
            f
        });
        let sub = cx.subscribe_in(&field, window, |me, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Changed => {
                let q = field.read(cx).text.clone();
                me.update_search(&q, cx);
            }
            TextFieldEvent::Submit => me.step_search(1, cx),
            TextFieldEvent::ShiftSubmit => me.step_search(-1, cx),
            TextFieldEvent::Cancel => me.close_search(window, cx),
            _ => {}
        });
        let replace_field = cx.new(|cx| {
            let mut f = TextField::new(tr("替换为…", "Replace with…"), cx);
            f.size = 13.;
            f.line_height = 18.;
            f.color = design::color::foreground();
            f
        });
        let rep_sub = cx.subscribe_in(&replace_field, window, |me, _, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => me.do_replace_current(cx),
            TextFieldEvent::Cancel => me.close_search(window, cx),
            TextFieldEvent::Changed => cx.notify(),
            _ => {}
        });
        let f_handle = field.read(cx).focus_handle(cx);
        self.search = Some(SearchBar {
            field,
            _sub: sub,
            replace_field,
            _rep_sub: rep_sub,
            replace_open: with_replace,
            hits: vec![],
            index: 0,
        });
        window.focus(&f_handle, cx);
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = None;
        self.filter_open = false;
        self.filter.clear();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn compute_search_hits(&self, query: &str) -> Vec<NodeId> {
        let mut hits = self.editor.search_nodes(query);
        if self.filter.is_active() {
            hits.retain(|id| self.editor.map.find(id).is_some_and(|n| self.filter.matches(n)));
        }
        hits
    }

    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.search.as_ref().map(|sb| sb.field.read(cx).text.clone()) else {
            cx.notify();
            return;
        };
        if query.trim().is_empty() {
            if let Some(sb) = &mut self.search {
                sb.hits.clear();
                sb.index = 0;
            }
            cx.notify();
            return;
        }
        self.update_search(&query, cx);
    }

    fn update_search(&mut self, query: &str, cx: &mut Context<Self>) {
        let hits = self.compute_search_hits(query);
        let first = hits.first().cloned();
        if let Some(sb) = &mut self.search {
            sb.hits = hits;
            sb.index = 0;
        }
        if let Some(id) = first {
            self.selection_cleared = false;
            if self.editor.focus_node(&id) { self.relayout(); }
            self.center_on_node(&id);
        }
        cx.notify();
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let target = {
            let Some(sb) = &mut self.search else { return };
            if sb.hits.is_empty() { return; }
            let len = sb.hits.len() as isize;
            sb.index = (sb.index as isize + delta).rem_euclid(len) as usize;
            sb.hits[sb.index].clone()
        };
        self.selection_cleared = false;
        if self.editor.focus_node(&target) { self.relayout(); }
        self.center_on_node(&target);
        cx.notify();
    }

    fn do_replace_current(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let Some((query, replacement, target, prev_idx)) = self.search.as_ref().and_then(|sb| {
            let target = sb.hits.get(sb.index)?.clone();
            Some((sb.field.read(cx).text.clone(), sb.replace_field.read(cx).text.clone(), target, sb.index))
        }) else { return };
        if self.editor.replace_in_node(&target, &query, &replacement) {
            self.emit_changed(cx);
            let hits = self.compute_search_hits(&query);
            let next_target = if let Some(sb) = &mut self.search {
                let next_idx = if hits.is_empty() {
                    0
                } else if hits.get(prev_idx) == Some(&target) {
                    (prev_idx + 1) % hits.len()
                } else {
                    prev_idx.min(hits.len() - 1)
                };
                sb.hits = hits;
                sb.index = next_idx;
                sb.hits.get(sb.index).cloned()
            } else {
                None
            };
            if let Some(id) = next_target {
                self.selection_cleared = false;
                if self.editor.focus_node(&id) { self.relayout(); }
                self.center_on_node(&id);
            }
            cx.notify();
        }
    }

    fn do_replace_all(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let Some((query, replacement, hits)) = self.search.as_ref().map(|sb| {
            (sb.field.read(cx).text.clone(), sb.replace_field.read(cx).text.clone(), sb.hits.clone())
        }) else { return };
        let changed = if self.filter.is_active() {
            let mut n = 0usize;
            for id in hits {
                if self.editor.replace_in_node(&id, &query, &replacement) { n += 1; }
            }
            n > 0
        } else {
            self.editor.replace_all(&query, &replacement) > 0
        };
        if changed {
            self.emit_changed(cx);
            self.update_search(&query, cx);
        }
    }

    // ---------------------------------------------------------------- drill-down & filter

    fn do_drill_down(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.editor.map.is_root(id) {
            self.exit_drill_down(cx);
            return;
        }
        if self.editor.map.find(id).is_none() { return; }
        self.drill_root = Some(id.to_string());
        self.editor.select(id);
        self.relayout();
        self.fit_to_view();
        cx.notify();
    }

    fn exit_drill_down(&mut self, cx: &mut Context<Self>) {
        if self.drill_root.take().is_some() {
            self.relayout();
            self.fit_to_view();
            cx.notify();
        }
    }

    fn filter_matches(&self) -> HashSet<NodeId> {
        if !self.filter.is_active() { return HashSet::new(); }
        let mut out = HashSet::new();
        fn walk(n: &MindNode, force_open: bool, f: &NodeFilter, layout: &Layout, out: &mut HashSet<NodeId>) {
            if layout.node(&n.id).is_some() && f.matches(n) {
                out.insert(n.id.clone());
            }
            if force_open || !n.collapsed {
                for c in &n.children { walk(c, false, f, layout, out); }
                for sm in &n.summaries { walk(&sm.topic, false, f, layout, out); }
            }
        }
        if let Some(dr) = self.drill_root.as_deref()
            && dr != self.editor.map.root.id
            && let Some(sub) = self.editor.map.find(dr)
        {
            walk(sub, true, &self.filter, &self.layout, &mut out);
        } else {
            walk(&self.editor.map.root, false, &self.filter, &self.layout, &mut out);
            for ft in &self.editor.map.floating { walk(&ft.root, false, &self.filter, &self.layout, &mut out); }
        }
        out
    }

    fn reveal_filter_matches(&mut self) {
        if !self.filter.is_active() { return; }
        fn reveal_walk(n: &mut MindNode, f: &NodeFilter, expanded: &mut bool) -> bool {
            let mut matched = f.matches(n);
            let mut child_matched = false;
            for c in &mut n.children {
                if reveal_walk(c, f, expanded) {
                    child_matched = true;
                }
            }
            for sm in &mut n.summaries {
                if reveal_walk(&mut sm.topic, f, expanded) {
                    child_matched = true;
                }
            }
            if child_matched && n.collapsed {
                n.collapsed = false;
                *expanded = true;
            }
            matched |= child_matched;
            matched
        }
        let mut expanded = false;
        reveal_walk(&mut self.editor.map.root, &self.filter, &mut expanded);
        for ft in &mut self.editor.map.floating {
            reveal_walk(&mut ft.root, &self.filter, &mut expanded);
        }
        if expanded { self.relayout(); }
    }

    fn do_expand_to_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.editor.expand_to_depth(depth) {
            self.emit_changed(cx);
            self.fit_to_view();
            cx.notify();
        }
    }

    fn do_balance_sides(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        if self.editor.balance_sides() {
            self.emit_changed(cx);
            self.fit_to_view();
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- actions

    fn do_add_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let parent = self.editor.selected.clone();
        let label = tr("分支主题", "Subtopic");
        if let Some(new_id) = self.editor.add_child(&parent, label) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            self.begin_edit(&new_id, true, window, cx);
        }
    }

    fn do_add_sibling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let cur = self.editor.selected.clone();
        if self.drill_root.as_deref() == Some(cur.as_str()) {
            self.do_add_child(window, cx);
            return;
        }
        let label = tr("分支主题", "Topic");
        if let Some(new_id) = self.editor.add_sibling(&cur, label) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            self.begin_edit(&new_id, true, window, cx);
        }
    }

    fn do_insert_parent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let cur = self.editor.selected.clone();
        if self.drill_root.as_deref() == Some(cur.as_str()) { return; }
        let label = tr("父主题", "Parent Topic");
        if let Some(new_id) = self.editor.insert_parent_for_selection(label) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            self.begin_edit(&new_id, true, window, cx);
        }
    }

    fn do_add_summary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let label = tr("概括", "Summary");
        if let Some(new_id) = self.editor.add_summary_for_selection(label) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            self.begin_edit(&new_id, true, window, cx);
        }
    }

    fn do_delete(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.selection_cleared && self.table_sel.is_none() {
            return;
        }
        if let Some(sel) = &self.table_sel
            && !sel.dragging
            && let Some((id, (r0, c0, r1, c1))) = self.table_sel_range()
        {
            if self.editor.clear_table_cells(&id, (r0, c0), (r1, c1)) {
                self.emit_changed(cx);
            }
            return;
        }
        if let Some(dr) = &self.drill_root && self.editor.selected_ids().iter().any(|id| id == dr) {
            return;
        }
        if self.editor.delete_selected() {
            self.table_sel = None;
            self.emit_changed(cx);
        }
    }

    fn do_delete_keep_children(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.selection_cleared { return; }
        let cur = self.editor.selected.clone();
        if self.editor.delete_node_keep_children(&cur) {
            self.emit_changed(cx);
        }
    }

    fn do_copy(&mut self, cx: &mut Context<Self>) {
        if self.selection_cleared { return; }
        if let Some(outline) = self.editor.copy_selected() {
            cx.write_to_clipboard(ClipboardItem::new_string(outline));
        }
    }

    fn do_cut(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.selection_cleared { return; }
        self.do_copy(cx);
        self.do_delete(cx);
    }

    fn do_paste(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let Some(item) = cx.read_from_clipboard() else { return };
        // 1. Check for pasted image or copied image file first -> embed directly in the selected node
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(img) => {
                    if let Some(ni) = encode_node_image(&img.bytes) {
                        let sel = self.editor.selected.clone();
                        if self.editor.set_node_image(&sel, Some(ni)) {
                            self.emit_changed(cx);
                        }
                        return;
                    }
                }
                ClipboardEntry::ExternalPaths(files) => {
                    if let Some(ni) = files.paths().iter().find_map(|p| load_image_from_path(p)) {
                        let sel = self.editor.selected.clone();
                        if self.editor.set_node_image(&sel, Some(ni)) {
                            self.emit_changed(cx);
                        }
                        return;
                    }
                }
                _ => {}
            }
        }
        // 2. Check for pasted GFM Markdown table -> embed directly as a node table
        if let Some(text) = item.text() {
            let parent = self.editor.selected.clone();
            if let Some(tbl) = NodeTable::from_gfm_markdown(&text) {
                if self.editor.set_node_table(&parent, Some(tbl)) {
                    self.emit_changed(cx);
                }
                return;
            }
            // 3. Otherwise paste Markdown / plain text outline as child topics
            if !self.editor.paste_outline(&parent, &text).is_empty() {
                self.emit_changed(cx);
            }
        }
    }

    fn on_drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if self.present.is_some() || self.is_read_only() { return; }
        let Some(ni) = paths.paths().iter().find_map(|p| load_image_from_path(p)) else { return };
        let pt = self.view().to_scene(window.mouse_position());
        let target_id = self.layout.hit_node(pt[0], pt[1])
            .map(|n| n.id.clone())
            .unwrap_or_else(|| self.editor.selected.clone());
        self.editor.select(&target_id);
        if self.editor.set_node_image(&target_id, Some(ni)) {
            self.emit_changed(cx);
        }
    }

    fn do_pick_image(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        let target_id = self.editor.selected.clone();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("插入图片", "Insert image").into()),
            extensions: Some(vec!["png".into(), "jpg".into(), "jpeg".into(), "tiff".into(), "tif".into()]),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let Ok(bytes) = std::fs::read(&path) else { return };
            let Some(ni) = encode_node_image(&bytes) else { return };
            let _ = this.update(cx, |me, cx| {
                if me.editor.set_node_image(&target_id, Some(ni)) {
                    me.emit_changed(cx);
                }
            });
        }).detach();
    }

    fn do_copy_style(&mut self, cx: &mut Context<Self>) {
        self.copied_style = self.editor.copy_style(&self.editor.selected);
        cx.notify();
    }

    fn do_paste_style(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let Some(style) = self.copied_style.clone() else { return };
        if self.editor.paste_style(&style) {
            self.emit_changed_preserving_view(cx);
        }
    }

    fn do_add_floating(&mut self, scene_pos: [f32; 2], window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        let id = self.editor.add_floating(tr("自由主题", "Floating Topic"), scene_pos[0], scene_pos[1]);
        self.emit_changed(cx);
        self.begin_edit(&id, true, window, cx);
    }

    fn do_copy_svg(&mut self, cx: &mut Context<Self>) {
        let svg = to_svg_with_cloze(&self.editor.map, false, None);
        cx.write_to_clipboard(ClipboardItem::new_string(svg));
    }

    fn save_export_async(
        name: String,
        window: &Window,
        cx: &mut Context<Self>,
        produce: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    ) {
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let picked = crate::devtools::take_pick().and_then(|mut v| v.pop());
        let rx = picked.is_none().then(|| cx.prompt_for_new_path(&dir, Some(&name)));
        let h = window.window_handle();
        cx.spawn(async move |_, cx| {
            let path = match rx {
                Some(rx) => rx.await.ok().and_then(Result::ok).flatten(),
                None => picked,
            };
            let Some(path) = path else { return };
            let res = cx.background_executor().spawn(async move {
                let bytes = produce()?;
                std::fs::write(&path, bytes).map_err(|e| e.to_string())
            }).await;
            if res.is_err() {
                cx.update(|cx| {
                    design::toast::show(h, design::Toast::new(design::ToastTone::Error, tr("导出失败，请重试", "Export failed; please try again")), cx);
                });
            }
        }).detach();
    }

    fn do_export_svg(&mut self, window: &Window, cx: &mut Context<Self>) {
        let svg = to_svg_with_cloze(&self.editor.map, false, None);
        let name = format!("{}.svg", self.export_stem());
        Self::save_export_async(name, window, cx, move || Ok(svg.into_bytes()));
    }

    fn subtree_stem(&self, node_id: &str) -> String {
        let raw = self.editor.map.find(node_id).map(|n| strip_inline_formatting(&n.text)).unwrap_or_default();
        let cleaned: String = raw.trim().chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).take(32).collect();
        if cleaned.is_empty() { "branch".into() } else { cleaned }
    }

    fn do_export_subtree_svg(&mut self, node_id: &str, window: &Window, cx: &mut Context<Self>) {
        let Some(svg) = to_svg_subtree_with_cloze(&self.editor.map, node_id, false, None) else { return };
        let name = format!("{}.svg", self.subtree_stem(node_id));
        Self::save_export_async(name, window, cx, move || Ok(svg.into_bytes()));
    }

    fn rasterize_svg_png(svg: &str) -> Result<Vec<u8>, String> {
        let mut opt = resvg::usvg::Options::default();
        opt.fontdb_mut().load_system_fonts();
        let tree = resvg::usvg::Tree::from_str(svg, &opt).map_err(|e| e.to_string())?;
        let sz = tree.size();
        let scale = 2.0f32;
        let w = (sz.width() * scale).ceil().clamp(1., 8192.) as u32;
        let h = (sz.height() * scale).ceil().clamp(1., 8192.) as u32;
        let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| "pixmap alloc failed".to_string())?;
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
        pm.encode_png().map_err(|e| e.to_string())
    }

    fn do_export_subtree_png(&mut self, node_id: &str, window: &Window, cx: &mut Context<Self>) {
        let Some(svg) = to_svg_subtree_with_cloze(&self.editor.map, node_id, false, None) else { return };
        let name = format!("{}.png", self.subtree_stem(node_id));
        Self::save_export_async(name, window, cx, move || Self::rasterize_svg_png(&svg));
    }

    fn do_export_png(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.do_export_png_inner(false, window, cx);
    }

    fn do_export_png_transparent(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.do_export_png_inner(true, window, cx);
    }

    fn do_export_png_inner(&mut self, transparent: bool, window: &Window, cx: &mut Context<Self>) {
        let svg = to_svg_with_cloze(&self.editor.map, transparent, None);
        let suffix = if transparent { "-transparent.png" } else { ".png" };
        let name = format!("{}{suffix}", self.export_stem());
        Self::save_export_async(name, window, cx, move || Self::rasterize_svg_png(&svg));
    }

    fn do_export_markdown(&mut self, window: &Window, cx: &mut Context<Self>) {
        let md = to_markdown_doc_with_cloze(&self.editor.map, None);
        let name = format!("{}.md", self.export_stem());
        Self::save_export_async(name, window, cx, move || Ok(md.into_bytes()));
    }

    fn do_export_xmind(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Ok(bytes) = to_xmind_bytes(&self.editor.map) else { return };
        let name = format!("{}.xmind", self.export_stem());
        Self::save_export_async(name, window, cx, move || Ok(bytes));
    }

    fn do_export_opml(&mut self, window: &Window, cx: &mut Context<Self>) {
        let opml = to_opml(&self.editor.map);
        let name = format!("{}.opml", self.export_stem());
        Self::save_export_async(name, window, cx, move || Ok(opml.into_bytes()));
    }

    fn do_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        let h = window.window_handle();
        let picked = crate::devtools::take_pick();
        let rx = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("导入 XMind / OPML / FreeMind (.mm)", "Import XMind / OPML / FreeMind").into()),
            extensions: Some(vec!["xmind".into(), "opml".into(), "mm".into(), "xml".into()]),
        }));
        cx.spawn(async move |this, cx| {
            let paths = match rx {
                Some(rx) => rx.await.ok().and_then(Result::ok).flatten(),
                None => picked,
            };
            let Some(path) = paths.and_then(|v| v.into_iter().next()) else { return };
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("思维导图").to_string();
            let stem_bg = stem.clone();
            let parsed = cx.background_executor().spawn(async move {
                if ext == "xmind" {
                    std::fs::read(&path).map_err(|_| ()).and_then(|b| from_xmind_bytes(&b).map_err(|_| ()))
                } else if ext == "mm" {
                    std::fs::read_to_string(&path).map_err(|_| ()).and_then(|s| from_freemind(&s, &stem_bg).map_err(|_| ()))
                } else {
                    std::fs::read_to_string(&path).map_err(|_| ()).and_then(|s| from_opml(&s, &stem_bg).map_err(|_| ()))
                }
            }).await;
            match parsed {
                Ok(imported) => {
                    let _ = this.update(cx, |me, cx| {
                        me.pending_import = Some((stem, imported));
                        cx.notify();
                    });
                }
                Err(()) => {
                    cx.update(|cx| {
                        design::toast::show(
                            h,
                            design::Toast::new(
                                design::ToastTone::Error,
                                tr("导入失败：不支持的文件格式或内容已损坏", "Import failed: unsupported or corrupted file"),
                            ),
                            cx,
                        );
                    });
                }
            }
        }).detach();
    }

    fn apply_pending_import(&mut self, as_subtree: bool, cx: &mut Context<Self>) {
        let Some((_, imported)) = self.pending_import.take() else { return };
        if as_subtree {
            let parent = self.editor.selected.clone();
            if self.editor.insert_subtree(&parent, imported.root).is_some() {
                self.emit_changed(cx);
            }
        } else {
            self.drill_root = None;
            self.editor.replace_map(imported);
            self.relayout();
            self.fit_to_view();
            cx.emit(MindMapEvent::Changed);
            cx.notify();
        }
    }

    fn render_import_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, map) = self.pending_import.as_ref()?;
        let count = map.node_count();
        let title = crate::localized_format!("导入「{}」", "Import “{}”", name);
        let desc = crate::localized_format!(
            "检测到 {} 个节点。可作为当前选中节点的子分支插入，或替换当前整张导图（替换后可按 ⌘Z 撤销）。",
            "Found {} nodes. Insert as a child branch of the selected node, or replace the entire current mind map (undoable with ⌘Z).",
            count
        );
        Some(
            scrim()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                    me.pending_import = None;
                    window.focus(&me.focus, cx);
                    cx.notify();
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Dialog::new("mm-import-confirm")
                                .w(px(440.))
                                .title(title)
                                .description(desc)
                                .closable(cx.listener(|me, _, window, cx| {
                                    me.pending_import = None;
                                    window.focus(&me.focus, cx);
                                    cx.notify();
                                }))
                                .footer(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap(px(8.))
                                        .child(
                                            Button::outline("mm-imp-cancel")
                                                .label(tr("取消", "Cancel"))
                                                .on_click(cx.listener(|me, _, window, cx| {
                                                    me.pending_import = None;
                                                    window.focus(&me.focus, cx);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::secondary("mm-imp-subtree")
                                                .label(tr("作为子分支插入", "Insert as branch"))
                                                .on_click(cx.listener(|me, _, window, cx| {
                                                    me.apply_pending_import(true, cx);
                                                    window.focus(&me.focus, cx);
                                                })),
                                        )
                                        .child(
                                            Button::destructive("mm-imp-replace")
                                                .label(tr("替换当前导图", "Replace current map"))
                                                .on_click(cx.listener(|me, _, window, cx| {
                                                    me.apply_pending_import(false, cx);
                                                    window.focus(&me.focus, cx);
                                                })),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn export_stem(&self) -> String {
        let raw = self.editor.map.root.text.trim();
        let clean: String = raw.chars().map(|c| if "/\\:*?\"<>|\n\r".contains(c) { '_' } else { c }).collect();
        if clean.is_empty() { "mindmap".to_string() } else { clean }
    }

    fn start_linking(&mut self, from_id: &str, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.close_dropdowns();
        let anchor = self.layout.node(from_id).map(|n| [n.cx(), n.cy()]).unwrap_or([0., 0.]);
        self.linking = Some((from_id.to_string(), anchor));
        cx.notify();
    }

    fn do_toggle_collapse(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.editor.toggle_collapse(id) {
            self.emit_changed(cx);
        }
    }

    fn do_cycle_todo(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let changed = if self.editor.has_multi_selection() {
            self.editor.cycle_selected_todo()
        } else {
            self.editor.cycle_todo(id)
        };
        if changed {
            self.emit_changed(cx);
        }
    }

    fn do_nav(&mut self, dir: NavDir, cx: &mut Context<Self>) {
        self.selection_cleared = false;
        if self.editor.navigate(&self.layout, dir) {
            self.ensure_selected_visible();
            cx.notify();
        } else {
            cx.notify();
        }
    }

    fn do_move_sibling(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let cur = self.editor.selected.clone();
        if self.editor.move_sibling(&cur, delta) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    fn do_undo(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.editor.undo() {
            self.emit_changed(cx);
        }
    }

    fn do_redo(&mut self, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        if self.editor.redo() {
            self.emit_changed(cx);
        }
    }

    fn do_set_layout(&mut self, kind: LayoutKind, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        self.more_menu_open = false;
        self.more_submenu = None;
        if self.editor.set_layout(kind) {
            self.relayout();
            self.fit_to_view();
            cx.emit(MindMapEvent::Changed);
            cx.notify();
        } else {
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- inline cloze & presentation mode

    fn fit_camera_target(&self) -> Option<([f32; 2], f32)> {
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return None; }
        let [min_x, min_y, max_x, max_y] = self.layout.bounds;
        let sw = (max_x - min_x).max(1.);
        let sh = (max_y - min_y).max(1.);
        let pad_x = 96.;
        let pad_top = 96.;
        let pad_bottom = 110.;
        let avail_w = (bw - pad_x * 2.).max(100.);
        let avail_h = (bh - pad_top - pad_bottom).max(100.);
        let z = (avail_w / sw).min(avail_h / sh).clamp(0.04, 1.15);
        let cx_s = (min_x + max_x) * 0.5;
        let cy_s = (min_y + max_y) * 0.5;
        Some(([bw * 0.5 - cx_s * z, (pad_top + avail_h * 0.5) - cy_s * z], z))
    }

    fn animate_camera(&mut self, to_pan: [f32; 2], to_zoom: f32) {
        self.camera_anim = Some(CameraAnim {
            from_pan: self.pan,
            from_zoom: self.zoom,
            to_pan,
            to_zoom,
            started: web_time::Instant::now(),
            duration_ms: 280.,
        });
    }

    fn animate_to_node(&mut self, id: &str, min_zoom: f32) {
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return; }
        let Some(n) = self.layout.node(id) else { return };
        let z = self.zoom.max(min_zoom).clamp(0.5, 1.6);
        let target_pan = [bw * 0.5 - n.cx() * z, bh * 0.46 - n.cy() * z];
        self.animate_camera(target_pan, z);
    }

    /// Build chapter-level presentation slides: root cover + all depth-1 branches + any deeper
    /// branch that has visible children (leaves at depth >= 2 appear as structured bullets on
    /// their parent's slide instead of fragmented single-word slides).
    fn build_present_slides(&self) -> Vec<NodeId> {
        let hide_done = self.editor.map.hide_completed;
        let visible = |n: &MindNode| !hide_done || n.todo != Some(true);
        let mut out = vec![];
        fn walk(n: &MindNode, depth: usize, visible: &dyn Fn(&MindNode) -> bool, out: &mut Vec<NodeId>) {
            if !visible(n) { return; }
            let has_vis_children = n.children.iter().any(visible);
            if depth <= 1 || has_vis_children {
                out.push(n.id.clone());
            }
            for c in &n.children {
                walk(c, depth + 1, visible, out);
            }
        }
        walk(&self.editor.map.root, 0, &visible, &mut out);
        for ft in &self.editor.map.floating {
            walk(&ft.root, 1, &visible, &mut out);
        }
        out
    }

    /// Direct visible bullet children shown on a chapter slide (empty on the root cover slide).
    fn present_slide_bullets<'a>(&'a self, slide_id: &str) -> Vec<&'a MindNode> {
        if slide_id == self.editor.map.root.id { return vec![]; }
        let hide_done = self.editor.map.hide_completed;
        let Some(node) = self.editor.map.find(slide_id) else { return vec![] };
        node.children.iter().filter(|c| !hide_done || c.todo != Some(true)).collect()
    }

    fn present_visible_set(&self) -> Option<HashSet<NodeId>> {
        let ps = self.present.as_ref()?;
        if !ps.progressive || ps.overview { return None; }
        let revealed: rustc_hash::FxHashSet<&str> = ps.slides.iter().take(ps.index + 1).map(String::as_str).collect();
        let mut vis = HashSet::with_capacity(revealed.len() * 2);
        fn walk(n: &MindNode, parent_revealed: bool, revealed: &rustc_hash::FxHashSet<&str>, vis: &mut HashSet<NodeId>) -> bool {
            let self_rev = revealed.contains(n.id.as_str());
            let mut hit = self_rev || (parent_revealed && n.children.is_empty());
            for c in &n.children {
                if walk(c, self_rev, revealed, vis) { hit = true; }
            }
            for sm in &n.summaries {
                if walk(&sm.topic, self_rev, revealed, vis) { hit = true; }
            }
            if hit { vis.insert(n.id.clone()); }
            hit
        }
        walk(&self.editor.map.root, false, &revealed, &mut vis);
        for ft in &self.editor.map.floating { walk(&ft.root, false, &revealed, &mut vis); }
        Some(vis)
    }

    fn frame_present_slide(&mut self) {
        let Some(ps) = &self.present else { return };
        if ps.overview || (!ps.progressive && ps.index == 0) {
            if let Some((pan, zoom)) = self.fit_camera_target() {
                self.animate_camera(pan, zoom);
            }
            return;
        }
        let Some(slide_id) = ps.slides.get(ps.index).cloned() else { return };
        let vis = self.present_visible_set();
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return; }
        let Some(main_box) = self.layout.node(&slide_id) else { return };

        // Frame the active slide node together with its immediate visible (and revealed) children
        let mut min_x = main_box.x;
        let mut min_y = main_box.y;
        let mut max_x = main_box.right();
        let mut max_y = main_box.bottom();
        if let Some(node) = self.editor.map.find(&slide_id) && !node.collapsed {
            for c in &node.children {
                if vis.as_ref().is_some_and(|v| !v.contains(&c.id)) { continue; }
                if let Some(cb) = self.layout.node(&c.id) {
                    min_x = min_x.min(cb.x);
                    min_y = min_y.min(cb.y);
                    max_x = max_x.max(cb.right());
                    max_y = max_y.max(cb.bottom());
                }
            }
        }
        let sw = (max_x - min_x).max(160.);
        let sh = (max_y - min_y).max(80.);
        let pad_x = 120.;
        let pad_top = 96.;
        let pad_bottom = 136.;
        let avail_w = (bw - pad_x * 2.).max(160.);
        let avail_h = (bh - pad_top - pad_bottom).max(120.);
        let z = (avail_w / sw).min(avail_h / sh).clamp(0.45, 1.45);
        let cx_s = (min_x + max_x) * 0.5;
        let cy_s = (min_y + max_y) * 0.5;
        let to_pan = [bw * 0.5 - cx_s * z, (pad_top + avail_h * 0.5) - cy_s * z];
        self.animate_camera(to_pan, z);
    }

    fn toggle_present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.present.is_some() {
            self.exit_present(cx);
        } else {
            self.start_present(window, cx);
        }
    }

    fn start_present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        self.search = None;
        self.filter_open = false;
        self.filter.clear();
        self.style_open = false;
        self.help_open = false;
        self.minimap_open = false;

        let slides = self.build_present_slides();
        if slides.is_empty() { return; }
        let start_idx = slides.iter().position(|id| id == &self.editor.selected)
            .or_else(|| {
                self.editor.map.parent_of(&self.editor.selected)
                    .and_then(|(p, _)| slides.iter().position(|id| id == &p.id))
            })
            .unwrap_or(0);
        let mut saved_collapsed = HashSet::new();
        fn collect_collapsed(n: &MindNode, out: &mut HashSet<NodeId>) {
            if n.collapsed { out.insert(n.id.clone()); }
            for c in &n.children { collect_collapsed(c, out); }
            for sm in &n.summaries { collect_collapsed(&sm.topic, out); }
        }
        collect_collapsed(&self.editor.map.root, &mut saved_collapsed);
        for ft in &self.editor.map.floating { collect_collapsed(&ft.root, &mut saved_collapsed); }

        let target_id = slides[start_idx].clone();
        let initial_bullets = self.present_slide_bullets(&target_id).len();
        if self.editor.focus_node(&target_id) { self.relayout(); }
        self.present = Some(PresentState {
            slides,
            index: start_idx,
            view: PresentView::Slides,
            progressive: false,
            revealed_bullets: initial_bullets,
            overview: false,
            outline_open: false,
            notes_open: false,
            theme: PresentTheme::Auto,
            saved_pan: self.pan,
            saved_zoom: self.zoom,
            saved_collapsed,
        });
        self.frame_present_slide();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn exit_present(&mut self, cx: &mut Context<Self>) {
        if let Some(ps) = self.present.take() {
            fn restore_collapsed(n: &mut MindNode, saved: &HashSet<NodeId>, changed: &mut bool) {
                let want = saved.contains(&n.id);
                if n.collapsed != want {
                    n.collapsed = want;
                    *changed = true;
                }
                for c in &mut n.children { restore_collapsed(c, saved, changed); }
                for sm in &mut n.summaries { restore_collapsed(&mut sm.topic, saved, changed); }
            }
            let mut changed = false;
            restore_collapsed(&mut self.editor.map.root, &ps.saved_collapsed, &mut changed);
            for ft in &mut self.editor.map.floating {
                restore_collapsed(&mut ft.root, &ps.saved_collapsed, &mut changed);
            }
            if changed { self.relayout(); }
            self.animate_camera(ps.saved_pan, ps.saved_zoom);
            cx.notify();
        }
    }

    fn step_present(&mut self, delta: isize, cx: &mut Context<Self>) {
        let (in_slides, progressive, cur_idx, total, cur_revealed, cur_id) = {
            let Some(ps) = &self.present else { return };
            if ps.slides.is_empty() { return; }
            (
                ps.view == PresentView::Slides,
                ps.progressive,
                ps.index,
                ps.slides.len(),
                ps.revealed_bullets,
                ps.slides[ps.index].clone(),
            )
        };
        if in_slides && progressive {
            let bullet_count = self.present_slide_bullets(&cur_id).len();
            if delta > 0 {
                if cur_revealed < bullet_count {
                    if let Some(ps) = &mut self.present { ps.revealed_bullets = cur_revealed + 1; }
                    cx.notify();
                    return;
                }
                if cur_idx + 1 < total {
                    self.jump_present_with_reveal(cur_idx + 1, 0, cx);
                }
                return;
            } else if delta < 0 {
                if cur_revealed > 0 {
                    if let Some(ps) = &mut self.present { ps.revealed_bullets = cur_revealed - 1; }
                    cx.notify();
                    return;
                }
                if cur_idx > 0 {
                    let prev_id = self.present.as_ref().and_then(|p| p.slides.get(cur_idx - 1)).cloned();
                    let prev_n = prev_id.as_deref().map_or(0, |id| self.present_slide_bullets(id).len());
                    self.jump_present_with_reveal(cur_idx - 1, prev_n, cx);
                }
                return;
            }
        }
        let next_idx = (cur_idx as isize + delta).clamp(0, (total - 1) as isize) as usize;
        self.jump_present(next_idx, cx);
    }

    fn jump_present(&mut self, idx: usize, cx: &mut Context<Self>) {
        let reveal = self.present.as_ref().and_then(|ps| {
            let sid = ps.slides.get(idx)?;
            Some(if ps.progressive { 0 } else { self.present_slide_bullets(sid).len() })
        }).unwrap_or(0);
        self.jump_present_with_reveal(idx, reveal, cx);
    }

    fn jump_present_with_reveal(&mut self, idx: usize, revealed_bullets: usize, cx: &mut Context<Self>) {
        let target_id = {
            let Some(ps) = &mut self.present else { return };
            if idx >= ps.slides.len() { return; }
            ps.index = idx;
            ps.revealed_bullets = revealed_bullets;
            ps.overview = false;
            ps.slides[idx].clone()
        };
        if self.editor.focus_node(&target_id) { self.relayout(); }
        self.frame_present_slide();
        cx.notify();
    }

    fn toggle_present_view(&mut self, cx: &mut Context<Self>) {
        let Some(ps) = &mut self.present else { return };
        ps.view = match ps.view {
            PresentView::Slides => {
                ps.overview = false;
                PresentView::Canvas
            }
            PresentView::Canvas => PresentView::Slides,
        };
        self.frame_present_slide();
        cx.notify();
    }

    fn toggle_present_overview(&mut self, cx: &mut Context<Self>) {
        let Some(ps) = &mut self.present else { return };
        ps.view = PresentView::Canvas;
        ps.overview = !ps.overview;
        self.frame_present_slide();
        cx.notify();
    }

    fn toggle_present_progressive(&mut self, cx: &mut Context<Self>) {
        let cur_id = self.present.as_ref().and_then(|ps| ps.slides.get(ps.index)).cloned();
        let bullet_n = cur_id.as_deref().map_or(0, |id| self.present_slide_bullets(id).len());
        let Some(ps) = &mut self.present else { return };
        ps.progressive = !ps.progressive;
        if ps.progressive {
            ps.overview = false;
            ps.revealed_bullets = if bullet_n > 0 { 1 } else { 0 };
        } else {
            ps.revealed_bullets = bullet_n;
        }
        self.frame_present_slide();
        cx.notify();
    }

    fn cycle_present_theme(&mut self, cx: &mut Context<Self>) {
        let Some(ps) = &mut self.present else { return };
        ps.theme = match ps.theme {
            PresentTheme::Auto => PresentTheme::Dark,
            PresentTheme::Dark => PresentTheme::Light,
            PresentTheme::Light => PresentTheme::Auto,
        };
        cx.notify();
    }

    // ---------------------------------------------------------------- pointer & typing

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        if self.present.is_some() && !m.platform && !m.control && !m.alt {
            match ev.keystroke.key.as_str() {
                "o" => self.toggle_present_view(cx),
                "r" => self.toggle_present_progressive(cx),
                "t" => {
                    if let Some(ps) = &mut self.present {
                        ps.outline_open = !ps.outline_open;
                        cx.notify();
                    }
                }
                "n" => {
                    if let Some(ps) = &mut self.present {
                        ps.notes_open = !ps.notes_open;
                        cx.notify();
                    }
                }
                "d" => self.cycle_present_theme(cx),
                "home" => self.jump_present(0, cx),
                "end" => {
                    let last = self.present.as_ref().map_or(0, |p| p.slides.len().saturating_sub(1));
                    self.jump_present(last, cx);
                }
                "pagedown" => self.step_present(1, cx),
                "pageup" => self.step_present(-1, cx),
                _ => {}
            }
        }
        // Direct text & IME input on a selected node is handled by `EntityInputHandler` below so
        // macOS IME compositions (e.g. Pinyin `wo -> 我`) never duplicate the first raw keystroke.
    }

    fn can_take_direct_input(&self) -> bool {
        !self.is_read_only()
            && self.present.is_none()
            && (!self.selection_cleared || self.table_sel.is_some())
            && self.editing.is_none()
            && self.note_editor.is_none()
            && self.link_editor.is_none()
            && self.tag_editor.is_none()
            && self.search.is_none()
            && self.context_menu.is_none()
            && self.lightbox_node.is_none()
            && self.pending_import.is_none()
    }

    fn find_drop_target(&self, dragged_id: &str, dragged_ids: &[NodeId], pt: [f32; 2]) -> Option<DropTarget> {
        let drop = self.layout.compute_drop_target(&self.editor.map, dragged_id, pt)?;
        if dragged_ids.len() > 1 {
            let parent_id = match drop.position {
                fdl_core::mindmap::DropPosition::Into => drop.target_id.clone(),
                fdl_core::mindmap::DropPosition::Before | fdl_core::mindmap::DropPosition::After => {
                    self.editor.map.parent_of(&drop.target_id)?.0.id.clone()
                }
            };
            if dragged_ids.iter().any(|id| {
                id == &drop.target_id
                    || id == &parent_id
                    || self.editor.map.find(id).is_some_and(|n| n.contains(&drop.target_id) || n.contains(&parent_id))
            }) {
                return None;
            }
        }
        Some(drop)
    }

    fn on_right_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.present.is_some() { return; }
        self.more_menu_open = false;
        self.more_submenu = None;
        self.context_menu = None;
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        self.camera_anim = None;
        self.right_pan = Some((self.pan, ev.position, false));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_right_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, _, was_drag)) = self.right_pan.take() else { return };
        if was_drag {
            cx.notify();
            return;
        }
        if self.present.is_some() { return; }
        self.open_context_menu_at(ev.position, window, cx);
    }

    fn open_context_menu_at(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_read_only() { return; }
        let pt = self.view().to_scene(position);
        let b = self.bounds.get();
        let local = [f32::from(position.x - b.origin.x), f32::from(position.y - b.origin.y)];
        let target = if let Some((n, r, c)) = self.layout.hit_table_cell(pt[0], pt[1])
            && !(self.editor.has_multi_selection()
                && !self.selection_cleared
                && self.editor.selected_ids().iter().any(|sid| sid == &n.id))
        {
            let id = n.id.clone();
            self.selection_cleared = false;
            self.editor.select(&id);
            let inside_sel = self.table_sel_range().is_some_and(|(sid, (r0, c0, r1, c1))| {
                sid == id && r >= r0 && r <= r1 && c >= c0 && c <= c1
            });
            if !inside_sel {
                self.table_sel = Some(TableSelection { node_id: id.clone(), anchor: (r, c), head: (r, c), dragging: false });
            }
            ContextTarget::TableCell(id, r, c)
        } else if let Some(n) = self.layout.hit_node(pt[0], pt[1]) {
            let id = n.id.clone();
            self.table_sel = None;
            // Preserve existing multi-selection when right-clicking any already-selected node
            if self.selection_cleared || !self.editor.selected_ids().iter().any(|sid| sid == &id) {
                self.editor.select(&id);
            }
            self.selection_cleared = false;
            ContextTarget::Node(id)
        } else if let Some(rel) = self.layout.hit_relationship(&self.editor.map, pt[0], pt[1]) {
            self.table_sel = None;
            ContextTarget::Relationship(rel.id.clone())
        } else {
            self.table_sel = None;
            ContextTarget::Canvas(pt)
        };
        self.context_menu = Some(ContextMenu { pos: local, target, submenu: None });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.close_dropdowns();
        let prev_edit_cell = self.editing.as_ref().and_then(|e| match &e.target {
            EditTarget::TableCell(id, r, c) => Some((id.clone(), *r, *c)),
            _ => None,
        });
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.tag_editor.is_some() { self.close_tag_editor(window, cx); }
        window.focus(&self.focus, cx);

        if ev.button == MouseButton::Middle {
            self.camera_anim = None;
            self.pan_drag = Some((MouseButton::Middle, self.pan, ev.position));
            cx.notify();
            return;
        }
        if ev.button != MouseButton::Left { return; }
        self.camera_anim = None;

        let pt = self.view().to_scene(ev.position);
        // Presentation mode (Canvas view): clicking a visible node jumps to its slide (or parent chapter);
        // double-click toggles overview; empty canvas pans.
        if self.present.is_some() {
            let vis = self.present_visible_set();
            if let Some(n) = self.layout.hit_node(pt[0], pt[1])
                && vis.as_ref().is_none_or(|v| v.contains(&n.id))
            {
                let id = n.id.clone();
                let slide_idx = self.present.as_ref().and_then(|p| {
                    p.slides.iter().position(|s| s == &id).or_else(|| {
                        self.editor.map.parent_of(&id)
                            .and_then(|(par, _)| p.slides.iter().position(|s| s == &par.id))
                    })
                });
                if let Some(idx) = slide_idx {
                    self.jump_present(idx, cx);
                    return;
                }
            }
            if ev.click_count >= 2 {
                self.toggle_present_overview(cx);
                return;
            }
            self.pan_drag = Some((MouseButton::Left, self.pan, ev.position));
            cx.notify();
            return;
        }
        // Clickable tag pills & inline `#tag` capsules -> 1-click toggle tag filter!
        if ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift {
            let hit_tag = self.tag_hits.borrow().iter().rev().find(|(_, r)| {
                ev.position.x >= r.origin.x - px(2.)
                    && ev.position.x <= r.origin.x + r.size.width + px(2.)
                    && ev.position.y >= r.origin.y - px(2.)
                    && ev.position.y <= r.origin.y + r.size.height + px(2.)
            }).map(|(t, _)| t.clone());
            if let Some(tag) = hit_tag {
                if self.filter.tag.as_deref() == Some(tag.as_str()) {
                    self.filter.tag = None;
                    if !self.filter.is_active() { self.filter_open = false; }
                } else {
                    self.filter.tag = Some(tag);
                    self.filter_open = true;
                    self.reveal_filter_matches();
                }
                cx.notify();
                return;
            }
        }
        // 0. Active linking mode: clicking a target node creates a relationship
        if let Some((from_id, _)) = self.linking.take() {
            if let Some(target) = self.layout.hit_node(pt[0], pt[1])
                && self.editor.add_relationship(&from_id, &target.id, None).is_some()
            {
                self.emit_changed_preserving_view(cx);
                return;
            }
            cx.notify();
            return;
        }
        // 1. Collapse/expand badge hit
        if let Some(n) = self.layout.hit_badge(pt[0], pt[1]) {
            let id = n.id.clone();
            self.do_toggle_collapse(&id, cx);
            return;
        }
        // 1a. Node hyperlink click -> jump to internal node or open external URL
        if let Some(n) = self.layout.hit_link(pt[0], pt[1])
            && let Some(url) = n.link.clone()
        {
            self.activate_link(&url, cx);
            return;
        }
        // 1a2. Embedded image click -> open Image Lightbox preview & resize modal
        if ev.click_count == 1
            && let Some(n) = self.layout.hit_image(pt[0], pt[1])
        {
            let id = n.id.clone();
            self.editor.select(&id);
            self.lightbox_node = Some(id);
            cx.notify();
            return;
        }
        // 1a2b. Embedded table column border drag -> live resize column width
        if ev.click_count == 1
            && let Some((n, col)) = self.layout.hit_table_col_border(pt[0], pt[1])
        {
            let id = n.id.clone();
            let cur_w = n.table.as_ref().and_then(|t| t.col_widths.get(col).copied()).unwrap_or(80.);
            let orig_saved = self.editor.map.find(&id)
                .and_then(|nd| nd.table.as_ref())
                .and_then(|t| t.col_widths.get(col).copied())
                .filter(|&w| w > 0);
            self.editor.select(&id);
            self.table_col_resize = Some((id, col, pt[0], orig_saved, cur_w));
            cx.notify();
            return;
        }
        // 1a2c. Embedded table cell press -> drag to multi-select (for merge/bg/valign), Shift+Click
        // extends range, single-click edits inline on release (double-click edits immediately).
        if let Some((n, r, c)) = self.layout.hit_table_cell(pt[0], pt[1])
        {
            let id = n.id.clone();
            self.editor.select(&id);
            if ev.modifiers.shift {
                let anchor = self.table_sel.as_ref().filter(|s| s.node_id == id).map(|s| s.anchor)
                    .or_else(|| prev_edit_cell.as_ref().filter(|(eid, _, _)| eid == &id).map(|(_, er, ec)| (*er, *ec)))
                    .unwrap_or((r, c));
                self.table_sel = Some(TableSelection { node_id: id, anchor, head: (r, c), dragging: false });
                cx.notify();
                return;
            }
            if ev.click_count >= 2 {
                self.table_sel = None;
                self.begin_edit_table_cell(&id, r, c, true, window, cx);
                return;
            }
            self.table_sel = Some(TableSelection { node_id: id, anchor: (r, c), head: (r, c), dragging: true });
            cx.notify();
            return;
        }
        self.table_sel = None;
        // 1a3. Callout bubble double-click -> inline edit callout text
        if ev.click_count >= 2
            && let Some(co) = self.layout.hit_callout(pt[0], pt[1])
        {
            let nid = co.node_id.clone();
            self.begin_edit_callout(&nid, window, cx);
            return;
        }
        // 1b. Boundary label pill double-click -> inline edit boundary title
        if ev.click_count >= 2
            && let Some(bd) = self.layout.hit_boundary_label(pt[0], pt[1])
        {
            let nid = bd.node_id.clone();
            self.begin_edit_boundary(&nid, window, cx);
            return;
        }
        // 1c. Summary card double-click -> inline edit summary text
        if ev.click_count >= 2
            && let Some(sm) = self.layout.hit_summary(pt[0], pt[1])
        {
            let nid = sm.node_id.clone();
            self.begin_edit_summary(&nid, window, cx);
            return;
        }
        // 1d. Relationship midpoint: double-click edits label; single-click drag bends curve!
        if !self.is_read_only()
            && let Some(rel) = self.layout.hit_relationship(&self.editor.map, pt[0], pt[1])
        {
            let rid = rel.id.clone();
            if ev.click_count >= 2 {
                self.begin_edit_relationship(&rid, window, cx);
            } else {
                let orig_off = rel.ctrl_offset.unwrap_or([0., 0.]);
                self.rel_drag = Some((rid, orig_off, pt));
            }
            return;
        }
        // 2. Checkbox hit
        if !self.is_read_only()
            && let Some(n) = self.layout.hit_checkbox(pt[0], pt[1])
        {
            let id = n.id.clone();
            if self.editor.toggle_todo_checked(&id) {
                self.emit_changed_preserving_view(cx);
            }
            return;
        }
        // 2a. Inline note subtitle click -> directly open Note editor popover
        if !self.is_read_only() && ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift
            && let Some(n) = self.layout.hit_note(pt[0], pt[1])
        {
            let id = n.id.clone();
            self.editor.select(&id);
            self.open_note(&id, window, cx);
            return;
        }
        // 2b. Summary curly-brace endpoint handle -> drag to expand/shrink summarized child range!
        if !self.is_read_only() && ev.click_count == 1
            && let Some((sm, is_start)) = self.layout.hit_summary_handle(pt[0], pt[1])
        {
            let sm_id = sm.node_id.clone();
            let owner_id = sm.owner_id.clone();
            let vertical = sm.vertical;
            let (orig_s, orig_e) = (sm.start_idx, sm.end_idx);
            self.selection_cleared = false;
            self.editor.select(&sm_id);
            self.summary_drag = Some((sm_id, owner_id, is_start, vertical, orig_s, orig_e));
            cx.notify();
            return;
        }
        // 2c. Right edge of a node -> double-click resets to map default; single-click drags to customize wrap width
        if !self.is_read_only()
            && let Some(n) = self.layout.hit_node_resize_edge(pt[0], pt[1])
        {
            let id = n.id.clone();
            self.selection_cleared = false;
            self.editor.select(&id);
            if ev.click_count >= 2 {
                if self.editor.set_node_max_width(&id, None) {
                    self.emit_changed_preserving_view(cx);
                }
                return;
            }
            let orig_saved = self.editor.map.find(&id).and_then(|nd| nd.max_width);
            let orig_w = orig_saved.map(|w| w as f32).unwrap_or_else(|| {
                if n.is_card() {
                    (n.w - fdl_core::mindmap::CARD_BODY_PAD_X * 2.).max(fdl_core::mindmap::CARD_MIN_W - fdl_core::mindmap::CARD_BODY_PAD_X * 2.)
                } else {
                    n.text_max_w()
                }
            });
            self.width_resize = Some((id, pt[0], orig_saved, orig_w));
            cx.notify();
            return;
        }
        // 3. Node hit -> select (Cmd/Shift+Click toggles multi-select; double-click edits; drag reparents/moves)
        if let Some(n) = self.layout.hit_node(pt[0], pt[1]) {
            let id = n.id.clone();
            if ev.modifiers.platform || ev.modifiers.shift {
                if self.selection_cleared {
                    self.selection_cleared = false;
                    self.editor.select(&id);
                } else {
                    self.editor.toggle_select(&id);
                }
                cx.notify();
                return;
            }
            let already_in_multi = !self.selection_cleared
                && self.editor.has_multi_selection()
                && self.editor.selected_ids().iter().any(|sid| sid == &id);
            self.selection_cleared = false;
            if !already_in_multi {
                self.editor.select(&id);
            }
            if self.text_painter.is_some() {
                if already_in_multi { self.editor.select(&id); }
                self.begin_edit(&id, false, window, cx);
            } else if ev.click_count >= 2 {
                if already_in_multi { self.editor.select(&id); }
                self.begin_edit(&id, true, window, cx);
            } else {
                let movable_ids: Vec<NodeId> = if already_in_multi {
                    self.editor.selected_ids().into_iter()
                        .filter(|nid| {
                            !self.editor.map.is_root(nid)
                                && !self.editor.map.is_summary_root(nid)
                                && self.drill_root.as_deref() != Some(nid.as_str())
                        })
                        .collect()
                } else if !self.editor.map.is_root(&id)
                    && !self.editor.map.is_summary_root(&id)
                    && self.drill_root.as_deref() != Some(id.as_str())
                {
                    vec![id.clone()]
                } else {
                    vec![]
                };
                if !self.is_read_only() && !movable_ids.is_empty() {
                    let anchor_id = if movable_ids.iter().any(|nid| nid == &id) { id.clone() } else { movable_ids[0].clone() };
                    self.node_drag = Some(NodeDrag {
                        id: anchor_id,
                        ids: movable_ids,
                        collapse_on_click: already_in_multi,
                        start_pos: ev.position,
                        active: false,
                        cur_scene: pt,
                        target: None,
                    });
                } else if already_in_multi {
                    self.editor.select(&id);
                }
                cx.notify();
            }
            return;
        }
        // 4. Empty canvas: single/double-click clears node selection; double-click also fits; Option+drag pans; drag marquee-selects
        if ev.click_count >= 2 {
            self.clear_canvas_selection();
            self.fit_to_view();
            cx.notify();
            return;
        }
        if ev.modifiers.alt {
            self.pan_drag = Some((MouseButton::Left, self.pan, ev.position));
            cx.notify();
            return;
        }
        let additive = ev.modifiers.shift || ev.modifiers.platform;
        let base = if additive && !self.selection_cleared { self.editor.selected_ids() } else { Vec::new() };
        if !additive {
            self.clear_canvas_selection();
        }
        self.marquee = Some(MarqueeState {
            start_scene: pt,
            end_scene: pt,
            start_pos: ev.position,
            active: false,
            additive,
            base,
        });
        cx.notify();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.minimap_drag.is_some() {
            self.drag_minimap(ev, cx);
            return;
        }
        if let Some((orig_pan, start_pos, dragged)) = &mut self.right_pan {
            if ev.pressed_button.is_none() {
                self.right_pan = None;
                cx.notify();
                return;
            }
            let dx = f32::from(ev.position.x - start_pos.x);
            let dy = f32::from(ev.position.y - start_pos.y);
            if !*dragged {
                if dx.hypot(dy) >= 5. {
                    // Start panning smoothly from the threshold point without a 5px snap
                    *dragged = true;
                    *orig_pan = self.pan;
                    *start_pos = ev.position;
                    cx.notify();
                }
                return;
            }
            self.pan = [orig_pan[0] + dx, orig_pan[1] + dy];
            cx.notify();
            return;
        }
        if let Some((_, orig_pan, start_pos)) = self.pan_drag {
            if ev.pressed_button.is_none() {
                self.pan_drag = None;
                cx.notify();
                return;
            }
            self.pan = [
                orig_pan[0] + f32::from(ev.position.x - start_pos.x),
                orig_pan[1] + f32::from(ev.position.y - start_pos.y),
            ];
            cx.notify();
            return;
        }
        let pt = self.view().to_scene(ev.position);
        if let Some((ref rid, orig_off, start_pt)) = self.rel_drag {
            if ev.pressed_button.is_none() {
                self.rel_drag = None;
                return;
            }
            let next_off = [orig_off[0] + (pt[0] - start_pt[0]) * 2., orig_off[1] + (pt[1] - start_pt[1]) * 2.];
            if let Some(r) = self.editor.map.relationships.iter_mut().find(|r| r.id == *rid) {
                r.ctrl_offset = Some(next_off);
                cx.notify();
            }
            return;
        }
        if let Some((ref id, col, start_x, _, orig_w)) = self.table_col_resize {
            let next_w = (orig_w + (pt[0] - start_x)).clamp(50., 420.).round() as u16;
            if let Some(tbl) = self.editor.map.find_mut(id).and_then(|n| n.table.as_mut()) {
                let changed = tbl.set_col_width(col, Some(next_w));
                if changed {
                    self.relayout();
                    cx.notify();
                }
            }
            return;
        }
        if let Some(sel) = &mut self.table_sel
            && sel.dragging
        {
            let sid = sel.node_id.clone();
            if let Some((n, r, c)) = self.layout.hit_table_cell(pt[0], pt[1])
                && n.id == sid
                && sel.head != (r, c)
            {
                sel.head = (r, c);
                cx.notify();
            }
            return;
        }
        if let Some((ref id, start_x, _, orig_w)) = self.width_resize {
            if ev.pressed_button.is_none() {
                self.width_resize = None;
                return;
            }
            let next_w = (orig_w + (pt[0] - start_x)).clamp(100., 960.).round() as u16;
            if let Some(n) = self.editor.map.find_mut(id)
                && n.max_width != Some(next_w)
            {
                n.max_width = Some(next_w);
                self.relayout();
                cx.notify();
            }
            return;
        }
        if let Some(m) = &mut self.marquee {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.marquee = None;
                cx.notify();
                return;
            }
            let dx = f32::from(ev.position.x - m.start_pos.x);
            let dy = f32::from(ev.position.y - m.start_pos.y);
            if !m.active && (dx * dx + dy * dy).sqrt() >= 3. {
                m.active = true;
            }
            m.end_scene = pt;
            if m.active {
                let rect = [m.start_scene[0], m.start_scene[1], m.end_scene[0], m.end_scene[1]];
                let hits = self.layout.nodes_in_rect(rect);
                if m.additive {
                    let mut merged = m.base.clone();
                    for id in hits {
                        if !merged.contains(&id) { merged.push(id); }
                    }
                    if !merged.is_empty() {
                        self.selection_cleared = false;
                        self.editor.set_selection(merged);
                    }
                } else if !hits.is_empty() {
                    self.selection_cleared = false;
                    self.editor.set_selection(hits);
                } else {
                    self.clear_canvas_selection();
                }
            }
            cx.notify();
            return;
        }
        if let Some((sm_id, owner_id, is_start, vertical, _, _)) = &self.summary_drag {
            if ev.pressed_button != Some(MouseButton::Left) {
                let (sm_id, _, _, _, orig_s, orig_e) = self.summary_drag.take().unwrap();
                let final_range = self.editor.summary_range_of(&sm_id);
                if let Some((fs, fe)) = final_range && (fs, fe) != (orig_s, orig_e) {
                    self.editor.set_summary_range_live(&sm_id, orig_s, orig_e);
                    if self.editor.set_summary_range(&sm_id, fs, fe) {
                        self.emit_changed_preserving_view(cx);
                    }
                }
                cx.notify();
                return;
            }
            let (sm_id, owner_id, is_start, vertical) = (sm_id.clone(), owner_id.clone(), *is_start, *vertical);
            if let Some(owner) = self.editor.map.find(&owner_id)
                && let Some((cur_s, cur_e)) = self.editor.summary_range_of(&sm_id)
            {
                let cur_side = owner.children.get(cur_s)
                    .and_then(|c| self.layout.node(&c.id))
                    .map(|nb| nb.side);
                let closest = owner.children.iter().enumerate()
                    .filter_map(|(i, c)| {
                        let nb = self.layout.node(&c.id)?;
                        if cur_side.is_some_and(|s| nb.side != s) { return None; }
                        let dist = if vertical { (nb.cx() - pt[0]).abs() } else { (nb.cy() - pt[1]).abs() };
                        Some((i, dist))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i);
                if let Some(target_i) = closest {
                    let (ns, ne) = if is_start {
                        (target_i.min(cur_e), cur_e)
                    } else {
                        (cur_s, target_i.max(cur_s))
                    };
                    if self.editor.set_summary_range_live(&sm_id, ns, ne) {
                        self.relayout();
                        cx.notify();
                    }
                }
            }
            return;
        }
        if let Some((_, cur)) = &mut self.linking {
            *cur = pt;
            cx.notify();
            return;
        }
        if let Some(drag) = &mut self.node_drag {
            let dist = (f32::from(ev.position.x - drag.start_pos.x).powi(2)
                + f32::from(ev.position.y - drag.start_pos.y).powi(2)).sqrt();
            if dist > 6. { drag.active = true; }
            if drag.active {
                drag.cur_scene = pt;
                let id = drag.id.clone();
                let ids = drag.ids.clone();
                let target = self.find_drop_target(&id, &ids, pt);
                if let Some(d) = &mut self.node_drag { d.target = target; }
                cx.notify();
            }
            return;
        }
        let next_sm_handle = self.present.is_none()
            .then(|| self.layout.hit_summary_handle(pt[0], pt[1]).map(|(sm, is_s)| (sm.node_id.clone(), is_s, sm.vertical)))
            .flatten();
        let next_resize = self.present.is_none()
            && next_sm_handle.is_none()
            && (self.layout.hit_node_resize_edge(pt[0], pt[1]).is_some()
                || self.layout.hit_table_col_border(pt[0], pt[1]).is_some());
        let next_hover = self.layout.hit_node(pt[0], pt[1])
            .or_else(|| self.layout.hit_badge(pt[0], pt[1]))
            .map(|n| n.id.clone());
        if next_hover != self.hover_id || next_resize != self.hover_resize || next_sm_handle != self.hover_summary_handle {
            self.hover_id = next_hover;
            self.hover_resize = next_resize;
            self.hover_summary_handle = next_sm_handle;
            cx.notify();
        }
    }

    fn table_sel_range(&self) -> Option<(NodeId, (usize, usize, usize, usize))> {
        let sel = self.table_sel.as_ref()?;
        let tbl = self.editor.map.find(&sel.node_id)?.table.as_ref()?;
        Some((sel.node_id.clone(), tbl.expand(sel.anchor, sel.head)))
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((btn, _, _)) = self.pan_drag {
            if ev.button == btn {
                self.pan_drag = None;
                cx.notify();
            }
            if ev.button == MouseButton::Middle {
                return;
            }
        } else if ev.button == MouseButton::Middle {
            return;
        }
        if self.minimap_drag.take().is_some() {
            cx.notify();
        }
        if let Some((id, col, _, orig_saved, _)) = self.table_col_resize.take() {
            let final_w = self.editor.map.find(&id)
                .and_then(|n| n.table.as_ref())
                .and_then(|t| t.col_widths.get(col).copied())
                .filter(|&w| w > 0);
            if let Some(tbl) = self.editor.map.find_mut(&id).and_then(|n| n.table.as_mut()) {
                tbl.set_col_width(col, orig_saved);
            }
            if final_w != orig_saved && self.editor.set_table_col_width(&id, col, final_w) {
                self.emit_changed_preserving_view(cx);
            }
            return;
        }
        if let Some(sel) = &mut self.table_sel
            && sel.dragging
        {
            sel.dragging = false;
            let same_cell = sel.anchor == sel.head;
            let (id, (r, c)) = (sel.node_id.clone(), sel.anchor);
            if same_cell {
                self.table_sel = None;
                self.begin_edit_table_cell(&id, r, c, false, window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if let Some((rid, orig_off, _)) = self.rel_drag.take() {
            let final_off = self.editor.map.relationships.iter().find(|r| r.id == rid).and_then(|r| r.ctrl_offset);
            if let Some(r) = self.editor.map.relationships.iter_mut().find(|r| r.id == rid) {
                r.ctrl_offset = (orig_off != [0., 0.]).then_some(orig_off);
            }
            if final_off != Some(orig_off) && self.editor.set_relationship_ctrl_offset(&rid, final_off) {
                self.emit_changed_preserving_view(cx);
            }
            return;
        }
        if let Some((id, _, orig_saved, _)) = self.width_resize.take() {
            let final_w = self.editor.map.find(&id).and_then(|n| n.max_width);
            if let Some(n) = self.editor.map.find_mut(&id) {
                n.max_width = orig_saved;
            }
            if final_w != orig_saved && self.editor.set_node_max_width(&id, final_w) {
                self.emit_changed_preserving_view(cx);
            }
            return;
        }
        if let Some((sm_id, _, _, _, orig_s, orig_e)) = self.summary_drag.take() {
            let final_range = self.editor.summary_range_of(&sm_id);
            if let Some((fs, fe)) = final_range && (fs, fe) != (orig_s, orig_e) {
                self.editor.set_summary_range_live(&sm_id, orig_s, orig_e);
                if self.editor.set_summary_range(&sm_id, fs, fe) {
                    self.emit_changed_preserving_view(cx);
                }
            }
            cx.notify();
            return;
        }
        if let Some(m) = self.marquee.take() {
            if !m.active && !m.additive && self.editor.has_multi_selection() {
                let keep = self.editor.selected.clone();
                self.editor.select(&keep);
            }
            cx.notify();
        }
        if let Some(drag) = self.node_drag.take() {
            if drag.active {
                if let Some(drop) = drag.target {
                    let moved = if drag.ids.len() > 1 {
                        self.editor.apply_drop_many(&drag.ids, &drop)
                    } else {
                        self.editor.apply_drop(&drag.id, &drop)
                    };
                    if moved {
                        self.emit_changed_preserving_view(cx);
                        return;
                    }
                } else if drag.ids.len() == 1
                    && self.editor.map.is_floating_root(&drag.id)
                    && self.editor.move_floating(&drag.id, drag.cur_scene[0], drag.cur_scene[1])
                {
                    self.emit_changed_preserving_view(cx);
                    return;
                }
            } else if drag.collapse_on_click {
                self.editor.select(&drag.id);
            }
            cx.notify();
        }
    }

    fn on_scroll_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = ev.delta.pixel_delta(px(20.));
        if ev.modifiers.control || ev.modifiers.platform {
            let dy = f32::from(delta.y);
            let factor = (1. + dy * 0.004).clamp(0.8, 1.25);
            self.zoom_at(factor, Some(ev.position), cx);
        } else {
            self.pan[0] += f32::from(delta.x);
            self.pan[1] += f32::from(delta.y);
        }
        // Keep active mouse-pan anchors aligned so wheel/trackpad nudges during drag never yank back
        if let Some((_, orig_pan, start_pos)) = &mut self.pan_drag {
            *orig_pan = self.pan;
            *start_pos = ev.position;
        }
        if let Some((orig_pan, start_pos, true)) = &mut self.right_pan {
            *orig_pan = self.pan;
            *start_pos = ev.position;
        }
        cx.notify();
    }

    fn has_active_drag(&self) -> bool {
        self.pan_drag.is_some()
            || self.right_pan.is_some()
            || self.minimap_drag.is_some()
            || self.marquee.as_ref().is_some_and(|m| m.active)
            || self.node_drag.as_ref().is_some_and(|d| d.active)
            || self.width_resize.is_some()
            || self.table_col_resize.is_some()
            || self.rel_drag.is_some()
            || self.summary_drag.is_some()
            || self.table_sel.as_ref().is_some_and(|s| s.dragging)
    }

    // ---------------------------------------------------------------- chrome

    fn layout_label(kind: LayoutKind) -> &'static str {
        match kind {
            LayoutKind::MindMap => tr("思维导图", "Mind Map"),
            LayoutKind::LogicRight => tr("右逻辑图", "Logic Right"),
            LayoutKind::LogicLeft => tr("左逻辑图", "Logic Left"),
            LayoutKind::OrgDown => tr("组织架构", "Org Chart"),
            LayoutKind::Fishbone => tr("鱼骨图", "Fishbone"),
            LayoutKind::Timeline => tr("时间轴", "Timeline"),
            LayoutKind::Tree => tr("树状图", "Tree"),
            LayoutKind::Brace => tr("括号图", "Brace"),
            LayoutKind::Matrix => tr("矩阵图", "Matrix"),
        }
    }

    /// Active status banners (Text Format Painter, Cloze study bar, hidden-todos notice, drill-down path, filter bar).
    /// Only rendered when at least one banner is active — otherwise the top of the canvas stays 100% clean.
    fn render_status_banners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let show_readonly = self.editor.is_read_only();
        let show_painter = self.text_painter.is_some();
        let done_n = if self.editor.map.hide_completed { self.editor.map.completed_todo_count() } else { 0 };
        let show_hidden_done = self.editor.map.hide_completed && done_n > 0;
        let show_drill = self.drill_root.is_some();
        let show_filter = self.filter_open && self.search.is_none();
        if !show_readonly && !show_painter && !show_hidden_done && !show_drill && !show_filter {
            return None;
        }
        let canvas_w = f32::from(self.bounds.get().size.width);
        let search_open = self.search.is_some();
        let narrow_under_search = search_open && canvas_w > 1. && canvas_w < 840.;
        let top_y = if narrow_under_search {
            let rep_open = self.search.as_ref().is_some_and(|s| s.replace_open);
            16. + if rep_open { 92. } else { 52. } + if self.filter_open { 86. } else { 0. }
        } else {
            12.
        };
        let right_pad = if search_open && !narrow_under_search { 388. } else { 64. };
        Some(
            div()
                .absolute()
                .top(px(top_y))
                .left_0()
                .right_0()
                .pl(px(64.))
                .pr(px(right_pad))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                    if !me.focus.contains_focused(window, cx) {
                        window.focus(&me.focus, cx);
                    }
                    cx.stop_propagation();
                }))
                .when(show_readonly, |d| {
                    let ver = self.editor.map.version;
                    let msg = format!(
                        "{} (v{ver} > v{})，{}",
                        tr("此导图由更高版本创建", "Created by a newer format version"),
                        fdl_core::mindmap::FORMAT_VERSION,
                        tr("当前以只读模式打开以防丢失新版本数据", "opened read-only to preserve unknown fields")
                    );
                    d.child(
                        Toolbar::new("mindmap-readonly-bar").child(
                            div()
                                .px(px(10.))
                                .py(px(2.))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(design::color::destructive())
                                .child(msg),
                        ),
                    )
                })
                .when_some(self.text_painter, |d, tp| {
                    let st = tp.style;
                    let is_dark = crate::theme::dark();
                    let fg: Hsla = match st.color {
                        Some(c) => rgb(c.hex(is_dark)).into(),
                        None => design::color::foreground(),
                    };
                    let bg: Option<Hsla> = match st.highlight {
                        Some(h) => {
                            let (hex, a) = h.canvas_bg(is_dark);
                            Some(design::alpha(rgb(hex).into(), a))
                        }
                        None if st.code => Some(design::color::muted()),
                        None => None,
                    };
                    let preview = div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if st.cloze { render::selection_ring_color() } else { design::color::border() })
                        .bg(bg.unwrap_or_else(design::color::background))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(fg)
                        .when(st.bold, |p| p.font_weight(FontWeight::BOLD))
                        .when(st.italic, |p| p.italic())
                        .when(st.underline || st.cloze, |p| p.underline())
                        .when(st.strikethrough, |p| p.line_through())
                        .when(st.code, |p| p.font_family(crate::theme::MONO_FONT))
                        .child("Aa");
                    let hint = if tp.locked {
                        tr("连续文字格式刷 · 拖选多处文字或单击其他节点应用", "Locked Format Painter · Drag text or click another node")
                    } else {
                        tr("文字格式刷 · 拖选文字或单击其他节点进入刷字", "Format Painter · Drag text or click another node")
                    };
                    d.child(
                        Toolbar::new("mindmap-text-painter-bar")
                            .occlude()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(6.))
                                    .child(crate::ui::icon("paintbrush", 14., design::color::foreground()))
                                    .child(preview)
                                    .child(div().text_size(px(11.5)).text_color(design::color::muted_foreground()).child(hint)),
                            )
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Button::ghost("mm-tp-all")
                                    .sized(ButtonSize::Sm)
                                    .label(tr("刷整节点", "Apply to Node"))
                                    .tip(tr("将文字格式直接应用到当前选中节点的全部文字", "Apply sampled text style to the whole selected node"), None)
                                    .on_click(cx.listener(|me, _, window, cx| me.apply_text_painter_to_selected_node(window, cx))),
                            )
                            .child(
                                Toggle::tool("mm-tp-lock")
                                    .pressed(tp.locked)
                                    .label(tr("连续", "Lock"))
                                    .tip(tr("开启后可连续给多处文字刷格式", "Keep painter active across multiple selections"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if let Some(p) = &mut me.text_painter {
                                            p.locked = !p.locked;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(
                                Button::ghost("mm-tp-exit")
                                    .sized(ButtonSize::Xs)
                                    .icon("x")
                                    .tip(tr("退出文字格式刷", "Exit Format Painter"), Some("Esc"))
                                    .on_click(cx.listener(|me, _, _, cx| me.exit_text_painter(cx))),
                            ),
                    )
                })
                .when(show_hidden_done, |d| {
                    d.child(
                        Toolbar::new("mindmap-hidden-done-bar")
                            .child(
                                div().px(px(8.)).text_size(px(11.5)).font_weight(FontWeight::MEDIUM)
                                    .text_color(design::color::muted_foreground())
                                    .child(format!("{} {done_n} {}", tr("已隐藏", "Hidden"), tr("项已完成待办", "completed todos"))),
                            )
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Button::ghost("mm-show-done")
                                    .sized(ButtonSize::Sm)
                                    .icon("eye-open")
                                    .label(tr("全部显示", "Show all"))
                                    .tip(tr("显示已完成的待办节点", "Show completed todos"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.set_hide_completed(false) { me.emit_changed(cx); }
                                    })),
                            ),
                    )
                })
                .when_some(self.drill_root.clone(), |d, dr_id| {
                    let crumbs = self.editor.map.ancestor_path(&dr_id);
                    d.child(
                        Toolbar::new("mindmap-drill-bar")
                            .child(
                                div().px(px(6.)).text_size(px(11.5)).font_weight(FontWeight::MEDIUM)
                                    .text_color(design::color::muted_foreground())
                                    .child(tr("聚焦分支:", "Drilled:")),
                            )
                            .children(crumbs.into_iter().enumerate().map(|(ci, cid)| {
                                let is_last = cid == dr_id;
                                let raw_title = self.editor.map.find(&cid).map(|n| strip_inline_formatting(&n.text)).unwrap_or_default();
                                let short: String = raw_title.chars().take(16).collect();
                                let lbl = if raw_title.chars().count() > 16 { format!("{short}…") } else { short };
                                let jump_id = cid.clone();
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .when(ci > 0, |x| x.child(div().text_size(px(11.)).text_color(design::color::muted_foreground()).child("›")))
                                    .child(
                                        Button::ghost(("mm-dr-c", ci))
                                            .sized(ButtonSize::Sm)
                                            .label(lbl)
                                            .disabled(is_last)
                                            .on_click(cx.listener(move |me, _, _, cx| me.do_drill_down(&jump_id, cx))),
                                    )
                            }))
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Button::ghost("mm-dr-exit")
                                    .sized(ButtonSize::Sm)
                                    .icon("x")
                                    .label(tr("返回全图", "Full map"))
                                    .tip(tr("退出下钻聚焦", "Exit drill down"), Some("Esc"))
                                    .on_click(cx.listener(|me, _, _, cx| me.exit_drill_down(cx))),
                            ),
                    )
                })
                .when(show_filter, |d| {
                    let tags = self.editor.map.all_tags();
                    let active = self.filter.is_active();
                    let match_count = if active { self.filter_matches().len() } else { self.layout.nodes.len() };
                    let count_lbl = if active {
                        format!("{} {match_count}", tr("匹配", "Matched"))
                    } else {
                        tr("点击条件筛选", "Pick filters").to_string()
                    };
                    d.child(
                        Toolbar::new("mindmap-filter-bar")
                            .children([(1u8, "P1"), (2u8, "P2"), (3u8, "P3")].into_iter().map(|(p, lbl)| {
                                let on = self.filter.priority == Some(p);
                                Toggle::tool(("mm-flt-p", p as usize)).label(lbl).pressed(on)
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        me.filter.priority = if on { None } else { Some(p) };
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    }))
                            }))
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Toggle::tool("mm-flt-todo-open").label(tr("未完成", "Open")).pressed(self.filter.todo == Some(false))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.filter.todo = if me.filter.todo == Some(false) { None } else { Some(false) };
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Toggle::tool("mm-flt-todo-done").label(tr("已完成", "Done")).pressed(self.filter.todo == Some(true))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.filter.todo = if me.filter.todo == Some(true) { None } else { Some(true) };
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    })),
                            )
                            .when(!tags.is_empty(), |t| t
                                .child(ButtonGroupSeparator::new())
                                .children(tags.into_iter().take(6).enumerate().map(|(i, tag)| {
                                    let on = self.filter.tag.as_deref() == Some(tag.as_str());
                                    let tc = tag.clone();
                                    Toggle::tool(("mm-flt-tag", i)).label(tag).pressed(on)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            me.filter.tag = if on { None } else { Some(tc.clone()) };
                                            me.reveal_filter_matches();
                                            cx.notify();
                                        }))
                                })))
                            .child(ButtonGroupSeparator::new())
                            .child(
                                div().px(px(6.)).text_size(px(11.5)).font_weight(FontWeight::MEDIUM)
                                    .text_color(design::color::muted_foreground())
                                    .child(count_lbl),
                            )
                            .when(active, |t| t.child(
                                Button::ghost("mm-flt-clear").sized(ButtonSize::Sm).label(tr("清除", "Clear"))
                                    .on_click(cx.listener(|me, _, _, cx| { me.filter.clear(); cx.notify(); })),
                            ))
                            .child(
                                Button::ghost("mm-flt-close").sized(ButtonSize::Sm).icon("x")
                                    .on_click(cx.listener(|me, _, _, cx| { me.filter_open = false; me.filter.clear(); cx.notify(); })),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    /// Compact 5-icon vertically centered far-right rail (Outline, Cloze | Style | Find, More).
    /// All secondary actions (Layout, View, Present, Focus, Filter, Import/Export, Undo/Redo) live
    /// cleanly inside the left-opening More menu or the Style & Layout panel.
    fn render_right_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let can_undo = self.editor.can_undo();
        let can_redo = self.editor.can_redo();
        let find_active = self.search.is_some() || self.filter_open || self.filter.is_active();
        let more_active = self.more_menu_open
            || self.focus_mode
            || self.editor.map.show_notes
            || self.editor.map.hide_completed
            || self.editor.map.image_display != ImageDisplayMode::Normal;

        let more_popover = self.more_menu_open.then(|| {
            let b = self.bounds.get();
            let canvas_w = f32::from(b.size.width);
            let canvas_h = f32::from(b.size.height);
            let rail_top = if canvas_h > 1. { ((canvas_h - 110.) * 0.5).max(16.) } else { 180. };
            let sub = self.more_submenu;
            fn close_sub(cx: &mut Context<MindMapView>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
                design::sub_hover(cx.listener(|me, on: &bool, _, cx| {
                    if *on && me.more_submenu.is_some() {
                        me.more_submenu = None;
                        cx.notify();
                    }
                }))
            }
            fn open_sub(kind: MoreSubmenu, cx: &mut Context<MindMapView>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
                design::sub_hover(cx.listener(move |me, on: &bool, _, cx| {
                    if *on && me.more_submenu != Some(kind) {
                        me.more_submenu = Some(kind);
                        cx.notify();
                    }
                }))
            }
            fn keep_sub_open(kind: MoreSubmenu, cx: &mut Context<MindMapView>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
                cx.listener(move |me, _, _, cx| {
                    if me.more_submenu != Some(kind) {
                        me.more_submenu = Some(kind);
                        cx.notify();
                    }
                })
            }

            let show_notes = self.editor.map.show_notes;
            let hide_done = self.editor.map.hide_completed;
            let done_n = self.editor.map.completed_todo_count();
            let img_mode = self.editor.map.image_display;
            let hide_lbl = if done_n > 0 {
                format!("{} ({done_n})", tr("隐藏已完成待办", "Hide completed"))
            } else {
                tr("隐藏已完成待办", "Hide completed").to_string()
            };
            let ro = self.is_read_only();
            let view_sub = Popover::new("mm-more-view-sub")
                .menu()
                .submenu()
                .w(px(design::menu_w::MD))
                .child(MenuItem::new("vw-notes").icon("sticky-note").label(tr("节点下内联显示备注", "Show notes inline")).selected(show_notes).disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| {
                        if me.is_read_only() { return; }
                        me.close_dropdowns();
                        if me.editor.toggle_show_notes() { me.emit_changed(cx); }
                    })))
                .child(MenuItem::new("vw-hide-done").icon("todo-check").label(hide_lbl).selected(hide_done).disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| {
                        if me.is_read_only() { return; }
                        me.close_dropdowns();
                        if me.editor.toggle_hide_completed() { me.emit_changed(cx); }
                    })))
                .child(MenuSeparator::new())
                .child(MenuItem::new("vw-img-n").icon("frame").label(tr("图片：完整显示", "Images: Full")).selected(img_mode == ImageDisplayMode::Normal).disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| {
                        if me.is_read_only() { return; }
                        me.close_dropdowns();
                        if me.editor.set_image_display(ImageDisplayMode::Normal) { me.emit_changed(cx); }
                    })))
                .child(MenuItem::new("vw-img-c").icon("frame").label(tr("图片：极简缩略图", "Images: Compact")).selected(img_mode == ImageDisplayMode::Compact).disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| {
                        if me.is_read_only() { return; }
                        me.close_dropdowns();
                        if me.editor.set_image_display(ImageDisplayMode::Compact) { me.emit_changed(cx); }
                    })))
                .child(MenuItem::new("vw-img-h").icon("eye").label(tr("图片：折叠为徽章", "Images: Badge only")).selected(img_mode == ImageDisplayMode::Hidden).disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| {
                        if me.is_read_only() { return; }
                        me.close_dropdowns();
                        if me.editor.set_image_display(ImageDisplayMode::Hidden) { me.emit_changed(cx); }
                    })))
                .child(MenuSeparator::new())
                .child(MenuItem::new("vw-d1").icon("list").label(tr("展开到第 1 层", "Level 1")).shortcut("⌥1").disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(1, cx))))
                .child(MenuItem::new("vw-d2").icon("list").label(tr("展开到第 2 层", "Level 2")).shortcut("⌥2").disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(2, cx))))
                .child(MenuItem::new("vw-d3").icon("list").label(tr("展开到第 3 层", "Level 3")).shortcut("⌥3").disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(3, cx))))
                .child(MenuItem::new("vw-dall").icon("expand").label(tr("全部展开", "Expand all")).shortcut("⌥0").disabled(ro)
                    .on_click(cx.listener(|me, _, _, cx| {
                        if me.is_read_only() { return; }
                        me.close_dropdowns();
                        if me.editor.expand_all() { me.emit_changed(cx); me.fit_to_view(); cx.notify(); }
                    })));

            let export_sub = Popover::new("mm-more-export-sub")
                .menu()
                .submenu()
                .w(px(design::menu_w::MD))
                .child(MenuItem::new("io-png").icon("export").label(tr("PNG 图片…", "PNG…"))
                    .on_click(cx.listener(|me, _, window, cx| { me.close_dropdowns(); me.do_export_png(window, cx); })))
                .child(MenuItem::new("io-png-tr").icon("export").label(tr("透明背景 PNG…", "Transparent PNG…"))
                    .on_click(cx.listener(|me, _, window, cx| { me.close_dropdowns(); me.do_export_png_transparent(window, cx); })))
                .child(MenuItem::new("io-svg").icon("export").label(tr("SVG 矢量图…", "SVG…"))
                    .on_click(cx.listener(|me, _, window, cx| { me.close_dropdowns(); me.do_export_svg(window, cx); })))
                .child(MenuItem::new("io-md").icon("file-text").label(tr("Markdown (.md)…", "Markdown (.md)…"))
                    .on_click(cx.listener(|me, _, window, cx| { me.close_dropdowns(); me.do_export_markdown(window, cx); })))
                .child(MenuItem::new("io-xmind").icon("export").label(tr("XMind (.xmind)…", "XMind (.xmind)…"))
                    .on_click(cx.listener(|me, _, window, cx| { me.close_dropdowns(); me.do_export_xmind(window, cx); })))
                .child(MenuItem::new("io-opml").icon("export").label(tr("OPML (.opml)…", "OPML (.opml)…"))
                    .on_click(cx.listener(|me, _, window, cx| { me.close_dropdowns(); me.do_export_opml(window, cx); })))
                .child(MenuSeparator::new())
                .child(MenuItem::new("io-copy-svg").icon("copy").label(tr("复制 SVG 代码", "Copy SVG"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_copy_svg(cx); })));

            let pop = Popover::new("mm-more-pop")
                .menu()
                .w(px(design::menu_w::MD))
                .child(MenuItem::new("mm-m-present").icon("layer-front").label(tr("演示模式", "Presentation")).shortcut("⇧⌘P")
                    .on_hover(close_sub(cx))
                    .on_click(cx.listener(|me, _, window, cx| me.start_present(window, cx))))
                .child(MenuItem::new("mm-m-focus").icon("eye").label(tr("分支聚焦", "Focus branch")).shortcut("⇧⌘F").selected(self.focus_mode)
                    .on_hover(close_sub(cx))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.focus_mode = !me.focus_mode; cx.notify(); })))
                .child(MenuSeparator::new())
                .child(
                    MenuItem::new("mm-m-view").icon("view-settings").label(tr("视图显示", "Display")).submenu(true).open(sub == Some(MoreSubmenu::View))
                        .on_hover(open_sub(MoreSubmenu::View, cx))
                        .on_click(keep_sub_open(MoreSubmenu::View, cx)),
                )
                .child(
                    MenuItem::new("mm-m-import").icon("import").label(tr("导入…", "Import…")).disabled(ro)
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| { if !me.is_read_only() { me.do_import_file(window, cx); } })),
                )
                .child(
                    MenuItem::new("mm-m-export").icon("export").label(tr("导出", "Export")).submenu(true).open(sub == Some(MoreSubmenu::Export))
                        .on_hover(open_sub(MoreSubmenu::Export, cx))
                        .on_click(keep_sub_open(MoreSubmenu::Export, cx)),
                )
                .child(MenuSeparator::new())
                .child(MenuItem::new("mm-m-undo").icon("arrow-undo").label(tr("撤销", "Undo")).shortcut("⌘Z").disabled(!can_undo)
                    .on_hover(close_sub(cx))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_undo(cx); })))
                .child(MenuItem::new("mm-m-redo").icon("arrow-redo").label(tr("重做", "Redo")).shortcut("⇧⌘Z").disabled(!can_redo)
                    .on_hover(close_sub(cx))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_redo(cx); })));

            let pos = point(b.origin.x + px((canvas_w - 60.).max(12.)), b.origin.y + px(rail_top));
            let row_h = design::menu::ROW_H;
            let base_y = 2. * row_h + design::menu::SEP_H;
            let sub_el = match sub {
                Some(MoreSubmenu::View) => Some((base_y, view_sub.into_any_element())),
                Some(MoreSubmenu::Export) => Some((base_y + 2. * row_h, export_sub.into_any_element())),
                None => None,
            };
            let mut overlays: Vec<AnyElement> = vec![
                deferred(
                    anchored()
                        .position(pos)
                        .anchor(Anchor::TopRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .occlude()
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                                    if !me.focus.contains_focused(window, cx) {
                                        window.focus(&me.focus, cx);
                                    }
                                    cx.stop_propagation();
                                }))
                                .child(pop),
                        ),
                )
                .with_priority(design::layer::MENU)
                .into_any_element(),
            ];
            if let Some((dy, sub_pop)) = sub_el {
                let sub_pos = point(pos.x - px(design::menu_w::MD + 4.), pos.y + px(dy));
                overlays.push(
                    deferred(
                        anchored()
                            .position(sub_pos)
                            .anchor(Anchor::TopRight)
                            .snap_to_window_with_margin(px(8.))
                            .child(
                                div()
                                    .occlude()
                                    .on_scroll(|_, _, cx| cx.stop_propagation())
                                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                    .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                                        if !me.focus.contains_focused(window, cx) {
                                            window.focus(&me.focus, cx);
                                        }
                                        cx.stop_propagation();
                                    }))
                                    .child(sub_pop),
                            ),
                    )
                    .with_priority(design::layer::DIALOG)
                    .into_any_element(),
                );
            }
            overlays
        });

        let rail_sep = || div().w(px(18.)).h(px(1.)).my(px(2.)).bg(design::color::border());

        let rail_pill = div()
            .id("mindmap-right-rail")
            .p(px(4.))
            .rounded(px(design::R + 2.))
            .bg(design::color::popover())
            .shadow(design::shadow::popover())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
            // ── Group 1: Design & Style (样式与画布：当前节点 / 画布与布局)
            .child(
                Toggle::new("mm-style")
                    .icon("palette")
                    .pressed(self.style_open && !self.is_read_only())
                    .disabled(self.is_read_only())
                    .tip(tr("样式与画布（当前节点 / 画布与布局）", "Style & Canvas (Node / Canvas)"), None)
                    .on_click(cx.listener(|me, _, window, cx| {
                        if me.is_read_only() { return; }
                        let next = !me.style_open;
                        me.close_dropdowns();
                        if next && me.selection_cleared {
                            me.style_tab = StyleTab::Canvas;
                        }
                        if next && me.search.is_some() {
                            me.close_search(window, cx);
                        }
                        me.style_open = next;
                        cx.notify();
                    })),
            )
            .child(rail_sep())
            // ── Group 3: Locate & Document (搜索与筛选 · 更多工具)
            .child(
                Toggle::new("mm-find")
                    .icon("search")
                    .pressed(find_active)
                    .tip(tr("搜索与筛选", "Find & Filter"), Some("⌘F"))
                    .on_click(cx.listener(|me, _, window, cx| {
                        me.close_dropdowns();
                        if me.search.is_some() {
                            me.close_search(window, cx);
                        } else {
                            me.open_search(false, window, cx);
                        }
                    })),
            )
            .child(
                Toggle::new("mm-more-menu")
                    .icon("ellipsis")
                    .pressed(more_active)
                    .tip(tr("更多（演示 / 聚焦 / 视图显示 / 导入导出）", "More (Present / Focus / Display / I/O)"), None)
                    .on_click(cx.listener(|me, _, _, cx| {
                        let next = !me.more_menu_open;
                        me.style_open = false;
                        me.context_menu = None;
                        me.more_menu_open = next;
                        me.more_submenu = None;
                        cx.notify();
                    })),
            )
            .children(more_popover.into_iter().flatten());

        div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(14.))
            .flex()
            .flex_col()
            .justify_center()
            .child(rail_pill)
    }

    fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let b = self.bounds.get();
        let anchor_pos = point(b.origin.x + px(menu.pos[0]), b.origin.y + px(menu.pos[1]));

        fn close_sub(cx: &mut Context<MindMapView>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
            design::sub_hover(cx.listener(|me, on: &bool, _, cx| {
                if *on && let Some(cm) = &mut me.context_menu && cm.submenu.is_some() {
                    cm.submenu = None;
                    cx.notify();
                }
            }))
        }
        fn open_sub(kind: CtxSubmenu, cx: &mut Context<MindMapView>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
            design::sub_hover(cx.listener(move |me, on: &bool, _, cx| {
                if *on && let Some(cm) = &mut me.context_menu && cm.submenu != Some(kind) {
                    cm.submenu = Some(kind);
                    cx.notify();
                }
            }))
        }
        fn toggle_sub(kind: CtxSubmenu, cx: &mut Context<MindMapView>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
            cx.listener(move |me, _, _, cx| {
                if let Some(cm) = &mut me.context_menu {
                    cm.submenu = if cm.submenu == Some(kind) { None } else { Some(kind) };
                    cx.notify();
                }
            })
        }
        /// Position a submenu `4px` off the parent menu's right edge, automatically flipping to the
        /// left edge (`design::beside`) when the right side overflows the window.
        fn hang_ctx_sub(menu_w: f32, sub: Popover) -> AnyElement {
            let parent_span = Bounds::new(
                point(px(-design::menu::PAD), px(-design::menu::PAD)),
                size(px(menu_w), px(0.)),
            );
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(
                    deferred(
                        design::beside(parent_span, 4., false)
                            .position_mode(AnchoredPositionMode::Local)
                            .child(sub),
                    )
                    .with_priority(design::layer::DIALOG),
                )
                .into_any_element()
        }

        let sub = menu.submenu;
        let pop = match &menu.target {
            ContextTarget::Node(id) => {
                let is_root = self.editor.map.is_root(id);
                let is_floating = self.editor.map.is_floating_root(id);
                let node = self.editor.map.find(id);
                let has_children = node.is_some_and(|n| !n.children.is_empty());
                let collapsed = node.is_some_and(|n| n.collapsed);
                let has_boundary = node.is_some_and(|n| n.boundary.is_some());
                let has_callout = node.is_some_and(|n| n.callout.is_some());
                let has_custom_w = node.is_some_and(|n| n.max_width.is_some());
                let has_image = node.is_some_and(|n| n.image.is_some());
                let has_table = node.is_some_and(|n| n.table.is_some());
                let can_paste_style = self.copied_style.is_some();
                let id_edit = id.clone();
                let id_todo = id.clone();
                let id_note = id.clone();
                let id_link = id.clone();
                let id_fold = id.clone();
                let id_bd_lbl = id.clone();
                let id_co = id.clone();
                let id_rw = id.clone();
                let id_rm_img = id.clone();
                let id_tbl = id.clone();
                let id_rm_tbl = id.clone();

                let insert_sub = Popover::new("mindmap-ctx-insert-sub")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::MD))
                    .child(MenuItem::new("ctx-todo").icon("list-todo").label(tr("切换待办复选框", "Toggle checkbox")).shortcut("⌘↩")
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; me.do_cycle_todo(&id_todo, cx); })))
                    .child(MenuItem::new("ctx-note").icon("sticky-note").label(tr("编辑备注", "Edit note")).shortcut("⇧⌘E")
                        .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.open_note(&id_note, window, cx); })))
                    .child(MenuItem::new("ctx-hlink").icon("ft-link").label(tr("设置超链接…", "Edit hyperlink…")).shortcut("⌘K")
                        .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.open_link_editor(&id_link, window, cx); })))
                    .child(MenuItem::new("ctx-img").icon("frame").label(tr("插入图片…", "Insert image…"))
                        .on_click(cx.listener(|me, _, _, cx| me.do_pick_image(cx))))
                    .when(has_image, |p| p.child(MenuItem::new("ctx-rm-img").icon("x").label(tr("移除图片", "Remove image"))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.set_node_image(&id_rm_img, None) { me.emit_changed(cx); }
                        }))))
                    .child(MenuItem::new("ctx-tbl").icon("doc-table")
                        .label(if has_table { tr("编辑表格", "Edit table") } else { tr("插入表格", "Insert table") })
                        .on_click(cx.listener(move |me, _, window, cx| me.do_insert_or_edit_table(&id_tbl, window, cx))))
                    .when(has_table, |p| p.child(MenuItem::new("ctx-rm-tbl").icon("x").label(tr("移除表格", "Remove table"))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.set_node_table(&id_rm_tbl, None) { me.emit_changed(cx); }
                        }))))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-callout").icon("quote")
                        .label(if has_callout { tr("移除气泡标注", "Remove callout") } else { tr("添加气泡标注", "Add callout") })
                        .on_click(cx.listener(move |me, _, window, cx| {
                            me.context_menu = None;
                            if has_callout {
                                if me.editor.set_callout(&id_co, None) { me.emit_changed(cx); }
                            } else {
                                if me.editor.set_callout(&id_co, Some(tr("气泡标注", "Callout").to_string())) { me.emit_changed(cx); }
                                me.begin_edit_callout(&id_co, window, cx);
                            }
                        })))
                    .child(MenuItem::new("ctx-boundary").icon("frame").label(tr("开关分支外框", "Toggle boundary"))
                        .on_click(cx.listener(|me, _, _, cx| {
                            me.context_menu = None;
                            let id = me.editor.selected.clone();
                            if me.editor.toggle_boundary(&id) { me.emit_changed(cx); }
                        })))
                    .when(has_boundary, |p| p.child(MenuItem::new("ctx-bd-title").icon("pen-line").label(tr("编辑外框标题", "Edit boundary title"))
                        .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.begin_edit_boundary(&id_bd_lbl, window, cx); }))))
                    .child(MenuItem::new("ctx-link").icon("shape-line").label(tr("添加联系线…", "Add relationship…")).shortcut("⌘L")
                        .on_click(cx.listener(|me, _, _, cx| {
                            let id = me.editor.selected.clone();
                            me.start_linking(&id, cx);
                        })))
                    .when(self.editor.has_relationships(id), |p| p.child(MenuItem::new("ctx-unlink").icon("x").label(tr("清除节点联系线", "Clear relationships"))
                        .on_click(cx.listener(|me, _, _, cx| {
                            me.context_menu = None;
                            let id = me.editor.selected.clone();
                            if me.editor.remove_relationships_of(&id) { me.emit_changed(cx); }
                        }))))
                    .when(has_custom_w, |p| p
                        .child(MenuSeparator::new())
                        .child(MenuItem::new("ctx-reset-w").icon("expand").label(tr("恢复默认节点宽度", "Reset node width"))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_node_max_width(&id_rw, None) { me.emit_changed(cx); }
                            }))));

                let clip_sub = Popover::new("mindmap-ctx-clip-sub")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::SM))
                    .child(MenuItem::new("ctx-copy").icon("copy").label(tr("复制分支", "Copy branch")).shortcut("⌘C")
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_copy(cx); })))
                    .child(MenuItem::new("ctx-paste").icon("file-text").label(tr("粘贴文本/图片", "Paste text/image")).shortcut("⌘V")
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_paste(cx); })))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-cp-style").icon("palette").label(tr("复制节点样式", "Copy style")).shortcut("⌥⌘C")
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_copy_style(cx); })))
                    .when(can_paste_style, |p| p.child(MenuItem::new("ctx-ps-style").icon("palette").label(tr("粘贴节点样式", "Paste style")).shortcut("⌥⌘V")
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_paste_style(cx); }))));

                let is_summary_root = self.editor.map.is_summary_root(id);
                let sel_count = self.editor.selected_ids().len();
                let can_summarize = sel_count >= 2 || (!is_root && !is_floating && !is_summary_root) || has_children;
                let summary_label: SharedString = if sel_count >= 2 {
                    format!("{} ({sel_count})", tr("添加概括", "Summarize")).into()
                } else {
                    tr("添加概括", "Add summary").into()
                };
                let insert_open = sub == Some(CtxSubmenu::Insert);
                let clip_open = sub == Some(CtxSubmenu::Clipboard);
                let num_open = sub == Some(CtxSubmenu::Numbering);
                let num_eligible_count = self.editor.selected_ids().iter()
                    .filter(|nid| !self.editor.map.is_root(nid) && !self.editor.map.is_floating_root(nid) && !self.editor.map.is_summary_root(nid))
                    .count();
                let can_node_num = num_eligible_count > 0;
                let cur_num_mode = node.map_or(NodeNumberingMode::Auto, |n| n.number_mode);
                let has_rendered_num = self.layout.node(id).is_some_and(|nb| nb.number.is_some());
                let prev_cont = self.editor.map.preview_node_number(id, NodeNumberingMode::Auto);
                let prev_restart = self.editor.map.preview_node_number(id, NodeNumberingMode::Restart);
                let cont_label = if sel_count >= 2 {
                    tr("继续上一个编号", "Continue numbering").to_string()
                } else {
                    match &prev_cont {
                        Some(lbl) => format!("{} ({lbl})", tr("继续上一个编号", "Continue numbering")),
                        None => tr("继续上一个编号", "Continue numbering").to_string(),
                    }
                };
                let restart_label = if sel_count >= 2 {
                    tr("从头开始编号 (1.)", "Restart from 1").to_string()
                } else {
                    match &prev_restart {
                        Some(lbl) => format!("{} ({lbl})", tr("从头开始编号", "Restart from 1")),
                        None => tr("从头开始编号", "Restart from 1").to_string(),
                    }
                };
                let num_menu_label: SharedString = if sel_count >= 2 {
                    format!("{} ({num_eligible_count})", tr("批量编号", "Batch numbering")).into()
                } else {
                    tr("节点序号", "Node numbering").into()
                };
                let cur_eff_kind = self.editor.map.expected_auto_slot(id).map(|(k, _, _)| k).unwrap_or(NumberingKind::None);
                let batch_num_formats: [(NumberingKind, &'static str); 5] = [
                    (NumberingKind::Number, "1.  2.  3."),
                    (NumberingKind::Decimal, "1.1  1.2  1.3"),
                    (NumberingKind::LowerAlpha, "a.  b.  c."),
                    (NumberingKind::Alpha, "A.  B.  C."),
                    (NumberingKind::Chinese, "一.  二.  三."),
                ];
                let numbering_sub = Popover::new("mindmap-ctx-num-sub")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::MD))
                    .children(batch_num_formats.into_iter().enumerate().map(|(i, (nk, lbl))| {
                        MenuItem::new(("ctx-num-fmt", i))
                            .icon("list-ordered")
                            .label(lbl)
                            .checked(sel_count == 1 && has_rendered_num && cur_eff_kind == nk)
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_selected_numbering(nk) {
                                    me.emit_changed(cx);
                                }
                            }))
                    }))
                    .child(MenuSeparator::new())
                    .child(
                        MenuItem::new("ctx-num-cont")
                            .icon("list-ordered")
                            .label(cont_label)
                            .checked(sel_count == 1 && has_rendered_num && cur_num_mode == NodeNumberingMode::Auto)
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_selected_numbering_mode(NodeNumberingMode::Auto) {
                                    me.emit_changed(cx);
                                }
                            })),
                    )
                    .child(
                        MenuItem::new("ctx-num-restart")
                            .icon("restore")
                            .label(restart_label)
                            .checked(sel_count == 1 && has_rendered_num && cur_num_mode == NodeNumberingMode::Restart)
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_selected_numbering_mode(NodeNumberingMode::Restart) {
                                    me.emit_changed(cx);
                                }
                            })),
                    )
                    .child(MenuSeparator::new())
                    .child(
                        MenuItem::new("ctx-num-off")
                            .icon("x")
                            .label(tr("无序号（取消编号）", "No number (remove)"))
                            .checked(sel_count == 1 && !has_rendered_num)
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_selected_numbering(NumberingKind::None) {
                                    me.emit_changed(cx);
                                }
                            })),
                    );

                if sel_count >= 2 {
                    let sel_ids = self.editor.selected_ids();
                    let deletable_count = sel_ids.iter().filter(|nid| !self.editor.map.is_root(nid)).count();
                    let can_group_parent = {
                        let non_root: Vec<&NodeId> = sel_ids.iter()
                            .filter(|nid| !self.editor.map.is_root(nid) && !self.editor.map.is_floating_root(nid) && !self.editor.map.is_summary_root(nid))
                            .collect();
                        let top: Vec<&NodeId> = non_root.iter().copied()
                            .filter(|nid| !non_root.iter().any(|o| *o != *nid && self.editor.map.find(o).is_some_and(|n| n.contains(nid))))
                            .collect();
                        top.len() >= 2 && {
                            let first_p = self.editor.map.parent_of(top[0]).map(|(p, _)| p.id.as_str());
                            first_p.is_some() && top.iter().all(|nid| self.editor.map.parent_of(nid).map(|(p, _)| p.id.as_str()) == first_p)
                        }
                    };
                    let header_lbl: SharedString = if crate::l10n::lang() == crate::l10n::Lang::Zh {
                        format!("已选 {sel_count} 个节点").into()
                    } else {
                        format!("{sel_count} nodes selected").into()
                    };
                    let del_lbl: SharedString = format!("{} ({deletable_count})", tr("删除选中节点", "Delete selected")).into();
                    let id_batch_todo = id.clone();
                    let id_batch_tag = id.clone();
                    Popover::new("mindmap-ctx")
                        .menu()
                        .w(px(design::menu_w::MD))
                        .child(MenuLabel::new(header_lbl))
                        .when(can_group_parent, |p| {
                            p.child(MenuItem::new("ctx-group-parent").icon("indent-decrease").label(tr("插入共同父节点", "Group under parent")).shortcut("⇧Tab")
                                .on_hover(close_sub(cx))
                                .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_insert_parent(window, cx); })))
                        })
                        .child(MenuItem::new("ctx-add-summary").icon("braces").label(summary_label).shortcut("⇧⌘G")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_add_summary(window, cx); })))
                        .child(MenuSeparator::new())
                        .when(can_node_num, |p| {
                            p.child(
                                MenuItem::new("ctx-num-menu")
                                    .icon("list-ordered")
                                    .label(num_menu_label)
                                    .submenu(true)
                                    .open(num_open)
                                    .on_hover(open_sub(CtxSubmenu::Numbering, cx))
                                    .on_click(toggle_sub(CtxSubmenu::Numbering, cx))
                                    .when(num_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, numbering_sub))),
                            )
                        })
                        .child(MenuItem::new("ctx-batch-tag").icon("ft-multi").label(tr("添加标签…", "Add tags…"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.context_menu = None;
                                me.open_tag_editor(&id_batch_tag, true, window, cx);
                            })))
                        .child(MenuItem::new("ctx-batch-todo").icon("list-todo").label(tr("批量切换待办", "Toggle checkboxes")).shortcut("⌘↩")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                me.do_cycle_todo(&id_batch_todo, cx);
                            })))
                        .child(MenuSeparator::new())
                        .child(MenuItem::new("ctx-batch-copy").icon("copy").label(tr("复制选中节点", "Copy selected")).shortcut("⌘C")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.context_menu = None;
                                me.do_copy(cx);
                            })))
                        .when(can_paste_style, |p| {
                            p.child(MenuItem::new("ctx-batch-paste-style").icon("palette").label(tr("粘贴节点样式", "Paste style")).shortcut("⌥⌘V")
                                .on_hover(close_sub(cx))
                                .on_click(cx.listener(|me, _, _, cx| {
                                    me.context_menu = None;
                                    me.do_paste_style(cx);
                                })))
                        })
                        .child(MenuItem::new("ctx-batch-style-panel").icon("palette").label(tr("打开样式面板…", "Open style panel…"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.context_menu = None;
                                me.style_open = true;
                                cx.notify();
                            })))
                        .when(deletable_count > 0, |p| {
                            p.child(MenuSeparator::new())
                                .child(MenuItem::new("ctx-del").icon("bin").label(del_lbl).shortcut("⌫").destructive(true)
                                    .on_hover(close_sub(cx))
                                    .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_delete(cx); })))
                        })
                } else {
                Popover::new("mindmap-ctx")
                    .menu()
                    .w(px(design::menu_w::MD))
                    .child(MenuItem::new("ctx-child").icon("plus").label(tr("添加子节点", "Add child")).shortcut("Tab")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_add_child(window, cx); })))
                    .child(MenuItem::new("ctx-sibling").icon("indent-increase").label(tr("添加同级节点", "Add sibling")).shortcut("Enter")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_add_sibling(window, cx); })))
                    .when(!is_root && !is_floating && !is_summary_root, |p| p.child(MenuItem::new("ctx-parent").icon("indent-decrease").label(tr("插入父节点", "Insert parent")).shortcut("⇧Tab")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_insert_parent(window, cx); }))))
                    .when(can_summarize, |p| p.child(MenuItem::new("ctx-add-summary").icon("braces").label(summary_label).shortcut("⇧⌘G")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_add_summary(window, cx); }))))
                    .child(MenuItem::new("ctx-edit").icon("pen-line").label(tr("编辑文字", "Edit text")).shortcut("Space")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.begin_edit(&id_edit, true, window, cx); })))
                    .child(MenuSeparator::new())
                    .when(has_children, |p| p.child(MenuItem::new("ctx-fold").icon("expand")
                        .label(if collapsed { tr("展开分支", "Expand branch") } else { tr("折叠分支", "Collapse branch") })
                        .shortcut("⇧⌘.")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; me.do_toggle_collapse(&id_fold, cx); }))))
                    .when(!is_root && self.drill_root.as_deref() != Some(id.as_str()), |p| {
                        let id_dr = id.clone();
                        p.child(MenuItem::new("ctx-drill").icon("eye").label(tr("下钻聚焦此分支", "Drill down")).shortcut("⌘D")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| me.do_drill_down(&id_dr, cx))))
                    })
                    .child({
                        let id_png = id.clone();
                        MenuItem::new("ctx-export-sub-png").icon("export").label(tr("仅导出此分支为 PNG", "Export branch as PNG"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.context_menu = None;
                                me.do_export_subtree_png(&id_png, window, cx);
                            }))
                    })
                    .child({
                        let id_svg = id.clone();
                        MenuItem::new("ctx-export-sub-svg").icon("export").label(tr("仅导出此分支 / 卡片为 SVG", "Export branch / card as SVG"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.context_menu = None;
                                me.do_export_subtree_svg(&id_svg, window, cx);
                            }))
                    })
                    .when(can_node_num, |p| {
                        p.child(
                            MenuItem::new("ctx-num-menu")
                                .icon("list-ordered")
                                .label(num_menu_label)
                                .submenu(true)
                                .open(num_open)
                                .on_hover(open_sub(CtxSubmenu::Numbering, cx))
                                .on_click(toggle_sub(CtxSubmenu::Numbering, cx))
                                .when(num_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, numbering_sub))),
                        )
                    })
                    .child({
                        let id_tag = id.clone();
                        let tag_n = node.map_or(0, |n| n.tags.len());
                        let tag_lbl: SharedString = if tag_n > 0 {
                            format!("{} ({tag_n})…", tr("节点标签", "Tags")).into()
                        } else {
                            tr("添加标签…", "Add tags…").into()
                        };
                        MenuItem::new("ctx-tags").icon("ft-multi").label(tag_lbl)
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.context_menu = None;
                                me.open_tag_editor(&id_tag, false, window, cx);
                            }))
                    })
                    .child(
                        MenuItem::new("ctx-insert-menu")
                            .icon("sticky-note")
                            .label(tr("插入与标注", "Insert & annotate"))
                            .submenu(true)
                            .open(insert_open)
                            .on_hover(open_sub(CtxSubmenu::Insert, cx))
                            .on_click(toggle_sub(CtxSubmenu::Insert, cx))
                            .when(insert_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, insert_sub))),
                    )
                    .child(
                        MenuItem::new("ctx-clip-menu")
                            .icon("copy")
                            .label(tr("复制与样式", "Copy & style"))
                            .submenu(true)
                            .open(clip_open)
                            .on_hover(open_sub(CtxSubmenu::Clipboard, cx))
                            .on_click(toggle_sub(CtxSubmenu::Clipboard, cx))
                            .when(clip_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, clip_sub))),
                    )
                    .when(!is_root, |p| p
                        .child(MenuSeparator::new())
                        .when(!is_floating && has_children, |p2| p2.child(MenuItem::new("ctx-del-keep").icon("eraser")
                            .label(tr("仅删当前（保留子节点）", "Delete node, keep children")).shortcut("⇧⌫")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_delete_keep_children(cx); }))))
                        .child(MenuItem::new("ctx-del").icon("bin").label(tr("删除节点", "Delete node")).shortcut("⌫").destructive(true)
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_delete(cx); }))))
                }
            }
            ContextTarget::TableCell(id, row, col) => {
                let (cur_r, cur_c) = (*row, *col);
                let (r0, c0, r1, c1) = self.table_sel_range()
                    .filter(|(sid, _)| sid == id)
                    .map(|(_, rng)| rng)
                    .unwrap_or((cur_r, cur_c, cur_r, cur_c));
                let tbl = self.editor.map.find(id).and_then(|n| n.table.as_ref());
                let nrows = tbl.map_or(1, |t| t.nrows());
                let ncols = tbl.map_or(1, |t| t.ncols());
                let can_merge = tbl.is_some_and(|t| t.can_merge((r0, c0), (r1, c1)));
                let is_merged = tbl.and_then(|t| t.cell_ref(cur_r, cur_c)).is_some_and(|c| c.is_merged());
                let header_row = tbl.is_some_and(|t| t.header_row);
                let header_col = tbl.is_some_and(|t| t.header_col);
                let can_up = tbl.is_some_and(|t| t.can_move_row(cur_r, -1));
                let can_down = tbl.is_some_and(|t| t.can_move_row(cur_r, 1));
                let can_left = tbl.is_some_and(|t| t.can_move_col(cur_c, -1));
                let can_right = tbl.is_some_and(|t| t.can_move_col(cur_c, 1));
                let cur_bg = tbl.and_then(|t| t.cell_ref(r0, c0)).and_then(|c| c.bg.clone());

                let id_ia = id.clone();
                let id_ib = id.clone();
                let id_il = id.clone();
                let id_ir = id.clone();
                let id_mu = id.clone();
                let id_md = id.clone();
                let id_ml = id.clone();
                let id_mr = id.clone();
                let rowcol_sub = Popover::new("mindmap-ctx-tbl-rc")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::SM))
                    .child(MenuItem::new("ctx-t-ia").icon("plus").label(tr("在上方插入行", "Insert row above"))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.insert_table_row_at(&id_ia, cur_r) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-ib").icon("plus").label(tr("在下方插入行", "Insert row below"))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.insert_table_row_at(&id_ib, cur_r + 1) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-il").icon("plus").label(tr("在左侧插入列", "Insert column left"))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.insert_table_col_at(&id_il, cur_c) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-ir").icon("plus").label(tr("在右侧插入列", "Insert column right"))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.insert_table_col_at(&id_ir, cur_c + 1) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-t-mu").icon("arrow-up").label(tr("上移当前行", "Move row up")).disabled(!can_up)
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.move_table_row(&id_mu, cur_r, -1) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-md").icon("arrow-down").label(tr("下移当前行", "Move row down")).disabled(!can_down)
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.move_table_row(&id_md, cur_r, 1) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-ml").icon("arrow-left").label(tr("左移当前列", "Move column left")).disabled(!can_left)
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.move_table_col(&id_ml, cur_c, -1) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-mr").icon("arrow-right").label(tr("右移当前列", "Move column right")).disabled(!can_right)
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.move_table_col(&id_mr, cur_c, 1) { me.table_sel = None; me.emit_changed(cx); } })));

                let bg_choices: [(Option<&'static str>, &'static str); 8] = [
                    (None, tr("无背景色", "No fill")),
                    (Some("light-gray"), tr("浅灰", "Gray")),
                    (Some("light-blue"), tr("浅蓝", "Blue")),
                    (Some("light-green"), tr("浅绿", "Green")),
                    (Some("light-yellow"), tr("浅黄", "Yellow")),
                    (Some("light-orange"), tr("浅橙", "Orange")),
                    (Some("light-red"), tr("浅红", "Red")),
                    (Some("light-purple"), tr("浅紫", "Purple")),
                ];
                let bg_sub = Popover::new("mindmap-ctx-tbl-bg")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::SM))
                    .children(bg_choices.into_iter().enumerate().map(|(i, (val, lbl))| {
                        let id_bg = id.clone();
                        let checked = cur_bg.as_deref() == val;
                        MenuItem::new(("ctx-t-bg", i)).icon("palette").label(lbl).checked(checked)
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_table_cells_bg(&id_bg, (r0, c0), (r1, c1), val.map(str::to_string)) {
                                    me.emit_changed(cx);
                                }
                            }))
                    }));

                let rc_open = sub == Some(CtxSubmenu::TableRowCol);
                let bg_open = sub == Some(CtxSubmenu::TableBg);
                let id_mg = id.clone();
                let id_um = id.clone();
                let id_hr = id.clone();
                let id_hc = id.clone();
                let id_ha = id.clone();
                let id_va = id.clone();
                let id_dr = id.clone();
                let id_dc = id.clone();
                let id_rm = id.clone();

                Popover::new("mindmap-ctx-table")
                    .menu()
                    .w(px(design::menu_w::MD))
                    .when(can_merge, |p| p.child(MenuItem::new("ctx-t-merge").icon("doc-table").label(tr("合并单元格", "Merge cells"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.merge_table_cells(&id_mg, (r0, c0), (r1, c1)) {
                                me.table_sel = None;
                                me.emit_changed(cx);
                            }
                        }))))
                    .when(is_merged, |p| p.child(MenuItem::new("ctx-t-unmerge").icon("doc-table").label(tr("拆分单元格", "Split cell"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.unmerge_table_cell(&id_um, cur_r, cur_c) {
                                me.table_sel = None;
                                me.emit_changed(cx);
                            }
                        }))))
                    .when(can_merge || is_merged, |p| p.child(MenuSeparator::new()))
                    .child(
                        MenuItem::new("ctx-t-rc-menu").icon("plus").label(tr("插入与移动行列", "Insert & move rows/cols"))
                            .submenu(true).open(rc_open)
                            .on_hover(open_sub(CtxSubmenu::TableRowCol, cx))
                            .on_click(toggle_sub(CtxSubmenu::TableRowCol, cx))
                            .when(rc_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, rowcol_sub))),
                    )
                    .child(
                        MenuItem::new("ctx-t-bg-menu").icon("palette").label(tr("单元格背景色", "Cell background"))
                            .submenu(true).open(bg_open)
                            .on_hover(open_sub(CtxSubmenu::TableBg, cx))
                            .on_click(toggle_sub(CtxSubmenu::TableBg, cx))
                            .when(bg_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, bg_sub))),
                    )
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-t-hr").icon("doc-table").label(tr("标题行", "Header row")).checked(header_row)
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.toggle_table_header(&id_hr) { me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-hc").icon("doc-table").label(tr("标题列", "Header column")).checked(header_col)
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.toggle_table_header_col(&id_hc) { me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-ha").icon("list").label(tr("切换水平对齐", "Cycle horizontal align"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.cycle_table_col_align(&id_ha, cur_c) { me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-va").icon("list").label(tr("切换垂直对齐", "Cycle vertical align"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.cycle_table_cells_valign(&id_va, (r0, c0), (r1, c1)) { me.emit_changed(cx); } })))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-t-dr").icon("minus").label(tr("删除当前行", "Delete row")).disabled(nrows <= 1)
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.remove_table_row(&id_dr, cur_r) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-dc").icon("minus").label(tr("删除当前列", "Delete column")).disabled(ncols <= 1)
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; if me.editor.remove_table_col(&id_dc, cur_c) { me.table_sel = None; me.emit_changed(cx); } })))
                    .child(MenuItem::new("ctx-t-rm").icon("bin").label(tr("删除整个表格", "Delete table")).destructive(true)
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; me.table_sel = None; if me.editor.set_node_table(&id_rm, None) { me.emit_changed(cx); } })))
            }
            ContextTarget::Relationship(rid) => {
                let rel = self.editor.map.relationships.iter().find(|r| r.id == *rid);
                let is_dashed = rel.is_none_or(|r| r.dashed);
                let is_bidir = rel.is_some_and(|r| r.bidirectional);
                let has_off = rel.is_some_and(|r| r.ctrl_offset.is_some());
                let rid_edit = rid.clone();
                let rid_dash = rid.clone();
                let rid_bi = rid.clone();
                let rid_reset = rid.clone();
                let rid_del = rid.clone();
                let rel_colors = [
                    (tr("默认紫", "Indigo"), None),
                    (tr("红色", "Red"), Some("#e11d48")),
                    (tr("绿色", "Green"), Some("#059669")),
                    (tr("橙色", "Amber"), Some("#d97706")),
                ];
                Popover::new("mindmap-ctx-rel")
                    .menu()
                    .w(px(design::menu_w::SM))
                    .child(MenuItem::new("ctx-rel-edit").icon("pen-line").label(tr("编辑联系说明", "Edit label"))
                        .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.begin_edit_relationship(&rid_edit, window, cx); })))
                    .child(MenuItem::new("ctx-rel-dash").icon("shape-line")
                        .label(if is_dashed { tr("切换为实线", "Solid line") } else { tr("切换为虚线", "Dashed line") })
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.toggle_relationship_dashed(&rid_dash) { me.emit_changed_preserving_view(cx); }
                        })))
                    .child(MenuItem::new("ctx-rel-bi").icon("arrow-right")
                        .label(if is_bidir { tr("切换为单向箭头", "Single arrow") } else { tr("切换为双向箭头", "Bidirectional arrows") })
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.toggle_relationship_bidirectional(&rid_bi) { me.emit_changed_preserving_view(cx); }
                        })))
                    .child(MenuSeparator::new())
                    .children(rel_colors.into_iter().enumerate().map(|(i, (lbl, hex))| {
                        let r_c = rid.clone();
                        MenuItem::new(("ctx-rel-c", i)).icon("palette").label(lbl)
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.set_relationship_color(&r_c, hex.map(str::to_string)) { me.emit_changed_preserving_view(cx); }
                            }))
                    }))
                    .when(has_off, |p| p.child(MenuItem::new("ctx-rel-reset").icon("restore").label(tr("重置连线弧度", "Reset curve"))
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.set_relationship_ctrl_offset(&rid_reset, None) { me.emit_changed_preserving_view(cx); }
                        }))))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-rel-del").icon("bin").label(tr("删除此联系线", "Delete relationship")).destructive(true)
                        .on_click(cx.listener(move |me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.remove_relationship(&rid_del) { me.emit_changed_preserving_view(cx); }
                        })))
            }
            ContextTarget::Canvas(scene_pos) => {
                let sp = *scene_pos;
                let expand_sub = Popover::new("mindmap-ctx-expand-sub")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::SM))
                    .child(MenuItem::new("ctx-lvl-1").icon("list").label(tr("展开到第 1 层", "Level 1")).shortcut("⌥1")
                        .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(1, cx))))
                    .child(MenuItem::new("ctx-lvl-2").icon("list").label(tr("展开到第 2 层", "Level 2")).shortcut("⌥2")
                        .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(2, cx))))
                    .child(MenuItem::new("ctx-lvl-3").icon("list").label(tr("展开到第 3 层", "Level 3")).shortcut("⌥3")
                        .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(3, cx))))
                    .child(MenuItem::new("ctx-lvl-4").icon("list").label(tr("展开到第 4 层", "Level 4")).shortcut("⌥4")
                        .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(4, cx))))
                    .child(MenuItem::new("ctx-lvl-5").icon("list").label(tr("展开到第 5 层", "Level 5")).shortcut("⌥5")
                        .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(5, cx))))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-expand-all").icon("expand").label(tr("全部展开", "Expand all")).shortcut("⌥0")
                        .on_click(cx.listener(|me, _, _, cx| {
                            me.context_menu = None;
                            if me.editor.expand_all() { me.emit_changed(cx); me.fit_to_view(); cx.notify(); }
                        })));

                let export_sub = Popover::new("mindmap-ctx-export-sub")
                    .menu()
                    .submenu()
                    .w(px(design::menu_w::SM))
                    .child(MenuItem::new("ctx-export-png").icon("export").label(tr("PNG 图片…", "PNG image…"))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_export_png(window, cx); })))
                    .child(MenuItem::new("ctx-export-png-tr").icon("export").label(tr("透明背景 PNG…", "Transparent PNG…"))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_export_png_transparent(window, cx); })))
                    .child(MenuItem::new("ctx-export-svg").icon("export").label(tr("SVG 矢量图…", "SVG vector…"))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_export_svg(window, cx); })))
                    .child(MenuItem::new("ctx-export-md").icon("file-text").label(tr("Markdown (.md)…", "Markdown (.md)…"))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_export_markdown(window, cx); })))
                    .child(MenuItem::new("ctx-export-xmind").icon("export").label(tr("XMind (.xmind)…", "XMind (.xmind)…"))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_export_xmind(window, cx); })))
                    .child(MenuItem::new("ctx-export-opml").icon("export").label(tr("OPML (.opml)…", "OPML (.opml)…"))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_export_opml(window, cx); })))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-copy-svg").icon("copy").label(tr("复制 SVG 代码", "Copy SVG"))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_copy_svg(cx); })));

                let expand_open = sub == Some(CtxSubmenu::Expand);
                let export_open = sub == Some(CtxSubmenu::Export);

                Popover::new("mindmap-ctx-canvas")
                    .menu()
                    .w(px(design::menu_w::MD))
                    .child(MenuItem::new("ctx-new-flt").icon("plus").label(tr("新建自由主题", "New floating topic"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, window, cx| me.do_add_floating(sp, window, cx))))
                    .child(MenuItem::new("ctx-present").icon("layer-front").label(tr("进入演示模式", "Start presentation")).shortcut("⇧⌘P")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| me.start_present(window, cx))))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-fit").icon("expand").label(tr("适应画布", "Fit to view")).shortcut("⌘0")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.fit_to_view(); cx.notify(); })))
                    .child(
                        MenuItem::new("ctx-expand-menu")
                            .icon("list")
                            .label(tr("展开层级", "Expand level"))
                            .submenu(true)
                            .open(expand_open)
                            .on_hover(open_sub(CtxSubmenu::Expand, cx))
                            .on_click(toggle_sub(CtxSubmenu::Expand, cx))
                            .when(expand_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, expand_sub))),
                    )
                    .when(self.editor.map.layout == LayoutKind::MindMap, |p| p
                        .child(MenuItem::new("ctx-balance").icon("mindmap").label(tr("一键左右均衡", "Balance sides"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, _, cx| me.do_balance_sides(cx)))))
                    .child(MenuSeparator::new())
                    .child(MenuItem::new("ctx-import").icon("import").label(tr("导入 XMind / OPML / .mm…", "Import XMind / OPML / .mm…"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| me.do_import_file(window, cx))))
                    .child(
                        MenuItem::new("ctx-export-menu")
                            .icon("export")
                            .label(tr("导出为", "Export as"))
                            .submenu(true)
                            .open(export_open)
                            .on_hover(open_sub(CtxSubmenu::Export, cx))
                            .on_click(toggle_sub(CtxSubmenu::Export, cx))
                            .when(export_open, |d| d.child(hang_ctx_sub(design::menu_w::MD, export_sub))),
                    )
            }
        };

        Some(
            deferred(
                anchored()
                    .position(anchor_pos)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .occlude()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                                if !me.focus.contains_focused(window, cx) {
                                    window.focus(&me.focus, cx);
                                }
                                cx.stop_propagation();
                            }))
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .child(pop),
                    ),
            )
            .with_priority(design::layer::MENU)
            .into_any_element(),
        )
    }

    fn render_note_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ne = self.note_editor.as_ref()?;
        let title = self.editor.map.find(&ne.id).map(|n| n.text.clone()).unwrap_or_default();
        let id_clear = ne.id.clone();
        Some(
            div()
                .absolute()
                .top(px(16.))
                .right(px(62.))
                .w(px(300.))
                .p(px(12.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .flex()
                .flex_col()
                .gap(px(8.))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(
                            if title.is_empty() { tr("节点备注", "Node Note").to_string() } else { format!("{} · {}", tr("备注", "Note"), title) }
                        ))
                        .child(
                            Button::ghost("mm-note-close")
                                .sized(ButtonSize::Sm)
                                .icon("x")
                                .on_click(cx.listener(|me, _, window, cx| me.commit_note(true, window, cx))),
                        ),
                )
                .child(
                    div()
                        .min_h(px(90.))
                        .max_h(px(220.))
                        .p(px(8.))
                        .rounded(px(design::R))
                        .border_1()
                        .border_color(design::color::input())
                        .bg(design::color::field())
                        .child(ne.field.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            Button::ghost("mm-note-clear")
                                .sized(ButtonSize::Sm)
                                .label(tr("清除备注", "Clear"))
                                .on_click(cx.listener(move |me, _, window, cx| {
                                    me.note_editor = None;
                                    if me.editor.set_note(&id_clear, None) { me.emit_changed(cx); }
                                    window.focus(&me.focus, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::primary("mm-note-save")
                                .sized(ButtonSize::Sm)
                                .label(tr("完成", "Done"))
                                .on_click(cx.listener(|me, _, window, cx| me.commit_note(true, window, cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_link_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let le = self.link_editor.as_ref()?;
        let id_clear = le.id.clone();
        let id_self = le.id.clone();
        let current_url = le.field.read(cx).text.trim().to_string();
        let has_url = !current_url.is_empty();
        // Candidate internal nodes for one-click `#node:<id>` jump link
        let jump_targets: Vec<(NodeId, String)> = self.editor.map.presentation_order().into_iter()
            .filter(|nid| nid != &id_self)
            .filter_map(|nid| {
                let raw = self.editor.map.find(&nid).map(|n| strip_inline_formatting(&n.text))?;
                let short: String = raw.chars().take(22).collect();
                let lbl = if raw.chars().count() > 22 { format!("{short}…") } else if short.is_empty() { "主题".into() } else { short };
                Some((nid, lbl))
            })
            .take(12)
            .collect();
        Some(
            div()
                .absolute()
                .top(px(16.))
                .right(px(62.))
                .w(px(316.))
                .p(px(12.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .flex()
                .flex_col()
                .gap(px(8.))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(tr("节点超链接 / 内部跳转", "Hyperlink / Node Jump")))
                        .child(Button::ghost("mm-link-close").sized(ButtonSize::Sm).icon("x")
                            .on_click(cx.listener(|me, _, window, cx| me.commit_link(false, window, cx)))),
                )
                .child(
                    div()
                        .p(px(7.))
                        .rounded(px(design::R))
                        .border_1()
                        .border_color(design::color::input())
                        .bg(design::color::field())
                        .child(le.field.clone()),
                )
                .when(!jump_targets.is_empty(), |d| {
                    d.child(
                        div().flex().flex_col().gap(px(4.))
                            .child(div().text_size(px(11.)).text_color(design::color::muted_foreground()).child(tr("或点击下方节点设为导图内跳转链接：", "Or jump to a node in this map:")))
                            .child(
                                div()
                                    .id("mm-link-jumps")
                                    .max_h(px(120.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(jump_targets.into_iter().enumerate().map(|(i, (tid, lbl))| {
                                        let src_id = id_self.clone();
                                        let target_url = format!("#node:{tid}");
                                        let active = current_url == target_url;
                                        Toggle::new(("mm-jmp", i)).label(format!("↪ {lbl}")).pressed(active)
                                            .on_click(cx.listener(move |me, _, window, cx| {
                                                me.link_editor = None;
                                                if me.editor.set_link(&src_id, Some(target_url.clone())) { me.emit_changed(cx); }
                                                window.focus(&me.focus, cx);
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div().flex().gap(px(4.))
                                .child(Button::ghost("mm-link-clear").sized(ButtonSize::Sm).label(tr("清除", "Clear"))
                                    .on_click(cx.listener(move |me, _, window, cx| {
                                        me.link_editor = None;
                                        if me.editor.set_link(&id_clear, None) { me.emit_changed(cx); }
                                        window.focus(&me.focus, cx);
                                        cx.notify();
                                    })))
                                .when(has_url, |d| {
                                    let url_open = current_url.clone();
                                    d.child(Button::ghost("mm-link-open").sized(ButtonSize::Sm).icon("globe").label(tr("打开", "Open"))
                                        .on_click(cx.listener(move |me, _, _, cx| me.activate_link(&url_open, cx))))
                                }),
                        )
                        .child(Button::primary("mm-link-save").sized(ButtonSize::Sm).label(tr("保存", "Save"))
                            .on_click(cx.listener(|me, _, window, cx| me.commit_link(true, window, cx)))),
                )
                .into_any_element(),
        )
    }

    fn render_tag_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let te = self.tag_editor.as_ref()?;
        let id = te.id.clone();
        let batch = te.batch && self.editor.has_multi_selection();
        let cur_tags: Vec<String> = self.editor.map.find(&id).map(|n| n.tags.clone()).unwrap_or_default();
        let other_tags: Vec<String> = self.editor.map.all_tags().into_iter()
            .filter(|t| !cur_tags.iter().any(|c| c == t))
            .take(16)
            .collect();
        let draft_non_empty = !te.field.read(cx).text.trim().is_empty();
        let title = if batch {
            tr("批量添加标签", "Add Tags to Selected")
        } else {
            tr("节点标签", "Node Tags")
        };
        Some(
            div()
                .absolute()
                .top(px(16.))
                .right(px(62.))
                .w(px(300.))
                .p(px(12.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .flex()
                .flex_col()
                .gap(px(8.))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                    if !me.focus.contains_focused(window, cx) {
                        window.focus(&me.focus, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(title))
                        .child(Button::ghost("mm-tag-close").sized(ButtonSize::Sm).icon("x")
                            .on_click(cx.listener(|me, _, window, cx| me.close_tag_editor(window, cx)))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(design::R))
                                .border_1()
                                .border_color(design::color::input())
                                .bg(design::color::field())
                                .child(te.field.clone()),
                        )
                        .child(
                            Button::primary("mm-tag-add")
                                .sized(ButtonSize::Sm)
                                .label(tr("添加", "Add"))
                                .disabled(!draft_non_empty)
                                .on_click(cx.listener(|me, _, _, cx| me.submit_tag_input(cx))),
                        ),
                )
                .when(!cur_tags.is_empty(), |d| {
                    let id_rm = id.clone();
                    d.child(
                        div().flex().flex_col().gap(px(4.))
                            .child(div().text_size(px(11.)).text_color(design::color::muted_foreground()).child(tr("当前标签（点击移除）", "Current tags (click to remove)")))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(cur_tags.into_iter().enumerate().map(|(i, tag)| {
                                        let id_t = id_rm.clone();
                                        let tag_c = tag.clone();
                                        Toggle::tool(("mm-tag-cur", i))
                                            .outline()
                                            .h(px(26.))
                                            .px(px(8.))
                                            .text_size(px(12.))
                                            .label(format!("{tag} ×"))
                                            .pressed(true)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                let changed = if batch && me.editor.has_multi_selection() {
                                                    me.editor.toggle_selected_tag(&tag_c)
                                                } else {
                                                    me.editor.toggle_tag(&id_t, &tag_c)
                                                };
                                                if changed { me.emit_changed_preserving_view(cx); }
                                            }))
                                    })),
                            ),
                    )
                })
                .when(!other_tags.is_empty(), |d| {
                    let id_re = id.clone();
                    d.child(
                        div().flex().flex_col().gap(px(4.))
                            .child(div().text_size(px(11.)).text_color(design::color::muted_foreground()).child(tr("复用本图已有标签", "Reuse tags from this map")))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(other_tags.into_iter().enumerate().map(|(i, tag)| {
                                        let id_t = id_re.clone();
                                        let tag_c = tag.clone();
                                        Toggle::tool(("mm-tag-reuse", i))
                                            .outline()
                                            .h(px(26.))
                                            .px(px(8.))
                                            .text_size(px(12.))
                                            .label(tag)
                                            .pressed(false)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                let changed = if batch && me.editor.has_multi_selection() {
                                                    me.editor.toggle_selected_tag(&tag_c)
                                                } else {
                                                    me.editor.toggle_tag(&id_t, &tag_c)
                                                };
                                                if changed { me.emit_changed_preserving_view(cx); }
                                            }))
                                    })),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_style_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.style_open || self.is_read_only() { return None; }
        let layout = self.editor.map.layout;
        let theme = self.editor.map.theme;
        let edge = self.editor.map.edge_style;
        let canvas_bg = self.editor.map.canvas_bg;
        let sel_id = self.editor.selected.clone();
        let sel = self.editor.map.find(&sel_id);
        let sel_depth = self.editor.map.depth_of(&sel_id).unwrap_or(1);
        let cur_color = sel.and_then(|n| n.color.clone());
        let cur_fill = sel.and_then(|n| n.fill_color.clone());
        let cur_text = sel.and_then(|n| n.text_color.clone());
        let cur_icon = sel.and_then(|n| n.icon.clone());
        let cur_priority = sel.and_then(|n| n.priority);
        let cur_shape = sel.and_then(|n| n.shape).unwrap_or(NodeShape::Rounded);
        let cur_bold = sel.and_then(|n| n.bold).unwrap_or(node_metrics(sel_depth).bold);
        let cur_italic = sel.is_some_and(|n| n.italic);
        let cur_strike = sel.is_some_and(|n| n.strikethrough);
        let cur_fsize = sel.and_then(|n| n.font_size).unwrap_or(FontSize::Normal);
        let cur_branch_num = sel.and_then(|n| n.numbering);
        let has_boundary = sel.is_some_and(|n| n.boundary.is_some());
        let has_callout = sel.is_some_and(|n| n.callout.is_some());
        let has_legacy_summary = sel.is_some_and(|n| n.summary.is_some());
        let has_children = sel.is_some_and(|n| !n.children.is_empty());
        let has_image = sel.is_some_and(|n| n.image.is_some());
        let is_sel_root = self.editor.map.is_root(&sel_id);
        let is_sel_floating = self.editor.map.is_floating_root(&sel_id);
        let is_sel_summary_root = self.editor.map.is_summary_root(&sel_id);
        let sel_count = self.editor.selected_ids().len();
        let can_summarize = sel_count >= 2 || (!is_sel_root && !is_sel_floating && !is_sel_summary_root) || has_children;
        let can_paste_style = self.copied_style.is_some();

        let g = design::geo();
        let dark = crate::theme::dark();
        let section = |title: &str| {
            div()
                .text_size(px(g.text_xs))
                .line_height(px(design::text::XS_LINE))
                .text_color(design::color::muted_foreground())
                .child(title.to_string())
        };
        let choice_row = |group_id: &'static str, items: Vec<Toggle>| {
            items.into_iter().fold(ToggleGroup::new(group_id).spacing(0.).w_full(), |grp, t| {
                grp.child(t.outline().flex_1().min_w(px(0.)).h(px(30.)).px(px(6.)).text_size(px(g.text_xs)))
            })
        };

        let themes = [
            (ThemeKind::Rainbow, tr("彩虹", "Rainbow")),
            (ThemeKind::Monochrome, tr("极简", "Mono")),
            (ThemeKind::Ocean, tr("海洋", "Ocean")),
            (ThemeKind::Forest, tr("森林", "Forest")),
            (ThemeKind::Sunset, tr("暖阳", "Sunset")),
        ];
        let edges = [
            (EdgeStyle::Bezier, tr("曲线", "Curve")),
            (EdgeStyle::Orthogonal, tr("折线", "Elbow")),
            (EdgeStyle::Straight, tr("直线", "Line")),
        ];
        let bgs = [
            CanvasBg::Default,
            CanvasBg::Gray,
            CanvasBg::Blue,
            CanvasBg::Warm,
            CanvasBg::Bronze,
        ];
        let shapes = [
            (NodeShape::Rounded, tr("圆角", "Rounded")),
            (NodeShape::Pill, tr("胶囊", "Pill")),
            (NodeShape::Underline, tr("下划线", "Line")),
        ];
        let fsizes = [
            (FontSize::Small, tr("小", "S")),
            (FontSize::Normal, tr("中", "M")),
            (FontSize::Large, tr("大", "L")),
        ];
        let swatches = [
            ("#4f46e5", 0x4f46e5u32), ("#0284c7", 0x0284c7), ("#059669", 0x059669),
            ("#d97706", 0xd97706), ("#e11d48", 0xe11d48), ("#7c3aed", 0x7c3aed), ("#334155", 0x334155),
        ];
        let fill_swatches = [
            ("#eef2ff", 0xeef2ffu32), ("#ecfdf5", 0xecfdf5), ("#fffbeb", 0xfffbeb),
            ("#fff1f2", 0xfff1f2), ("#f0f9ff", 0xf0f9ff), ("#f4f4f5", 0xf4f4f5),
        ];
        let text_swatches = [
            ("#18181b", 0x18181bu32), ("#4f46e5", 0x4f46e5), ("#059669", 0x059669),
            ("#b45309", 0xb45309), ("#be123c", 0xbe123c), ("#64748b", 0x64748b),
        ];
        let preset_icons = ["🎯", "🔥", "💡", "⚡", "📌", "⚠️"];

        let id_bd = sel_id.clone();
        let id_sm = sel_id.clone();
        let id_co = sel_id.clone();
        let id_bn = sel_id.clone();
        let id_rm_img = sel_id.clone();
        let has_table = self.editor.map.find(&sel_id).is_some_and(|n| n.table.is_some());
        let id_tbl = sel_id.clone();
        let id_rm_tbl = sel_id.clone();

        let active_tab = self.style_tab;
        let map_def_w = self.editor.map.default_node_width.unwrap_or(DEFAULT_NODE_MAX_WIDTH);
        let cur_node_w = sel.and_then(|n| n.max_width);
        let cur_eff_w = cur_node_w.unwrap_or(map_def_w);
        let node_tab_label = if sel_count > 1 {
            format!("{} ({sel_count})", tr("当前节点", "Node"))
        } else {
            tr("当前节点", "Node").to_string()
        };

        let body: AnyElement = match active_tab {
            StyleTab::Node if self.selection_cleared => div()
                .id("mindmap-style-body-empty")
                .w_full()
                .px(px(g.popover_pad))
                .py(px(40.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(g.text))
                .line_height(px(design::text::SM_LINE))
                .text_color(design::color::muted_foreground())
                .child(tr("当前未选中节点", "No node selected"))
                .child(div().text_size(px(g.text_xs)).line_height(px(design::text::XS_LINE)).child(tr("点击画布中的任意节点即可调整其样式", "Click any node on the canvas to style it")))
                .into_any_element(),
            StyleTab::Node => div()
                .id("mindmap-style-body-node")
                .w_full()
                .max_h(px(560.))
                .overflow_y_scroll()
                .p(px(g.popover_pad))
                .flex()
                .flex_col()
                .gap(px(g.popover_gap))
                .child(
                    div().flex().flex_col().gap(px(g.panel_gap))
                        .child(section(tr("节点形状", "Shape")))
                        .child(choice_row(
                            "mm-sh-grp",
                            shapes.into_iter().enumerate().map(|(i, (sh, lbl))| {
                                Toggle::tool(("mm-sh", i)).label(lbl).pressed(cur_shape == sh)
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        if me.editor.set_selected_shape(Some(sh)) { me.emit_changed_preserving_view(cx); }
                                    }))
                            }).collect(),
                        )),
                )
                .child(
                    div().flex().flex_col().gap(px(g.panel_gap))
                        .child(section(tr("文字排版", "Typography")))
                        .child(
                            div().w_full().flex().items_center().gap(px(g.panel_gap))
                                .child(
                                    ToggleGroup::new("mm-typo-grp").spacing(0.)
                                        .child(Toggle::tool("mm-bold").outline().h(px(30.)).w(px(32.)).px(px(0.)).editor_icon("bold").pressed(cur_bold)
                                            .tip(tr("加粗", "Bold"), None)
                                            .on_click(cx.listener(|me, _, _, cx| {
                                                if me.editor.toggle_selected_bold() { me.emit_changed_preserving_view(cx); }
                                            })))
                                        .child(Toggle::tool("mm-italic").outline().h(px(30.)).w(px(32.)).px(px(0.)).editor_icon("italic").pressed(cur_italic)
                                            .tip(tr("斜体", "Italic"), None)
                                            .on_click(cx.listener(|me, _, _, cx| {
                                                if me.editor.toggle_selected_italic() { me.emit_changed_preserving_view(cx); }
                                            })))
                                        .child(Toggle::tool("mm-strike").outline().h(px(30.)).w(px(32.)).px(px(0.)).editor_icon("strikethrough").pressed(cur_strike)
                                            .tip(tr("删除线", "Strikethrough"), None)
                                            .on_click(cx.listener(|me, _, _, cx| {
                                                if me.editor.toggle_selected_strikethrough() { me.emit_changed_preserving_view(cx); }
                                            }))),
                                )
                                .child(
                                    fsizes.into_iter().enumerate().fold(ToggleGroup::new("mm-fs-grp").spacing(0.).flex_1(), |grp, (i, (fs, lbl))| {
                                        grp.child(
                                            Toggle::tool(("mm-fs", i)).outline().flex_1().min_w(px(0.)).h(px(30.)).px(px(4.)).text_size(px(g.text_xs)).label(lbl).pressed(cur_fsize == fs)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_selected_font_size(Some(fs)) { me.emit_changed_preserving_view(cx); }
                                                })),
                                        )
                                    }),
                                ),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(g.panel_gap))
                        .child(
                            div().flex().items_center().justify_between()
                                .child(section(tr("最大宽度", "Max Width")))
                                .when(cur_node_w.is_some(), |d| {
                                    d.child(
                                        Button::ghost("mm-nw-reset")
                                            .sized(ButtonSize::Xs)
                                            .label(tr("恢复跟随", "Auto"))
                                            .on_click(cx.listener(|me, _, _, cx| {
                                                if me.editor.set_selected_max_width(None) {
                                                    me.emit_changed_preserving_view(cx);
                                                }
                                            })),
                                    )
                                }),
                        )
                        .child(
                            div().w_full().flex().items_center().justify_between().gap(px(g.panel_gap))
                                .child(
                                    div().text_size(px(g.text_xs)).line_height(px(design::text::XS_LINE)).text_color(if cur_node_w.is_some() { design::color::foreground() } else { design::color::muted_foreground() })
                                        .child(if let Some(w) = cur_node_w { format!("{w}px") } else { format!("{} ({map_def_w}px)", tr("跟随全图", "Default")) }),
                                )
                                .child(
                                    ButtonGroup::new()
                                        .child(
                                            Button::outline("mm-nw-dec")
                                                .sized(ButtonSize::Xs)
                                                .icon("minus")
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    let next = cur_eff_w.saturating_sub(20).max(100);
                                                    if me.editor.set_selected_max_width(Some(next)) {
                                                        me.emit_changed_preserving_view(cx);
                                                    }
                                                })),
                                        )
                                        .child(
                                            Button::outline("mm-nw-inc")
                                                .sized(ButtonSize::Xs)
                                                .icon("plus")
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    let next = (cur_eff_w + 20).min(960);
                                                    if me.editor.set_selected_max_width(Some(next)) {
                                                        me.emit_changed_preserving_view(cx);
                                                    }
                                                })),
                                        ),
                                ),
                        ),
                )
                .child(Separator::new())
                .child(
                    div().flex().flex_col().gap(px(8.))
                        .child(
                            div().flex().flex_col().gap(px(5.))
                                .child(
                                    div().flex().items_center().justify_between()
                                        .child(section(tr("边框 / 主题色", "Border Color")))
                                        .when(cur_color.is_some(), |d| {
                                            let id_reset = sel_id.clone();
                                            d.child(Button::ghost("mm-sw-clear").sized(ButtonSize::Xs).label(tr("默认", "Reset"))
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    let changed = if me.editor.has_multi_selection() {
                                                        me.editor.set_selected_color(None)
                                                    } else {
                                                        me.editor.set_node_color(&id_reset, None)
                                                    };
                                                    if changed { me.emit_changed_preserving_view(cx); }
                                                })))
                                        }),
                                )
                                .child(
                                    div().flex().items_center().gap(px(7.))
                                        .children(swatches.into_iter().enumerate().map(|(i, (hex, val))| {
                                            let active = cur_color.as_deref() == Some(hex);
                                            let id_c = sel_id.clone();
                                            Swatch::new(("mm-sw", i), rgb(val).into())
                                                .sized(22.)
                                                .selected(active)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    let changed = if me.editor.has_multi_selection() {
                                                        me.editor.set_selected_color(Some(hex.to_string()))
                                                    } else {
                                                        me.editor.set_node_color(&id_c, Some(hex.to_string()))
                                                    };
                                                    if changed { me.emit_changed_preserving_view(cx); }
                                                }))
                                        })),
                                ),
                        )
                        .child(
                            div().flex().flex_col().gap(px(5.))
                                .child(
                                    div().flex().items_center().justify_between()
                                        .child(section(tr("填充背景", "Fill Color")))
                                        .when(cur_fill.is_some(), |d| {
                                            d.child(Button::ghost("mm-fl-clear").sized(ButtonSize::Xs).label(tr("默认", "Reset"))
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.editor.set_selected_fill_color(None) { me.emit_changed_preserving_view(cx); }
                                                })))
                                        }),
                                )
                                .child(
                                    div().flex().items_center().gap(px(7.))
                                        .children(fill_swatches.into_iter().enumerate().map(|(i, (hex, val))| {
                                            let active = cur_fill.as_deref() == Some(hex);
                                            let sw_bg = render::resolve_fill_color(hex).unwrap_or_else(|| rgb(val).into());
                                            Swatch::new(("mm-fl", i), sw_bg)
                                                .sized(22.)
                                                .selected(active)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_selected_fill_color(Some(hex.to_string())) { me.emit_changed_preserving_view(cx); }
                                                }))
                                        })),
                                ),
                        )
                        .child(
                            div().flex().flex_col().gap(px(5.))
                                .child(
                                    div().flex().items_center().justify_between()
                                        .child(section(tr("文字颜色", "Text Color")))
                                        .when(cur_text.is_some(), |d| {
                                            d.child(Button::ghost("mm-tc-clear").sized(ButtonSize::Xs).label(tr("默认", "Reset"))
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.editor.set_selected_text_color(None) { me.emit_changed_preserving_view(cx); }
                                                })))
                                        }),
                                )
                                .child(
                                    div().flex().items_center().gap(px(7.))
                                        .children(text_swatches.into_iter().enumerate().map(|(i, (hex, val))| {
                                            let active = cur_text.as_deref() == Some(hex);
                                            let sw_fg = render::resolve_text_color(hex).unwrap_or_else(|| rgb(val).into());
                                            Swatch::new(("mm-tc", i), sw_fg)
                                                .sized(22.)
                                                .selected(active)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_selected_text_color(Some(hex.to_string())) { me.emit_changed_preserving_view(cx); }
                                                }))
                                        })),
                                ),
                        ),
                )
                .when(
                    self.editor.selected_ids().iter().any(|nid| {
                        !self.editor.map.is_root(nid)
                            && !self.editor.map.is_floating_root(nid)
                            && !self.editor.map.is_summary_root(nid)
                    }) || has_children,
                    |d| d.child(Separator::new()),
                )
                .when(
                    self.editor.selected_ids().iter().any(|nid| {
                        !self.editor.map.is_root(nid)
                            && !self.editor.map.is_floating_root(nid)
                            && !self.editor.map.is_summary_root(nid)
                    }),
                    |d| {
                        let num_eligible = self.editor.selected_ids().iter()
                            .filter(|nid| {
                                !self.editor.map.is_root(nid)
                                    && !self.editor.map.is_floating_root(nid)
                                    && !self.editor.map.is_summary_root(nid)
                            })
                            .count();
                        let cur_mode = sel.map_or(NodeNumberingMode::Auto, |n| n.number_mode);
                        let has_num = self.layout.node(&sel_id).is_some_and(|nb| nb.number.is_some());
                        let cur_eff_kind = self.editor.map.expected_auto_slot(&sel_id).map(|(k, _, _)| k).unwrap_or(NumberingKind::None);
                        let cont_lbl = if sel_count >= 2 {
                            tr("继续编号", "Continue").to_string()
                        } else {
                            match self.editor.map.preview_node_number(&sel_id, NodeNumberingMode::Auto) {
                                Some(p) => format!("{} ({p})", tr("继续", "Cont")),
                                None => tr("继续编号", "Continue").to_string(),
                            }
                        };
                        let res_lbl = if sel_count >= 2 {
                            tr("从头编号", "Restart").to_string()
                        } else {
                            match self.editor.map.preview_node_number(&sel_id, NodeNumberingMode::Restart) {
                                Some(p) => format!("{} ({p})", tr("重排", "Reset")),
                                None => tr("从头编号", "Restart").to_string(),
                            }
                        };
                        let sec_lbl = if sel_count >= 2 {
                            format!("{} ({num_eligible})", tr("批量编号", "Batch Numbering"))
                        } else {
                            tr("节点序号", "Node Numbering").to_string()
                        };
                        let node_num_fmts: [(NumberingKind, &'static str); 6] = [
                            (NumberingKind::None, tr("无", "Off")),
                            (NumberingKind::Number, "1."),
                            (NumberingKind::Decimal, "1.1"),
                            (NumberingKind::LowerAlpha, "a."),
                            (NumberingKind::Alpha, "A."),
                            (NumberingKind::Chinese, "一."),
                        ];
                        d.child(
                            div().flex().flex_col().gap(px(g.panel_gap))
                                .child(section(&sec_lbl))
                                .child(choice_row(
                                    "mm-nnum-grp",
                                    node_num_fmts.into_iter().enumerate().map(|(i, (nk, lbl))| {
                                        let pressed = if nk == NumberingKind::None {
                                            sel_count == 1 && !has_num
                                        } else {
                                            sel_count == 1 && has_num && cur_eff_kind == nk
                                        };
                                        Toggle::tool(("mm-nnum-fmt", i)).label(lbl).pressed(pressed)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if me.editor.set_selected_numbering(nk) {
                                                    me.emit_changed_preserving_view(cx);
                                                }
                                            }))
                                    }).collect(),
                                ))
                                .child(choice_row("mm-nnum-mode", vec![
                                    Toggle::tool("mm-nnum-cont")
                                        .label(cont_lbl)
                                        .pressed(sel_count == 1 && has_num && cur_mode == NodeNumberingMode::Auto)
                                        .on_click(cx.listener(|me, _, _, cx| {
                                            if me.editor.set_selected_numbering_mode(NodeNumberingMode::Auto) {
                                                me.emit_changed_preserving_view(cx);
                                            }
                                        })),
                                    Toggle::tool("mm-nnum-res")
                                        .label(res_lbl)
                                        .pressed(sel_count == 1 && has_num && cur_mode == NodeNumberingMode::Restart)
                                        .on_click(cx.listener(|me, _, _, cx| {
                                            if me.editor.set_selected_numbering_mode(NodeNumberingMode::Restart) {
                                                me.emit_changed_preserving_view(cx);
                                            }
                                        })),
                                ])),
                        )
                    },
                )
                .when(has_children, |d| {
                    let b_top: [(Option<NumberingKind>, &'static str); 2] = [
                        (None, tr("继承上级", "Inherit")),
                        (Some(NumberingKind::None), tr("关闭编号", "Off")),
                    ];
                    let b_fmts: [(Option<NumberingKind>, &'static str); 5] = [
                        (Some(NumberingKind::Number), "1."),
                        (Some(NumberingKind::Decimal), "1.1"),
                        (Some(NumberingKind::LowerAlpha), "a."),
                        (Some(NumberingKind::Alpha), "A."),
                        (Some(NumberingKind::Chinese), "一."),
                    ];
                    d.child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(section(tr("子分支编号", "Branch Numbering")))
                            .child(choice_row(
                                "mm-bnum-top-grp",
                                b_top.into_iter().enumerate().map(|(i, (nk, lbl))| {
                                    let b_id = id_bn.clone();
                                    Toggle::tool(("mm-bnum-top", i)).label(lbl).pressed(cur_branch_num == nk)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_branch_numbering(&b_id, nk) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }).collect(),
                            ))
                            .child(choice_row(
                                "mm-bnum-grp",
                                b_fmts.into_iter().enumerate().map(|(i, (nk, lbl))| {
                                    let b_id = id_bn.clone();
                                    Toggle::tool(("mm-bnum", i)).label(lbl).pressed(cur_branch_num == nk)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_branch_numbering(&b_id, nk) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }).collect(),
                            )),
                    )
                })
                .child(Separator::new())
                .child(
                    div().flex().flex_col().gap(px(12.))
                        .child(
                            div().flex().flex_col().gap(px(g.panel_gap))
                                .child(section(tr("优先级", "Priority")))
                                .child(choice_row(
                                    "mm-prio-grp",
                                    [(None, tr("无", "None")), (Some(1u8), "P1"), (Some(2u8), "P2"), (Some(3u8), "P3")].into_iter().enumerate().map(|(i, (p, lbl))| {
                                        let active = cur_priority == p;
                                        Toggle::tool(("mm-prio", i)).label(lbl).pressed(active)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                let next = if p.is_some() && active { None } else { p };
                                                if me.editor.set_selected_priority(next) { me.emit_changed_preserving_view(cx); }
                                            }))
                                    }).collect(),
                                )),
                        )
                        .child(
                            div().flex().flex_col().gap(px(g.panel_gap))
                                .child(
                                    div().flex().items_center().justify_between()
                                        .child(section(tr("节点图标", "Icon")))
                                        .when(cur_icon.is_some(), |d| {
                                            let id_clear = sel_id.clone();
                                            d.child(Button::ghost("mm-ic-clear").sized(ButtonSize::Xs).label(tr("清除", "Clear"))
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    let changed = if me.editor.has_multi_selection() {
                                                        me.editor.set_selected_icon(None)
                                                    } else {
                                                        me.editor.set_node_icon(&id_clear, None)
                                                    };
                                                    if changed { me.emit_changed_preserving_view(cx); }
                                                })))
                                        }),
                                )
                                .child(choice_row(
                                    "mm-ic-grp",
                                    preset_icons.into_iter().enumerate().map(|(i, ic)| {
                                        let active = cur_icon.as_deref() == Some(ic);
                                        let id_i = sel_id.clone();
                                        Toggle::tool(("mm-ic", i)).label(ic).pressed(active)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                let next = if active { None } else { Some(ic.to_string()) };
                                                let changed = if me.editor.has_multi_selection() {
                                                    me.editor.set_selected_icon(next)
                                                } else {
                                                    me.editor.set_node_icon(&id_i, next)
                                                };
                                                if changed { me.emit_changed_preserving_view(cx); }
                                            }))
                                    }).collect(),
                                )),
                        ),
                )
                .child(Separator::new())
                .child(
                    div().flex().flex_col().gap(px(6.))
                        .child(section(tr("附加元素", "Elements")))
                        .child(
                            div().w_full().flex().gap(px(6.))
                                .child(
                                    Toggle::tool("mm-st-bd").outline().flex_1().min_w(px(0.)).h(px(28.)).text_size(px(12.)).icon("frame").label(tr("外框", "Boundary")).pressed(has_boundary)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.toggle_boundary(&id_bd) { me.emit_changed_preserving_view(cx); }
                                        })),
                                )
                                .child(
                                    Toggle::tool("mm-st-co").outline().flex_1().min_w(px(0.)).h(px(28.)).text_size(px(12.)).icon("quote").label(tr("标注", "Callout")).pressed(has_callout)
                                        .on_click(cx.listener(move |me, _, window, cx| {
                                            if has_callout {
                                                if me.editor.set_callout(&id_co, None) { me.emit_changed_preserving_view(cx); }
                                            } else {
                                                if me.editor.set_callout(&id_co, Some(tr("气泡标注", "Callout").to_string())) { me.emit_changed_preserving_view(cx); }
                                                me.begin_edit_callout(&id_co, window, cx);
                                            }
                                        })),
                                ),
                        )
                        .child(
                            div().w_full().flex().gap(px(6.))
                                .child(
                                    ButtonGroup::new().flex_1()
                                        .child(
                                            Button::outline("mm-pick-img").sized(ButtonSize::Xs).flex_1().min_w(px(0.)).h(px(28.)).icon("image").label(tr("图片", "Image"))
                                                .on_click(cx.listener(|me, _, _, cx| me.do_pick_image(cx))),
                                        )
                                        .when(has_image, |g| {
                                            g.child(Button::outline("mm-del-img").sized(ButtonSize::Xs).h(px(28.)).icon("x")
                                                .tip(tr("移除图片", "Remove image"), None)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_node_image(&id_rm_img, None) { me.emit_changed_preserving_view(cx); }
                                                })))
                                        }),
                                )
                                .child(
                                    ButtonGroup::new().flex_1()
                                        .child(
                                            Button::outline("mm-add-tbl").sized(ButtonSize::Xs).flex_1().min_w(px(0.)).h(px(28.)).icon("doc-table").label(tr("表格", "Table"))
                                                .on_click(cx.listener(move |me, _, window, cx| me.do_insert_or_edit_table(&id_tbl, window, cx))),
                                        )
                                        .when(has_table, |g| {
                                            g.child(Button::outline("mm-del-tbl").sized(ButtonSize::Xs).h(px(28.)).icon("x")
                                                .tip(tr("移除表格", "Remove table"), None)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_node_table(&id_rm_tbl, None) { me.emit_changed_preserving_view(cx); }
                                                })))
                                        }),
                                ),
                        )
                        .when(can_summarize || has_legacy_summary, |d| {
                            let sm_lbl: SharedString = if sel_count >= 2 {
                                format!("{} ({sel_count})", tr("添加概括", "Summarize")).into()
                            } else {
                                tr("添加概括", "Add Summary").into()
                            };
                            d.child(
                                ButtonGroup::new().w_full()
                                    .when(can_summarize, |g| {
                                        g.child(
                                            Button::outline("mm-st-sm")
                                                .sized(ButtonSize::Xs)
                                                .flex_1()
                                                .min_w(px(0.))
                                                .h(px(28.))
                                                .icon("braces")
                                                .label(sm_lbl)
                                                .tip(tr("添加 XMind 式范围概括", "Add XMind-style range summary"), Some("⇧⌘G"))
                                                .on_click(cx.listener(|me, _, window, cx| me.do_add_summary(window, cx))),
                                        )
                                    })
                                    .when(has_legacy_summary, |g| {
                                        g.child(Button::outline("mm-del-legacy-sm").sized(ButtonSize::Xs).h(px(28.)).icon("x")
                                            .tip(tr("移除旧版节点概要", "Remove legacy summary"), None)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if me.editor.set_summary(&id_sm, None) { me.emit_changed_preserving_view(cx); }
                                            })))
                                    }),
                            )
                        }),
                )
                .child(Separator::new())
                .child(
                    div().flex().flex_col().gap(px(6.))
                        .child(section(tr("样式刷", "Style Brush")))
                        .child(
                            ButtonGroup::new().w_full()
                                .child(Button::outline("mm-brush-cp").sized(ButtonSize::Xs).flex_1().min_w(px(0.)).h(px(28.)).icon("copy").label(tr("复制样式", "Copy"))
                                    .tip(tr("复制当前节点样式", "Copy style"), Some("⌥⌘C"))
                                    .on_click(cx.listener(|me, _, _, cx| me.do_copy_style(cx))))
                                .child(Button::outline("mm-brush-ps").sized(ButtonSize::Xs).flex_1().min_w(px(0.)).h(px(28.)).icon("paintbrush").label(tr("粘贴样式", "Paste"))
                                    .disabled(!can_paste_style)
                                    .tip(tr("应用已复制的样式", "Paste style"), Some("⌥⌘V"))
                                    .on_click(cx.listener(|me, _, _, cx| me.do_paste_style(cx)))),
                        ),
                )
                .into_any_element(),
            StyleTab::Canvas => {
                let layout_rows: [[LayoutKind; 3]; 3] = [
                    [LayoutKind::MindMap, LayoutKind::LogicRight, LayoutKind::LogicLeft],
                    [LayoutKind::OrgDown, LayoutKind::Fishbone, LayoutKind::Timeline],
                    [LayoutKind::Tree, LayoutKind::Brace, LayoutKind::Matrix],
                ];
                let width_presets: [(u16, &'static str); 4] = [
                    (180, tr("窄", "Narrow")),
                    (DEFAULT_NODE_MAX_WIDTH, tr("标准", "Default")),
                    (400, tr("宽", "Wide")),
                    (560, tr("超宽", "X-Wide")),
                ];
                let toggle_row = |id: &'static str, sw_id: &'static str, lbl: &'static str, on: bool, on_click: Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>| {
                    div()
                        .id(id)
                        .w_full()
                        .h(px(30.))
                        .rounded(px(g.menu_row_r))
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_control()
                        .text_size(px(g.text))
                        .line_height(px(design::text::SM_LINE))
                        .text_color(design::color::foreground())
                        .on_click(on_click)
                        .child(lbl)
                        .child(Switch::new(sw_id, on))
                };
                div()
                    .id("mindmap-style-body-canvas")
                    .w_full()
                    .max_h(px(560.))
                    .overflow_y_scroll()
                    .p(px(g.popover_pad))
                    .flex()
                    .flex_col()
                    .gap(px(g.popover_gap))
                    .child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(
                                div().flex().items_center().justify_between()
                                    .child(section(tr("导图结构", "Layout")))
                                    .when(layout == LayoutKind::MindMap, |d| {
                                        d.child(
                                            Button::ghost("mm-stl-balance")
                                                .sized(ButtonSize::Xs)
                                                .icon("mindmap")
                                                .label(tr("左右均衡", "Balance"))
                                                .on_click(cx.listener(|me, _, _, cx| me.do_balance_sides(cx))),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .p(px(3.))
                                    .rounded(px(g.seg_r))
                                    .when(!dark, |d| d.bg(design::color::muted()))
                                    .when(dark, |d| d.border_1().border_color(design::color::border()))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .children(layout_rows.into_iter().enumerate().map(|(r, row)| {
                                        div().w_full().flex().gap(px(2.))
                                            .children(row.into_iter().enumerate().map(|(c, lk)| {
                                                let idx = r * 3 + c;
                                                let on = layout == lk;
                                                div()
                                                    .id(("mm-stl-lk", idx))
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .h(px(30.))
                                                    .rounded(px(g.menu_row_r))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_control()
                                                    .text_size(px(g.text_xs))
                                                    .line_height(px(design::text::XS_LINE))
                                                    .text_color(if on {
                                                        design::color::foreground()
                                                    } else if dark {
                                                        design::color::muted_foreground()
                                                    } else {
                                                        design::alpha(design::color::foreground(), 0.65)
                                                    })
                                                    .when(on && !dark, |d| d.bg(design::color::background()).shadow(design::shadow::sm()))
                                                    .when(on && dark, |d| d.bg(design::color::accent()))
                                                    .when(!on, |d| d.hover(|s| s.text_color(design::color::foreground())))
                                                    .on_click(cx.listener(move |me, _, _, cx| me.do_set_layout(lk, cx)))
                                                    .child(Self::layout_label(lk))
                                            }))
                                    })),
                            ),
                    )
                    .child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(section(tr("主题配色", "Theme")))
                            .child(
                                div()
                                    .w_full()
                                    .p(px(3.))
                                    .rounded(px(g.seg_r))
                                    .when(!dark, |d| d.bg(design::color::muted()))
                                    .when(dark, |d| d.border_1().border_color(design::color::border()))
                                    .flex()
                                    .gap(px(2.))
                                    .children(themes.into_iter().enumerate().map(|(i, (tk, lbl))| {
                                        let on = theme == tk;
                                        div()
                                            .id(("mm-th", i))
                                            .flex_1()
                                            .min_w(px(0.))
                                            .py(px(6.))
                                            .rounded(px(g.menu_row_r))
                                            .when(on && !dark, |d| d.bg(design::color::background()).shadow(design::shadow::sm()))
                                            .when(on && dark, |d| d.bg(design::color::accent()))
                                            .when(!on, |d| d.hover(|s| s.text_color(design::color::foreground())))
                                            .cursor_control()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap(px(4.))
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if me.editor.set_theme(tk) { me.emit_changed_preserving_view(cx); }
                                            }))
                                            .child(
                                                div().flex().items_center().gap(px(3.))
                                                    .child(div().size(px(6.)).rounded_full().bg(render::branch_color(tk, 0)))
                                                    .child(div().size(px(6.)).rounded_full().bg(render::branch_color(tk, 1)))
                                                    .child(div().size(px(6.)).rounded_full().bg(render::branch_color(tk, 2))),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(g.text_xs))
                                                    .line_height(px(design::text::XS_LINE))
                                                    .text_color(if on {
                                                        design::color::foreground()
                                                    } else if dark {
                                                        design::color::muted_foreground()
                                                    } else {
                                                        design::alpha(design::color::foreground(), 0.65)
                                                    })
                                                    .child(lbl),
                                            )
                                    })),
                            ),
                    )
                    .child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(section(tr("画布背景", "Canvas background")))
                            .child(
                                div().w_full().flex().items_center().gap(px(10.))
                                    .children(bgs.into_iter().enumerate().map(|(i, bg)| {
                                        Swatch::new(("mm-cbg", i), render::canvas_bg_color(bg))
                                            .sized(24.)
                                            .selected(canvas_bg == bg)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if me.editor.set_canvas_bg(bg) { me.emit_changed_preserving_view(cx); }
                                            }))
                                    })),
                            ),
                    )
                    .child(Separator::new())
                    .child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(section(tr("连线风格", "Connector")))
                            .child(choice_row(
                                "mm-es-grp",
                                edges.into_iter().enumerate().map(|(i, (es, lbl))| {
                                    Toggle::tool(("mm-es", i)).label(lbl).pressed(edge == es)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_edge_style(es) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }).collect(),
                            )),
                    )
                    .child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(
                                div().flex().items_center().justify_between()
                                    .child(section(tr("默认节点宽度", "Default Node Width")))
                                    .child(
                                        div().flex().items_center().gap(px(6.))
                                            .child(div().text_size(px(g.text_xs)).line_height(px(design::text::XS_LINE)).text_color(design::color::muted_foreground()).child(format!("{map_def_w}px")))
                                            .child(
                                                ButtonGroup::new()
                                                    .child(
                                                        Button::outline("mm-defw-dec")
                                                            .sized(ButtonSize::Xs)
                                                            .icon("minus")
                                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                                let cur = me.editor.map.default_node_width.unwrap_or(DEFAULT_NODE_MAX_WIDTH);
                                                                let next = cur.saturating_sub(20).max(120);
                                                                if me.editor.set_default_node_width(Some(next)) {
                                                                    me.emit_changed_preserving_view(cx);
                                                                }
                                                            })),
                                                    )
                                                    .child(
                                                        Button::outline("mm-defw-inc")
                                                            .sized(ButtonSize::Xs)
                                                            .icon("plus")
                                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                                let cur = me.editor.map.default_node_width.unwrap_or(DEFAULT_NODE_MAX_WIDTH);
                                                                let next = (cur + 20).min(960);
                                                                if me.editor.set_default_node_width(Some(next)) {
                                                                    me.emit_changed_preserving_view(cx);
                                                                }
                                                            })),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(choice_row(
                                "mm-defw-grp",
                                width_presets.into_iter().enumerate().map(|(i, (w_val, lbl))| {
                                    Toggle::tool(("mm-defw", i))
                                        .label(lbl)
                                        .pressed(map_def_w == w_val)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_default_node_width(Some(w_val)) {
                                                me.emit_changed_preserving_view(cx);
                                            }
                                        }))
                                }).collect(),
                            )),
                    )
                    .child(Separator::new())
                    .child(
                        div().flex().flex_col().gap(px(g.panel_gap))
                            .child(section(tr("显示选项", "Display")))
                            .child(toggle_row(
                                "mm-sp-notes",
                                "mm-sw-notes",
                                tr("显示内联备注", "Inline notes"),
                                self.editor.map.show_notes,
                                Box::new(cx.listener(|me, _, _, cx| {
                                    if me.editor.toggle_show_notes() { me.emit_changed_preserving_view(cx); }
                                })),
                            ))
                            .child(toggle_row(
                                "mm-sp-hdone",
                                "mm-sw-hdone",
                                tr("隐藏已完成待办", "Hide completed"),
                                self.editor.map.hide_completed,
                                Box::new(cx.listener(|me, _, _, cx| {
                                    if me.editor.toggle_hide_completed() { me.emit_changed_preserving_view(cx); }
                                })),
                            ))
                            .child(
                                div().flex().flex_col().gap(px(g.panel_gap)).pt(px(4.))
                                    .child(section(tr("节点图片显示", "Node Images")))
                                    .child(choice_row(
                                        "mm-imgm-grp",
                                        [
                                            (ImageDisplayMode::Normal, tr("完整", "Full")),
                                            (ImageDisplayMode::Compact, tr("缩略", "Compact")),
                                            (ImageDisplayMode::Hidden, tr("徽章", "Badge")),
                                        ].into_iter().enumerate().map(|(i, (mode, lbl))| {
                                            Toggle::tool(("mm-sp-imgm", i)).label(lbl).pressed(self.editor.map.image_display == mode)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_image_display(mode) { me.emit_changed_preserving_view(cx); }
                                                }))
                                        }).collect(),
                                    )),
                            ),
                    )
                    .into_any_element()
            }
        };

        Some(
            div()
                .absolute()
                .top(px(16.))
                .right(px(62.))
                .child(
                    Popover::new("mindmap-style-panel")
                        .w(px(308.))
                        .max_h(px(668.))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                            if !me.focus.contains_focused(window, cx) {
                                window.focus(&me.focus, cx);
                            }
                            cx.stop_propagation();
                        }))
                        .child(
                            div()
                                .px(px(g.popover_pad))
                                .pt(px(14.))
                                .pb(px(12.))
                                .border_b_1()
                                .border_color(design::color::border())
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                .child(
                                    div().flex().items_center().justify_between()
                                        .child(
                                            div()
                                                .text_size(px(g.text))
                                                .line_height(px(design::text::SM_LINE))
                                                .text_color(design::color::foreground())
                                                .child(tr("样式与画布", "Style & Canvas")),
                                        )
                                        .child(Button::ghost("mm-style-close").sized(ButtonSize::Xs).icon("x")
                                            .on_click(cx.listener(|me, _, _, cx| { me.style_open = false; cx.notify(); }))),
                                )
                                .child(
                                    Segmented::new("mm-style-tabs")
                                        .w_full()
                                        .when(dark, |d| d.border_1().border_color(design::color::border()))
                                        .child(
                                            Segment::new("mm-stab-node", node_tab_label)
                                                .selected(active_tab == StyleTab::Node)
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.style_tab != StyleTab::Node {
                                                        me.style_tab = StyleTab::Node;
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                        .child(
                                            Segment::new("mm-stab-canvas", tr("画布与布局", "Canvas & Layout"))
                                                .selected(active_tab == StyleTab::Canvas)
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.style_tab != StyleTab::Canvas {
                                                        me.style_tab = StyleTab::Canvas;
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                ),
                        )
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn render_help_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help_open { return None; }
        let rows = [
            ("Tab / Enter", tr("添加子节点 / 添加同级节点", "Add child / sibling")),
            ("⇧Tab / ⇧⌘G", tr("插入父节点 / 添加 XMind 式概括", "Insert parent / Add summary")),
            ("Space / 直接打字", tr("编辑当前节点文字", "Edit node text")),
            ("Enter / ⇧Enter", tr("编辑确认 / 节点及表格内换行", "Commit edit / newline")),
            ("编辑 ⌘B / I / U / E", tr("局部粗体 / 斜体 / 下划线 / 代码", "Inline bold / italic / underline / code")),
            ("⌥⇧⌘C / ⌥⇧⌘V", tr("文字格式刷复制 / 粘贴局部格式", "Text Format Painter copy / apply")),
            ("⌥⌘C / ⌥⌘V", tr("节点样式刷复制 / 粘贴整节点样式", "Copy / paste node style")),
            ("拖右边缘 / 双击", tr("调整节点宽度 / 双击恢复默认宽", "Resize node width / double-click reset")),
            ("表格 Tab / ⇧Tab", tr("切换下一格 / 上一格（末格增行）", "Next / prev table cell")),
            ("⌫ / ⇧⌫", tr("删除分支（或清空单元格）/ 保留子节点", "Delete / clear cells / keep children")),
            ("⌥↑ / ⌥↓", tr("同级节点上移 / 下移", "Reorder sibling")),
            ("⇧⌘. / 双击圆点", tr("折叠或展开当前分支", "Collapse / expand branch")),
            ("⌘↩ / ⇧⌘E / ⌘K", tr("待办复选框 / 节点备注 / 超链接", "Todo / Note / Link")),
            ("⌘L / 右键连线", tr("添加或删除跨分支联系线", "Cross-branch relationship")),
            ("⌘V", tr("粘贴大纲 / 图片 / Markdown 表格", "Paste outline, image, or table")),
            ("左键拖拽 / ⌘点击", tr("框选或多选节点 / 表格拖选多格", "Marquee / multi-select")),
            ("双指滑动 / 右键拖拽", tr("平移画布（⌥+左键亦可）", "Pan canvas (or Option+drag)")),
            ("双指捏合 / ⌘± / ⌘0", tr("缩放画布 / 适应与 100% 切换", "Zoom / fit & 100% toggle")),
            ("⌘F / ⇧⌘H", tr("搜索节点 / 查找并替换", "Find / Find & Replace")),
            ("⌘D / ⇧⌘L / ⇧⌘F", tr("下钻聚焦 / 节点筛选 / 焦点模式", "Drill down / Filter / Focus")),
            ("⌥1~5 / ⌥0", tr("快速展开到第 1~5 层 / 全部展开", "Expand to level 1–5 / all")),
            ("⇧⌘M / ⇧⌘P / ?", tr("大纲模式 / 演示模式 / 快捷键速查", "Outline / Present / Shortcuts")),
        ];
        Some(
            div()
                .absolute()
                .bottom(px(62.))
                .right(px(16.))
                .w(px(368.))
                .max_h(px(540.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .overflow_hidden()
                .flex()
                .flex_col()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                    if !me.focus.contains_focused(window, cx) {
                        window.focus(&me.focus, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(design::color::border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(tr("快捷键速查", "Keyboard Shortcuts")))
                        .child(Button::ghost("mm-help-close").sized(ButtonSize::Sm).icon("x")
                            .on_click(cx.listener(|me, _, _, cx| { me.help_open = false; cx.notify(); }))),
                )
                .child(
                    div()
                        .id("mindmap-help-list")
                        .w_full()
                        .max_h(px(480.))
                        .overflow_y_scroll()
                        .p(px(14.))
                        .pt(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .children(rows.into_iter().map(|(k, desc)| {
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(12.))
                                .text_size(px(12.))
                                .child(div().text_color(design::color::muted_foreground()).child(desc))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(design::color::border())
                                        .bg(design::color::muted())
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(design::color::foreground())
                                        .child(k),
                                )
                        })),
                )
                .into_any_element(),
        )
    }

    fn render_search_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sb = self.search.as_ref()?;
        let counter = if sb.hits.is_empty() {
            "0/0".to_string()
        } else {
            format!("{}/{}", sb.index + 1, sb.hits.len())
        };
        let has_hits = !sb.hits.is_empty();
        let rep_open = sb.replace_open;
        Some(
            div()
                .absolute()
                .top(px(16.))
                .right(px(16.))
                .w(px(356.))
                .p(px(7.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .flex()
                .flex_col()
                .gap(px(6.))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().flex_1().min_w_0().px(px(6.)).py(px(3.)).rounded(px(design::R - 1.)).bg(design::color::field()).child(sb.field.clone()))
                        .child(div().text_size(px(11.5)).text_color(design::color::muted_foreground()).child(counter))
                        .child(
                            Button::ghost("mm-find-prev")
                                .sized(ButtonSize::Sm)
                                .icon("chevron-left")
                                .on_click(cx.listener(|me, _, _, cx| me.step_search(-1, cx))),
                        )
                        .child(
                            Button::ghost("mm-find-next")
                                .sized(ButtonSize::Sm)
                                .icon("chevron-right")
                                .on_click(cx.listener(|me, _, _, cx| me.step_search(1, cx))),
                        )
                        .child(
                            Toggle::tool("mm-find-rep-toggle")
                                .label(tr("替换", "Replace"))
                                .pressed(rep_open)
                                .disabled(self.is_read_only())
                                .on_click(cx.listener(|me, _, window, cx| {
                                    if me.is_read_only() { return; }
                                    if let Some(sb) = &mut me.search {
                                        sb.replace_open = !sb.replace_open;
                                        if sb.replace_open {
                                            let fh = sb.replace_field.read(cx).focus_handle(cx);
                                            window.focus(&fh, cx);
                                        }
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Toggle::tool("mm-find-filter-toggle")
                                .label(tr("筛选", "Filter"))
                                .pressed(self.filter_open || self.filter.is_active())
                                .tip(tr("按标签 / 优先级 / 待办筛选节点", "Filter by tag, priority, or todo"), Some("⇧⌘L"))
                                .on_click(cx.listener(|me, _, _, cx| {
                                    me.filter_open = !me.filter_open;
                                    if !me.filter_open {
                                        me.filter.clear();
                                        me.refresh_search(cx);
                                    } else {
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::ghost("mm-find-close")
                                .sized(ButtonSize::Sm)
                                .icon("x")
                                .on_click(cx.listener(|me, _, window, cx| me.close_search(window, cx))),
                        ),
                )
                .when(rep_open, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(div().flex_1().min_w_0().px(px(6.)).py(px(3.)).rounded(px(design::R - 1.)).bg(design::color::field()).child(sb.replace_field.clone()))
                            .child(
                                Button::ghost("mm-rep-one")
                                    .sized(ButtonSize::Sm)
                                    .label(tr("替换", "One"))
                                    .disabled(!has_hits)
                                    .on_click(cx.listener(|me, _, _, cx| me.do_replace_current(cx))),
                            )
                            .child(
                                Button::primary("mm-rep-all")
                                    .sized(ButtonSize::Sm)
                                    .label(tr("全部", "All"))
                                    .disabled(!has_hits)
                                    .on_click(cx.listener(|me, _, _, cx| me.do_replace_all(cx))),
                            ),
                    )
                })
                .when(self.filter_open, |d| {
                    let tags = self.editor.map.all_tags();
                    let active = self.filter.is_active();
                    let match_count = if active { self.filter_matches().len() } else { self.layout.nodes.len() };
                    let count_lbl = if active {
                        format!("{} {match_count}", tr("匹配", "Matched"))
                    } else {
                        tr("点击条件筛选", "Pick filters").to_string()
                    };
                    d.child(Separator::new())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            [(1u8, "P1"), (2u8, "P2"), (3u8, "P3")].into_iter().fold(ButtonGroup::new().flex_1(), |g, (p, lbl)| {
                                                let on = self.filter.priority == Some(p);
                                                g.child(
                                                    Toggle::tool(("mm-sflt-p", p as usize)).outline().flex_1().min_w(px(0.)).h(px(26.)).px(px(4.)).text_size(px(11.5)).label(lbl).pressed(on)
                                                        .on_click(cx.listener(move |me, _, _, cx| {
                                                            me.filter.priority = if on { None } else { Some(p) };
                                                            me.reveal_filter_matches();
                                                            me.refresh_search(cx);
                                                        })),
                                                )
                                            }),
                                        )
                                        .child(
                                            ButtonGroup::new().flex_1()
                                                .child(
                                                    Toggle::tool("mm-sflt-todo-open").outline().flex_1().min_w(px(0.)).h(px(26.)).px(px(4.)).text_size(px(11.5)).label(tr("未完成", "Open")).pressed(self.filter.todo == Some(false))
                                                        .on_click(cx.listener(|me, _, _, cx| {
                                                            me.filter.todo = if me.filter.todo == Some(false) { None } else { Some(false) };
                                                            me.reveal_filter_matches();
                                                            me.refresh_search(cx);
                                                        })),
                                                )
                                                .child(
                                                    Toggle::tool("mm-sflt-todo-done").outline().flex_1().min_w(px(0.)).h(px(26.)).px(px(4.)).text_size(px(11.5)).label(tr("已完成", "Done")).pressed(self.filter.todo == Some(true))
                                                        .on_click(cx.listener(|me, _, _, cx| {
                                                            me.filter.todo = if me.filter.todo == Some(true) { None } else { Some(true) };
                                                            me.reveal_filter_matches();
                                                            me.refresh_search(cx);
                                                        })),
                                                ),
                                        ),
                                )
                                .when(!tags.is_empty(), |c| {
                                    c.child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .children(tags.into_iter().take(8).enumerate().map(|(i, tag)| {
                                                let on = self.filter.tag.as_deref() == Some(tag.as_str());
                                                let tc = tag.clone();
                                                Toggle::tool(("mm-sflt-tag", i)).outline().h(px(24.)).px(px(7.)).text_size(px(11.5)).label(tag).pressed(on)
                                                    .on_click(cx.listener(move |me, _, _, cx| {
                                                        me.filter.tag = if on { None } else { Some(tc.clone()) };
                                                        me.reveal_filter_matches();
                                                        me.refresh_search(cx);
                                                    }))
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px(px(2.))
                                        .child(div().text_size(px(11.5)).text_color(design::color::muted_foreground()).child(count_lbl))
                                        .when(active, |r| {
                                            r.child(
                                                Button::ghost("mm-sflt-clear").sized(ButtonSize::Xs).label(tr("清除筛选", "Clear"))
                                                    .on_click(cx.listener(|me, _, _, cx| {
                                                        me.filter.clear();
                                                        me.refresh_search(cx);
                                                    })),
                                            )
                                        }),
                                ),
                        )
                })
                .into_any_element(),
        )
    }

    fn render_bottom_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pct = format!("{}%", (self.zoom * 100.).round() as i32);
        div()
            .absolute()
            .bottom(px(14.))
            .right(px(16.))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
            .child(
                Toolbar::new("mindmap-zoom")
                            .child(
                                Button::ghost("mm-zoom-out")
                                    .sized(ButtonSize::Sm)
                                    .icon("minus")
                                    .tip_above(tr("缩小", "Zoom out"), Some("⌘-"))
                                    .on_click(cx.listener(|me, _, _, cx| { me.zoom_at(0.85, None, cx); cx.notify(); })),
                            )
                            .child(
                                Button::ghost("mm-zoom-fit")
                                    .sized(ButtonSize::Sm)
                                    .label(pct)
                                    .tip_above(tr("切换适应画布 / 100% 居中", "Toggle fit to view / 100%"), Some("⌘0"))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        let prev_zoom = me.zoom;
                                        me.fit_to_view();
                                        if (me.zoom - prev_zoom).abs() < 0.03 && prev_zoom < 0.92 {
                                            me.zoom = 1.0;
                                            let sel = me.editor.selected.clone();
                                            me.center_on_node(&sel);
                                        }
                                        me.sync_editing_font_scale(cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::ghost("mm-zoom-in")
                                    .sized(ButtonSize::Sm)
                                    .icon("plus")
                                    .tip_above(tr("放大", "Zoom in"), Some("⌘+"))
                                    .on_click(cx.listener(|me, _, _, cx| { me.zoom_at(1.18, None, cx); cx.notify(); })),
                            )
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Toggle::tool("mm-minimap")
                                    .icon("frame")
                                    .pressed(self.minimap_open)
                                    .tip_above(tr("小地图导航", "Minimap"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.help_open = false;
                                        me.minimap_open = !me.minimap_open;
                                        cx.notify();
                                    })),
                            ),
                    )
    }

    fn clamp_minimap_pan(&self, tf: render::MinimapTransform, pan: [f32; 2]) -> [f32; 2] {
        let b = self.bounds.get();
        let bw = f32::from(b.size.width);
        let bh = f32::from(b.size.height);
        if bw <= 1. || bh <= 1. { return pan; }
        let half_w = (bw * 0.5) / self.zoom.max(0.05);
        let half_h = (bh * 0.5) / self.zoom.max(0.05);
        let [wx0, wy0, wx1, wy1] = tf.world;
        let cx_min = (wx0 + half_w).min((wx0 + wx1) * 0.5);
        let cx_max = (wx1 - half_w).max((wx0 + wx1) * 0.5);
        let cy_min = (wy0 + half_h).min((wy0 + wy1) * 0.5);
        let cy_max = (wy1 - half_h).max((wy0 + wy1) * 0.5);
        let cx = ((bw * 0.5 - pan[0]) / self.zoom.max(0.05)).clamp(cx_min, cx_max);
        let cy = ((bh * 0.5 - pan[1]) / self.zoom.max(0.05)).clamp(cy_min, cy_max);
        [bw * 0.5 - cx * self.zoom, bh * 0.5 - cy * self.zoom]
    }

    fn start_minimap_drag(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let mb = self.minimap_bounds.get();
        if f32::from(mb.size.width) <= 1. || f32::from(mb.size.height) <= 1. { return; }
        let main_bounds = self.bounds.get();
        let main_view = self.view();
        let tf = render::minimap_transform(mb, &self.layout, main_bounds, main_view);
        self.camera_anim = None;
        let inside_vp = render::minimap_viewport_rect(tf, main_bounds, main_view).is_some_and(|[x1, y1, x2, y2]| {
            let px_ = f32::from(pos.x);
            let py_ = f32::from(pos.y);
            px_ >= x1 && px_ <= x2 && py_ >= y1 && py_ <= y2
        });
        if !inside_vp {
            let sx = (f32::from(pos.x) - tf.ox) / tf.scale;
            let sy = (f32::from(pos.y) - tf.oy) / tf.scale;
            let raw = [
                f32::from(main_bounds.size.width) * 0.5 - sx * self.zoom,
                f32::from(main_bounds.size.height) * 0.5 - sy * self.zoom,
            ];
            self.pan = self.clamp_minimap_pan(tf, raw);
        }
        self.minimap_drag = Some(MinimapDrag { tf, start_pos: pos, start_pan: self.pan });
        cx.notify();
    }

    fn drag_minimap(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if ev.pressed_button != Some(MouseButton::Left) {
            if self.minimap_drag.take().is_some() {
                cx.notify();
            }
            return;
        }
        let Some(drag) = self.minimap_drag else { return; };
        let dx = f32::from(ev.position.x - drag.start_pos.x);
        let dy = f32::from(ev.position.y - drag.start_pos.y);
        let raw = [
            drag.start_pan[0] - (dx / drag.tf.scale) * self.zoom,
            drag.start_pan[1] - (dy / drag.tf.scale) * self.zoom,
        ];
        self.pan = self.clamp_minimap_pan(drag.tf, raw);
        cx.notify();
    }

    fn render_minimap(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.minimap_open { return None; }
        let layout = self.layout.clone();
        let theme = self.editor.map.theme;
        let main_bounds_cell = self.bounds.clone();
        let zoom = self.zoom;
        let pan = self.pan;
        let mm_bounds = self.minimap_bounds.clone();
        let frozen_tf = self.minimap_drag.map(|d| d.tf);
        let dragging = self.minimap_drag.is_some();

        let well_bg = design::alpha(design::color::muted(), if crate::theme::dark() { 0.35 } else { 0.5 });
        Some(
            div()
                .id("mindmap-minimap")
                .absolute()
                .bottom(px(62.))
                .right(px(16.))
                .w(px(208.))
                .h(px(126.))
                .p(px(6.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .size_full()
                        .rounded(px(design::R - 2.))
                        .bg(well_bg)
                        .border_1()
                        .border_color(design::alpha(design::color::border(), 0.7))
                        .overflow_hidden()
                        .when(dragging, |d| d.cursor_grabbing())
                        .when(!dragging, |d| d.cursor_grab())
                        .on_mouse_down(MouseButton::Left, cx.listener(|me, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            me.start_minimap_drag(ev.position, cx);
                        }))
                        .on_mouse_up(MouseButton::Left, cx.listener(|me, _, _, cx| {
                            if me.minimap_drag.take().is_some() { cx.notify(); }
                        }))
                        .on_mouse_up_out(MouseButton::Left, cx.listener(|me, _, _, cx| {
                            if me.minimap_drag.take().is_some() { cx.notify(); }
                        }))
                        .child(
                            canvas(
                                move |bounds, _, _| { mm_bounds.set(bounds); bounds },
                                move |bounds, _, window, _| {
                                    let main_bounds = main_bounds_cell.get();
                                    let main_view = View {
                                        zoom,
                                        origin: point(main_bounds.origin.x + px(pan[0]), main_bounds.origin.y + px(pan[1])),
                                    };
                                    render::paint_minimap(bounds, &layout, theme, main_bounds, main_view, frozen_tf, window);
                                },
                            )
                            .size_full(),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_inline_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ed = self.editing.as_ref()?;
        let (left, top, width, height) = match &ed.target {
            EditTarget::Summary(id) => {
                let sm = self.layout.summaries.iter().find(|s| s.node_id == *id)?;
                let [rx, ry, rw, rh] = sm.box_rect;
                (self.pan[0] + (rx + 6.) * self.zoom, self.pan[1] + (ry + 4.) * self.zoom, ((rw - 12.) * self.zoom).max(48.), ((rh - 8.) * self.zoom).max(18.))
            }
            EditTarget::Boundary(id) => {
                let bd = self.layout.boundaries.iter().find(|b| b.node_id == *id)?;
                let [lx, ly, lw, lh] = bd.label_rect();
                (self.pan[0] + lx * self.zoom, self.pan[1] + ly * self.zoom, (lw * self.zoom).max(86.), (lh * self.zoom).max(22.))
            }
            EditTarget::Callout(id) => {
                let co = self.layout.callouts.iter().find(|c| c.node_id == *id)?;
                (self.pan[0] + (co.x + 6.) * self.zoom, self.pan[1] + (co.y + 4.) * self.zoom, ((co.w - 12.) * self.zoom).max(72.), ((co.h - 8.) * self.zoom).max(20.))
            }
            EditTarget::Relationship(rid) => {
                let rel = self.editor.map.relationships.iter().find(|r| r.id == *rid)?;
                let [mx, my] = self.layout.relationship_midpoint(rel)?;
                let txt = ed.field.read(cx).text.clone();
                let (tw, _) = fdl_core::mindmap::TextMeasure::measure(&self.measure, &txt, 11.5, false, 320.);
                let w = (tw + 26.).max(104.) * self.zoom.max(0.8);
                let h = 24. * self.zoom.max(0.8);
                (self.pan[0] + mx * self.zoom - w * 0.5, self.pan[1] + my * self.zoom - h * 0.5, w, h)
            }
            EditTarget::Node(id) => {
                let n = self.layout.node(id)?;
                let text_top = n.text_top();
                let h = if n.is_card() {
                    (n.card_header_h - CARD_HEADER_PAD_Y * 2.).max(18.)
                } else {
                    let met = node_metrics(n.depth);
                    let attach_space = n.attach_space();
                    let tags_space = if n.tags.is_empty() { 0. } else { TAG_ROW_H + TAG_ROW_GAP };
                    let note_space = if n.note_preview.is_some() && n.note_h > 0. { n.note_h + NOTE_GAP } else { 0. };
                    let table_space = n.table.as_ref().map_or(0., |t| t.h + TABLE_GAP);
                    (n.bottom() - text_top - met.pad_y - attach_space - tags_space - note_space - table_space).max(16.)
                };
                (self.pan[0] + n.text_x() * self.zoom, self.pan[1] + text_top * self.zoom, (n.text_max_w() * self.zoom).max(12.), (h * self.zoom).max(8.))
            }
            EditTarget::CardBody(id) => {
                let n = self.layout.node(id)?;
                let [bx, by, bw, bh] = n.card_body_text_rect()?;
                (self.pan[0] + bx * self.zoom, self.pan[1] + by * self.zoom, (bw * self.zoom).max(40.), (bh * self.zoom).max(18.))
            }
            EditTarget::TableCell(id, r, c) => {
                let n = self.layout.node(id)?;
                let [cx, cy, cw, ch] = n.table_cell_rect(*r, *c)?;
                let ix = self.pan[0] + (cx + TABLE_CELL_PX) * self.zoom;
                let iy = self.pan[1] + (cy + TABLE_CELL_PY) * self.zoom;
                let iw = ((cw - TABLE_CELL_PX * 2.) * self.zoom).max(12.);
                let ih = ((ch - TABLE_CELL_PY * 2.) * self.zoom).max(8.);
                (ix, iy, iw, ih)
            }
        };
        let node_bounds_y = match &ed.target {
            EditTarget::Node(id) | EditTarget::CardBody(id) | EditTarget::TableCell(id, _, _) => {
                self.layout.node(id).map(|n| (self.pan[1] + n.y * self.zoom, self.pan[1] + n.bottom() * self.zoom))
            }
            _ => None,
        };
        let is_table_cell = matches!(ed.target, EditTarget::TableCell(_, _, _));
        let floating_pill = matches!(ed.target, EditTarget::Relationship(_) | EditTarget::Boundary(_) | EditTarget::Callout(_));
        let (has_text_selection, has_inline_markup, sel_st) = {
            let f = ed.field.read(cx);
            (!f.selection().is_empty(), f.has_any_formatting(), f.selection_style_summary())
        };
        let show_format_bar = has_text_selection && !ed.suppress_format_bar;
        let canvas_w = f32::from(self.bounds.get().size.width);

        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(width))
                        .min_h(px(height))
                        .when(floating_pill, |d| d.px(px(6.)).py(px(2.)).rounded(px(design::R)).bg(design::color::popover()).shadow(design::shadow::popover()))
                        .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                            if me.inline_bar_pop.is_some() {
                                me.inline_bar_pop = None;
                                cx.notify();
                            }
                            if !me.focus.contains_focused(window, cx) {
                                window.focus(&me.focus, cx);
                            }
                            cx.stop_propagation();
                        }))
                        .capture_key_down(cx.listener(|me, ev: &KeyDownEvent, _, cx| {
                            let m = &ev.keystroke.modifiers;
                            if m.platform && m.alt && m.shift && !m.control {
                                match ev.keystroke.key.as_str() {
                                    "c" => {
                                        if let Some(ed) = &me.editing {
                                            let st = ed.field.read(cx).sample_style();
                                            me.arm_text_painter(st, false, cx);
                                            cx.stop_propagation();
                                        }
                                        return;
                                    }
                                    "v" => {
                                        let style = me.text_painter.map(|p| p.style).or(me.copied_text_style);
                                        if let (Some(st), Some(ed)) = (style, &me.editing) {
                                            let field = ed.field.clone();
                                            let target = ed.target.clone();
                                            if field.update(cx, |f, cx| f.apply_edit_style(st, cx)) {
                                                let txt = field.read(cx).to_markup();
                                                me.relayout_live_target(&target, &txt);
                                                cx.emit(MindMapEvent::Changed);
                                                cx.notify();
                                            }
                                            cx.stop_propagation();
                                        }
                                        return;
                                    }
                                    _ => {}
                                }
                            }
                            if !m.platform || m.control || m.alt || m.shift { return; }
                            let toggle = match ev.keystroke.key.as_str() {
                                "b" => Some(RichToggle::Bold),
                                "i" => Some(RichToggle::Italic),
                                "u" => Some(RichToggle::Underline),
                                "e" => Some(RichToggle::Code),
                                _ => None,
                            };
                            if let Some(kind) = toggle
                                && let Some(ed) = &me.editing
                            {
                                let field = ed.field.clone();
                                let target = ed.target.clone();
                                let changed = field.update(cx, |f, cx| f.toggle_style(kind, cx));
                                if changed {
                                    let txt = field.read(cx).to_markup();
                                    me.relayout_live_target(&target, &txt);
                                    cx.notify();
                                }
                                cx.stop_propagation();
                            }
                        }))
                        .child(ed.field.clone()),
                )
                .when(show_format_bar, |d| {
                    let (n_top, n_bottom) = node_bounds_y.unwrap_or((top, top + height));
                    // When editing a table cell, place the text format bar below the node so it never
                    // collides with the table toolbar anchored above the node.
                    let bar_top = if is_table_cell {
                        n_bottom + 8.
                    } else if n_top - 48. >= 14. {
                        n_top - 48.
                    } else {
                        n_bottom + 8.
                    };
                    let editing_node_id = match &ed.target {
                        EditTarget::Node(id) => Some(id.clone()),
                        _ => None,
                    };
                    let editing_node = editing_node_id.as_deref().and_then(|id| self.editor.map.find(id));
                    let node_has_todo = editing_node.is_some_and(|n| n.todo.is_some());
                    let node_has_note = editing_node.is_some_and(|n| n.note.as_deref().is_some_and(|s| !s.trim().is_empty()));
                    let node_has_image = editing_node.is_some_and(|n| n.image.is_some());
                    let node_has_link = editing_node.is_some_and(|n| n.link.as_deref().is_some_and(|s| !s.trim().is_empty()));
                    let cur_node_fsize = editing_node.and_then(|n| n.font_size).unwrap_or(FontSize::Normal);
                    let est_w = if editing_node_id.is_some() { 500. } else { 320. };
                    let anchor_right = canvas_w > 1. && left.max(12.) + est_w > canvas_w - 62.;
                    let inline_pop = self.inline_bar_pop;
                    let (last_fg, last_bg) = self.last_inline_color;
                    let is_dark = crate::theme::dark();
                    let pop_above = !is_table_cell && bar_top >= 210.;
                    let toggle_action = |kind: RichToggle| {
                        cx.listener(move |me, _, window, cx| {
                            me.inline_bar_pop = None;
                            if let Some(ed) = &me.editing {
                                let field = ed.field.clone();
                                let target = ed.target.clone();
                                let changed = field.update(cx, |f, cx| f.toggle_style(kind, cx));
                                if changed {
                                    let txt = field.read(cx).to_markup();
                                    me.relayout_live_target(&target, &txt);
                                }
                                let fh = field.read(cx).focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            }
                        })
                    };
                    let apply_colors_action = |color: Option<Option<InlineColor>>, highlight: Option<Option<HighlightColor>>, close_pop: bool| {
                        cx.listener(move |me, _, window, cx| {
                            if let Some(Some(c)) = color {
                                me.last_inline_color.0 = Some(c);
                            }
                            if let Some(Some(h)) = highlight {
                                me.last_inline_color.1 = Some(h);
                            }
                            if close_pop {
                                me.inline_bar_pop = None;
                            }
                            if let Some(ed) = &me.editing {
                                let field = ed.field.clone();
                                let target = ed.target.clone();
                                let changed = field.update(cx, |f, cx| f.set_selection_colors(color, highlight, cx));
                                if changed {
                                    let txt = field.read(cx).to_markup();
                                    me.relayout_live_target(&target, &txt);
                                }
                                let fh = field.read(cx).focus_handle(cx);
                                window.focus(&fh, cx);
                                cx.notify();
                            }
                        })
                    };
                    let toggle_pop = |which: InlineBarPop| {
                        cx.listener(move |me, _, window, cx| {
                            me.inline_bar_pop = if me.inline_bar_pop == Some(which) { None } else { Some(which) };
                            if let Some(ed) = &me.editing {
                                let fh = ed.field.read(cx).focus_handle(cx);
                                window.focus(&fh, cx);
                            }
                            cx.notify();
                        })
                    };
                    // Match the document selection toolbar's `A▾` split glyph: current/last text + highlight fill.
                    let active_or_last_fg = sel_st.color.or(last_fg);
                    let active_or_last_bg = sel_st.highlight.or(last_bg);
                    let glyph_bg: Option<Hsla> = active_or_last_bg.map(|h| {
                        let (hex, a) = h.canvas_bg(is_dark);
                        design::alpha(rgb(hex).into(), a.max(0.55))
                    });
                    let glyph_ink: Hsla = active_or_last_fg
                        .map(|c| rgb(c.hex(is_dark)).into())
                        .unwrap_or_else(design::color::foreground);
                    let split_fg = active_or_last_fg;
                    let split_bg = active_or_last_bg;

                    let text_colors: [(Option<InlineColor>, &'static str); 6] = [
                        (None, tr("默认文字颜色", "Default text color")),
                        (Some(InlineColor::Red), tr("红色文字", "Red text")),
                        (Some(InlineColor::Blue), tr("蓝色文字", "Blue text")),
                        (Some(InlineColor::Green), tr("绿色文字", "Green text")),
                        (Some(InlineColor::Amber), tr("橙色文字", "Amber text")),
                        (Some(InlineColor::Purple), tr("紫色文字", "Purple text")),
                    ];
                    let bg_colors: [(Option<HighlightColor>, &'static str); 5] = [
                        (None, tr("无背景高亮", "No highlight")),
                        (Some(HighlightColor::Yellow), tr("黄色高亮", "Yellow highlight")),
                        (Some(HighlightColor::Green), tr("绿色高亮", "Green highlight")),
                        (Some(HighlightColor::Blue), tr("蓝色高亮", "Blue highlight")),
                        (Some(HighlightColor::Pink), tr("粉色高亮", "Pink highlight")),
                    ];
                    let nid_todo = editing_node_id.clone();
                    let nid_note = editing_node_id.clone();
                    let nid_link = editing_node_id.clone();
                    let has_node_actions = editing_node_id.is_some();

                    d.child(
                        div()
                            .absolute()
                            .when(anchor_right, |d| d.right(px(62.)))
                            .when(!anchor_right, |d| d.left(px(left.max(12.))))
                            .top(px(bar_top))
                            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                                if !me.focus.contains_focused(window, cx) {
                                    window.focus(&me.focus, cx);
                                }
                                cx.stop_propagation();
                            }))
                            .child(
                                Toolbar::new("mm-inline-cloze-bar")
                                    .child(
                                        Toggle::tool("mm-inl-b")
                                            .editor_icon("bold")
                                            .pressed(sel_st.bold)
                                            .tip_above(tr("粗体", "Bold"), Some("⌘B"))
                                            .on_click(toggle_action(RichToggle::Bold)),
                                    )
                                    .child(
                                        Toggle::tool("mm-inl-s")
                                            .editor_icon("strikethrough")
                                            .pressed(sel_st.strikethrough)
                                            .tip_above(tr("删除线", "Strikethrough"), None)
                                            .on_click(toggle_action(RichToggle::Strikethrough)),
                                    )
                                    .child(
                                        Toggle::tool("mm-inl-i")
                                            .editor_icon("italic")
                                            .pressed(sel_st.italic)
                                            .tip_above(tr("斜体", "Italic"), Some("⌘I"))
                                            .on_click(toggle_action(RichToggle::Italic)),
                                    )
                                    .child(
                                        Toggle::tool("mm-inl-u")
                                            .editor_icon("underline")
                                            .pressed(sel_st.underline)
                                            .tip_above(tr("下划线", "Underline"), Some("⌘U"))
                                            .on_click(toggle_action(RichToggle::Underline)),
                                    )
                                    .child(
                                        Toggle::tool("mm-inl-code")
                                            .editor_icon("code")
                                            .pressed(sel_st.code)
                                            .tip_above(tr("代码", "Code"), Some("⌘E"))
                                            .on_click(toggle_action(RichToggle::Code)),
                                    )
                                    .child(
                                        ButtonGroup::new()
                                            .child(
                                                Button::ghost(("mm-inl-color", 0usize))
                                                    .sized(ButtonSize::Sm)
                                                    .tip_above(tr("应用上次颜色", "Apply last color"), None)
                                                    .child(
                                                        div()
                                                            .size(px(20.))
                                                            .rounded(px(2.))
                                                            .when_some(glyph_bg, |d, c| d.bg(c))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_size(px(15.))
                                                            .text_color(glyph_ink)
                                                            .child("A"),
                                                    )
                                                    .on_click(apply_colors_action(
                                                        split_fg.map(Some),
                                                        split_bg.map(Some),
                                                        true,
                                                    )),
                                            )
                                            .child(
                                                Button::ghost(("mm-inl-color", 1usize))
                                                    .sized(ButtonSize::Sm)
                                                    .icon("chevron-down")
                                                    .has_popup()
                                                    .selected(inline_pop == Some(InlineBarPop::Color))
                                                    .tip_above(tr("字体与背景颜色", "Text & highlight color"), None)
                                                    .on_click(toggle_pop(InlineBarPop::Color)),
                                            ),
                                    )
                                    .child(
                                        Toggle::tool("mm-inl-painter")
                                            .editor_icon("paint-roller")
                                            .pressed(self.text_painter.is_some())
                                            .tip_above(tr("格式刷（单击刷一次 / 双击连续刷）", "Format Painter (click once / double-click lock)"), Some("⌥⇧⌘C"))
                                            .on_mouse_down(MouseButton::Left, cx.listener(|me, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                me.inline_bar_pop = None;
                                                if let Some(ed) = &me.editing {
                                                    let field = ed.field.clone();
                                                    let st = field.read(cx).sample_style();
                                                    if ev.click_count >= 2 {
                                                        me.arm_text_painter(st, true, cx);
                                                    } else if me.text_painter.is_some() {
                                                        me.exit_text_painter(cx);
                                                    } else {
                                                        me.arm_text_painter(st, false, cx);
                                                    }
                                                    let fh = field.read(cx).focus_handle(cx);
                                                    window.focus(&fh, cx);
                                                }
                                            })),
                                    )
                                    .when(has_node_actions, |t| t.child(ButtonGroupSeparator::new()))
                                    .when_some(nid_todo, |t, nid| {
                                        t.child(
                                            Toggle::tool("mm-inl-todo")
                                                .editor_icon("list-todo")
                                                .pressed(node_has_todo)
                                                .tip_above(tr("待办复选框", "Toggle todo"), Some("⌘↩"))
                                                .on_click(cx.listener(move |me, _, window, cx| {
                                                    me.inline_bar_pop = None;
                                                    if me.editor.cycle_todo(&nid) {
                                                        if let Some(ed) = &me.editing {
                                                            let field = ed.field.clone();
                                                            let txt = field.read(cx).to_markup();
                                                            me.relayout_live_edit(&nid, &txt);
                                                            let fh = field.read(cx).focus_handle(cx);
                                                            window.focus(&fh, cx);
                                                        } else {
                                                            me.relayout();
                                                        }
                                                        cx.emit(MindMapEvent::Changed);
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                    })
                                    .when_some(nid_note, |t, nid| {
                                        t.child(
                                            Toggle::tool("mm-inl-note")
                                                .editor_icon("comment")
                                                .pressed(node_has_note)
                                                .tip_above(tr("添加 / 编辑备注", "Add / edit note"), Some("⇧⌘E"))
                                                .on_click(cx.listener(move |me, _, window, cx| {
                                                    me.inline_bar_pop = None;
                                                    me.open_note(&nid, window, cx);
                                                })),
                                        )
                                    })
                                    .when(has_node_actions, |t| {
                                        t.child(
                                            Toggle::tool("mm-inl-img")
                                                .editor_icon("image")
                                                .pressed(node_has_image)
                                                .tip_above(tr("插入图片", "Insert image"), None)
                                                .on_click(cx.listener(|me, _, window, cx| {
                                                    me.inline_bar_pop = None;
                                                    if me.editing.is_some() { me.commit_edit(true, window, cx); }
                                                    me.do_pick_image(cx);
                                                })),
                                        )
                                    })
                                    .when_some(nid_link, |t, nid| {
                                        t.child(
                                            Toggle::tool("mm-inl-link")
                                                .editor_icon("link")
                                                .pressed(node_has_link)
                                                .tip_above(tr("添加 / 编辑链接", "Add / edit link"), Some("⌘K"))
                                                .on_click(cx.listener(move |me, _, window, cx| {
                                                    me.inline_bar_pop = None;
                                                    me.open_link_editor(&nid, window, cx);
                                                })),
                                        )
                                    })
                                    .child(ButtonGroupSeparator::new())
                                    .child(
                                        Button::ghost("mm-inl-more")
                                            .sized(ButtonSize::Sm)
                                            .editor_icon("layout-grid")
                                            .has_popup()
                                            .selected(inline_pop == Some(InlineBarPop::More))
                                            .tip_above(tr("更多格式", "More options"), None)
                                            .on_click(toggle_pop(InlineBarPop::More)),
                                    ),
                            )
                            .when_some(inline_pop, |wrap, pop| {
                                let content: AnyElement = match pop {
                                    InlineBarPop::Color => {
                                        let swatch_tile = |id: (&'static str, usize), active: bool, hairline: bool, inner: Div| {
                                            div()
                                                .id(id)
                                                .size(px(26.))
                                                .rounded(px(4.))
                                                .border_2()
                                                .border_color(if active { crate::editor_theme::Theme::primary_500() } else { transparent_black() })
                                                .cursor_pointer()
                                                .child(
                                                    inner
                                                        .size(px(22.))
                                                        .rounded(px(2.))
                                                        .when(hairline && !active, |d| d.border_1().border_color(crate::editor_theme::Theme::swatch_border())),
                                                )
                                        };
                                        let sec_title = |label: &'static str| {
                                            div()
                                                .mt(px(7.))
                                                .mb(px(4.))
                                                .text_size(px(12.))
                                                .line_height(px(20.))
                                                .text_color(design::color::foreground())
                                                .child(label)
                                        };
                                        Popover::new("mm-inline-color-panel")
                                            .w(px(214.))
                                            .pt(px(4.))
                                            .px(px(10.))
                                            .pb(px(12.))
                                            .occlude()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .child(sec_title(tr("字体颜色", "Text color")))
                                            .child(
                                                div().flex().items_center().justify_between().children(
                                                    text_colors.into_iter().enumerate().map(|(i, (col, tip))| {
                                                        let active = sel_st.color == col;
                                                        let next = if active && col.is_some() { None } else { col };
                                                        let fg: Hsla = match col {
                                                            Some(c) => rgb(c.hex(is_dark)).into(),
                                                            None => design::color::foreground(),
                                                        };
                                                        let inner = div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_size(px(14.))
                                                            .text_color(fg)
                                                            .child("A");
                                                        swatch_tile(("mm-inl-tc", i), active, true, inner)
                                                            .tip_above(tip, None)
                                                            .on_click(apply_colors_action(Some(next), None, false))
                                                    }),
                                                ),
                                            )
                                            .child(sec_title(tr("背景颜色", "Background color")))
                                            .child(
                                                div().flex().items_center().gap(px(6.)).children(
                                                    bg_colors.into_iter().enumerate().map(|(i, (hl, tip))| {
                                                        let active = sel_st.highlight == hl;
                                                        let next = if active && hl.is_some() { None } else { hl };
                                                        let inner = match hl {
                                                            Some(h) => {
                                                                let (hex, a) = h.canvas_bg(is_dark);
                                                                div().bg(design::alpha(rgb(hex).into(), a.max(0.58)))
                                                            }
                                                            None => div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .bg(design::color::background())
                                                                .child(crate::ui::icon("swatch-none", 20., design::color::muted_foreground())),
                                                        };
                                                        swatch_tile(("mm-inl-bg", i), active, hl.is_none(), inner)
                                                            .tip_above(tip, None)
                                                            .on_click(apply_colors_action(None, Some(next), false))
                                                    }),
                                                ),
                                            )
                                            .child(
                                                Button::outline("mm-inl-color-reset")
                                                    .sized(ButtonSize::Xs)
                                                    .mt(px(12.))
                                                    .w_full()
                                                    .label(tr("恢复默认", "Reset"))
                                                    .on_click(apply_colors_action(Some(None), Some(None), true)),
                                            )
                                            .into_any_element()
                                    }
                                    InlineBarPop::More => {
                                        let set_fsize = |fs: FontSize| {
                                            cx.listener(move |me, _, window, cx| {
                                                me.inline_bar_pop = None;
                                                if me.editor.set_selected_font_size(Some(fs)) {
                                                    if let Some(ed) = &me.editing {
                                                        let field = ed.field.clone();
                                                        let target = ed.target.clone();
                                                        let txt = field.read(cx).to_markup();
                                                        me.sync_editing_font_scale(cx);
                                                        me.relayout_live_target(&target, &txt);
                                                        let fh = field.read(cx).focus_handle(cx);
                                                        window.focus(&fh, cx);
                                                    } else {
                                                        me.relayout();
                                                    }
                                                    cx.emit(MindMapEvent::Changed);
                                                    cx.notify();
                                                }
                                            })
                                        };
                                        Popover::new("mm-inline-more-menu")
                                            .menu()
                                            .w(px(176.))
                                            .occlude()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .child(
                                                MenuItem::new("mm-inl-more-clear")
                                                    .icon("eraser")
                                                    .label(tr("清除文字格式", "Clear formatting"))
                                                    .disabled(!has_inline_markup)
                                                    .on_click(toggle_action(RichToggle::ClearFormatting)),
                                            )
                                            .when(has_node_actions, |m| {
                                                m.child(MenuSeparator::new())
                                                    .child(
                                                        MenuItem::new("mm-inl-fs-s")
                                                            .icon("heading-3")
                                                            .label(tr("节点字号：小", "Node size: Small"))
                                                            .checked(cur_node_fsize == FontSize::Small)
                                                            .on_click(set_fsize(FontSize::Small)),
                                                    )
                                                    .child(
                                                        MenuItem::new("mm-inl-fs-m")
                                                            .icon("heading-2")
                                                            .label(tr("节点字号：中", "Node size: Normal"))
                                                            .checked(cur_node_fsize == FontSize::Normal)
                                                            .on_click(set_fsize(FontSize::Normal)),
                                                    )
                                                    .child(
                                                        MenuItem::new("mm-inl-fs-l")
                                                            .icon("heading-1")
                                                            .label(tr("节点字号：大", "Node size: Large"))
                                                            .checked(cur_node_fsize == FontSize::Large)
                                                            .on_click(set_fsize(FontSize::Large)),
                                                    )
                                            })
                                            .into_any_element()
                                    }
                                };
                                wrap.child(
                                    div()
                                        .absolute()
                                        .when(pop_above, |p| p.bottom(px(44.)))
                                        .when(!pop_above, |p| p.top(px(44.)))
                                        .when(pop == InlineBarPop::More, |p| p.right(px(0.)))
                                        .when(pop == InlineBarPop::Color, |p| p.left(px(164.)))
                                        .child(content),
                                )
                            }),
                    )
                })
                .when_some(self.node_slash.clone().filter(|m| !m.items.is_empty()), |d, menu| {
                    let (n_top, n_bottom) = node_bounds_y.unwrap_or((top, top + height));
                    let canvas_h = f32::from(self.bounds.get().size.height);
                    let pop_w = 216.0_f32;
                    let est_h = (menu.items.len() as f32) * 30. + 26.;
                    let pop_left = if canvas_w > 1. {
                        left.max(12.).min((canvas_w - pop_w - 16.).max(12.))
                    } else {
                        left.max(12.)
                    };
                    let show_above = canvas_h > 1. && n_bottom + 6. + est_h > canvas_h - 16. && n_top - 6. - est_h >= 12.;
                    let pop_top = if show_above { (n_top - est_h - 6.).max(12.) } else { n_bottom + 6. };
                    let sel_idx = menu.selected;
                    d.child(
                        div()
                            .absolute()
                            .left(px(pop_left))
                            .top(px(pop_top))
                            .child(
                                Popover::new("mm-node-slash-menu")
                                    .menu()
                                    .w(px(pop_w))
                                    .occlude()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .child(
                                        div()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .text_size(px(11.))
                                            .text_color(design::color::muted_foreground())
                                            .child(tr("插入内容", "Insert")),
                                    )
                                    .children(menu.items.iter().enumerate().map(|(row_i, &item_i)| {
                                        let item = &NODE_SLASH_ITEMS[item_i];
                                        let kind = item.kind;
                                        MenuItem::new(("mm-slash-item", item_i))
                                            .icon(item.icon)
                                            .label(tr(item.label_zh, item.label_en))
                                            .shortcut(item.cmd)
                                            .selected(row_i == sel_idx)
                                            .on_hover(cx.listener(move |me, &hovered, _, cx| {
                                                if hovered && let Some(m) = &mut me.node_slash && m.selected != row_i {
                                                    m.selected = row_i;
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(move |me, _, window, cx| {
                                                me.execute_node_slash(kind, window, cx);
                                            }))
                                    })),
                            ),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_table_toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Show floating table toolbar while editing a table cell OR holding a non-dragging table selection
        let (tid, r0, c0, r1, c1, focus_r, focus_c, was_editing) = if let Some(ed) = &self.editing
            && let EditTarget::TableCell(id, r, c) = &ed.target
        {
            (id.clone(), *r, *c, *r, *c, *r, *c, true)
        } else if let Some(sel) = &self.table_sel
            && !sel.dragging
            && let Some((id, (r0, c0, r1, c1))) = self.table_sel_range()
        {
            (id, r0, c0, r1, c1, sel.anchor.0, sel.anchor.1, false)
        } else {
            return None;
        };
        let n = self.layout.node(&tid)?;
        let [tx, _ty, _tw, _th] = n.table_rect()?;
        let tbl = self.editor.map.find(&tid)?.table.as_ref()?;
        let nrows = tbl.nrows();
        let ncols = tbl.ncols();
        let can_merge = tbl.can_merge((r0, c0), (r1, c1));
        let is_merged = tbl.cell_ref(focus_r, focus_c).is_some_and(|c| c.is_merged());
        let header_on = tbl.header_row;
        let header_col = tbl.header_col;
        let cur_align = tbl.align_of(focus_c);
        let cur_valign = tbl.cell_ref(r0, c0).and_then(|c| c.valign).unwrap_or_default();
        let cur_bg = tbl.cell_ref(r0, c0).and_then(|c| c.bg.clone());

        let t_left = self.pan[0] + tx * self.zoom;
        let n_top = self.pan[1] + n.y * self.zoom;
        let n_bottom = self.pan[1] + n.bottom() * self.zoom;
        let canvas_w = f32::from(self.bounds.get().size.width);
        let bar_top = if n_top - 44. >= 14. { n_top - 44. } else { n_bottom + 8. };
        let est_w = if can_merge || is_merged { 860. } else { 780. };
        let anchor_right = canvas_w > 1. && t_left.max(12.) + est_w > canvas_w - 62.;

        let align_lbl = match cur_align {
            TableAlign::Left => tr("左", "L"),
            TableAlign::Center => tr("中", "C"),
            TableAlign::Right => tr("右", "R"),
        };
        let valign_lbl = match cur_valign {
            TableVAlign::Top => tr("顶", "T"),
            TableVAlign::Middle => tr("中", "M"),
            TableVAlign::Bottom => tr("底", "B"),
        };
        let bg_dots: [(Option<&'static str>, u32, &'static str); 8] = [
            (None, 0xffffff, tr("无背景色", "No fill")),
            (Some("light-gray"), 0xd4d4d8, tr("浅灰", "Gray")),
            (Some("light-blue"), 0x93c5fd, tr("浅蓝", "Blue")),
            (Some("light-green"), 0x86efac, tr("浅绿", "Green")),
            (Some("light-yellow"), 0xfde047, tr("浅黄", "Yellow")),
            (Some("light-orange"), 0xfdba74, tr("浅橙", "Orange")),
            (Some("light-red"), 0xfca5a5, tr("浅红", "Red")),
            (Some("light-purple"), 0xd8b4fe, tr("浅紫", "Purple")),
        ];

        let id_mg = tid.clone();
        let id_um = tid.clone();
        let id_ar = tid.clone();
        let id_dr = tid.clone();
        let id_ac = tid.clone();
        let id_dc = tid.clone();
        let id_hd = tid.clone();
        let id_hc = tid.clone();
        let id_al = tid.clone();
        let id_va = tid.clone();
        let id_rm = tid.clone();

        Some(
            div()
                .absolute()
                .when(anchor_right, |d| d.right(px(62.)))
                .when(!anchor_right, |d| d.left(px(t_left.max(12.))))
                .when(canvas_w > 1., |d| d.max_w(px((canvas_w - 74.).max(160.))))
                .top(px(bar_top))
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                .child(
                    Toolbar::new("mm-table-bar")
                        .when(can_merge, |t| t.child(
                            Button::ghost("mm-tbl-merge").sized(ButtonSize::Sm).icon("doc-table").label(tr("合并", "Merge"))
                                .tip_above(tr("合并所选单元格", "Merge selected cells"), None)
                                .on_click(cx.listener(move |me, _, window, cx| {
                                    me.commit_edit(true, window, cx);
                                    if me.editor.merge_table_cells(&id_mg, (r0, c0), (r1, c1)) {
                                        me.table_sel = None;
                                        me.emit_changed(cx);
                                        me.begin_edit_table_cell(&id_mg, r0, c0, false, window, cx);
                                    }
                                })),
                        ))
                        .when(is_merged, |t| t.child(
                            Button::ghost("mm-tbl-unmerge").sized(ButtonSize::Sm).icon("doc-table").label(tr("拆分", "Split"))
                                .tip_above(tr("拆分合并单元格", "Split merged cell"), None)
                                .on_click(cx.listener(move |me, _, window, cx| {
                                    me.commit_edit(true, window, cx);
                                    if me.editor.unmerge_table_cell(&id_um, focus_r, focus_c) {
                                        me.table_sel = None;
                                        me.emit_changed(cx);
                                        me.begin_edit_table_cell(&id_um, focus_r, focus_c, false, window, cx);
                                    }
                                })),
                        ))
                        .when(can_merge || is_merged, |t| t.child(ButtonGroupSeparator::new()))
                        .child(Button::ghost("mm-tbl-add-r").sized(ButtonSize::Sm).icon("plus").label(tr("行", "Row"))
                            .tip_above(tr("在下方插入一行", "Insert row below"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.insert_table_row_at(&id_ar, r1 + 1) {
                                    me.table_sel = None;
                                    me.emit_changed(cx);
                                    me.begin_edit_table_cell(&id_ar, r1 + 1, focus_c, false, window, cx);
                                }
                            })))
                        .child(Button::ghost("mm-tbl-del-r").sized(ButtonSize::Sm).icon("minus").label(tr("行", "Row"))
                            .disabled(nrows <= 1)
                            .tip_above(tr("删除当前行", "Delete row"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.remove_table_row(&id_dr, focus_r) {
                                    me.table_sel = None;
                                    me.emit_changed(cx);
                                    let nr = focus_r.min(nrows.saturating_sub(2));
                                    me.begin_edit_table_cell(&id_dr, nr, focus_c, false, window, cx);
                                }
                            })))
                        .child(ButtonGroupSeparator::new())
                        .child(Button::ghost("mm-tbl-add-c").sized(ButtonSize::Sm).icon("plus").label(tr("列", "Col"))
                            .tip_above(tr("在右侧插入一列", "Insert column right"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.insert_table_col_at(&id_ac, c1 + 1) {
                                    me.table_sel = None;
                                    me.emit_changed(cx);
                                    me.begin_edit_table_cell(&id_ac, focus_r, c1 + 1, false, window, cx);
                                }
                            })))
                        .child(Button::ghost("mm-tbl-del-c").sized(ButtonSize::Sm).icon("minus").label(tr("列", "Col"))
                            .disabled(ncols <= 1)
                            .tip_above(tr("删除当前列", "Delete column"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.remove_table_col(&id_dc, focus_c) {
                                    me.table_sel = None;
                                    me.emit_changed(cx);
                                    let nc = focus_c.min(ncols.saturating_sub(2));
                                    me.begin_edit_table_cell(&id_dc, focus_r, nc, false, window, cx);
                                }
                            })))
                        .child(ButtonGroupSeparator::new())
                        .child(Toggle::new("mm-tbl-head").label(tr("标题行", "Row H")).pressed(header_on)
                            .tip_above(tr("切换首行表头样式", "Toggle header row"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.toggle_table_header(&id_hd) { me.emit_changed(cx); }
                                if was_editing { me.begin_edit_table_cell(&id_hd, focus_r, focus_c, false, window, cx); }
                            })))
                        .child(Toggle::new("mm-tbl-hcol").label(tr("标题列", "Col H")).pressed(header_col)
                            .tip_above(tr("切换首列表头样式", "Toggle header column"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.toggle_table_header_col(&id_hc) { me.emit_changed(cx); }
                                if was_editing { me.begin_edit_table_cell(&id_hc, focus_r, focus_c, false, window, cx); }
                            })))
                        .child(Button::ghost("mm-tbl-align").sized(ButtonSize::Sm).label(format!("{}:{}", tr("水平", "H"), align_lbl))
                            .tip_above(tr("切换当前列水平对齐", "Cycle horizontal alignment"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.cycle_table_col_align(&id_al, focus_c) { me.emit_changed(cx); }
                                if was_editing { me.begin_edit_table_cell(&id_al, focus_r, focus_c, false, window, cx); }
                            })))
                        .child(Button::ghost("mm-tbl-valign").sized(ButtonSize::Sm).label(format!("{}:{}", tr("垂直", "V"), valign_lbl))
                            .tip_above(tr("切换所选单元格垂直对齐", "Cycle vertical alignment"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(true, window, cx);
                                if me.editor.cycle_table_cells_valign(&id_va, (r0, c0), (r1, c1)) { me.emit_changed(cx); }
                                if was_editing { me.begin_edit_table_cell(&id_va, focus_r, focus_c, false, window, cx); }
                            })))
                        .child(ButtonGroupSeparator::new())
                        .children(bg_dots.into_iter().enumerate().map(|(i, (val, hex, tip))| {
                            let active = cur_bg.as_deref() == val;
                            let id_bg = tid.clone();
                            div()
                                .id(("mm-tbl-bg", i))
                                .size(px(20.))
                                .rounded(px(design::R - 4.))
                                .flex().items_center().justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(design::color::accent()))
                                .tip_above(tip, None)
                                .on_click(cx.listener(move |me, _, window, cx| {
                                    me.commit_edit(true, window, cx);
                                    if me.editor.set_table_cells_bg(&id_bg, (r0, c0), (r1, c1), val.map(str::to_string)) {
                                        me.emit_changed(cx);
                                    }
                                    if was_editing { me.begin_edit_table_cell(&id_bg, focus_r, focus_c, false, window, cx); }
                                }))
                                .child(
                                    div()
                                        .size(px(11.))
                                        .rounded_full()
                                        .bg(rgb(hex))
                                        .border_1()
                                        .border_color(if active { design::color::foreground() } else { design::color::border() }),
                                )
                        }))
                        .child(ButtonGroupSeparator::new())
                        .child(Button::ghost("mm-tbl-rm").sized(ButtonSize::Sm).icon("bin")
                            .tip_above(tr("删除整个表格", "Delete table"), None)
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.commit_edit(false, window, cx);
                                me.table_sel = None;
                                if me.editor.set_node_table(&id_rm, None) { me.emit_changed(cx); }
                            }))),
                )
                .into_any_element(),
        )
    }

    fn render_presentation_chrome(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ps = self.present.as_ref()?;
        let in_slides = ps.view == PresentView::Slides;
        let stage_dark = match ps.theme {
            PresentTheme::Auto => crate::theme::dark(),
            PresentTheme::Light => false,
            PresentTheme::Dark => true,
        };
        let eff_dark = if in_slides { stage_dark } else { crate::theme::dark() };
        with_stage_scheme(eff_dark, || self.render_presentation_chrome_inner(ps, in_slides, stage_dark, window, cx))
    }

    fn render_presentation_chrome_inner(
        &self,
        ps: &PresentState,
        in_slides: bool,
        stage_dark: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let total = ps.slides.len().max(1);
        let cur_idx = ps.index.min(total - 1);
        let cur_id = ps.slides.get(cur_idx)?;
        let cur_node = self.editor.map.find(cur_id)?;
        let crumbs = self.editor.map.ancestor_path(cur_id);
        let cur_note = Some(cur_node)
            .filter(|n| n.shape != Some(NodeShape::Card))
            .and_then(|n| n.note.as_deref())
            .map(strip_inline_formatting)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let has_note = cur_note.is_some();
        let pct = ((cur_idx + 1) as f32 / total as f32).clamp(0., 1.);
        let counter = format!("{} / {}", cur_idx + 1, total);
        let is_cover = *cur_id == self.editor.map.root.id;
        let branch_idx = self.layout.node(cur_id).map_or(0, |nb| nb.branch_index);
        let accent: Hsla = if is_cover {
            render::branch_color(self.editor.map.theme, 0)
        } else {
            render::branch_color(self.editor.map.theme, branch_idx)
        };
        let stage_bg = design::color::background();
        let card_bg = design::color::card();
        let card_border = design::color::border();
        let fg = design::color::foreground();
        let muted = design::color::muted_foreground();
        let soft_bg = design::color::muted();

        let theme_lbl = match ps.theme {
            PresentTheme::Auto => tr("自动", "Auto"),
            PresentTheme::Light => tr("浅色", "Light"),
            PresentTheme::Dark => tr("深色", "Dark"),
        };

        let outline_drawer = ps.outline_open.then(|| {
            let items: Vec<_> = ps.slides.iter().enumerate().map(|(si, sid)| {
                let on = si == cur_idx;
                let depth = self.editor.map.depth_of(sid).unwrap_or(0);
                let b_idx = self.layout.node(sid).map_or(0, |nb| nb.branch_index);
                let dot_col = if depth == 0 { design::color::primary() } else { render::branch_color(self.editor.map.theme, b_idx) };
                let title = self.editor.map.find(sid)
                    .map(|n| strip_inline_formatting(&n.text).trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| tr("未命名", "Untitled").to_string());
                let pad_l = 10. + (depth.min(3) as f32) * 12.;
                div()
                    .id(("mm-pr-toc", si))
                    .w_full()
                    .pl(px(pad_l))
                    .pr(px(10.))
                    .py(px(6.))
                    .rounded(px(design::R - 1.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .bg(if on { design::color::muted() } else { transparent_black() })
                    .hover(|s| s.bg(design::color::muted()))
                    .on_click(cx.listener(move |me, _, _, cx| me.jump_present(si, cx)))
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(dot_col))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                            .text_color(if on { design::color::foreground() } else { design::color::muted_foreground() })
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(design::color::muted_foreground())
                            .child(format!("{}", si + 1)),
                    )
            }).collect();

            div()
                .id("mm-pr-outline-drawer")
                .absolute()
                .top(px(52.))
                .bottom(px(76.))
                .left(px(16.))
                .w(px(248.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .overflow_hidden()
                .flex()
                .flex_col()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                    if !me.focus.contains_focused(window, cx) { window.focus(&me.focus, cx); }
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(design::color::border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(format!("{} ({total})", tr("演示目录", "Slides"))))
                        .child(Button::ghost("mm-pr-toc-close").sized(ButtonSize::Xs).icon("x")
                            .on_click(cx.listener(|me, _, _, cx| {
                                if let Some(p) = &mut me.present { p.outline_open = false; cx.notify(); }
                            }))),
                )
                .child(
                    div()
                        .id("mm-pr-toc-list")
                        .flex_1()
                        .overflow_y_scroll()
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(items),
                )
        });

        let note_card = (ps.notes_open && has_note).then(|| {
            let note_text = cur_note.clone().unwrap_or_default();
            let left_x = if ps.outline_open { 276. } else { 20. };
            div()
                .absolute()
                .bottom(px(76.))
                .left(px(left_x))
                .max_w(px(340.))
                .p(px(12.))
                .rounded(px(design::R + 2.))
                .bg(design::color::popover())
                .shadow(design::shadow::popover())
                .flex()
                .flex_col()
                .gap(px(4.))
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                    if !me.focus.contains_focused(window, cx) { window.focus(&me.focus, cx); }
                    cx.stop_propagation();
                }))
                .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::muted_foreground()).child(tr("演讲备注", "Speaker Note")))
                .child(div().text_size(px(12.5)).line_height(px(19.)).text_color(design::color::foreground()).child(note_text))
        });

        let hud = div()
            .absolute()
            .bottom(px(18.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) { window.focus(&me.focus, cx); }
                cx.stop_propagation();
            }))
            .child(
                Toolbar::new("mindmap-present-hud")
                    .child(
                        Toggle::tool("mm-pr-toc-btn")
                            .icon("list")
                            .pressed(ps.outline_open)
                            .tip_above(tr("演示目录", "Slide outline"), Some("T"))
                            .on_click(cx.listener(|me, _, _, cx| {
                                if let Some(p) = &mut me.present { p.outline_open = !p.outline_open; cx.notify(); }
                            })),
                    )
                    .child(ButtonGroupSeparator::new())
                    .child(
                        Button::ghost("mm-pr-prev")
                            .sized(ButtonSize::Sm)
                            .icon("chevron-left")
                            .disabled(cur_idx == 0 && (!ps.progressive || ps.revealed_bullets == 0))
                            .tip_above(tr("上一步", "Previous"), Some("←"))
                            .on_click(cx.listener(|me, _, _, cx| me.step_present(-1, cx))),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(design::color::foreground()).child(counter))
                            .child(
                                div()
                                    .w(px(64.))
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(design::color::muted())
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(px(64. * pct))
                                            .rounded_full()
                                            .bg(design::color::primary()),
                                    ),
                            ),
                    )
                    .child(
                        Button::ghost("mm-pr-next")
                            .sized(ButtonSize::Sm)
                            .icon("chevron-right")
                            .disabled(cur_idx + 1 >= total && (!ps.progressive || ps.revealed_bullets >= self.present_slide_bullets(cur_id).len()))
                            .tip_above(tr("下一步", "Next"), Some("→ / Space"))
                            .on_click(cx.listener(|me, _, _, cx| me.step_present(1, cx))),
                    )
                    .child(ButtonGroupSeparator::new())
                    .child(
                        Toggle::tool("mm-pr-prog")
                            .icon("layer-front")
                            .label(tr("逐条", "Step"))
                            .pressed(ps.progressive)
                            .tip_above(tr("逐条揭示要点（按 → / 空格逐步展示）", "Reveal bullets step by step"), Some("R"))
                            .on_click(cx.listener(|me, _, _, cx| me.toggle_present_progressive(cx))),
                    )
                    .child(
                        Toggle::tool("mm-pr-view")
                            .icon(if in_slides { "mindmap" } else { "file-text" })
                            .label(if in_slides { tr("画布", "Canvas") } else { tr("幻灯片", "Slides") })
                            .pressed(!in_slides)
                            .tip_above(tr("切换幻灯片 / 导图画布视图", "Switch Slides / Mind Map canvas"), Some("O"))
                            .on_click(cx.listener(|me, _, _, cx| me.toggle_present_view(cx))),
                    )
                    .when(!in_slides, |t| {
                        t.child(
                            Toggle::tool("mm-pr-overview")
                                .icon("expand")
                                .label(tr("全景", "Fit"))
                                .pressed(ps.overview)
                                .tip_above(tr("全图全景 / 聚焦当前分支", "Fit full map / focus chapter"), None)
                                .on_click(cx.listener(|me, _, _, cx| me.toggle_present_overview(cx))),
                        )
                    })
                    .child(
                        Toggle::tool("mm-pr-notes")
                            .icon("sticky-note")
                            .pressed(ps.notes_open)
                            .disabled(!has_note && !ps.notes_open)
                            .tip_above(
                                if has_note { tr("显示 / 隐藏演讲备注", "Toggle speaker notes") } else { tr("当前页无备注", "No speaker note on this slide") },
                                Some("N"),
                            )
                            .on_click(cx.listener(|me, _, _, cx| {
                                if let Some(p) = &mut me.present { p.notes_open = !p.notes_open; cx.notify(); }
                            })),
                    )
                    .when(in_slides, |t| {
                        t.child(
                            Button::ghost("mm-pr-theme")
                                .sized(ButtonSize::Sm)
                                .label(theme_lbl)
                                .tip_above(tr("切换演说背景主题（自动 / 深色 / 浅色）", "Cycle stage theme (Auto / Dark / Light)"), Some("D"))
                                .on_click(cx.listener(|me, _, _, cx| me.cycle_present_theme(cx))),
                        )
                    })
                    .child(ButtonGroupSeparator::new())
                    .child(
                        Button::ghost("mm-pr-exit")
                            .sized(ButtonSize::Sm)
                            .icon("x")
                            .label(tr("退出", "Exit"))
                            .tip_above(tr("退出演示模式", "Exit presentation"), Some("Esc"))
                            .on_click(cx.listener(|me, _, _, cx| me.exit_present(cx))),
                    ),
            );

        // Mode 2: Live Mind Map Canvas walk / overview
        if !in_slides {
            return Some(
                div()
                    .absolute()
                    .inset_0()
                    .child(
                        div()
                            .absolute()
                            .top(px(16.))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                                if !me.focus.contains_focused(window, cx) { window.focus(&me.focus, cx); }
                                cx.stop_propagation();
                            }))
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(design::R + 4.))
                                    .bg(design::color::popover())
                                    .shadow(design::shadow::popover())
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .children(crumbs.into_iter().enumerate().map(|(ci, cid)| {
                                        let is_last = cid == *cur_id;
                                        let raw_title = self.editor.map.find(&cid).map(|n| strip_inline_formatting(&n.text)).unwrap_or_default();
                                        let short: String = raw_title.chars().take(18).collect();
                                        let label = if raw_title.chars().count() > 18 { format!("{short}…") } else { short };
                                        let target_idx = ps.slides.iter().position(|s| s == &cid);
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when(ci > 0, |d| d.child(div().text_size(px(11.)).text_color(design::color::muted_foreground()).child("›")))
                                            .child(
                                                div()
                                                    .id(("mm-crumb", ci))
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .text_size(px(12.))
                                                    .font_weight(if is_last { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                                    .text_color(if is_last { design::color::foreground() } else { design::color::muted_foreground() })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |me, _, _, cx| {
                                                        if let Some(i) = target_idx { me.jump_present(i, cx); }
                                                    }))
                                                    .child(label),
                                            )
                                    })),
                            ),
                    )
                    .children(outline_drawer)
                    .children(note_card)
                    .child(hud)
                    .into_any_element(),
            );
        }

        // Mode 1: Full-window immersive XMind Pitch / Keynote slide stage
        let vp = window.viewport_size();
        let raw_title = strip_inline_formatting(&cur_node.text).trim().to_string();
        let slide_title = if raw_title.is_empty() { tr("未命名主题", "Untitled Topic").to_string() } else { raw_title };
        let hide_done = self.editor.map.hide_completed;

        let render_slide_image = |im: &NodeImage, max_w: f32, max_h: f32| -> AnyElement {
            let data_url = im.data_url.clone();
            let cache = self.image_cache.clone();
            let (nw, nh) = (im.width.max(1) as f32, im.height.max(1) as f32);
            let scale = (max_w / nw).min(max_h / nh).min(1.5);
            let dw = (nw * scale).clamp(80., max_w);
            let dh = (nh * scale).clamp(60., max_h);
            div()
                .w(px(dw))
                .h(px(dh))
                .rounded(px(12.))
                .overflow_hidden()
                .border_1()
                .border_color(card_border)
                .child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            use base64::Engine;
                            let key = {
                                use std::hash::{Hash, Hasher};
                                let mut h = std::collections::hash_map::DefaultHasher::new();
                                data_url.len().hash(&mut h);
                                data_url.hash(&mut h);
                                h.finish()
                            };
                            let img_opt = cache.borrow_mut().entry(key).or_insert_with(|| {
                                let (_, b64) = data_url.split_once(";base64,")?;
                                let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
                                let mut rgba = render::decode_image_bytes(&bytes)?;
                                for px_ in rgba.as_chunks_mut::<4>().0 { px_.swap(0, 2); }
                                Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
                            }).clone();
                            if let Some(ri) = img_opt {
                                let _ = window.paint_image(bounds, bounds, Corners::all(px(10.)), ri, 0, false);
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        };

        let render_slide_table = |tbl: &fdl_core::mindmap::NodeTable, bg: Hsla, border: Hsla, header_bg: Hsla, text_fg: Hsla| -> AnyElement {
            let nrows = tbl.nrows();
            let ncols = tbl.ncols();
            if nrows == 0 || ncols == 0 { return div().into_any_element(); }
            div()
                .w_full()
                .max_w(px(760.))
                .rounded(px(10.))
                .overflow_hidden()
                .bg(bg)
                .border_1()
                .border_color(border)
                .shadow(design::shadow::xs())
                .flex()
                .flex_col()
                .children((0..nrows).map(|r| {
                    let is_hdr_row = tbl.header_row && r == 0;
                    div()
                        .w_full()
                        .flex()
                        .items_stretch()
                        .when(r > 0, |d| d.border_t_1().border_color(border))
                        .children((0..ncols).map(|c| {
                            let is_hdr = is_hdr_row || (tbl.header_col && c == 0);
                            let align = tbl.aligns.get(c).copied().unwrap_or(TableAlign::Left);
                            let txt = strip_inline_formatting(tbl.cell(r, c)).trim().to_string();
                            let cell = div()
                                .flex_1()
                                .min_w(px(0.))
                                .px(px(14.))
                                .py(px(10.))
                                .when(c > 0, |d| d.border_l_1().border_color(border))
                                .when(is_hdr, |d| d.bg(header_bg).font_weight(FontWeight::SEMIBOLD))
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .text_color(text_fg)
                                .child(if txt.is_empty() { " ".to_string() } else { txt });
                            match align {
                                TableAlign::Center => cell.text_center(),
                                TableAlign::Right => cell.text_right(),
                                TableAlign::Left => cell,
                            }
                        }))
                }))
                .into_any_element()
        };

        let slide_body: AnyElement = if is_cover {
            let chapters: Vec<(usize, String, Hsla, Option<usize>)> = self.editor.map.root.children.iter()
                .filter(|c| !hide_done || c.todo != Some(true))
                .enumerate()
                .map(|(i, c)| {
                    let t = strip_inline_formatting(&c.text).trim().to_string();
                    let lbl = if t.is_empty() { tr("未命名分支", "Untitled").to_string() } else { t };
                    let col = render::branch_color(self.editor.map.theme, i);
                    let target = ps.slides.iter().position(|s| s == &c.id);
                    (i + 1, lbl, col, target)
                })
                .collect();
            let cover_img = cur_node.image.as_ref().map(|im| render_slide_image(im, 420., 220.));
            let cover_tbl = cur_node.table.as_ref().map(|tbl| render_slide_table(tbl, card_bg, card_border, soft_bg, fg));
            div()
                .w_full()
                .max_w(px(860.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(24.))
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_size(px(40.))
                        .line_height(px(52.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(fg)
                        .child(slide_title),
                )
                .when_some(cur_note.clone(), |d, sub| {
                    d.child(
                        div()
                            .max_w(px(640.))
                            .text_center()
                            .text_size(px(16.))
                            .line_height(px(26.))
                            .text_color(muted)
                            .child(sub),
                    )
                })
                .when_some(cover_img, |d, el| d.child(el))
                .when_some(cover_tbl, |d, el| d.child(el))
                .when(!chapters.is_empty(), |d| {
                    d.child(
                        div()
                            .pt(px(12.))
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .children(chapters.into_iter().map(|(num, lbl, col, target)| {
                                div()
                                    .id(("mm-pr-cov-ch", num))
                                    .px(px(14.))
                                    .py(px(9.))
                                    .rounded(px(10.))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(card_border)
                                    .shadow(design::shadow::xs())
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        if let Some(ti) = target { me.jump_present(ti, cx); }
                                    }))
                                    .child(div().size(px(7.)).rounded_full().bg(col))
                                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(muted).child(format!("{num:02}")))
                                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(fg).child(lbl))
                            })),
                    )
                })
                .into_any_element()
        } else {
            let bullets = self.present_slide_bullets(cur_id);
            let mut ch_parts: Vec<String> = vec![];
            for (ci, cid) in crumbs.iter().enumerate().skip(1) {
                if let Some((par, _)) = self.editor.map.parent_of(cid)
                    && let Some(pos) = par.children.iter().filter(|c| !hide_done || c.todo != Some(true)).position(|c| c.id == *cid)
                {
                    if ci == 1 {
                        ch_parts.push(format!("{:02}", pos + 1));
                    } else {
                        ch_parts.push(format!("{}", pos + 1));
                    }
                }
            }
            let chapter_badge = if ch_parts.is_empty() {
                tr("要点", "Focus").to_string()
            } else {
                ch_parts.join(".")
            };
            let make_badge = |lbl: String| {
                div()
                    .px(px(12.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(design::alpha(accent, if stage_dark { 0.18 } else { 0.11 }))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().size(px(7.)).rounded_full().bg(accent))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent)
                            .child(lbl),
                    )
            };
            if bullets.is_empty() {
                // Clean focused Statement Slide for a leaf depth-1 branch
                let leaf_img = cur_node.image.as_ref().map(|im| render_slide_image(im, 520., 300.));
                let leaf_tbl = cur_node.table.as_ref().map(|tbl| render_slide_table(tbl, card_bg, card_border, soft_bg, fg));
                div()
                    .w_full()
                    .max_w(px(780.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(18.))
                    .child(make_badge(chapter_badge))
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(34.))
                            .line_height(px(46.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(fg)
                            .child(slide_title),
                    )
                    .when(cur_node.priority.is_some() || !cur_node.tags.is_empty() || cur_node.todo.is_some(), |d| {
                        d.child(
                            div().flex().flex_wrap().items_center().justify_center().gap(px(6.))
                                .when_some(cur_node.todo, |r, done| {
                                    r.child(
                                        div().px(px(9.)).py(px(3.)).rounded_full().bg(soft_bg).text_size(px(12.)).text_color(muted)
                                            .child(if done { tr("已完成", "Done") } else { tr("待办", "To-do") }),
                                    )
                                })
                                .when_some(cur_node.priority, |r, p| {
                                    let pc = render::priority_color(p);
                                    r.child(
                                        div().px(px(9.)).py(px(3.)).rounded_full().bg(design::alpha(pc, 0.15)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(pc)
                                            .child(format!("P{p}")),
                                    )
                                })
                                .children(cur_node.tags.iter().map(|t| {
                                    div().px(px(9.)).py(px(3.)).rounded_full().bg(soft_bg).text_size(px(12.)).text_color(muted).child(format!("#{t}"))
                                })),
                        )
                    })
                    .when_some(cur_note.clone(), |d, note| {
                        d.child(
                            div()
                                .max_w(px(640.))
                                .text_center()
                                .text_size(px(16.))
                                .line_height(px(28.))
                                .text_color(muted)
                                .child(note),
                        )
                    })
                    .when_some(leaf_img, |d, el| d.child(el))
                    .when_some(leaf_tbl, |d, el| d.child(el))
                    .into_any_element()
            } else {
                // Structured Chapter Slide with bullet cards & progressive reveal
                let use_two_cols = bullets.len() >= 5 && bullets.iter().all(|b| {
                    strip_inline_formatting(&b.text).chars().count() <= 24
                        && b.note.as_deref().is_none_or(|s| s.trim().is_empty())
                        && b.children.is_empty()
                });
                let render_bullet = |bi: usize, b: &MindNode| -> AnyElement {
                    let revealed = !ps.progressive || bi < ps.revealed_bullets;
                    let is_latest = ps.progressive && ps.revealed_bullets > 0 && bi + 1 == ps.revealed_bullets;
                    let b_title = strip_inline_formatting(&b.text).trim().to_string();
                    let b_title = if b_title.is_empty() { tr("未命名要点", "Untitled").to_string() } else { b_title };
                    let b_note = b.note.as_deref().map(strip_inline_formatting).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                    let sub_labels: Vec<String> = b.children.iter()
                        .filter(|sc| !hide_done || sc.todo != Some(true))
                        .take(5)
                        .map(|sc| strip_inline_formatting(&sc.text).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    let sub_total = b.children.iter().filter(|sc| !hide_done || sc.todo != Some(true)).count();
                    let target_slide = ps.slides.iter().position(|s| s == &b.id);
                    let border_col = if is_latest { accent } else { card_border };
                    let b_num = self.layout.node(&b.id).and_then(|nb| nb.number.clone());

                    div()
                        .id(("mm-pr-bul", bi))
                        .flex_1()
                        .min_w_0()
                        .px(px(18.))
                        .py(px(14.))
                        .rounded(px(12.))
                        .bg(card_bg)
                        .border_1()
                        .border_color(border_col)
                        .shadow(design::shadow::xs())
                        .when(!revealed, |d| d.opacity(0.12))
                        .flex()
                        .items_start()
                        .gap(px(12.))
                        .when(target_slide.is_some() || !revealed, |d| d.cursor_pointer())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |me, _, _, cx| {
                            if !revealed {
                                if let Some(p) = &mut me.present {
                                    p.revealed_bullets = bi + 1;
                                    cx.notify();
                                }
                            } else if let Some(ti) = target_slide {
                                me.jump_present(ti, cx);
                            }
                        }))
                        .child(
                            div()
                                .pt(px(3.))
                                .flex_none()
                                .child(if let Some(done) = b.todo {
                                    div()
                                        .size(px(16.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(if done { accent } else { muted })
                                        .bg(if done { accent } else { transparent_black() })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(done, |c| c.child(crate::ui::icon("todo-check", 11., rgb(0xffffff).into())))
                                        .into_any_element()
                                } else if let Some(num) = b_num {
                                    div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(accent).child(num).into_any_element()
                                } else {
                                    div().mt(px(5.)).size(px(7.)).rounded_full().bg(accent).into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(16.))
                                                .line_height(px(23.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .when(b.todo == Some(true), |t| t.line_through().text_color(muted))
                                                .child(b_title),
                                        )
                                        .when_some(b.priority, |r, p| {
                                            let pc = render::priority_color(p);
                                            r.child(
                                                div().px(px(6.)).py(px(1.)).rounded(px(5.)).bg(design::alpha(pc, 0.15)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(pc)
                                                    .child(format!("P{p}")),
                                            )
                                        })
                                        .when(target_slide.is_some(), |r| {
                                            r.child(
                                                div().flex().items_center().gap(px(3.)).text_size(px(11.5)).text_color(muted)
                                                    .child(format!("{sub_total}"))
                                                    .child(crate::ui::icon("chevron-right", 13., muted)),
                                            )
                                        }),
                                )
                                .when(!b.tags.is_empty(), |c| {
                                    c.child(
                                        div().flex().flex_wrap().gap(px(5.)).children(b.tags.iter().map(|t| {
                                            div().px(px(7.)).py(px(1.5)).rounded_full().bg(soft_bg).text_size(px(11.)).text_color(muted).child(format!("#{t}"))
                                        })),
                                    )
                                })
                                .when_some(b_note, |c, nt| {
                                    c.child(div().text_size(px(13.)).line_height(px(19.)).text_color(muted).child(nt))
                                })
                                .when(!sub_labels.is_empty(), |c| {
                                    c.child(
                                        div().pt(px(2.)).flex().flex_wrap().gap(px(6.))
                                            .children(sub_labels.into_iter().map(|sl| {
                                                div().px(px(8.)).py(px(2.5)).rounded(px(6.)).bg(soft_bg).text_size(px(12.)).text_color(muted).child(sl)
                                            }))
                                            .when(sub_total > 5, |r| {
                                                r.child(div().px(px(6.)).py(px(2.5)).text_size(px(11.5)).text_color(muted).child(format!("+{}", sub_total - 5)))
                                            }),
                                    )
                                }),
                        )
                        .into_any_element()
                };

                let bullet_list: AnyElement = if use_two_cols {
                    let rows: Vec<AnyElement> = bullets.chunks(2).enumerate().map(|(ri, chunk)| {
                        div()
                            .w_full()
                            .flex()
                            .gap(px(12.))
                            .child(render_bullet(ri * 2, chunk[0]))
                            .child(if chunk.len() > 1 {
                                render_bullet(ri * 2 + 1, chunk[1])
                            } else {
                                div().flex_1().into_any_element()
                            })
                            .into_any_element()
                    }).collect();
                    div().w_full().flex().flex_col().gap(px(12.)).children(rows).into_any_element()
                } else {
                    div().w_full().flex().flex_col().gap(px(10.))
                        .children(bullets.iter().enumerate().map(|(bi, b)| render_bullet(bi, b)))
                        .into_any_element()
                };

                let ch_img = cur_node.image.as_ref().map(|im| render_slide_image(im, 480., 200.));
                let ch_tbl = cur_node.table.as_ref().map(|tbl| render_slide_table(tbl, card_bg, card_border, soft_bg, fg));
                div()
                    .w_full()
                    .max_w(px(900.))
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(div().flex().items_center().child(make_badge(chapter_badge)))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(div().w(px(4.)).h(px(28.)).flex_none().rounded_full().bg(accent))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(28.))
                                            .line_height(px(36.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(fg)
                                            .child(slide_title),
                                    ),
                            )
                            .when_some(cur_note.clone(), |d, nt| {
                                d.child(div().pl(px(16.)).text_size(px(14.5)).line_height(px(22.)).text_color(muted).child(nt))
                            }),
                    )
                    .when_some(ch_img, |d, el| d.child(el))
                    .when_some(ch_tbl, |d, el| d.child(el))
                    .child(bullet_list)
                    .into_any_element()
            }
        };

        let left_inset = if ps.outline_open { 280. } else { 48. };
        let stage = div()
            .id("mindmap-pitch-stage")
            .w(vp.width)
            .h(vp.height)
            .relative()
            .bg(stage_bg)
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            // Native draggable title bar strip (respecting macOS traffic lights on the left)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(44.))
                    .pl(px(if cfg!(target_os = "macos") { 84. } else { 20. }))
                    .pr(px(20.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .title_bar()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .children(crumbs.into_iter().enumerate().map(|(ci, cid)| {
                                let is_last = cid == *cur_id;
                                let raw = self.editor.map.find(&cid).map(|n| strip_inline_formatting(&n.text)).unwrap_or_default();
                                let short: String = raw.chars().take(18).collect();
                                let lbl = if raw.chars().count() > 18 { format!("{short}…") } else { short };
                                let target_idx = ps.slides.iter().position(|s| s == &cid);
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(ci > 0, |d| d.child(div().text_size(px(11.)).text_color(muted).child("›")))
                                    .child(
                                        div()
                                            .id(("mm-pcrumb", ci))
                                            .px(px(5.))
                                            .py(px(2.))
                                            .rounded(px(4.))
                                            .text_size(px(12.))
                                            .font_weight(if is_last { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                                            .text_color(if is_last { fg } else { muted })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if let Some(i) = target_idx { me.jump_present(i, cx); }
                                            }))
                                            .child(lbl),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted)
                            .child(format!("{:02} / {:02}", cur_idx + 1, total)),
                    ),
            )
            // Centered scrollable slide content stage (clicking blank area advances to next step)
            .child(
                div()
                    .id("mindmap-pitch-scroll")
                    .absolute()
                    .top(px(48.))
                    .bottom(px(76.))
                    .left(px(left_inset))
                    .right(px(48.))
                    .overflow_y_scroll()
                    .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                        if !me.focus.contains_focused(window, cx) { window.focus(&me.focus, cx); }
                        me.step_present(1, cx);
                        cx.stop_propagation();
                    }))
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .py(px(20.))
                            .child(slide_body),
                    ),
            )
            .children(outline_drawer)
            .children(note_card)
            .child(hud);

        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(PitchScheme { dark: stage_dark, child: stage.into_any_element() }),
            )
            .with_priority(design::layer::VIEWER)
            .into_any_element(),
        )
    }
    fn render_image_lightbox(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let nid = self.lightbox_node.as_ref()?;
        let im = self.editor.map.find(nid)?.image.as_ref()?;
        let cur_pct = im.scale_pct.unwrap_or(100);
        let data_url = im.data_url.clone();
        let (nw, nh) = (im.width.max(1) as f32, im.height.max(1) as f32);
        let fit_scale = (560. / nw).min(380. / nh).min(1.8);
        let disp_w = (nw * fit_scale).clamp(120., 560.);
        let disp_h = (nh * fit_scale).clamp(80., 380.);
        let cache = self.image_cache.clone();
        let nid_del = nid.clone();
        let nid_sc = nid.clone();
        let presets: [u16; 5] = [60, 80, 100, 140, 180];

        Some(
            div()
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, _, _, cx| {
                    cx.stop_propagation();
                    me.lightbox_node = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .p(px(16.))
                        .rounded(px(design::R + 4.))
                        .bg(design::color::popover())
                        .shadow(design::shadow::popover())
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(12.))
                        .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                        .child(
                            div()
                                .w(px(disp_w))
                                .h(px(disp_h))
                                .rounded(px(design::R))
                                .overflow_hidden()
                                .child(
                                    canvas(
                                        |bounds, _, _| bounds,
                                        move |bounds, _, window, _| {
                                            use base64::Engine;
                                            let key = {
                                                use std::hash::{Hash, Hasher};
                                                let mut h = std::collections::hash_map::DefaultHasher::new();
                                                data_url.len().hash(&mut h);
                                                data_url.hash(&mut h);
                                                h.finish()
                                            };
                                            let img_opt = cache.borrow_mut().entry(key).or_insert_with(|| {
                                                let (_, b64) = data_url.split_once(";base64,")?;
                                                let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
                                                let mut rgba = render::decode_image_bytes(&bytes)?;
                                                for px in rgba.as_chunks_mut::<4>().0 { px.swap(0, 2); }
                                                Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
                                            }).clone();
                                            if let Some(ri) = img_opt {
                                                let _ = window.paint_image(bounds, bounds, Corners::all(px(6.)), ri, 0, false);
                                            }
                                        },
                                    )
                                    .size_full(),
                                ),
                        )
                        .child(
                            Toolbar::new("mm-lightbox-bar")
                                .child(
                                    div().px(px(6.)).text_size(px(11.5)).text_color(design::color::muted_foreground())
                                        .child(tr("节点显示比例:", "Node size:")),
                                )
                                .children(presets.into_iter().enumerate().map(|(i, pct)| {
                                    let id_s = nid_sc.clone();
                                    Toggle::new(("mm-lb-sc", i)).label(format!("{pct}%")).pressed(cur_pct == pct)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_node_image_scale(&id_s, pct) { me.emit_changed(cx); }
                                        }))
                                }))
                                .child(ButtonGroupSeparator::new())
                                .child(
                                    Button::ghost("mm-lb-del")
                                        .sized(ButtonSize::Sm)
                                        .icon("bin")
                                        .label(tr("移除", "Remove"))
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            me.lightbox_node = None;
                                            if me.editor.set_node_image(&nid_del, None) { me.emit_changed(cx); }
                                        })),
                                )
                                .child(
                                    Button::ghost("mm-lb-close")
                                        .sized(ButtonSize::Sm)
                                        .icon("x")
                                        .tip_above(tr("关闭预览", "Close"), Some("Esc"))
                                        .on_click(cx.listener(|me, _, _, cx| { me.lightbox_node = None; cx.notify(); })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// Load and encode an image file from disk (supports PNG/JPEG/TIFF/WebP/GIF/BMP).
fn load_image_from_path(path: &std::path::Path) -> Option<NodeImage> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "tiff" | "tif" | "webp" | "gif" | "bmp") {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    encode_node_image(&bytes)
}

/// Decode raw image bytes (PNG/JPEG/TIFF), downscale large images so `.mindmap` stays compact,
/// and encode into a PNG data URL `NodeImage`.
fn encode_node_image(bytes: &[u8]) -> Option<NodeImage> {
    use base64::Engine;
    let rgba = render::decode_image_bytes(bytes)?;
    let (mut w, mut h) = rgba.dimensions();
    if w == 0 || h == 0 { return None; }
    let max_dim = 480u32;
    let final_img = if w > max_dim || h > max_dim {
        let scale = (max_dim as f32 / w.max(h) as f32).min(1.);
        w = ((w as f32 * scale).round() as u32).max(1);
        h = ((h as f32 * scale).round() as u32).max(1);
        image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Triangle)
    } else {
        rgba
    };
    let mut png_bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut png_bytes);
    image::DynamicImage::ImageRgba8(final_img).write_to(&mut cursor, image::ImageFormat::Png).ok()?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some(NodeImage {
        data_url: format!("data:image/png;base64,{b64}"),
        width: w,
        height: h,
        scale_pct: None,
    })
}

impl Render for MindMapView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Advance smooth cubic ease-out camera animation (used by Presentation Mode & Cloze jump)
        if let Some(anim) = &self.camera_anim {
            let elapsed = anim.started.elapsed().as_secs_f32() * 1000.;
            let t = (elapsed / anim.duration_ms).clamp(0., 1.);
            let e = 1. - (1. - t).powi(3);
            self.pan = [
                anim.from_pan[0] + (anim.to_pan[0] - anim.from_pan[0]) * e,
                anim.from_pan[1] + (anim.to_pan[1] - anim.from_pan[1]) * e,
            ];
            self.zoom = anim.from_zoom + (anim.to_zoom - anim.from_zoom) * e;
            if t >= 1. {
                self.camera_anim = None;
            } else {
                window.request_animation_frame();
            }
        }

        let is_presenting = self.present.is_some();
        let bounds_cell = self.bounds.clone();
        let layout = self.layout.clone();
        let no_sel = is_presenting || self.selection_cleared;
        let selected = if no_sel { String::new() } else { self.editor.selected.clone() };
        let multi_selected = if no_sel { HashSet::new() } else { self.editor.selected_set() };
        let editing_id = self.editing.as_ref().and_then(|e| match &e.target { EditTarget::Node(id) => Some(id.clone()), _ => None });
        let editing_card_body = self.editing.as_ref().and_then(|e| match &e.target { EditTarget::CardBody(id) => Some(id.clone()), _ => None });
        let editing_cell = self.editing.as_ref().and_then(|e| match &e.target { EditTarget::TableCell(id, r, c) => Some((id.clone(), *r, *c)), _ => None });
        let table_sel_paint = self.table_sel_range();
        let hover_id = self.hover_id.clone();
        let hovered_summary_handle: Option<(NodeId, bool)> = self.summary_drag.as_ref()
            .map(|(id, _, is_s, _, _, _)| (id.clone(), *is_s))
            .or_else(|| self.hover_summary_handle.as_ref().map(|(id, is_s, _)| (id.clone(), *is_s)));
        let (focus_set, present_spotlight): (Option<HashSet<NodeId>>, Option<NodeId>) = if let Some(ps) = &self.present {
            if ps.overview {
                (None, None)
            } else if let Some(sid) = ps.slides.get(ps.index) {
                (Some(self.editor.map.presentation_focus_set(sid)), Some(sid.clone()))
            } else {
                (None, None)
            }
        } else if self.filter.is_active() {
            (Some(self.filter_matches()), None)
        } else {
            ((self.focus_mode && !selected.is_empty()).then(|| self.editor.active_branch(&selected)), None)
        };
        let search_hits: Option<HashSet<NodeId>> = self.search.as_ref().filter(|s| !s.hits.is_empty()).map(|s| s.hits.iter().cloned().collect());
        let drag_preview = self.node_drag.as_ref().filter(|d| d.active).map(|d| DragPreview {
            dragged_id: d.id.clone(),
            dragged_ids: d.ids.iter().cloned().collect(),
            cursor_scene: d.cur_scene,
            drop_target: d.target.clone(),
        });
        let marquee_rect = self.marquee.as_ref().filter(|m| m.active).map(|m| [m.start_scene[0], m.start_scene[1], m.end_scene[0], m.end_scene[1]]);
        let theme = self.editor.map.theme;
        let edge_style = self.editor.map.edge_style;
        let canvas_bg = self.editor.map.canvas_bg;
        let grid_style = GridStyle::None;
        let relationships = self.editor.map.relationships.clone();
        let linking = self.linking.clone();
        let images = self.image_cache.clone();
        let tag_hits = self.tag_hits.clone();
        let visible_set = self.present_visible_set();
        let zoom = self.zoom;
        let pan = self.pan;
        let fitted = self.fitted;
        let fit_entity = cx.entity().downgrade();
        let paint_entity = cx.entity().downgrade();

        let canvas_el = canvas(
            move |bounds, window, cx| {
                let prev_sz = bounds_cell.get().size;
                bounds_cell.set(bounds);
                // Keep dirty across a DisplayLink tick that lands between macOS `setFrameSize:`
                // and `displayLayer:` so CoreAnimation's transactional resize frame never skips.
                if prev_sz != bounds.size && f32::from(prev_sz.width) > 1. {
                    window.request_animation_frame();
                }
                if !fitted && f32::from(bounds.size.width) > 1. && let Some(ent) = fit_entity.upgrade() {
                    ent.update(cx, |me, cx| {
                        if !me.fitted {
                            if let Some(target_id) = me.pending_center.take() {
                                me.fitted = true;
                                me.center_on_node(&target_id);
                            } else {
                                me.fit_to_view();
                            }
                            cx.notify();
                        }
                    });
                }
                bounds
            },
            move |bounds, _, window, cx| {
                let (zoom, pan) = paint_entity
                    .upgrade()
                    .map(|e| {
                        let me = e.read(cx);
                        (me.zoom, me.pan)
                    })
                    .unwrap_or((zoom, pan));
                let view = View {
                    zoom,
                    origin: point(bounds.origin.x + px(pan[0]), bounds.origin.y + px(pan[1])),
                };
                let state = PaintState {
                    theme,
                    edge_style,
                    grid_style,
                    relationships: &relationships,
                    selected: if is_presenting { "" } else { &selected },
                    multi_selected: &multi_selected,
                    editing: editing_id.as_deref(),
                    editing_card_body: editing_card_body.as_deref(),
                    editing_cell: editing_cell.as_ref().map(|(id, r, c)| (id.as_str(), *r, *c)),
                    table_sel: table_sel_paint.as_ref().map(|(id, rng)| (id.as_str(), *rng)),
                    hover: hover_id.as_deref(),
                    hovered_summary_handle: hovered_summary_handle.as_ref().map(|(id, is_s)| (id.as_str(), *is_s)),
                    focus_set: focus_set.as_ref(),
                    search_hits: search_hits.as_ref(),
                    drag: drag_preview.as_ref(),
                    marquee: marquee_rect,
                    linking: linking.as_ref().map(|(id, pt)| (id.as_str(), *pt)),
                    images: Some(&images),
                    cloze_mode: false,
                    cloze_revealed: None,
                    cloze_cursor: None,
                    cloze_weak: None,
                    cloze_hits: None,
                    tag_hits: Some(&tag_hits),
                    card_todo_hits: None,
                    card_line_hits: None,
                    visible_set: visible_set.as_ref(),
                    present_spotlight: present_spotlight.as_deref(),
                    active_attachment_id: None,
                };
                render::paint_mindmap(bounds, &layout, &state, view, window, cx);
            },
        )
        .absolute()
        .size_full();

        let cursor = if self.linking.is_some() || self.text_painter.is_some() {
            CursorStyle::Crosshair
        } else if let Some((_, _, _, vert, _, _)) = self.summary_drag {
            if vert { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown }
        } else if let Some((_, _, vert)) = self.hover_summary_handle {
            if vert { CursorStyle::ResizeLeftRight } else { CursorStyle::ResizeUpDown }
        } else if self.width_resize.is_some() || self.table_col_resize.is_some() || self.hover_resize {
            CursorStyle::ResizeLeftRight
        } else if self.pan_drag.is_some()
            || self.right_pan.is_some_and(|(_, _, dragged)| dragged)
            || self.rel_drag.is_some()
            || self.node_drag.as_ref().is_some_and(|d| d.active)
        {
            CursorStyle::ClosedHand
        } else if self.hover_id.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::Arrow
        };

        div()
            .id("mindmap-view")
            .key_context("MindMap")
            .font_family(crate::theme::ui_family())
            .track_focus(&self.focus)
            .occlude()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(render::canvas_bg_color(canvas_bg))
            .overflow_hidden()
            .cursor(cursor)
            .on_action(cx.listener(|me, _: &keys::AddChild, window, cx| {
                if me.present.is_some() { me.step_present(1, cx); } else if !me.selection_cleared { me.do_add_child(window, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::AddSibling, window, cx| {
                if me.present.is_some() { me.step_present(1, cx); } else if !me.selection_cleared { me.do_add_sibling(window, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::InsertParent, window, cx| {
                if me.present.is_some() { me.step_present(-1, cx); } else if !me.selection_cleared { me.do_insert_parent(window, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::AddSummary, window, cx| {
                if me.present.is_none() && !me.selection_cleared { me.do_add_summary(window, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::Delete, _, cx| {
                if me.present.is_some() { me.step_present(-1, cx); } else { me.do_delete(cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::DeleteKeepChildren, _, cx| {
                if me.present.is_none() { me.do_delete_keep_children(cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::Edit, window, cx| {
                if me.present.is_some() {
                    me.step_present(1, cx);
                    return;
                }
                if !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    me.begin_edit(&id, true, window, cx);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleCollapse, _, cx| {
                if me.present.is_none() && !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    me.do_toggle_collapse(&id, cx);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleTodo, _, cx| {
                if me.present.is_none() && !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    me.do_cycle_todo(&id, cx);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::EditNote, window, cx| {
                if me.present.is_none() && !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    me.open_note(&id, window, cx);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::EditLink, window, cx| {
                if me.present.is_none() && !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    me.open_link_editor(&id, window, cx);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::LinkNode, _, cx| {
                if me.present.is_none() && !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    me.start_linking(&id, cx);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleHelp, _, cx| {
                if me.present.is_none() {
                    me.minimap_open = false;
                    me.help_open = !me.help_open;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|me, _: &keys::NavUp, _, cx| {
                if me.present.is_some() { me.step_present(-1, cx); } else { me.do_nav(NavDir::Up, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::NavDown, _, cx| {
                if me.present.is_some() { me.step_present(1, cx); } else { me.do_nav(NavDir::Down, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::NavLeft, _, cx| {
                if me.present.is_some() { me.step_present(-1, cx); }
                else { me.do_nav(NavDir::Left, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::NavRight, _, cx| {
                if me.present.is_some() { me.step_present(1, cx); }
                else { me.do_nav(NavDir::Right, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::MoveUp, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_move_sibling(-1, cx); } }))
            .on_action(cx.listener(|me, _: &keys::MoveDown, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_move_sibling(1, cx); } }))
            .on_action(cx.listener(|me, _: &keys::Undo, _, cx| { if me.present.is_none() { me.do_undo(cx); } }))
            .on_action(cx.listener(|me, _: &keys::Redo, _, cx| { if me.present.is_none() { me.do_redo(cx); } }))
            .on_action(cx.listener(|me, _: &keys::SelectAll, _, cx| {
                if me.present.is_none() && me.editor.select_all(&me.layout) {
                    me.selection_cleared = false;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|me, _: &keys::Copy, _, cx| { if me.present.is_none() { me.do_copy(cx); } }))
            .on_action(cx.listener(|me, _: &keys::Cut, _, cx| { if me.present.is_none() { me.do_cut(cx); } }))
            .on_action(cx.listener(|me, _: &keys::Paste, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_paste(cx); } }))
            .on_action(cx.listener(|me, _: &keys::CopyStyle, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_copy_style(cx); } }))
            .on_action(cx.listener(|me, _: &keys::PasteStyle, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_paste_style(cx); } }))
            .on_action(cx.listener(|me, _: &keys::Find, window, cx| { if me.present.is_none() { me.open_search(false, window, cx); } }))
            .on_action(cx.listener(|me, _: &keys::FindReplace, window, cx| { if me.present.is_none() { me.open_search(true, window, cx); } }))
            .on_action(cx.listener(|me, _: &keys::DrillDown, _, cx| {
                if me.present.is_none() && !me.selection_cleared {
                    let id = me.editor.selected.clone();
                    if me.drill_root.as_deref() == Some(id.as_str()) {
                        me.exit_drill_down(cx);
                    } else {
                        me.do_drill_down(&id, cx);
                    }
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleFilter, _, cx| {
                if me.present.is_none() {
                    me.close_dropdowns();
                    me.filter_open = !me.filter_open;
                    if !me.filter_open { me.filter.clear(); }
                    if me.search.is_some() { me.refresh_search(cx); }
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleFocus, _, cx| { if me.present.is_none() { me.focus_mode = !me.focus_mode; cx.notify(); } }))
            .on_action(cx.listener(|me, _: &keys::TogglePresent, window, cx| me.toggle_present(window, cx)))
            .on_action(cx.listener(|me, _: &keys::SwitchOutline, window, cx| {
                if me.present.is_none() {
                    me.finish_pending(window, cx);
                    cx.emit(MindMapEvent::SwitchToOutline);
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ExpandLevel1, _, cx| { if me.present.is_none() { me.do_expand_to_depth(1, cx); } }))
            .on_action(cx.listener(|me, _: &keys::ExpandLevel2, _, cx| { if me.present.is_none() { me.do_expand_to_depth(2, cx); } }))
            .on_action(cx.listener(|me, _: &keys::ExpandLevel3, _, cx| { if me.present.is_none() { me.do_expand_to_depth(3, cx); } }))
            .on_action(cx.listener(|me, _: &keys::ExpandLevel4, _, cx| { if me.present.is_none() { me.do_expand_to_depth(4, cx); } }))
            .on_action(cx.listener(|me, _: &keys::ExpandLevel5, _, cx| { if me.present.is_none() { me.do_expand_to_depth(5, cx); } }))
            .on_action(cx.listener(|me, _: &keys::ExpandAll, _, cx| {
                if me.present.is_none() && !me.is_read_only() {
                    me.close_dropdowns();
                    if me.editor.expand_all() { me.emit_changed(cx); me.fit_to_view(); cx.notify(); }
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ZoomIn, _, cx| { me.camera_anim = None; me.zoom_at(1.18, None, cx); cx.notify(); }))
            .on_action(cx.listener(|me, _: &keys::ZoomOut, _, cx| { me.camera_anim = None; me.zoom_at(0.85, None, cx); cx.notify(); }))
            .on_action(cx.listener(|me, _: &keys::ZoomFit, _, cx| {
                me.camera_anim = None;
                let prev_zoom = me.zoom;
                me.fit_to_view();
                if (me.zoom - prev_zoom).abs() < 0.03 && prev_zoom < 0.92 {
                    me.zoom = 1.0;
                    let sel = me.editor.selected.clone();
                    me.center_on_node(&sel);
                }
                me.sync_editing_font_scale(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|me, _: &keys::Escape, window, cx| {
                if me.pending_import.is_some() { me.pending_import = None; cx.notify(); }
                else if me.lightbox_node.is_some() { me.lightbox_node = None; cx.notify(); }
                else if me.present.is_some() { me.exit_present(cx); }
                else if me.text_painter.is_some() { me.exit_text_painter(cx); }
                else if me.linking.is_some() { me.linking = None; cx.notify(); }
                else if me.context_menu.is_some() || me.more_menu_open { me.close_dropdowns(); cx.notify(); }
                else if me.help_open { me.help_open = false; cx.notify(); }
                else if me.style_open { me.style_open = false; cx.notify(); }
                else if me.editing.is_some() { me.commit_edit(false, window, cx); }
                else if me.table_sel.take().is_some() { cx.notify(); }
                else if me.note_editor.is_some() { me.commit_note(true, window, cx); }
                else if me.link_editor.is_some() { me.commit_link(false, window, cx); }
                else if me.tag_editor.is_some() { me.close_tag_editor(window, cx); }
                else if me.search.is_some() { me.close_search(window, cx); }
                else if me.filter_open || me.filter.is_active() { me.filter_open = false; me.filter.clear(); cx.notify(); }
                else if me.drill_root.is_some() { me.exit_drill_down(cx); }
                else if me.focus_mode { me.focus_mode = false; cx.notify(); }
                else if me.editor.has_multi_selection() { let keep = me.editor.selected.clone(); me.editor.select(&keep); cx.notify(); }
                else if !me.selection_cleared { me.clear_canvas_selection(); cx.notify(); }
                else if !me.standalone_file { cx.emit(MindMapEvent::Close); }
            }))
            .on_drop(cx.listener(|me, paths: &ExternalPaths, window, cx| me.on_drop_files(paths, window, cx)))
            .on_key_down(cx.listener(|me, ev, window, cx| me.on_key_down(ev, window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|me, ev, window, cx| me.on_mouse_down(ev, window, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(|me, ev, window, cx| me.on_mouse_down(ev, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|me, ev, window, cx| me.on_right_down(ev, window, cx)))
            .on_mouse_move(cx.listener(|me, ev, _, cx| me.on_mouse_move(ev, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|me, ev, window, cx| me.on_mouse_up(ev, window, cx)))
            .on_mouse_up(MouseButton::Middle, cx.listener(|me, ev, window, cx| me.on_mouse_up(ev, window, cx)))
            .on_mouse_up(MouseButton::Right, cx.listener(|me, ev, window, cx| me.on_right_up(ev, window, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|me, ev, window, cx| me.on_mouse_up(ev, window, cx)))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(|me, ev, window, cx| me.on_mouse_up(ev, window, cx)))
            .on_mouse_up_out(MouseButton::Right, cx.listener(|me, ev, window, cx| me.on_right_up(ev, window, cx)))
            .on_scroll(cx.listener(|me, ev, _, cx| { me.camera_anim = None; me.on_scroll_wheel(ev, cx); }))
            .on_pinch(cx.listener(|me, ev: &PinchEvent, _, cx| {
                if ev.delta.abs() < 1e-5 { return; }
                me.camera_anim = None;
                let factor = ev.delta.exp().clamp(0.5, 2.0);
                me.zoom_at(factor, Some(ev.position), cx);
                if let Some((_, orig_pan, start_pos)) = &mut me.pan_drag {
                    *orig_pan = me.pan;
                    *start_pos = ev.position;
                }
                if let Some((orig_pan, start_pos, true)) = &mut me.right_pan {
                    *orig_pan = me.pan;
                    *start_pos = ev.position;
                }
                cx.notify();
            }))
            .child(canvas_el)
            .when(self.can_take_direct_input(), |d| {
                let focus = self.focus.clone();
                let entity = cx.entity();
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, cx| {
                            window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
            .when(is_presenting, |d| d.children(self.render_presentation_chrome(window, cx)))
            .when(!is_presenting, |d| {
                d.children(self.render_inline_editor(cx))
                    .children(self.render_table_toolbar(cx))
                    .children(self.render_status_banners(cx))
                    .child(self.render_right_rail(cx))
                    .children(self.render_search_bar(cx))
                    .children(self.render_note_popover(cx))
                    .children(self.render_link_popover(cx))
                    .children(self.render_tag_popover(cx))
                    .children(self.render_style_panel(cx))
                    .children(self.render_context_menu(cx))
                    .children(self.render_minimap(cx))
                    .children(self.render_help_overlay(cx))
                    .children(self.render_image_lightbox(cx))
                    .children(self.render_import_dialog(cx))
                    .child(self.render_bottom_controls(cx))
            })
            .when(self.has_active_drag(), |d| {
                // Window-level pointer capture layer (mirrors `board/canvas.rs::capture_layer`):
                // shields floating chrome from hover/steal and delivers every MouseMove smoothly
                // even when dragging across panels, toolbars, or past the canvas edges.
                let view = cx.entity().downgrade();
                let listen = canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                let _ = view.update(cx, |me, cx| me.on_mouse_move(ev, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full();
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor(cursor)
                        .on_scroll(cx.listener(|me, ev, _, cx| { me.camera_anim = None; me.on_scroll_wheel(ev, cx); }))
                        .on_pinch(cx.listener(|me, ev: &PinchEvent, _, cx| {
                            if ev.delta.abs() < 1e-5 { return; }
                            me.camera_anim = None;
                            let factor = ev.delta.exp().clamp(0.5, 2.0);
                            me.zoom_at(factor, Some(ev.position), cx);
                            if let Some((_, orig_pan, start_pos)) = &mut me.pan_drag {
                                *orig_pan = me.pan;
                                *start_pos = ev.position;
                            }
                            if let Some((orig_pan, start_pos, true)) = &mut me.right_pan {
                                *orig_pan = me.pan;
                                *start_pos = ev.position;
                            }
                            cx.notify();
                        }))
                        .child(listen),
                )
            })
    }
}

/// While a node is selected (not yet in inline edit mode), the canvas accepts text and IME input
/// directly: typing appends to the end of the selected node's existing text without overwriting it,
/// and an IME's first composition moves seamlessly into the inline `RichTextField` without duplicating keys.
impl EntityInputHandler for MindMapView {
    fn text_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(String::new())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_take_direct_input() || text.is_empty() || text.chars().all(char::is_control) {
            return;
        }
        if let Some(sel) = self.table_sel.as_ref().filter(|s| !s.dragging) {
            let (id, (r, c)) = (sel.node_id.clone(), sel.anchor);
            self.begin_edit_table_cell_inner(&id, r, c, Some(text.to_string()), false, window, cx);
            return;
        }
        // Under CJK IME on macOS, pressing Space on a selected node routes here before `keys::Edit`:
        // match `Space -> Edit` (select-all edit mode) instead of inserting a rogue leading space.
        if text == " " || text == "\u{3000}" {
            let id = self.editor.selected.clone();
            self.begin_edit(&id, true, window, cx);
            return;
        }
        let id = self.editor.selected.clone();
        self.begin_edit(&id, false, window, cx);
        if let Some(ed) = &self.editing {
            let field = ed.field.clone();
            field.update(cx, |f, cx| f.replace_text_in_range(None, text, window, cx));
            let txt = field.read(cx).to_markup();
            self.relayout_live_edit(&id, &txt);
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        new_sel: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_take_direct_input() || text.is_empty() {
            return;
        }
        if let Some(sel) = self.table_sel.as_ref().filter(|s| !s.dragging) {
            let (id, (r, c)) = (sel.node_id.clone(), sel.anchor);
            self.begin_edit_table_cell_inner(&id, r, c, Some(String::new()), false, window, cx);
            if let Some(ed) = &self.editing {
                let field = ed.field.clone();
                let target = ed.target.clone();
                field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, text, new_sel, window, cx));
                let txt = field.read(cx).to_markup();
                self.relayout_live_target(&target, &txt);
                cx.notify();
            }
            return;
        }
        let id = self.editor.selected.clone();
        self.begin_edit(&id, false, window, cx);
        if let Some(ed) = &self.editing {
            let field = ed.field.clone();
            field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, text, new_sel, window, cx));
            let txt = field.read(cx).to_markup();
            self.relayout_live_edit(&id, &txt);
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(sel) = self.table_sel.as_ref().filter(|s| !s.dragging)
            && let Some(n) = self.layout.node(&sel.node_id)
            && let Some([cx, cy, cw, ch]) = n.table_cell_rect(sel.anchor.0, sel.anchor.1)
        {
            return Some(self.view().rect(cx, cy, cw, ch));
        }
        let n = self.layout.node(&self.editor.selected)?;
        Some(self.view().rect(n.x, n.y, n.w, n.h))
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn node_slash_trigger_timing_and_filtering() {
        // Trigger at line start or right after whitespace (halfwidth & fullwidth slash)
        assert_eq!(detect_node_slash("/", 1), Some((0, String::new())));
        assert_eq!(detect_node_slash("/bg", 3), Some((0, "bg".into())));
        assert_eq!(detect_node_slash("重点 /kp", "重点 /kp".len()), Some(("重点 ".len(), "kp".into())));
        assert_eq!(detect_node_slash("第一行\n/todo", "第一行\n/todo".len()), Some(("第一行\n".len(), "todo".into())));
        assert_eq!(detect_node_slash("／wk", "／wk".len()), Some((0, "wk".into())));
        // IME marked text with macOS Pinyin syllable separators (` ` or `'`) still filters live
        assert_eq!(detect_node_slash_with_marked("/dai ban", 8, Some(1..8)), Some((0, "daiban".into())));
        assert_eq!(detect_node_slash_with_marked("/biao'ge", 8, Some(1..8)), Some((0, "biaoge".into())));
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("daiban")[0]].kind, NodeSlashKind::Todo);

        // Never trigger inside URLs, dates, A/B words, or after whitespace ends the query
        assert_eq!(detect_node_slash("https://quiet.md", "https://quiet.md".len()), None);
        assert_eq!(detect_node_slash("https://", "https://".len()), None);
        assert_eq!(detect_node_slash("2026/12/01", "2026/12/01".len()), None);
        assert_eq!(detect_node_slash("A/B测试", "A/B测试".len()), None);
        assert_eq!(detect_node_slash("/bg 后续", "/bg 后续".len()), None);
        assert_eq!(detect_node_slash("/ ", 2), None);

        // Pinyin, Chinese, and English keyword filtering (5 core items)
        assert_eq!(NODE_SLASH_ITEMS.len(), 5);
        assert_eq!(filter_node_slash("").len(), NODE_SLASH_ITEMS.len());
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("bg")[0]].kind, NodeSlashKind::Table);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("rw")[0]].kind, NodeSlashKind::Todo);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("bz")[0]].kind, NodeSlashKind::Note);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("tp")[0]].kind, NodeSlashKind::Image);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("lj")[0]].kind, NodeSlashKind::Link);
        assert!(filter_node_slash("wk").is_empty());
        assert!(filter_node_slash("cloze").is_empty());
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("表格")[0]].kind, NodeSlashKind::Table);
        assert!(filter_node_slash("zzz").is_empty());

        // Empty or untouched default table detection for Backspace-to-normal restoration
        let mut t = NodeTable::new(3, 3);
        for c in 0..3 { t.rows[0][c].text = format!("列 {}", c + 1); }
        assert!(is_empty_or_default_table(&t, None));
        assert!(is_empty_or_default_table(&t, Some("")));
        assert!(!is_empty_or_default_table(&t, Some("名称")));
        t.rows[1][0].text = "内容".into();
        assert!(!is_empty_or_default_table(&t, Some("")));
    }
}
