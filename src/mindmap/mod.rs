//! Interactive GPUI view for `.mindmap` files (`MindMapView`).
//! Supports keyboard-first editing, right-click context menus, magnetic drag-and-drop,
//! multi-select batch ops, floating topics, embedded images, hyperlinks, priority badges,
//! custom tags, node shapes & bold & style brush, task checkboxes with automatic parent rollup,
//! node notes, titled boundaries, brace summaries, cross-branch relationships, 6 layouts
//! (MindMap / LogicRight / LogicLeft / OrgDown / Fishbone / Timeline), XMind & OPML import/export,
//! PNG & SVG export, in-canvas search (`⌘F`), Focus Mode (`⇧⌘F`), Minimap, and Shortcut Help (`⌘/`).

pub mod attachment;
pub mod keys;
pub mod render;
pub mod rich_field;

use crate::design::{self, Button, ButtonGroupSeparator, ButtonSize, Dialog, MenuItem, MenuLabel, MenuSeparator, Popover, Toggle, Toolbar, scrim};
use crate::editor::view::{Editor, EditorEvent};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::tr;
use crate::ui::TipExt;
use fdl_core::editor::core::{Pos, Selection};
use fdl_core::mindmap::{
    CARD_BODY_FONT_SIZE, CARD_BODY_LINE_RATIO, CARD_HEADER_PAD_Y, CanvasBg, ClozeExport, CopiedStyle,
    DEFAULT_NODE_MAX_WIDTH, DropTarget,
    EdgeStyle, FontSize, GridStyle, HighlightColor, ImageDisplayMode, InlineColor, LINE_HEIGHT_RATIO, Layout,
    LayoutKind, MapAttachmentKind, MindMap, MindMapEditor, MindNode, NOTE_GAP, NavDir, NodeId, NodeImage, NodeShape,
    NodeTable, NodeNumberingMode, NumberingKind, TABLE_CELL_PX, TABLE_CELL_PY, TABLE_FONT_SIZE, TABLE_GAP, TAG_ROW_GAP, TAG_ROW_H,
    TableAlign, TableVAlign, ThemeKind, card_node_to_doc, compute, compute_from,
    doc_to_card_node_fields, from_freemind, from_opml, from_xmind_bytes, node_metrics, parse_numbering_trigger,
    strip_inline_formatting,
    to_markdown_doc_with_cloze, to_opml, to_svg_subtree_with_cloze, to_svg_with_cloze, to_xmind_bytes,
};
use gpui::prelude::FluentBuilder;
use gpui::*;
use render::{CardLineHitMap, CardTodoHitMap, ClozeHitMap, DragPreview, GpuiTextMeasure, ImageCache, PaintState, TagHitMap, View};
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
    /// Emitted when the user opens a Knowledge Card node in Quiet.md's native Markdown editor drawer.
    EditCard(NodeId),
    /// Emitted when the user toggles the docked Attachment / Library Note drawer.
    ToggleAttachments,
    /// Emitted when the user clicks an attachment pill on a node (jumping straight to file + optional page).
    OpenAttachment { attachment_id: String, page: Option<u32> },
    /// Emitted when the selected node changes on canvas (for Follow-Node attachment sync).
    SelectionChanged(NodeId),
    /// Emitted when the user extracts a Knowledge Card's Markdown body into a standalone library `.xml` doc.
    ExtractCardToDoc(NodeId),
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

/// On-demand native Quiet.md WYSIWYG block `Editor` mounted directly inside a Knowledge Card body.
struct CardInlineEditor {
    node_id: NodeId,
    orig_note: Option<String>,
    editor: Entity<Editor>,
    _sub: Subscription,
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
    only_cloze: bool,
}

impl NodeFilter {
    fn is_active(&self) -> bool {
        self.priority.is_some() || self.todo.is_some() || self.tag.is_some() || self.only_cloze
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    fn matches(&self, node: &MindNode) -> bool {
        if let Some(p) = self.priority && node.priority != Some(p) { return false; }
        if let Some(done) = self.todo && node.todo != Some(done) { return false; }
        if let Some(tag) = &self.tag && !node.has_tag(tag) { return false; }
        if self.only_cloze && !node.has_any_inline_cloze() { return false; }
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

struct CameraAnim {
    from_pan: [f32; 2],
    from_zoom: f32,
    to_pan: [f32; 2],
    to_zoom: f32,
    started: web_time::Instant,
    duration_ms: f32,
}

struct PresentState {
    slides: Vec<NodeId>,
    index: usize,
    overview: bool,
    progressive: bool,
    saved_pan: [f32; 2],
    saved_zoom: f32,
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
    Highlight,
    TextColor,
    More,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeSlashKind {
    Todo,
    Card,
    Note,
    Table,
    Image,
    Link,
    Attach,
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
        kind: NodeSlashKind::Card,
        icon: "file-text",
        label_zh: "知识卡片",
        label_en: "Knowledge card",
        cmd: "/card",
        keywords: &["card", "kapian", "kp", "zhishikapian", "zskp", "卡片", "知识卡片"],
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
    NodeSlashItem {
        kind: NodeSlashKind::Attach,
        icon: "ft-attach",
        label_zh: "关联笔记 / PDF",
        label_en: "Link note / PDF",
        cmd: "/attach",
        keywords: &["attach", "ref", "pdf", "doc", "fujian", "fj", "yinyong", "yy", "guanlian", "gl", "biji", "bj", "附件", "引用", "关联", "笔记"],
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
    Io,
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
    pan_drag: Option<([f32; 2], Point<Pixels>)>,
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
    card_inline_editor: Option<CardInlineEditor>,
    search: Option<SearchBar>,
    note_editor: Option<NoteEditor>,
    link_editor: Option<LinkEditor>,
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
    custom_tag_field: Entity<TextField>,
    _tag_sub: Subscription,
    more_menu_open: bool,
    more_submenu: Option<MoreSubmenu>,
    style_open: bool,
    style_tab: StyleTab,
    help_open: bool,
    minimap_open: bool,
    minimap_drag: bool,
    minimap_bounds: Rc<Cell<Bounds<Pixels>>>,
    focus_mode: bool,
    cloze_mode: bool,
    cloze_revealed: HashSet<(NodeId, usize)>,
    cloze_cursor: Option<(NodeId, usize)>,
    cloze_weak_only: bool,
    cloze_hits: ClozeHitMap,
    tag_hits: TagHitMap,
    card_todo_hits: CardTodoHitMap,
    card_line_hits: CardLineHitMap,
    drill_root: Option<NodeId>,
    filter_open: bool,
    filter: NodeFilter,
    present: Option<PresentState>,
    camera_anim: Option<CameraAnim>,
    pending_center: Option<NodeId>,
    recenter_on_resize: Option<NodeId>,
    active_attachment_id: Option<String>,
    pending_import: Option<(String, MindMap)>,
    pub focus: FocusHandle,
}

impl EventEmitter<MindMapEvent> for MindMapView {}

impl MindMapView {
    pub fn new(map: Arc<MindMap>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let measure = GpuiTextMeasure::new(window.text_system().clone());
        let editor = MindMapEditor::new((*map).clone());
        let layout = Rc::new(compute(&editor.map, &measure));
        let custom_tag_field = cx.new(|cx| {
            let mut f = TextField::new(tr("输入标签回车添加…", "Add tag, press Enter…"), cx);
            f.size = 12.;
            f.line_height = 17.;
            f.color = design::color::foreground();
            f
        });
        let tag_sub = cx.subscribe_in(&custom_tag_field, window, |me, field, ev: &TextFieldEvent, window, cx| match ev {
            TextFieldEvent::Submit => {
                let raw = field.read(cx).text.trim().to_string();
                if !raw.is_empty() {
                    let sel = me.editor.selected.clone();
                    let changed = if me.editor.has_multi_selection() {
                        me.editor.toggle_selected_tag(&raw)
                    } else {
                        me.editor.toggle_tag(&sel, &raw)
                    };
                    field.update(cx, |f, cx| f.set_text("", cx));
                    if changed { me.emit_changed_preserving_view(cx); }
                }
            }
            TextFieldEvent::Cancel => {
                window.focus(&me.focus, cx);
                cx.notify();
            }
            _ => {}
        });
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
            card_inline_editor: None,
            search: None,
            note_editor: None,
            link_editor: None,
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
            custom_tag_field,
            _tag_sub: tag_sub,
            more_menu_open: false,
            more_submenu: None,
            style_open: false,
            style_tab: StyleTab::Node,
            help_open: false,
            minimap_open: false,
            minimap_drag: false,
            minimap_bounds: Rc::new(Cell::new(Bounds::default())),
            focus_mode: false,
            cloze_mode: false,
            cloze_revealed: HashSet::new(),
            cloze_cursor: None,
            cloze_weak_only: false,
            cloze_hits: render::new_cloze_hit_map(),
            tag_hits: render::new_tag_hit_map(),
            card_todo_hits: render::new_card_todo_hit_map(),
            card_line_hits: render::new_card_line_hit_map(),
            drill_root: None,
            filter_open: false,
            filter: NodeFilter::default(),
            present: None,
            camera_anim: None,
            pending_center: None,
            recenter_on_resize: None,
            active_attachment_id: None,
            pending_import: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ce) = &self.card_inline_editor {
            let f = ce.editor.read(cx).focus.clone();
            window.focus(&f, cx);
        } else if let Some(ed) = &self.editing {
            let f = ed.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else if let Some(ne) = &self.note_editor {
            let f = ne.field.read(cx).focus_handle(cx);
            window.focus(&f, cx);
        } else if let Some(le) = &self.link_editor {
            let f = le.field.read(cx).focus_handle(cx);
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
            || self.card_inline_editor.as_ref().is_some_and(|c| c.editor.read(cx).holds_focus(window, cx))
    }

    pub fn open_search_external(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.present.is_none() {
            self.open_search(replace, window, cx);
        }
    }

    pub fn mindmap(&self) -> Arc<MindMap> {
        Arc::new(self.editor.map.clone())
    }

    /// Return a snapshot of the mind map including any in-progress inline edit draft
    /// (card WYSIWYG body, node title, table cell, note, summary, boundary, callout, or relationship)
    /// without disturbing the active editor, caret, or undo stack — used by live auto-save & `flush()`.
    pub fn mindmap_with_draft(&self, cx: &App) -> Arc<MindMap> {
        let mut map = self.editor.map.clone();
        if let Some(ce) = &self.card_inline_editor {
            let (_, next_note) = doc_to_card_node_fields(&ce.editor.read(cx).core.doc);
            if let Some(n) = map.find_mut(&ce.node_id) {
                n.note = next_note;
            }
        }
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

    pub fn cloze_state(&self) -> (bool, HashSet<(NodeId, usize)>) {
        (self.cloze_mode, self.cloze_revealed.clone())
    }

    pub fn restore_cloze_state(&mut self, active: bool, revealed: HashSet<(NodeId, usize)>, cx: &mut Context<Self>) {
        self.cloze_mode = active;
        self.cloze_revealed = revealed;
        cx.notify();
    }

    pub fn busy(&self) -> bool {
        self.editing.is_some()
            || self.card_inline_editor.is_some()
            || self.note_editor.is_some()
            || self.link_editor.is_some()
            || self.pan_drag.is_some()
            || self.node_drag.as_ref().is_some_and(|d| d.active)
    }

    #[allow(dead_code)]
    pub fn reload(&mut self, map: &MindMap, cx: &mut Context<Self>) {
        self.editing = None;
        self.card_inline_editor = None;
        self.note_editor = None;
        self.link_editor = None;
        self.node_drag = None;
        self.context_menu = None;
        self.editor.reload(map.clone());
        self.relayout();
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn finish_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.card_inline_editor.is_some() { self.commit_inline_card(window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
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
        let mut preview = self.editor.map.clone();
        if let Some(n) = preview.find_mut(node_id) {
            n.text = live_text.to_string();
        }
        self.layout = Rc::new(compute_from(&preview, self.drill_root.as_deref(), &self.measure));
    }

    fn relayout_live_target(&mut self, target: &EditTarget, live_text: &str) {
        let mut preview = self.editor.map.clone();
        match target {
            EditTarget::Node(id) => {
                if let Some(n) = preview.find_mut(id) { n.text = live_text.to_string(); }
            }
            EditTarget::CardBody(id) => {
                if let Some(n) = preview.find_mut(id) {
                    n.note = (!live_text.is_empty()).then(|| live_text.to_string());
                    n.card_collapsed = false;
                }
            }
            EditTarget::TableCell(id, r, c) => {
                if let Some(t) = preview.find_mut(id).and_then(|n| n.table.as_mut()) {
                    t.set_cell(*r, *c, live_text.to_string());
                }
            }
            EditTarget::Summary(id) => {
                if let Some(n) = preview.find_mut(id) {
                    n.summary = Some(if live_text.is_empty() { " ".into() } else { live_text.to_string() });
                }
            }
            EditTarget::Boundary(id) => {
                if let Some(n) = preview.find_mut(id) { n.boundary = Some(live_text.to_string()); }
            }
            EditTarget::Callout(id) => {
                if let Some(n) = preview.find_mut(id) {
                    n.callout = Some(if live_text.is_empty() { " ".into() } else { live_text.to_string() });
                }
            }
            EditTarget::Relationship(_) => return,
        }
        self.layout = Rc::new(compute_from(&preview, self.drill_root.as_deref(), &self.measure));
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
        self.relayout();
        self.ensure_selected_visible();
        cx.emit(MindMapEvent::Changed);
        cx.notify();
    }

    /// Relayout & persist without yanking the camera back to `self.editor.selected`
    /// (used for direct pointer edits like dragging relationships, summaries, floating topics, or resizing).
    fn emit_changed_preserving_view(&mut self, cx: &mut Context<Self>) {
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
        self.close_dropdowns();
        if self.card_inline_editor.is_some() { self.commit_inline_card(window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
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

    /// Live-apply title & Markdown body updates coming from the right-side native `Editor` drawer.
    pub fn apply_card_drawer_edit(
        &mut self,
        id: &str,
        title: String,
        note: Option<String>,
        coalesce: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.editor.set_card_fields(id, title, note, coalesce) {
            self.emit_changed(cx);
            true
        } else {
            false
        }
    }

    pub fn set_active_attachment(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.active_attachment_id != id {
            self.active_attachment_id = id;
            cx.notify();
        }
    }

    pub fn add_and_link_attachment(
        &mut self,
        name: String,
        path: String,
        kind: MapAttachmentKind,
        link_to_selected: bool,
        page: Option<u32>,
        cx: &mut Context<Self>,
    ) -> String {
        let had = self.editor.map.attachments.len();
        let att_id = self.editor.add_attachment(name, path, kind);
        let mut changed = self.editor.map.attachments.len() != had;
        if link_to_selected {
            let sel = self.editor.selected.clone();
            changed |= self.editor.link_node_attachment(&sel, &att_id, page, None);
        }
        if changed {
            self.emit_changed(cx);
        }
        att_id
    }

    pub fn remove_attachment(&mut self, attachment_id: &str, cx: &mut Context<Self>) -> bool {
        if self.editor.remove_attachment(attachment_id) {
            if self.active_attachment_id.as_deref() == Some(attachment_id) {
                self.active_attachment_id = None;
            }
            self.emit_changed(cx);
            true
        } else {
            false
        }
    }

    pub fn link_selected_to_attachment(
        &mut self,
        attachment_id: &str,
        page: Option<u32>,
        cx: &mut Context<Self>,
    ) -> bool {
        let sel = self.editor.selected.clone();
        if self.editor.link_node_attachment(&sel, attachment_id, page, None) {
            self.emit_changed(cx);
            true
        } else {
            false
        }
    }

    pub fn unlink_selected_attachment(
        &mut self,
        attachment_id: &str,
        page: Option<u32>,
        cx: &mut Context<Self>,
    ) -> bool {
        let sel = self.editor.selected.clone();
        if self.editor.unlink_node_attachment(&sel, attachment_id, page) {
            self.emit_changed(cx);
            true
        } else {
            false
        }
    }

    pub fn add_card_from_attachment(
        &mut self,
        title: String,
        body: Option<String>,
        attachment_id: &str,
        page: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Option<NodeId> {
        let parent = self.editor.selected.clone();
        let id = self.editor.add_card_from_attachment(&parent, title, body, attachment_id, page)?;
        self.emit_changed(cx);
        self.ensure_selected_visible();
        Some(id)
    }

    pub fn add_card_with_image_and_attachment(
        &mut self,
        title: String,
        image: NodeImage,
        attachment_id: &str,
        page: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Option<NodeId> {
        let parent = self.editor.selected.clone();
        let id = self.editor.add_card_with_image_and_attachment(&parent, title, image, attachment_id, page)?;
        self.emit_changed(cx);
        self.ensure_selected_visible();
        Some(id)
    }

    pub fn do_merge_selected_cards(&mut self, cx: &mut Context<Self>) {
        if self.editor.merge_selected_cards().is_some() {
            self.emit_changed(cx);
            self.ensure_selected_visible();
        }
    }

    /// Queue re-centering the selected node once the canvas finishes resizing into a split pane.
    pub fn center_selected_in_viewport(&mut self, cx: &mut Context<Self>) {
        self.recenter_on_resize = Some(self.editor.selected.clone());
        cx.notify();
    }

    fn begin_edit_card_body(&mut self, node_id: &str, target_line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if let Some(existing) = &self.card_inline_editor {
            if existing.node_id == node_id {
                let fh = existing.editor.read(cx).focus.clone();
                window.focus(&fh, cx);
                return;
            }
            self.commit_inline_card(window, cx);
        }
        let Some(node) = self.editor.map.find(node_id) else { return };
        if node.card_collapsed {
            self.editor.toggle_card_collapsed(node_id);
            self.relayout();
        }
        let Some(node) = self.editor.map.find(node_id) else { return };
        let orig_note = node.note.clone();
        // Map a clicked `CardBodyLine` index into the matching DFS text-block ordinal in `doc`.
        let target_block_ord = target_line.and_then(|li| {
            let nb = self.layout.node(node_id)?;
            let mut ord = 0usize;
            for (i, bl) in nb.card_body_lines.iter().enumerate() {
                if bl.bullet == fdl_core::mindmap::CardBulletKind::Divider {
                    if i == li { return Some(ord.saturating_sub(1)); }
                    continue;
                }
                if i > 0
                    && bl.bullet == fdl_core::mindmap::CardBulletKind::Code
                    && nb.card_body_lines[i - 1].bullet == fdl_core::mindmap::CardBulletKind::Code
                {
                    if i == li { return Some(ord.saturating_sub(1)); }
                    continue;
                }
                if i == li {
                    return Some(ord);
                }
                ord += 1;
            }
            Some(ord.saturating_sub(1))
        });
        let doc = card_node_to_doc(node);
        self.table_sel = None;
        self.editor.select(node_id);
        // Snap zoom to 1:1 if zoomed far out/in so the native WYSIWYG Editor fits the card cleanly.
        if self.zoom < 0.92 || self.zoom > 1.18 {
            self.zoom = 1.0;
            self.center_on_node(node_id);
        } else {
            self.ensure_selected_visible();
        }

        let child = cx.new(|cx| {
            let mut ed = Editor::new(doc, 0, crate::store::PageWidth::Full, window, cx);
            ed.cat_pinned = false;
            ed.embedded_card = true;
            ed.mindmap_cloze = true;
            fn collect_editable_blocks(blocks: &[fdl_core::model::Block], out: &mut Vec<fdl_core::model::BlockId>) {
                for b in blocks {
                    let is_wrapper = matches!(
                        b.kind,
                        fdl_core::model::BlockKind::Quote | fdl_core::model::BlockKind::Callout { .. }
                    ) && b.text.is_empty() && !b.children.is_empty();
                    if !is_wrapper && !matches!(b.kind, fdl_core::model::BlockKind::Divider) {
                        out.push(b.id);
                    }
                    collect_editable_blocks(&b.children, out);
                }
            }
            let mut editable = Vec::new();
            collect_editable_blocks(&ed.core.doc.blocks, &mut editable);
            let chosen = target_block_ord
                .and_then(|ord| editable.get(ord).or_else(|| editable.last()).copied())
                .or_else(|| editable.first().copied());
            if let Some(bid) = chosen
                && let Some(rt) = ed.core.text_of(bid)
            {
                let len = rt.len();
                ed.core.sel = Selection::caret(Pos::new(bid, len));
            }
            ed
        });
        let nid_sub = node_id.to_string();
        let sub = cx.subscribe_in(&child, window, move |me, child_ed, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => {
                let (_, next_note) = doc_to_card_node_fields(&child_ed.read(cx).core.doc);
                if let Some(n) = me.editor.map.find_mut(&nid_sub)
                    && n.note != next_note
                {
                    n.note = next_note;
                    me.relayout();
                    cx.emit(MindMapEvent::Changed);
                    cx.notify();
                }
            }
            EditorEvent::FocusEscape => {
                me.commit_inline_card(window, cx);
            }
            EditorEvent::CardBackspaceEmpty => {
                me.card_inline_editor = None;
                if me.editor.set_node_shape(&nid_sub, None) {
                    me.emit_changed_preserving_view(cx);
                } else {
                    me.relayout();
                    cx.notify();
                }
                me.begin_edit(&nid_sub, false, window, cx);
            }
            _ => {}
        });
        let fh = child.read(cx).focus.clone();
        self.card_inline_editor = Some(CardInlineEditor {
            node_id: node_id.to_string(),
            orig_note,
            editor: child,
            _sub: sub,
        });
        window.focus(&fh, cx);
        cx.notify();
    }

    fn commit_inline_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ce) = self.card_inline_editor.take() else { return };
        let (_, final_note) = doc_to_card_node_fields(&ce.editor.read(cx).core.doc);
        if final_note != ce.orig_note {
            if let Some(n) = self.editor.map.find_mut(&ce.node_id) {
                n.note = ce.orig_note;
            }
            if self.editor.set_note(&ce.node_id, final_note) {
                self.emit_changed(cx);
            } else {
                self.relayout();
                cx.notify();
            }
        } else {
            self.relayout();
            cx.notify();
        }
        window.focus(&self.focus, cx);
    }

    fn begin_edit_table_cell(&mut self, node_id: &str, row: usize, col: usize, select_all: bool, window: &mut Window, cx: &mut Context<Self>) {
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
            NodeSlashKind::Card => {
                self.commit_edit(true, window, cx);
                self.editor.select(&node_id);
                let mut changed = false;
                if self.editor.map.find(&node_id).is_some_and(|n| n.shape != Some(NodeShape::Card)) {
                    changed |= self.editor.set_selected_shape(Some(NodeShape::Card));
                }
                if self.editor.map.find(&node_id).is_some_and(|n| n.card_collapsed) {
                    changed |= self.editor.toggle_card_collapsed(&node_id);
                }
                if changed {
                    self.emit_changed_preserving_view(cx);
                }
                self.begin_edit_card_body(&node_id, None, window, cx);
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
            NodeSlashKind::Attach => {
                self.commit_edit(true, window, cx);
                self.editor.select(&node_id);
                cx.emit(MindMapEvent::ToggleAttachments);
                cx.notify();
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
            } else {
                self.relayout();
            }
        } else {
            self.relayout();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------- note & link popovers

    fn open_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.map.find(id).is_some_and(|n| n.shape == Some(NodeShape::Card)) {
            self.begin_edit_card_body(id, None, window, cx);
            return;
        }
        self.close_dropdowns();
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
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
        self.close_dropdowns();
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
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
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn update_search(&mut self, query: &str, cx: &mut Context<Self>) {
        let hits = self.editor.search_nodes(query);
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
        let Some((query, replacement, target)) = self.search.as_ref().and_then(|sb| {
            let target = sb.hits.get(sb.index)?.clone();
            Some((sb.field.read(cx).text.clone(), sb.replace_field.read(cx).text.clone(), target))
        }) else { return };
        if self.editor.replace_in_node(&target, &query, &replacement) {
            self.emit_changed(cx);
            self.update_search(&query, cx);
        }
    }

    fn do_replace_all(&mut self, cx: &mut Context<Self>) {
        let Some((query, replacement)) = self.search.as_ref().map(|sb| {
            (sb.field.read(cx).text.clone(), sb.replace_field.read(cx).text.clone())
        }) else { return };
        if self.editor.replace_all(&query, &replacement) > 0 {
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
        for nb in &self.layout.nodes {
            if let Some(node) = self.editor.map.find(&nb.id) && self.filter.matches(node) {
                out.insert(nb.id.clone());
            }
        }
        out
    }

    fn reveal_filter_matches(&mut self) {
        if !self.filter.is_active() { return; }
        let mut to_reveal = vec![];
        fn gather(n: &MindNode, f: &NodeFilter, out: &mut Vec<NodeId>) {
            if f.matches(n) { out.push(n.id.clone()); }
            for c in &n.children { gather(c, f, out); }
        }
        gather(&self.editor.map.root, &self.filter, &mut to_reveal);
        for ft in &self.editor.map.floating { gather(&ft.root, &self.filter, &mut to_reveal); }
        let mut expanded = false;
        for id in to_reveal {
            if self.editor.map.reveal(&id) { expanded = true; }
        }
        if expanded { self.relayout(); }
    }

    fn do_expand_to_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.editor.expand_to_depth(depth) {
            self.emit_changed(cx);
            self.fit_to_view();
            cx.notify();
        }
    }

    fn do_balance_sides(&mut self, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.editor.balance_sides() {
            self.emit_changed(cx);
            self.fit_to_view();
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- actions

    fn do_add_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        let label = tr("概括", "Summary");
        if let Some(new_id) = self.editor.add_summary_for_selection(label) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            self.begin_edit(&new_id, true, window, cx);
        }
    }

    fn do_delete(&mut self, cx: &mut Context<Self>) {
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
        if self.selection_cleared { return; }
        self.do_copy(cx);
        self.do_delete(cx);
    }

    fn do_paste(&mut self, cx: &mut Context<Self>) {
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
        if self.present.is_some() { return; }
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
        let Some(style) = self.copied_style.clone() else { return };
        if self.editor.paste_style(&style) {
            self.emit_changed_preserving_view(cx);
        }
    }

    fn do_add_floating(&mut self, scene_pos: [f32; 2], window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdowns();
        let id = self.editor.add_floating(tr("自由主题", "Floating Topic"), scene_pos[0], scene_pos[1]);
        self.emit_changed(cx);
        self.begin_edit(&id, true, window, cx);
    }

    fn active_cloze_export(&self) -> Option<ClozeExport<'_>> {
        self.cloze_mode.then_some(ClozeExport { revealed: &self.cloze_revealed })
    }

    fn do_copy_svg(&mut self, cx: &mut Context<Self>) {
        let cloze = self.active_cloze_export();
        let svg = to_svg_with_cloze(&self.editor.map, false, cloze.as_ref());
        cx.write_to_clipboard(ClipboardItem::new_string(svg));
    }

    fn do_export_svg(&mut self, cx: &mut Context<Self>) {
        let cloze = self.active_cloze_export();
        let svg = to_svg_with_cloze(&self.editor.map, false, cloze.as_ref());
        let name = format!("{}.svg", self.export_stem());
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = std::fs::write(path, svg.as_bytes());
            }
        }).detach();
    }

    fn subtree_stem(&self, node_id: &str) -> String {
        let raw = self.editor.map.find(node_id).map(|n| strip_inline_formatting(&n.text)).unwrap_or_default();
        let cleaned: String = raw.trim().chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).take(32).collect();
        if cleaned.is_empty() { "branch".into() } else { cleaned }
    }

    fn do_export_subtree_svg(&mut self, node_id: &str, cx: &mut Context<Self>) {
        let cloze = self.active_cloze_export();
        let Some(svg) = to_svg_subtree_with_cloze(&self.editor.map, node_id, false, cloze.as_ref()) else { return };
        let name = format!("{}.svg", self.subtree_stem(node_id));
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = std::fs::write(path, svg.as_bytes());
            }
        }).detach();
    }

    fn do_export_subtree_png(&mut self, node_id: &str, cx: &mut Context<Self>) {
        let cloze = self.active_cloze_export();
        let Some(svg) = to_svg_subtree_with_cloze(&self.editor.map, node_id, false, cloze.as_ref()) else { return };
        let name = format!("{}.png", self.subtree_stem(node_id));
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let mut opt = resvg::usvg::Options::default();
            opt.fontdb_mut().load_system_fonts();
            let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opt) else { return };
            let sz = tree.size();
            let scale = 2.0f32;
            let w = (sz.width() * scale).ceil().clamp(1., 8192.) as u32;
            let h = (sz.height() * scale).ceil().clamp(1., 8192.) as u32;
            let Some(mut pixmap) = resvg::tiny_skia::Pixmap::new(w, h) else { return };
            resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
            let _ = pixmap.save_png(path);
        }).detach();
    }

    fn do_export_png(&mut self, cx: &mut Context<Self>) {
        self.do_export_png_inner(false, cx);
    }

    fn do_export_png_transparent(&mut self, cx: &mut Context<Self>) {
        self.do_export_png_inner(true, cx);
    }

    fn do_export_png_inner(&mut self, transparent: bool, cx: &mut Context<Self>) {
        let cloze = self.active_cloze_export();
        let svg = to_svg_with_cloze(&self.editor.map, transparent, cloze.as_ref());
        let suffix = if transparent { "-transparent.png" } else { ".png" };
        let name = format!("{}{suffix}", self.export_stem());
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let mut opt = resvg::usvg::Options::default();
            opt.fontdb_mut().load_system_fonts();
            let Ok(tree) = resvg::usvg::Tree::from_str(&svg, &opt) else { return };
            let sz = tree.size();
            let scale = 2.0f32;
            let Some(mut pm) = resvg::tiny_skia::Pixmap::new((sz.width() * scale).ceil() as u32, (sz.height() * scale).ceil() as u32) else { return };
            resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
            if let Ok(bytes) = pm.encode_png() {
                let _ = std::fs::write(path, bytes);
            }
        }).detach();
    }

    fn do_export_markdown(&mut self, cx: &mut Context<Self>) {
        let cloze = self.active_cloze_export();
        let md = to_markdown_doc_with_cloze(&self.editor.map, cloze.as_ref());
        let name = format!("{}.md", self.export_stem());
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = std::fs::write(path, md.as_bytes());
            }
        }).detach();
    }

    fn do_export_xmind(&mut self, cx: &mut Context<Self>) {
        let Ok(bytes) = to_xmind_bytes(&self.editor.map) else { return };
        let name = format!("{}.xmind", self.export_stem());
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = std::fs::write(path, bytes);
            }
        }).detach();
    }

    fn do_export_opml(&mut self, cx: &mut Context<Self>) {
        let opml = to_opml(&self.editor.map);
        let name = format!("{}.opml", self.export_stem());
        let dir = dirs::desktop_dir().or_else(dirs::home_dir).unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = std::fs::write(path, opml.as_bytes());
            }
        }).detach();
    }

    fn do_import_file(&mut self, cx: &mut Context<Self>) {
        self.close_dropdowns();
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
            let parsed = if ext == "xmind" {
                std::fs::read(&path).ok().and_then(|b| from_xmind_bytes(&b).ok())
            } else if ext == "mm" {
                std::fs::read_to_string(&path).ok().and_then(|s| from_freemind(&s, &stem).ok())
            } else {
                std::fs::read_to_string(&path).ok().and_then(|s| from_opml(&s, &stem).ok())
            };
            let Some(imported) = parsed else { return };
            let _ = this.update(cx, |me, cx| {
                me.pending_import = Some((stem, imported));
                cx.notify();
            });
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
            cx.emit(MindMapEvent::SelectionChanged(self.editor.selected.clone()));
            cx.notify();
        } else {
            cx.notify();
        }
    }

    fn do_move_sibling(&mut self, delta: isize, cx: &mut Context<Self>) {
        let cur = self.editor.selected.clone();
        if self.editor.move_sibling(&cur, delta) {
            self.emit_changed(cx);
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    fn do_undo(&mut self, cx: &mut Context<Self>) {
        if self.editor.undo() {
            self.emit_changed(cx);
        }
    }

    fn do_redo(&mut self, cx: &mut Context<Self>) {
        if self.editor.redo() {
            self.emit_changed(cx);
        }
    }

    fn do_set_layout(&mut self, kind: LayoutKind, cx: &mut Context<Self>) {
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

    fn cloze_study_items(&self) -> Vec<(NodeId, usize)> {
        let all = self.editor.map.inline_cloze_items();
        if !self.cloze_weak_only {
            return all;
        }
        let weak: Vec<_> = all.into_iter().filter(|(nid, i)| self.editor.map.is_weak_cloze(nid, *i)).collect();
        weak
    }

    fn cloze_reset_session(&mut self, cx: &mut Context<Self>) {
        self.cloze_revealed.clear();
        if self.cloze_weak_only {
            // In weak-only mode, auto-reveal mastered blanks so only weak blanks stay masked.
            for k in self.editor.map.inline_cloze_items() {
                if !self.editor.map.is_weak_cloze(&k.0, k.1) {
                    self.cloze_revealed.insert(k);
                }
            }
        }
        let items = self.cloze_study_items();
        self.cloze_cursor = items.first().cloned();
        if let Some(first) = self.cloze_cursor.clone() {
            self.cloze_focus_item(first, cx);
        } else {
            cx.notify();
        }
    }

    fn cloze_focus_item(&mut self, item: (NodeId, usize), cx: &mut Context<Self>) {
        let focus_node = if let Some(rel_id) = item.0.strip_prefix("rel:") {
            self.editor.map.relationships.iter().find(|r| r.id == rel_id).map(|r| r.from.clone())
        } else {
            Some(item.0.clone())
        };
        self.cloze_cursor = Some(item);
        if let Some(focus_id) = focus_node {
            self.editor.select(&focus_id);
            self.animate_to_node(&focus_id, 1.05);
        }
        cx.notify();
    }

    fn cloze_space_step(&mut self, cx: &mut Context<Self>) {
        let items = self.cloze_study_items();
        if items.is_empty() { return; }
        let cur = self.cloze_cursor.as_ref().filter(|c| items.contains(c)).cloned()
            .or_else(|| items.iter().find(|k| !self.cloze_revealed.contains(*k)).cloned())
            .or_else(|| items.first().cloned());
        let Some(cur) = cur else { return };
        if !self.cloze_revealed.contains(&cur) {
            self.cloze_revealed.insert(cur.clone());
            self.cloze_cursor = Some(cur);
            cx.notify();
            return;
        }
        // Current blank is already revealed -> jump to next unrevealed blank in reading order
        let start_pos = items.iter().position(|k| k == &cur).map_or(0, |p| (p + 1) % items.len());
        let next = (0..items.len())
            .map(|off| &items[(start_pos + off) % items.len()])
            .find(|k| !self.cloze_revealed.contains(*k))
            .cloned()
            .unwrap_or_else(|| items[start_pos].clone());
        self.cloze_focus_item(next, cx);
    }

    fn cloze_nav(&mut self, delta: isize, cx: &mut Context<Self>) {
        let items = self.cloze_study_items();
        if items.is_empty() { return; }
        let cur_idx = self.cloze_cursor.as_ref()
            .and_then(|c| items.iter().position(|k| k == c))
            .unwrap_or(0);
        let len = items.len() as isize;
        let next_idx = ((cur_idx as isize + delta).rem_euclid(len)) as usize;
        self.cloze_focus_item(items[next_idx].clone(), cx);
    }

    fn cloze_toggle_active_weak(&mut self, cx: &mut Context<Self>) {
        let items = self.cloze_study_items();
        let target = self.cloze_cursor.clone().or_else(|| items.first().cloned());
        let Some((nid, idx)) = target else { return };
        self.editor.toggle_weak_cloze(&nid, idx);
        if self.cloze_weak_only && self.editor.map.weak_clozes.is_empty() {
            self.cloze_weak_only = false;
        }
        cx.emit(MindMapEvent::Changed);
        cx.notify();
    }

    fn toggle_cloze_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdowns();
        if self.present.is_some() { self.exit_present(cx); }
        if self.cloze_mode {
            self.cloze_mode = false;
            self.cloze_revealed.clear();
            self.cloze_cursor = None;
            self.cloze_weak_only = false;
        } else {
            if self.card_inline_editor.is_some() { self.commit_inline_card(window, cx); }
            if self.editing.is_some() { self.commit_edit(true, window, cx); }
            if self.note_editor.is_some() { self.commit_note(true, window, cx); }
            if self.link_editor.is_some() { self.commit_link(true, window, cx); }
            self.cloze_mode = true;
            self.cloze_revealed.clear();
            self.cloze_cursor = self.editor.map.inline_cloze_items().into_iter().next();
        }
        cx.notify();
    }

    fn toggle_inline_cloze(&mut self, id: &str, idx: usize, cx: &mut Context<Self>) {
        let key = (id.to_string(), idx);
        self.cloze_cursor = Some(key.clone());
        if !self.cloze_revealed.remove(&key) {
            self.cloze_revealed.insert(key);
        }
        cx.notify();
    }

    /// Reveal the next hidden inline cloze inside `id` (or re-hide all blanks in `id` once all are revealed).
    /// Returns false if `id` contains no inline clozes.
    fn step_node_inline_cloze(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let count = self.editor.map.find(id).map_or(0, MindNode::total_inline_cloze_count);
        if count == 0 { return false; }
        for i in 0..count {
            let key = (id.to_string(), i);
            if !self.cloze_revealed.contains(&key) {
                self.cloze_cursor = Some(key.clone());
                self.cloze_revealed.insert(key);
                cx.notify();
                return true;
            }
        }
        for i in 0..count {
            self.cloze_revealed.remove(&(id.to_string(), i));
        }
        self.cloze_cursor = Some((id.to_string(), 0));
        cx.notify();
        true
    }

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

    fn present_visible_set(&self) -> Option<HashSet<NodeId>> {
        let ps = self.present.as_ref()?;
        if !ps.progressive || ps.overview { return None; }
        let mut vis = HashSet::new();
        for sid in ps.slides.iter().take(ps.index + 1) {
            for anc in self.editor.map.ancestor_path(sid) {
                vis.insert(anc);
            }
            vis.insert(sid.clone());
        }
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
        self.style_open = false;
        self.help_open = false;
        self.minimap_open = false;
        self.cloze_mode = false;
        self.cloze_revealed.clear();

        let slides: Vec<NodeId> = self.editor.map.presentation_order()
            .into_iter()
            .filter(|id| !self.editor.map.hide_completed || self.layout.node(id).is_some())
            .collect();
        if slides.is_empty() { return; }
        let start_idx = slides.iter().position(|id| id == &self.editor.selected).unwrap_or(0);
        let target_id = slides[start_idx].clone();
        if self.editor.focus_node(&target_id) { self.relayout(); }
        self.present = Some(PresentState {
            slides,
            index: start_idx,
            overview: false,
            progressive: false,
            saved_pan: self.pan,
            saved_zoom: self.zoom,
        });
        self.frame_present_slide();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn exit_present(&mut self, cx: &mut Context<Self>) {
        if let Some(ps) = self.present.take() {
            self.animate_camera(ps.saved_pan, ps.saved_zoom);
            cx.notify();
        }
    }

    fn step_present(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next_idx = {
            let Some(ps) = &self.present else { return };
            if ps.slides.is_empty() { return; }
            (ps.index as isize + delta).clamp(0, (ps.slides.len() - 1) as isize) as usize
        };
        self.jump_present(next_idx, cx);
    }

    fn jump_present(&mut self, idx: usize, cx: &mut Context<Self>) {
        let target_id = {
            let Some(ps) = &mut self.present else { return };
            if idx >= ps.slides.len() { return; }
            ps.index = idx;
            ps.overview = false;
            ps.slides[idx].clone()
        };
        if self.editor.focus_node(&target_id) { self.relayout(); }
        self.frame_present_slide();
        cx.notify();
    }

    fn toggle_present_overview(&mut self, cx: &mut Context<Self>) {
        let Some(ps) = &mut self.present else { return };
        ps.overview = !ps.overview;
        self.frame_present_slide();
        cx.notify();
    }

    fn toggle_present_progressive(&mut self, cx: &mut Context<Self>) {
        let Some(ps) = &mut self.present else { return };
        ps.progressive = !ps.progressive;
        if ps.progressive { ps.overview = false; }
        self.frame_present_slide();
        cx.notify();
    }

    // ---------------------------------------------------------------- pointer & typing

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        if self.present.is_some() {
            if !m.platform && !m.control && !m.alt {
                match ev.keystroke.key.as_str() {
                    "o" => self.toggle_present_overview(cx),
                    "r" => self.toggle_present_progressive(cx),
                    "home" => self.jump_present(0, cx),
                    _ => {}
                }
            }
        } else if self.cloze_mode && !m.platform && !m.control && !m.alt {
            match ev.keystroke.key.as_str() {
                "r" => self.cloze_reset_session(cx),
                "m" => self.cloze_toggle_active_weak(cx),
                _ => {}
            }
        }
        // Direct text & IME input on a selected node is handled by `EntityInputHandler` below so
        // macOS IME compositions (e.g. Pinyin `wo -> 我`) never duplicate the first raw keystroke.
    }

    fn can_take_direct_input(&self) -> bool {
        self.present.is_none()
            && (!self.selection_cleared || self.table_sel.is_some())
            && !self.cloze_mode
            && self.editing.is_none()
            && self.card_inline_editor.is_none()
            && self.note_editor.is_none()
            && self.link_editor.is_none()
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
        if self.present.is_some() { return; }
        self.more_menu_open = false;
        self.more_submenu = None;
        self.context_menu = None;
        if self.card_inline_editor.is_some() { self.commit_inline_card(window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        self.camera_anim = None;
        self.right_pan = Some((self.pan, ev.position, false));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_right_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let was_drag = self.right_pan.take().is_some_and(|(_, _, dragged)| dragged);
        if was_drag {
            cx.notify();
            return;
        }
        if self.present.is_some() { return; }
        self.open_context_menu_at(ev.position, window, cx);
    }

    fn open_context_menu_at(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let pt = self.view().to_scene(position);
        let b = self.bounds.get();
        let local = [f32::from(position.x - b.origin.x), f32::from(position.y - b.origin.y)];
        let target = if !self.cloze_mode
            && let Some((n, r, c)) = self.layout.hit_table_cell(pt[0], pt[1])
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
        if self.card_inline_editor.is_some() { self.commit_inline_card(window, cx); }
        if self.editing.is_some() { self.commit_edit(true, window, cx); }
        if self.note_editor.is_some() { self.commit_note(true, window, cx); }
        if self.link_editor.is_some() { self.commit_link(true, window, cx); }
        window.focus(&self.focus, cx);

        if ev.button == MouseButton::Middle {
            self.pan_drag = Some((self.pan, ev.position));
            return;
        }
        if ev.button != MouseButton::Left { return; }
        self.camera_anim = None;

        let pt = self.view().to_scene(ev.position);
        // Presentation mode: clicking a visible node jumps directly to its slide; empty canvas pans
        if self.present.is_some() {
            let vis = self.present_visible_set();
            if let Some(n) = self.layout.hit_node(pt[0], pt[1])
                && vis.as_ref().is_none_or(|v| v.contains(&n.id))
            {
                let id = n.id.clone();
                if let Some(idx) = self.present.as_ref().and_then(|p| p.slides.iter().position(|s| s == &id)) {
                    self.jump_present(idx, cx);
                    return;
                }
            }
            if ev.click_count >= 2 {
                self.toggle_present_overview(cx);
                return;
            }
            self.pan_drag = Some((self.pan, ev.position));
            return;
        }
        // Inline Cloze Mode: clicking directly on a specific `{{...}}` blank toggles ONLY that blank!
        if self.cloze_mode && ev.click_count == 1 {
            let hit = self.cloze_hits.borrow().iter().rev().find(|(_, _, r)| {
                ev.position.x >= r.origin.x - px(3.)
                    && ev.position.x <= r.origin.x + r.size.width + px(3.)
                    && ev.position.y >= r.origin.y - px(3.)
                    && ev.position.y <= r.origin.y + r.size.height + px(3.)
            }).map(|(id, idx, _)| (id.clone(), *idx));
            if let Some((nid, cidx)) = hit {
                if !nid.starts_with("rel:") {
                    self.editor.select(&nid);
                }
                self.toggle_inline_cloze(&nid, cidx, cx);
                return;
            }
        }
        // Clickable tag pills & inline `#tag` capsules -> 1-click toggle tag filter!
        if !self.cloze_mode && ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift {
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
        // 1a0. MarginNote-style Card top-right `>` / `⌄` chevron hit -> fold/unfold card body
        if let Some(n) = self.layout.hit_card_toggle(pt[0], pt[1]) {
            let id = n.id.clone();
            self.editor.select(&id);
            if self.editor.toggle_card_collapsed(&id) {
                self.emit_changed(cx);
            }
            return;
        }
        // 1a0b. MarginNote-style Card top-right pen icon -> open native Markdown editor drawer
        if let Some(n) = self.layout.hit_card_edit(pt[0], pt[1]) {
            let id = n.id.clone();
            if self.editing.is_some() { self.commit_edit(true, window, cx); }
            if self.note_editor.is_some() { self.commit_note(true, window, cx); }
            if self.link_editor.is_some() { self.commit_link(true, window, cx); }
            self.close_dropdowns();
            self.editor.select(&id);
            if self.editor.map.find(&id).is_some_and(|nd| nd.card_collapsed)
                && self.editor.toggle_card_collapsed(&id)
            {
                self.emit_changed(cx);
            }
            cx.emit(MindMapEvent::EditCard(id));
            cx.notify();
            return;
        }
        // 1a0c. Node attachment pill click -> jump directly to linked file/note & optional page
        if !self.cloze_mode && ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift
            && let Some((n, pill)) = self.layout.hit_attachment(pt[0], pt[1])
        {
            let node_id = n.id.clone();
            let attachment_id = pill.attachment_id.clone();
            let page = pill.page;
            self.editor.select(&node_id);
            cx.emit(MindMapEvent::OpenAttachment { attachment_id, page });
            cx.notify();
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
        if !self.cloze_mode && ev.click_count == 1
            && let Some(n) = self.layout.hit_image(pt[0], pt[1])
        {
            let id = n.id.clone();
            self.editor.select(&id);
            self.lightbox_node = Some(id);
            cx.notify();
            return;
        }
        // 1a2b. Embedded table column border drag -> live resize column width
        if !self.cloze_mode && ev.click_count == 1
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
        if !self.cloze_mode
            && let Some((n, r, c)) = self.layout.hit_table_cell(pt[0], pt[1])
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
        if let Some(rel) = self.layout.hit_relationship(&self.editor.map, pt[0], pt[1]) {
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
        if let Some(n) = self.layout.hit_checkbox(pt[0], pt[1]) {
            let id = n.id.clone();
            if self.editor.toggle_todo_checked(&id) {
                self.emit_changed_preserving_view(cx);
            }
            return;
        }
        // 2a. Inline note subtitle click -> directly open Note editor popover
        if !self.cloze_mode && ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift
            && let Some(n) = self.layout.hit_note(pt[0], pt[1])
        {
            let id = n.id.clone();
            self.editor.select(&id);
            self.open_note(&id, window, cx);
            return;
        }
        // 2a1. Single-click directly on a Markdown task checkbox inside a Knowledge Card body -> toggle immediately
        if !self.cloze_mode && ev.click_count == 1 && !ev.modifiers.platform && !ev.modifiers.shift {
            let hit_card_todo = self.card_todo_hits.borrow().iter().rev().find(|(_, _, r)| {
                ev.position.x >= r.origin.x
                    && ev.position.x <= r.origin.x + r.size.width
                    && ev.position.y >= r.origin.y
                    && ev.position.y <= r.origin.y + r.size.height
            }).map(|(nid, ord, _)| (nid.clone(), *ord));
            if let Some((nid, ord)) = hit_card_todo {
                self.editor.select(&nid);
                if self.editor.toggle_card_body_todo(&nid, ord) {
                    self.emit_changed_preserving_view(cx);
                }
                return;
            }
        }
        // 2a2. MarginNote-style Card body double-click (or single-click on empty placeholder) -> inline edit body
        if !self.cloze_mode && !ev.modifiers.platform && !ev.modifiers.shift
            && let Some(n) = self.layout.hit_card_body(pt[0], pt[1])
            && (ev.click_count >= 2 || (ev.click_count == 1 && n.card_body_lines.is_empty() && n.image.is_none() && n.table.is_none()))
        {
            let id = n.id.clone();
            let clicked_line = {
                let hits = self.card_line_hits.borrow();
                hits.iter()
                    .filter(|(nid, _, _)| nid == &id)
                    .find(|(_, _, r)| ev.position.y >= r.origin.y - px(4.) && ev.position.y <= r.origin.y + r.size.height + px(4.))
                    .or_else(|| {
                        hits.iter()
                            .filter(|(nid, _, _)| nid == &id)
                            .min_by(|(_, _, a), (_, _, b)| {
                                let da = (f32::from(ev.position.y) - (f32::from(a.origin.y) + f32::from(a.size.height) * 0.5)).abs();
                                let db = (f32::from(ev.position.y) - (f32::from(b.origin.y) + f32::from(b.size.height) * 0.5)).abs();
                                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                            })
                    })
                    .map(|(_, li, _)| *li)
            };
            self.selection_cleared = false;
            self.editor.select(&id);
            self.begin_edit_card_body(&id, clicked_line, window, cx);
            return;
        }
        // 2b. Summary curly-brace endpoint handle -> drag to expand/shrink summarized child range!
        if !self.cloze_mode && ev.click_count == 1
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
        if !self.cloze_mode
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
                cx.emit(MindMapEvent::SelectionChanged(id.clone()));
            }
            if self.text_painter.is_some() {
                if already_in_multi { self.editor.select(&id); }
                self.begin_edit(&id, false, window, cx);
            } else if ev.click_count >= 2 {
                if already_in_multi { self.editor.select(&id); }
                self.begin_edit(&id, true, window, cx);
            } else if self.cloze_mode && self.step_node_inline_cloze(&id, cx) {
                return;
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
                if !movable_ids.is_empty() {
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
                    cx.emit(MindMapEvent::SelectionChanged(id.clone()));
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
            self.pan_drag = Some((self.pan, ev.position));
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
        if self.minimap_drag {
            self.pan_from_minimap(ev.position);
            cx.notify();
            return;
        }
        if let Some((orig_pan, start_pos, dragged)) = &mut self.right_pan {
            if ev.pressed_button != Some(MouseButton::Right) {
                self.right_pan = None;
                cx.notify();
                return;
            }
            let dx = f32::from(ev.position.x - start_pos.x);
            let dy = f32::from(ev.position.y - start_pos.y);
            if !*dragged && (dx * dx + dy * dy).sqrt() >= 5. {
                *dragged = true;
            }
            if *dragged {
                self.pan = [orig_pan[0] + dx, orig_pan[1] + dy];
                cx.notify();
            }
            return;
        }
        if let Some((orig_pan, start_pos)) = self.pan_drag {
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
        let next_sm_handle = (!self.cloze_mode && self.present.is_none())
            .then(|| self.layout.hit_summary_handle(pt[0], pt[1]).map(|(sm, is_s)| (sm.node_id.clone(), is_s, sm.vertical)))
            .flatten();
        let next_resize = !self.cloze_mode
            && self.present.is_none()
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

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.pan_drag = None;
        self.minimap_drag = false;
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
                cx.emit(MindMapEvent::SelectionChanged(drag.id.clone()));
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
        cx.notify();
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
        let show_painter = self.text_painter.is_some();
        let show_cloze = self.cloze_mode;
        let done_n = if self.editor.map.hide_completed { self.editor.map.completed_todo_count() } else { 0 };
        let show_hidden_done = self.editor.map.hide_completed && done_n > 0;
        let show_drill = self.drill_root.is_some();
        let show_filter = self.filter_open;
        if !show_painter && !show_cloze && !show_hidden_done && !show_drill && !show_filter {
            return None;
        }
        Some(
            div()
                .absolute()
                .top(px(12.))
                .left_0()
                .right_0()
                .px(px(64.))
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
                                Toggle::new("mm-tp-lock")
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
                .when(show_cloze, |d| {
                    let all_items = self.editor.map.inline_cloze_items();
                    let items = self.cloze_study_items();
                    let total = items.len();
                    let revealed_n = items.iter().filter(|k| self.cloze_revealed.contains(*k)).count();
                    let weak_count = all_items.iter().filter(|(nid, i)| self.editor.map.is_weak_cloze(nid, *i)).count();
                    let active_is_weak = self.cloze_cursor.as_ref().is_some_and(|(nid, i)| self.editor.map.is_weak_cloze(nid, *i));
                    let status = if all_items.is_empty() {
                        tr("卡片内框选文字点「挖空」(⌥⌘K) 或输入 {{关键词}}", "Select text in card → Cloze (⌥⌘K) or type {{word}}").to_string()
                    } else if self.cloze_weak_only {
                        format!("{} {revealed_n}/{total}", tr("薄弱复刷", "Weak review"))
                    } else {
                        format!("{} {revealed_n}/{total} {}", tr("已揭示", "Revealed"), tr("处挖空", "blanks"))
                    };
                    d.child(
                        Toolbar::new("mindmap-cloze-bar")
                            .child(
                                div()
                                    .px(px(8.))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(design::color::muted_foreground())
                                    .child(status),
                            )
                            .when(!all_items.is_empty(), |t| t
                                .child(ButtonGroupSeparator::new())
                                .child(
                                    Button::ghost("mm-clz-next")
                                        .sized(ButtonSize::Sm)
                                        .icon("chevron-right")
                                        .label(tr("下一处", "Next"))
                                        .tip(tr("空格揭示当前空白，再按空格跳下一处；←/→ 切换", "Space reveals & advances; ←/→ navigate"), Some("Space"))
                                        .on_click(cx.listener(|me, _, _, cx| me.cloze_space_step(cx))),
                                )
                                .child(
                                    Toggle::new("mm-clz-weak-mark")
                                        .label(if active_is_weak { tr("已标未掌握", "Marked weak") } else { tr("未掌握", "Weak") })
                                        .pressed(active_is_weak)
                                        .tip(tr("将当前空白标记/取消「未掌握」（薄弱点标红）", "Bookmark current blank as weak / mastered"), Some("M"))
                                        .on_click(cx.listener(|me, _, _, cx| me.cloze_toggle_active_weak(cx))),
                                )
                                .when(weak_count > 0, |t2| t2.child(
                                    Toggle::new("mm-clz-weak-only")
                                        .label(format!("{} ({weak_count})", tr("只练未掌握", "Weak only")))
                                        .pressed(self.cloze_weak_only)
                                        .tip(tr("仅遮盖未掌握空白，定向复刷薄弱考点", "Mask only weak blanks for targeted review"), None)
                                        .on_click(cx.listener(|me, _, _, cx| {
                                            me.cloze_weak_only = !me.cloze_weak_only;
                                            me.cloze_reset_session(cx);
                                        })),
                                ))
                                .child(
                                    Button::ghost("mm-clz-show-all")
                                        .sized(ButtonSize::Sm)
                                        .icon("eye-open")
                                        .label(tr("全显", "Reveal all"))
                                        .on_click(cx.listener(|me, _, _, cx| {
                                            me.cloze_revealed = me.editor.map.inline_cloze_items().into_iter().collect();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::ghost("mm-clz-reset")
                                        .sized(ButtonSize::Sm)
                                        .icon("restore")
                                        .label(tr("重置", "Reset"))
                                        .tip(tr("重新遮盖本轮空白", "Hide blanks again"), Some("R"))
                                        .on_click(cx.listener(|me, _, _, cx| me.cloze_reset_session(cx))),
                                ))
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Button::ghost("mm-clz-exit")
                                    .sized(ButtonSize::Sm)
                                    .icon("x")
                                    .tip(tr("退出挖空模式", "Exit cloze mode"), Some("Esc"))
                                    .on_click(cx.listener(|me, _, window, cx| me.toggle_cloze_mode(window, cx))),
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
                                    .tip(tr("显示已完成的待办节点", "Show completed todos"), Some("⇧⌘H"))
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
                                Toggle::new(("mm-flt-p", p as usize)).label(lbl).pressed(on)
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        me.filter.priority = if on { None } else { Some(p) };
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    }))
                            }))
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Toggle::new("mm-flt-todo-open").label(tr("未完成", "Open")).pressed(self.filter.todo == Some(false))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.filter.todo = if me.filter.todo == Some(false) { None } else { Some(false) };
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Toggle::new("mm-flt-todo-done").label(tr("已完成", "Done")).pressed(self.filter.todo == Some(true))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.filter.todo = if me.filter.todo == Some(true) { None } else { Some(true) };
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Toggle::new("mm-flt-cloze").label(tr("含挖空", "Cloze")).pressed(self.filter.only_cloze)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.filter.only_cloze = !me.filter.only_cloze;
                                        me.reveal_filter_matches();
                                        cx.notify();
                                    })),
                            )
                            .when(!tags.is_empty(), |t| t
                                .child(ButtonGroupSeparator::new())
                                .children(tags.into_iter().take(6).enumerate().map(|(i, tag)| {
                                    let on = self.filter.tag.as_deref() == Some(tag.as_str());
                                    let tc = tag.clone();
                                    Toggle::new(("mm-flt-tag", i)).label(tag).pressed(on)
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
        let b = self.bounds.get();
        let canvas_w = f32::from(b.size.width);
        let canvas_h = f32::from(b.size.height);
        let rail_h = 194.0f32;
        let rail_top = if canvas_h > 1. { ((canvas_h - rail_h) * 0.5).max(16.) } else { 180. };
        let can_undo = self.editor.can_undo();
        let can_redo = self.editor.can_redo();
        let find_active = self.search.is_some() || self.filter_open || self.filter.is_active();
        let more_active = self.more_menu_open
            || self.focus_mode
            || self.editor.map.show_notes
            || self.editor.map.hide_completed
            || self.editor.map.image_display != ImageDisplayMode::Normal;

        let more_popover = self.more_menu_open.then(|| {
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
            let view_sub = Popover::new("mm-more-view-sub")
                .menu()
                .submenu()
                .w(px(design::menu_w::MD))
                .child(MenuItem::new("vw-notes").icon("sticky-note").label(tr("节点下内联显示备注", "Show notes inline")).shortcut("⌥⌘N").selected(show_notes)
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.close_dropdowns();
                        if me.editor.toggle_show_notes() { me.emit_changed(cx); }
                    })))
                .child(MenuItem::new("vw-hide-done").icon("todo-check").label(hide_lbl).shortcut("⇧⌘H").selected(hide_done)
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.close_dropdowns();
                        if me.editor.toggle_hide_completed() { me.emit_changed(cx); }
                    })))
                .child(MenuSeparator::new())
                .child(MenuItem::new("vw-img-n").icon("frame").label(tr("图片：完整显示", "Images: Full")).selected(img_mode == ImageDisplayMode::Normal)
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.close_dropdowns();
                        if me.editor.set_image_display(ImageDisplayMode::Normal) { me.emit_changed(cx); }
                    })))
                .child(MenuItem::new("vw-img-c").icon("frame").label(tr("图片：极简缩略图", "Images: Compact")).selected(img_mode == ImageDisplayMode::Compact)
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.close_dropdowns();
                        if me.editor.set_image_display(ImageDisplayMode::Compact) { me.emit_changed(cx); }
                    })))
                .child(MenuItem::new("vw-img-h").icon("eye").label(tr("图片：折叠为徽章", "Images: Badge only")).selected(img_mode == ImageDisplayMode::Hidden)
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.close_dropdowns();
                        if me.editor.set_image_display(ImageDisplayMode::Hidden) { me.emit_changed(cx); }
                    })))
                .child(MenuSeparator::new())
                .child(MenuItem::new("vw-d1").icon("list").label(tr("展开到第 1 层", "Level 1")).shortcut("⌥1")
                    .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(1, cx))))
                .child(MenuItem::new("vw-d2").icon("list").label(tr("展开到第 2 层", "Level 2")).shortcut("⌥2")
                    .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(2, cx))))
                .child(MenuItem::new("vw-d3").icon("list").label(tr("展开到第 3 层", "Level 3")).shortcut("⌥3")
                    .on_click(cx.listener(|me, _, _, cx| me.do_expand_to_depth(3, cx))))
                .child(MenuItem::new("vw-dall").icon("expand").label(tr("全部展开", "Expand all")).shortcut("⌥0")
                    .on_click(cx.listener(|me, _, _, cx| {
                        me.close_dropdowns();
                        if me.editor.expand_all() { me.emit_changed(cx); me.fit_to_view(); cx.notify(); }
                    })));

            let io_sub = Popover::new("mm-more-io-sub")
                .menu()
                .submenu()
                .w(px(design::menu_w::MD))
                .child(MenuItem::new("io-import").icon("import").label(tr("导入 XMind / OPML / FreeMind…", "Import XMind / OPML / .mm…"))
                    .on_click(cx.listener(|me, _, _, cx| me.do_import_file(cx))))
                .child(MenuSeparator::new())
                .child(MenuItem::new("io-png").icon("export").label(tr("导出为 PNG 图片…", "Export PNG…"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_export_png(cx); })))
                .child(MenuItem::new("io-png-tr").icon("export").label(tr("导出透明背景 PNG…", "Export Transparent PNG…"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_export_png_transparent(cx); })))
                .child(MenuItem::new("io-svg").icon("export").label(tr("导出为 SVG 文件…", "Export SVG…"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_export_svg(cx); })))
                .child(MenuItem::new("io-md").icon("file-text").label(tr("导出为 Markdown (.md)…", "Export Markdown…"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_export_markdown(cx); })))
                .child(MenuItem::new("io-xmind").icon("export").label(tr("导出为 XMind (.xmind)…", "Export XMind…"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_export_xmind(cx); })))
                .child(MenuItem::new("io-opml").icon("export").label(tr("导出为 OPML (.opml)…", "Export OPML…"))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.do_export_opml(cx); })))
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
                .child(MenuItem::new("mm-m-filter").icon("view-list").label(tr("筛选节点", "Filter nodes")).shortcut("⌥⌘L").selected(self.filter_open || self.filter.is_active())
                    .on_hover(close_sub(cx))
                    .on_click(cx.listener(|me, _, _, cx| { me.close_dropdowns(); me.filter_open = !me.filter_open; cx.notify(); })))
                .child(MenuSeparator::new())
                .child(
                    MenuItem::new("mm-m-view").icon("view-settings").label(tr("视图显示", "Display")).submenu(true).open(sub == Some(MoreSubmenu::View))
                        .on_hover(open_sub(MoreSubmenu::View, cx))
                        .on_click(keep_sub_open(MoreSubmenu::View, cx)),
                )
                .child(
                    MenuItem::new("mm-m-io").icon("export").label(tr("导入 / 导出", "Import / Export")).submenu(true).open(sub == Some(MoreSubmenu::Io))
                        .on_hover(open_sub(MoreSubmenu::Io, cx))
                        .on_click(keep_sub_open(MoreSubmenu::Io, cx)),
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
            let base_y = 3. * row_h + design::menu::SEP_H;
            let sub_el = match sub {
                Some(MoreSubmenu::View) => Some((base_y, view_sub.into_any_element())),
                Some(MoreSubmenu::Io) => Some((base_y + row_h, io_sub.into_any_element())),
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
                .with_priority(1)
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
                    .with_priority(2)
                    .into_any_element(),
                );
            }
            overlays
        });

        let rail_sep = || div().w(px(18.)).h(px(1.)).my(px(2.)).bg(design::color::border());

        div()
            .id("mindmap-right-rail")
            .absolute()
            .right(px(14.))
            .top(px(rail_top))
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
            // ── Group 1: Views & Modes (大纲模式 · 挖空背诵)
            .child(
                Button::ghost("mm-outline")
                    .sized(ButtonSize::Sm)
                    .icon("outline")
                    .tip(tr("切换大纲模式", "Outline mode"), Some("⇧⌘M"))
                    .on_click(cx.listener(|me, _, window, cx| {
                        me.close_dropdowns();
                        me.finish_pending(window, cx);
                        cx.emit(MindMapEvent::SwitchToOutline);
                    })),
            )
            .child(
                Toggle::new("mm-cloze")
                    .icon("cloze-mode")
                    .pressed(self.cloze_mode)
                    .tip(tr("挖空背诵模式", "Cloze study mode"), Some("⇧⌘C"))
                    .on_click(cx.listener(|me, _, window, cx| {
                        me.close_dropdowns();
                        me.toggle_cloze_mode(window, cx);
                    })),
            )
            .child(rail_sep())
            // ── Group 2: Design & Style (样式与画布：当前节点 / 画布与布局)
            .child(
                Toggle::new("mm-style")
                    .icon("palette")
                    .pressed(self.style_open)
                    .tip(tr("样式与画布（当前节点 / 画布与布局）", "Style & Canvas (Node / Canvas)"), None)
                    .on_click(cx.listener(|me, _, window, cx| {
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
            .children(more_popover.into_iter().flatten())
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
                    .with_priority(2),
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
                let is_card_node = node.is_some_and(|n| n.shape == Some(NodeShape::Card));
                let card_folded = node.is_some_and(|n| n.card_collapsed);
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
                    .child(MenuItem::new("ctx-todo").icon("list-todo").label(tr("切换待办复选框", "Toggle checkbox")).shortcut("⇧⌘T")
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; me.do_cycle_todo(&id_todo, cx); })))
                    .child(MenuItem::new("ctx-note").icon("sticky-note").label(tr("编辑备注", "Edit note")).shortcut("⇧⌘N")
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
                    let all_cards = sel_ids.iter().all(|nid| self.editor.map.find(nid).is_some_and(|n| n.shape == Some(NodeShape::Card)));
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
                    let header_lbl: SharedString = if crate::settings::lang() == crate::settings::Lang::Zh {
                        format!("已选 {sel_count} 个节点").into()
                    } else {
                        format!("{sel_count} nodes selected").into()
                    };
                    let del_lbl: SharedString = format!("{} ({deletable_count})", tr("删除选中节点", "Delete selected")).into();
                    let id_batch_todo = id.clone();
                    Popover::new("mindmap-ctx")
                        .menu()
                        .w(px(design::menu_w::MD))
                        .child(MenuLabel::new(header_lbl))
                        .when(can_group_parent, |p| {
                            p.child(MenuItem::new("ctx-group-parent").icon("indent-decrease").label(tr("插入共同父节点", "Group under parent")).shortcut("⇧Tab")
                                .on_hover(close_sub(cx))
                                .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_insert_parent(window, cx); })))
                        })
                        .child(MenuItem::new("ctx-add-summary").icon("braces").label(summary_label).shortcut("⌘]")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_add_summary(window, cx); })))
                        .child(MenuItem::new("ctx-merge-cards").icon("sticky-note").label(tr("合并选中项为知识卡片", "Merge selected into card"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(|me, _, _, cx| {
                                me.context_menu = None;
                                me.do_merge_selected_cards(cx);
                            })))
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
                        .child(MenuItem::new("ctx-batch-todo").icon("list-todo").label(tr("批量切换待办", "Toggle checkboxes")).shortcut("⇧⌘T")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                me.do_cycle_todo(&id_batch_todo, cx);
                            })))
                        .when(can_node_num, |p| {
                            p.child(MenuItem::new("ctx-batch-cloze").icon("cloze").label(tr("批量切换挖空", "Toggle cloze"))
                                .on_hover(close_sub(cx))
                                .on_click(cx.listener(|me, _, _, cx| {
                                    me.context_menu = None;
                                    if me.editor.toggle_selected_cloze() {
                                        me.emit_changed(cx);
                                    }
                                })))
                        })
                        .child(MenuSeparator::new())
                        .child(MenuItem::new("ctx-batch-card").icon("file-text")
                            .label(if all_cards { tr("批量转为普通节点", "Convert all to topics") } else { tr("批量转为知识卡片", "Convert all to cards") })
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                let next = if all_cards { None } else { Some(NodeShape::Card) };
                                if me.editor.set_selected_shape(next) {
                                    me.emit_changed_preserving_view(cx);
                                }
                            })))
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
                    .when(can_summarize, |p| p.child(MenuItem::new("ctx-add-summary").icon("braces").label(summary_label).shortcut("⌘]")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, window, cx| { me.context_menu = None; me.do_add_summary(window, cx); }))))
                    .child(MenuItem::new("ctx-edit").icon("pen-line").label(tr("编辑文字", "Edit text")).shortcut("Space")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.begin_edit(&id_edit, true, window, cx); })))
                    .child({
                        let id_card = id.clone();
                        MenuItem::new("ctx-toggle-card").icon("sticky-note")
                            .label(if is_card_node { tr("转为普通节点", "Convert to topic") } else { tr("转为知识卡片并编辑正文", "Convert to study card & edit") })
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.context_menu = None;
                                if me.editor.toggle_card_shape(&id_card) {
                                    me.emit_changed(cx);
                                    if !is_card_node {
                                        me.begin_edit_card_body(&id_card, None, window, cx);
                                    }
                                }
                            }))
                    })
                    .when(is_card_node, |p| {
                        let id_cf = id.clone();
                        let id_cb = id.clone();
                        let id_md = id.clone();
                        let id_ex = id.clone();
                        p.child(MenuItem::new("ctx-card-md-drawer").icon("doc-md").label(tr("用 Markdown 编辑器精编", "Edit in Markdown drawer"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                me.editor.select(&id_md);
                                if me.editor.map.find(&id_md).is_some_and(|nd| nd.card_collapsed)
                                    && me.editor.toggle_card_collapsed(&id_md)
                                {
                                    me.emit_changed(cx);
                                }
                                cx.emit(MindMapEvent::EditCard(id_md.clone()));
                                cx.notify();
                            })))
                        .child(MenuItem::new("ctx-card-body").icon("pen-line").label(tr("快速内联编辑正文", "Quick inline edit body"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, window, cx| { me.context_menu = None; me.begin_edit_card_body(&id_cb, None, window, cx); })))
                        .child(MenuItem::new("ctx-card-extract-doc").icon("file-text").label(tr("拆分为库内独立文档 (.xml)", "Extract to library doc (.xml)"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                me.editor.select(&id_ex);
                                cx.emit(MindMapEvent::ExtractCardToDoc(id_ex.clone()));
                                cx.notify();
                            })))
                        .child(MenuItem::new("ctx-card-fold").icon("expand")
                            .label(if card_folded { tr("展开卡片正文", "Expand card body") } else { tr("收起卡片正文", "Collapse card body") })
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                if me.editor.toggle_card_collapsed(&id_cf) { me.emit_changed(cx); }
                            })))
                    })
                    .child(MenuSeparator::new())
                    .when(has_children, |p| p.child(MenuItem::new("ctx-fold").icon("expand")
                        .label(if collapsed { tr("展开分支", "Expand branch") } else { tr("折叠分支", "Collapse branch") })
                        .shortcut("⌘.")
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(move |me, _, _, cx| { me.context_menu = None; me.do_toggle_collapse(&id_fold, cx); }))))
                    .when(!is_root && self.drill_root.as_deref() != Some(id.as_str()), |p| {
                        let id_dr = id.clone();
                        p.child(MenuItem::new("ctx-drill").icon("eye").label(tr("下钻聚焦此分支", "Drill down")).shortcut("⌘D")
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| me.do_drill_down(&id_dr, cx))))
                    })
                    .child(MenuItem::new("ctx-attach").icon("ft-attach").label(tr("关联附件 / 库内笔记", "Link attachment / note"))
                        .on_hover(close_sub(cx))
                        .on_click(cx.listener(|me, _, _, cx| {
                            me.context_menu = None;
                            cx.emit(MindMapEvent::ToggleAttachments);
                        })))
                    .when(node.is_some_and(|n| !n.attachments.is_empty()), |p| {
                        let refs: Vec<(String, Option<u32>, String)> = node.map(|n| {
                            n.attachments.iter().filter_map(|r| {
                                let att = self.editor.map.attachment(&r.attachment_id)?;
                                let lbl = match r.page {
                                    Some(pg) => format!("{} · P.{pg}", att.name),
                                    None => att.name.clone(),
                                };
                                Some((r.attachment_id.clone(), r.page, lbl))
                            }).collect()
                        }).unwrap_or_default();
                        let id_un = id.clone();
                        let mut p2 = p;
                        for (idx, (aid, pg, lbl)) in refs.into_iter().take(3).enumerate() {
                            let aid_open = aid.clone();
                            let aid_un = aid.clone();
                            let nid_un = id_un.clone();
                            p2 = p2
                                .child(MenuItem::new(("ctx-att-open", idx)).icon("eye").label(format!("{} {lbl}", tr("查看", "Open")))
                                    .on_hover(close_sub(cx))
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        me.context_menu = None;
                                        cx.emit(MindMapEvent::OpenAttachment { attachment_id: aid_open.clone(), page: pg });
                                    })))
                                .child(MenuItem::new(("ctx-att-un", idx)).icon("x").label(format!("{} {lbl}", tr("解绑", "Unlink")))
                                    .on_hover(close_sub(cx))
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        me.context_menu = None;
                                        if me.editor.unlink_node_attachment(&nid_un, &aid_un, pg) {
                                            me.emit_changed(cx);
                                        }
                                    })));
                        }
                        p2
                    })
                    .child({
                        let id_png = id.clone();
                        MenuItem::new("ctx-export-sub-png").icon("export").label(tr("仅导出此分支 / 卡片为 PNG", "Export branch / card as PNG"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                me.do_export_subtree_png(&id_png, cx);
                            }))
                    })
                    .child({
                        let id_svg = id.clone();
                        MenuItem::new("ctx-export-sub-svg").icon("export").label(tr("仅导出此分支 / 卡片为 SVG", "Export branch / card as SVG"))
                            .on_hover(close_sub(cx))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                me.context_menu = None;
                                me.do_export_subtree_svg(&id_svg, cx);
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
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_export_png(cx); })))
                    .child(MenuItem::new("ctx-export-png-tr").icon("export").label(tr("透明背景 PNG…", "Transparent PNG…"))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_export_png_transparent(cx); })))
                    .child(MenuItem::new("ctx-export-svg").icon("export").label(tr("SVG 矢量图…", "SVG vector…"))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_export_svg(cx); })))
                    .child(MenuItem::new("ctx-export-md").icon("file-text").label(tr("Markdown (.md)…", "Markdown (.md)…"))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_export_markdown(cx); })))
                    .child(MenuItem::new("ctx-export-xmind").icon("export").label(tr("XMind (.xmind)…", "XMind (.xmind)…"))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_export_xmind(cx); })))
                    .child(MenuItem::new("ctx-export-opml").icon("export").label(tr("OPML (.opml)…", "OPML (.opml)…"))
                        .on_click(cx.listener(|me, _, _, cx| { me.context_menu = None; me.do_export_opml(cx); })))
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
                        .on_click(cx.listener(|me, _, _, cx| me.do_import_file(cx))))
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
            .with_priority(1)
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

    fn render_style_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.style_open { return None; }
        let layout = self.editor.map.layout;
        let theme = self.editor.map.theme;
        let edge = self.editor.map.edge_style;
        let numbering = self.editor.map.numbering;
        let canvas_bg = self.editor.map.canvas_bg;
        let grid_style = self.editor.map.grid_style;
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
        let cur_tags: Vec<String> = sel.map(|n| n.tags.clone()).unwrap_or_default();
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

        let section = |title: &str| {
            div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(design::color::muted_foreground()).child(title.to_string())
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
        let numberings = [
            (NumberingKind::None, tr("无", "None")),
            (NumberingKind::Number, "1."),
            (NumberingKind::Decimal, "1.1"),
            (NumberingKind::LowerAlpha, "a."),
            (NumberingKind::Alpha, "A."),
            (NumberingKind::Chinese, "一."),
        ];
        let branch_nums: [(Option<NumberingKind>, &'static str); 7] = [
            (None, tr("继承", "Inherit")),
            (Some(NumberingKind::None), tr("关闭", "Off")),
            (Some(NumberingKind::Number), "1."),
            (Some(NumberingKind::Decimal), "1.1"),
            (Some(NumberingKind::LowerAlpha), "a."),
            (Some(NumberingKind::Alpha), "A."),
            (Some(NumberingKind::Chinese), "一."),
        ];
        let bgs = [
            (CanvasBg::Default, tr("纯净", "Default")),
            (CanvasBg::Warm, tr("米黄", "Warm")),
            (CanvasBg::Gray, tr("浅灰", "Gray")),
        ];
        let grids = [
            (GridStyle::Dots, tr("点阵", "Dots")),
            (GridStyle::Grid, tr("方格", "Grid")),
            (GridStyle::None, tr("无网格", "None")),
        ];
        let shapes = [
            (NodeShape::Rounded, tr("圆角", "Rounded")),
            (NodeShape::Card, tr("卡片", "Card")),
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
        let preset_tags = ["P0", "P1", "重要", "待确认"];
        let custom_tags: Vec<String> = cur_tags.iter().filter(|t| !preset_tags.contains(&t.as_str())).cloned().collect();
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
        let tab_btn = |id: &'static str, lbl: String, tab: StyleTab| {
            let on = active_tab == tab;
            div()
                .id(id)
                .flex_1()
                .h(px(26.))
                .rounded(px(design::R - 2.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                .text_color(if on { design::color::foreground() } else { design::color::muted_foreground() })
                .when(on, |d| d.bg(design::color::background()).shadow(design::shadow::xs()))
                .when(!on, |d| d.hover(|s| s.text_color(design::color::foreground())))
                .on_click(cx.listener(move |me, _, _, cx| {
                    if me.style_tab != tab {
                        me.style_tab = tab;
                        cx.notify();
                    }
                }))
                .child(lbl)
        };

        let body: AnyElement = match active_tab {
            StyleTab::Node if self.selection_cleared => div()
                .id("mindmap-style-body-empty")
                .w_full()
                .px(px(16.))
                .py(px(36.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(design::color::muted_foreground())
                .child(tr("当前未选中节点", "No node selected"))
                .child(div().text_size(px(11.)).child(tr("点击画布中的任意节点即可调整其样式", "Click any node on the canvas to style it")))
                .into_any_element(),
            StyleTab::Node => div()
                .id("mindmap-style-body-node")
                .w_full()
                .max_h(px(536.))
                .overflow_y_scroll()
                .p(px(14.))
                .pt(px(10.))
                .flex()
                .flex_col()
                .gap(px(11.))
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("形状与排版", "Shape & Typography")))
                        .child(
                            div().flex().flex_wrap().items_center().gap(px(4.))
                                .children(shapes.into_iter().enumerate().map(|(i, (sh, lbl))| {
                                    Toggle::new(("mm-sh", i)).label(lbl).pressed(cur_shape == sh)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_selected_shape(Some(sh)) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .child(Toggle::new("mm-bold").icon("bold").pressed(cur_bold)
                                    .tip(tr("加粗", "Bold"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.toggle_selected_bold() { me.emit_changed_preserving_view(cx); }
                                    })))
                                .child(Toggle::new("mm-italic").icon("italic").pressed(cur_italic)
                                    .tip(tr("斜体", "Italic"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.toggle_selected_italic() { me.emit_changed_preserving_view(cx); }
                                    })))
                                .child(Toggle::new("mm-strike").icon("strikethrough").pressed(cur_strike)
                                    .tip(tr("删除线", "Strikethrough"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.toggle_selected_strikethrough() { me.emit_changed_preserving_view(cx); }
                                    })))
                                .children(fsizes.into_iter().enumerate().map(|(i, (fs, lbl))| {
                                    Toggle::new(("mm-fs", i)).label(lbl).pressed(cur_fsize == fs)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_selected_font_size(Some(fs)) { me.emit_changed_preserving_view(cx); }
                                        }))
                                })),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("节点最大宽度（可拖右边缘调整）", "Max Width (or drag right edge)")))
                        .child(
                            div().flex().items_center().gap(px(6.))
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
                                    div()
                                        .min_w(px(72.))
                                        .text_center()
                                        .text_size(px(11.5))
                                        .text_color(if cur_node_w.is_some() { design::color::foreground() } else { design::color::muted_foreground() })
                                        .child(if let Some(w) = cur_node_w { format!("{w}px") } else { format!("{} ({map_def_w}px)", tr("跟随", "Auto")) }),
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
                                )
                                .when(cur_node_w.is_some(), |d| {
                                    d.child(
                                        Button::ghost("mm-nw-reset")
                                            .sized(ButtonSize::Sm)
                                            .icon("restore")
                                            .label(tr("恢复默认", "Reset"))
                                            .on_click(cx.listener(|me, _, _, cx| {
                                                if me.editor.set_selected_max_width(None) {
                                                    me.emit_changed_preserving_view(cx);
                                                }
                                            })),
                                    )
                                }),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("边框 / 主题色", "Border / Accent Color")))
                        .child(
                            div().flex().items_center().gap(px(6.))
                                .children(swatches.into_iter().enumerate().map(|(i, (hex, val))| {
                                    let active = cur_color.as_deref() == Some(hex);
                                    let id_c = sel_id.clone();
                                    div()
                                        .id(("mm-sw", i))
                                        .size(px(20.))
                                        .rounded_full()
                                        .bg(rgb(val))
                                        .border_2()
                                        .border_color(if active { design::color::foreground() } else { transparent_black() })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let changed = if me.editor.has_multi_selection() {
                                                me.editor.set_selected_color(Some(hex.to_string()))
                                            } else {
                                                me.editor.set_node_color(&id_c, Some(hex.to_string()))
                                            };
                                            if changed { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .child({
                                    let id_reset = sel_id.clone();
                                    Button::ghost("mm-sw-clear").sized(ButtonSize::Sm).label(tr("默认", "Reset"))
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let changed = if me.editor.has_multi_selection() {
                                                me.editor.set_selected_color(None)
                                            } else {
                                                me.editor.set_node_color(&id_reset, None)
                                            };
                                            if changed { me.emit_changed_preserving_view(cx); }
                                        }))
                                }),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("填充背景色", "Fill Color")))
                        .child(
                            div().flex().items_center().gap(px(6.))
                                .children(fill_swatches.into_iter().enumerate().map(|(i, (hex, val))| {
                                    let active = cur_fill.as_deref() == Some(hex);
                                    let sw_bg = render::resolve_fill_color(hex).unwrap_or_else(|| rgb(val).into());
                                    div()
                                        .id(("mm-fl", i))
                                        .size(px(20.))
                                        .rounded_full()
                                        .bg(sw_bg)
                                        .border_2()
                                        .border_color(if active { design::color::foreground() } else { design::color::border() })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_selected_fill_color(Some(hex.to_string())) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .child(Button::ghost("mm-fl-clear").sized(ButtonSize::Sm).label(tr("默认", "Reset"))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.set_selected_fill_color(None) { me.emit_changed_preserving_view(cx); }
                                    }))),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("文字颜色", "Text Color")))
                        .child(
                            div().flex().items_center().gap(px(6.))
                                .children(text_swatches.into_iter().enumerate().map(|(i, (hex, val))| {
                                    let active = cur_text.as_deref() == Some(hex);
                                    let sw_fg = render::resolve_text_color(hex).unwrap_or_else(|| rgb(val).into());
                                    div()
                                        .id(("mm-tc", i))
                                        .size(px(20.))
                                        .rounded_full()
                                        .bg(sw_fg)
                                        .border_2()
                                        .border_color(if active { design::color::foreground() } else { design::color::border() })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            if me.editor.set_selected_text_color(Some(hex.to_string())) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .child(Button::ghost("mm-tc-clear").sized(ButtonSize::Sm).label(tr("默认", "Reset"))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.set_selected_text_color(None) { me.emit_changed_preserving_view(cx); }
                                    }))),
                        ),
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
                                Some(p) => format!("{} ({p})", tr("继续编号", "Continue")),
                                None => tr("继续编号", "Continue").to_string(),
                            }
                        };
                        let res_lbl = if sel_count >= 2 {
                            tr("从头编号", "Restart").to_string()
                        } else {
                            match self.editor.map.preview_node_number(&sel_id, NodeNumberingMode::Restart) {
                                Some(p) => format!("{} ({p})", tr("从头编号", "Restart")),
                                None => tr("从头编号", "Restart").to_string(),
                            }
                        };
                        let sec_lbl = if sel_count >= 2 {
                            format!("{} ({num_eligible})", tr("批量编号", "Batch Numbering"))
                        } else {
                            tr("当前节点序号", "Node Numbering").to_string()
                        };
                        let node_num_fmts: [(NumberingKind, &'static str); 5] = [
                            (NumberingKind::Number, "1."),
                            (NumberingKind::Decimal, "1.1"),
                            (NumberingKind::LowerAlpha, "a."),
                            (NumberingKind::Alpha, "A."),
                            (NumberingKind::Chinese, "一."),
                        ];
                        d.child(
                            div().flex().flex_col().gap(px(5.))
                                .child(section(&sec_lbl))
                                .child(
                                    div().flex().flex_wrap().gap(px(4.))
                                        .children(node_num_fmts.into_iter().enumerate().map(|(i, (nk, lbl))| {
                                            Toggle::new(("mm-nnum-fmt", i))
                                                .label(lbl)
                                                .pressed(sel_count == 1 && has_num && cur_eff_kind == nk)
                                                .on_click(cx.listener(move |me, _, _, cx| {
                                                    if me.editor.set_selected_numbering(nk) {
                                                        me.emit_changed_preserving_view(cx);
                                                    }
                                                }))
                                        }))
                                        .child(
                                            Toggle::new("mm-nnum-off")
                                                .label(tr("无序号", "Off"))
                                                .pressed(sel_count == 1 && !has_num)
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.editor.set_selected_numbering(NumberingKind::None) {
                                                        me.emit_changed_preserving_view(cx);
                                                    }
                                                })),
                                        ),
                                )
                                .child(
                                    div().flex().flex_wrap().gap(px(4.))
                                        .child(
                                            Toggle::new("mm-nnum-cont")
                                                .label(cont_lbl)
                                                .pressed(sel_count == 1 && has_num && cur_mode == NodeNumberingMode::Auto)
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.editor.set_selected_numbering_mode(NodeNumberingMode::Auto) {
                                                        me.emit_changed_preserving_view(cx);
                                                    }
                                                })),
                                        )
                                        .child(
                                            Toggle::new("mm-nnum-res")
                                                .label(res_lbl)
                                                .pressed(sel_count == 1 && has_num && cur_mode == NodeNumberingMode::Restart)
                                                .on_click(cx.listener(|me, _, _, cx| {
                                                    if me.editor.set_selected_numbering_mode(NodeNumberingMode::Restart) {
                                                        me.emit_changed_preserving_view(cx);
                                                    }
                                                })),
                                        ),
                                ),
                        )
                    },
                )
                .when(has_children, |d| d.child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("当前分支独立编号", "Branch Numbering")))
                        .child(div().flex().flex_wrap().gap(px(4.)).children(branch_nums.into_iter().enumerate().map(|(i, (nk, lbl))| {
                            let b_id = id_bn.clone();
                            Toggle::new(("mm-bnum", i)).label(lbl).pressed(cur_branch_num == nk)
                                .on_click(cx.listener(move |me, _, _, cx| { if me.editor.set_branch_numbering(&b_id, nk) { me.emit_changed_preserving_view(cx); } }))
                        }))),
                ))
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("优先级与图标", "Priority & Icon")))
                        .child(
                            div().flex().flex_wrap().items_center().gap(px(4.))
                                .children([(1u8, "P1"), (2u8, "P2"), (3u8, "P3")].into_iter().map(|(p, lbl)| {
                                    let active = cur_priority == Some(p);
                                    Toggle::new(("mm-prio", p as usize)).label(lbl).pressed(active)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let next = if active { None } else { Some(p) };
                                            if me.editor.set_selected_priority(next) { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .child(Button::ghost("mm-prio-clear").sized(ButtonSize::Sm).icon("x")
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        if me.editor.set_selected_priority(None) { me.emit_changed_preserving_view(cx); }
                                    }))),
                        )
                        .child(
                            div().flex().flex_wrap().items_center().gap(px(3.))
                                .children(preset_icons.into_iter().enumerate().map(|(i, ic)| {
                                    let active = cur_icon.as_deref() == Some(ic);
                                    let id_i = sel_id.clone();
                                    Toggle::new(("mm-ic", i)).label(ic).pressed(active)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let next = if active { None } else { Some(ic.to_string()) };
                                            let changed = if me.editor.has_multi_selection() {
                                                me.editor.set_selected_icon(next)
                                            } else {
                                                me.editor.set_node_icon(&id_i, next)
                                            };
                                            if changed { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .child({
                                    let id_clear = sel_id.clone();
                                    Button::ghost("mm-ic-clear").sized(ButtonSize::Sm).icon("x")
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let changed = if me.editor.has_multi_selection() {
                                                me.editor.set_selected_icon(None)
                                            } else {
                                                me.editor.set_node_icon(&id_clear, None)
                                            };
                                            if changed { me.emit_changed_preserving_view(cx); }
                                        }))
                                }),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("节点标签", "Tags")))
                        .child(
                            div().flex().flex_wrap().gap(px(4.))
                                .children(preset_tags.into_iter().enumerate().map(|(i, tag)| {
                                    let active = cur_tags.iter().any(|t| t == tag);
                                    let id_t = sel_id.clone();
                                    Toggle::new(("mm-tag", i)).label(tag).pressed(active)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let changed = if me.editor.has_multi_selection() {
                                                me.editor.toggle_selected_tag(tag)
                                            } else {
                                                me.editor.toggle_tag(&id_t, tag)
                                            };
                                            if changed { me.emit_changed_preserving_view(cx); }
                                        }))
                                }))
                                .children(custom_tags.into_iter().enumerate().map(|(i, tag)| {
                                    let id_t = sel_id.clone();
                                    let tag_c = tag.clone();
                                    Toggle::new(("mm-ctag", i)).label(tag).pressed(true)
                                        .on_click(cx.listener(move |me, _, _, cx| {
                                            let changed = if me.editor.has_multi_selection() {
                                                me.editor.toggle_selected_tag(&tag_c)
                                            } else {
                                                me.editor.toggle_tag(&id_t, &tag_c)
                                            };
                                            if changed { me.emit_changed_preserving_view(cx); }
                                        }))
                                })),
                        )
                        .child(
                            div()
                                .px(px(7.))
                                .py(px(4.))
                                .rounded(px(design::R))
                                .border_1()
                                .border_color(design::color::input())
                                .bg(design::color::field())
                                .child(self.custom_tag_field.clone()),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("分支结构、插图与表格", "Structure, Image & Table")))
                        .child(
                            div().flex().flex_wrap().gap(px(4.))
                                .child(Toggle::new("mm-st-bd").icon("frame").label(tr("外框", "Boundary")).pressed(has_boundary)
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        if me.editor.toggle_boundary(&id_bd) { me.emit_changed_preserving_view(cx); }
                                    })))
                                .child(Toggle::new("mm-st-co").icon("quote").label(tr("标注", "Callout")).pressed(has_callout)
                                    .on_click(cx.listener(move |me, _, window, cx| {
                                        if has_callout {
                                            if me.editor.set_callout(&id_co, None) { me.emit_changed_preserving_view(cx); }
                                        } else {
                                            if me.editor.set_callout(&id_co, Some(tr("气泡标注", "Callout").to_string())) { me.emit_changed_preserving_view(cx); }
                                            me.begin_edit_callout(&id_co, window, cx);
                                        }
                                    })))
                                .when(can_summarize, |d| {
                                    let sm_lbl: SharedString = if sel_count >= 2 {
                                        format!("{} ({sel_count})", tr("添加概括", "Summarize")).into()
                                    } else {
                                        tr("概括", "Summary").into()
                                    };
                                    d.child(
                                        Button::ghost("mm-st-sm")
                                            .sized(ButtonSize::Sm)
                                            .icon("braces")
                                            .label(sm_lbl)
                                            .tip(tr("添加 XMind 式范围概括", "Add XMind-style range summary"), Some("⌘]"))
                                            .on_click(cx.listener(|me, _, window, cx| me.do_add_summary(window, cx))),
                                    )
                                })
                                .when(has_legacy_summary, |d| d.child(Button::ghost("mm-del-legacy-sm").sized(ButtonSize::Sm).icon("x")
                                    .tip(tr("移除旧版节点概要", "Remove legacy summary"), None)
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        if me.editor.set_summary(&id_sm, None) { me.emit_changed_preserving_view(cx); }
                                    }))))
                                .child(Button::ghost("mm-pick-img").sized(ButtonSize::Sm).icon("frame").label(tr("图片", "Image"))
                                    .on_click(cx.listener(|me, _, _, cx| me.do_pick_image(cx))))
                                .when(has_image, |d| d.child(Button::ghost("mm-del-img").sized(ButtonSize::Sm).icon("x")
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        if me.editor.set_node_image(&id_rm_img, None) { me.emit_changed_preserving_view(cx); }
                                    }))))
                                .child(Button::ghost("mm-add-tbl").sized(ButtonSize::Sm).icon("doc-table").label(tr("表格", "Table"))
                                    .on_click(cx.listener(move |me, _, window, cx| me.do_insert_or_edit_table(&id_tbl, window, cx))))
                                .when(has_table, |d| d.child(Button::ghost("mm-del-tbl").sized(ButtonSize::Sm).icon("x")
                                    .on_click(cx.listener(move |me, _, _, cx| {
                                        if me.editor.set_node_table(&id_rm_tbl, None) { me.emit_changed_preserving_view(cx); }
                                    })))),
                        ),
                )
                .child(
                    div().flex().flex_col().gap(px(5.))
                        .child(section(tr("节点样式刷", "Node Style Brush")))
                        .child(
                            div().flex().flex_wrap().gap(px(4.))
                                .child(Button::ghost("mm-brush-cp").sized(ButtonSize::Sm).icon("copy").label(tr("复制样式", "Copy"))
                                    .tip(tr("复制当前节点样式", "Copy style"), Some("⌥⌘C"))
                                    .on_click(cx.listener(|me, _, _, cx| me.do_copy_style(cx))))
                                .child(Button::ghost("mm-brush-ps").sized(ButtonSize::Sm).icon("paintbrush").label(tr("粘贴样式", "Paste"))
                                    .disabled(!can_paste_style)
                                    .tip(tr("应用已复制的样式", "Paste style"), Some("⌥⌘V"))
                                    .on_click(cx.listener(|me, _, _, cx| me.do_paste_style(cx)))),
                        ),
                )
                .into_any_element(),
            StyleTab::Canvas => {
                let layouts = [
                    LayoutKind::MindMap,
                    LayoutKind::LogicRight,
                    LayoutKind::LogicLeft,
                    LayoutKind::OrgDown,
                    LayoutKind::Fishbone,
                    LayoutKind::Timeline,
                    LayoutKind::Tree,
                    LayoutKind::Brace,
                    LayoutKind::Matrix,
                ];
                let width_presets: [(u16, &'static str); 4] = [
                    (180, tr("窄 180", "Narrow")),
                    (DEFAULT_NODE_MAX_WIDTH, tr("默认 280", "Default")),
                    (400, tr("宽 400", "Wide")),
                    (560, tr("超宽 560", "X-Wide")),
                ];
                div()
                    .id("mindmap-style-body-canvas")
                    .w_full()
                    .max_h(px(536.))
                    .overflow_y_scroll()
                    .p(px(14.))
                    .pt(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(11.))
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("导图结构", "Layout")))
                            .child(
                                div().flex().flex_wrap().gap(px(4.))
                                    .children(layouts.into_iter().enumerate().map(|(i, lk)| {
                                        Toggle::new(("mm-stl-lk", i)).label(Self::layout_label(lk)).pressed(layout == lk)
                                            .on_click(cx.listener(move |me, _, _, cx| me.do_set_layout(lk, cx)))
                                    }))
                                    .when(layout == LayoutKind::MindMap, |d| {
                                        d.child(
                                            Button::ghost("mm-stl-balance")
                                                .sized(ButtonSize::Sm)
                                                .icon("mindmap")
                                                .label(tr("左右均衡", "Balance"))
                                                .on_click(cx.listener(|me, _, _, cx| me.do_balance_sides(cx))),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("主题配色", "Theme")))
                            .child(div().flex().flex_wrap().gap(px(4.)).children(themes.into_iter().enumerate().map(|(i, (tk, lbl))| {
                                Toggle::new(("mm-th", i)).label(lbl).pressed(theme == tk)
                                    .on_click(cx.listener(move |me, _, _, cx| { if me.editor.set_theme(tk) { me.emit_changed_preserving_view(cx); } }))
                            }))),
                    )
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("画布纸张与背景网格", "Canvas & Grid")))
                            .child(div().flex().flex_wrap().gap(px(4.))
                                .children(bgs.into_iter().enumerate().map(|(i, (bg, lbl))| {
                                    Toggle::new(("mm-cbg", i)).label(lbl).pressed(canvas_bg == bg)
                                        .on_click(cx.listener(move |me, _, _, cx| { if me.editor.set_canvas_bg(bg) { me.emit_changed_preserving_view(cx); } }))
                                }))
                                .children(grids.into_iter().enumerate().map(|(i, (gr, lbl))| {
                                    Toggle::new(("mm-grid", i)).label(lbl).pressed(grid_style == gr)
                                        .on_click(cx.listener(move |me, _, _, cx| { if me.editor.set_grid_style(gr) { me.emit_changed_preserving_view(cx); } }))
                                }))),
                    )
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("连线风格", "Connector")))
                            .child(div().flex().gap(px(4.)).children(edges.into_iter().enumerate().map(|(i, (es, lbl))| {
                                Toggle::new(("mm-es", i)).label(lbl).pressed(edge == es)
                                    .on_click(cx.listener(move |me, _, _, cx| { if me.editor.set_edge_style(es) { me.emit_changed_preserving_view(cx); } }))
                            }))),
                    )
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("全图编号", "Numbering")))
                            .child(div().flex().flex_wrap().gap(px(4.)).children(numberings.into_iter().enumerate().map(|(i, (nk, lbl))| {
                                Toggle::new(("mm-num", i)).label(lbl).pressed(numbering == nk)
                                    .on_click(cx.listener(move |me, _, _, cx| { if me.editor.set_numbering(nk) { me.emit_changed_preserving_view(cx); } }))
                            }))),
                    )
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("全图默认节点宽度", "Default Node Width")))
                            .child(
                                div().flex().flex_wrap().items_center().gap(px(4.))
                                    .children(width_presets.into_iter().enumerate().map(|(i, (w_val, lbl))| {
                                        Toggle::new(("mm-defw", i))
                                            .label(lbl)
                                            .pressed(map_def_w == w_val)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if me.editor.set_default_node_width(Some(w_val)) {
                                                    me.emit_changed_preserving_view(cx);
                                                }
                                            }))
                                    })),
                            )
                            .child(
                                div().flex().items_center().gap(px(6.))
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
                                    .child(div().min_w(px(46.)).text_center().text_size(px(11.5)).text_color(design::color::foreground()).child(format!("{map_def_w}px")))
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
                    )
                    .child(
                        div().flex().flex_col().gap(px(5.))
                            .child(section(tr("视图与显示", "Display")))
                            .child(
                                div().flex().flex_wrap().gap(px(4.))
                                    .child(Toggle::new("mm-sp-notes").icon("sticky-note").label(tr("内联备注", "Inline notes")).pressed(self.editor.map.show_notes)
                                        .on_click(cx.listener(|me, _, _, cx| {
                                            if me.editor.toggle_show_notes() { me.emit_changed_preserving_view(cx); }
                                        })))
                                    .child(Toggle::new("mm-sp-hdone").icon("todo-check").label(tr("隐藏已完成", "Hide done")).pressed(self.editor.map.hide_completed)
                                        .on_click(cx.listener(|me, _, _, cx| {
                                            if me.editor.toggle_hide_completed() { me.emit_changed_preserving_view(cx); }
                                        })))
                                    .children([
                                        (ImageDisplayMode::Normal, tr("图:完整", "Img:Full")),
                                        (ImageDisplayMode::Compact, tr("图:缩略", "Img:Mini")),
                                        (ImageDisplayMode::Hidden, tr("图:徽章", "Img:Badge")),
                                    ].into_iter().enumerate().map(|(i, (mode, lbl))| {
                                        Toggle::new(("mm-sp-imgm", i)).label(lbl).pressed(self.editor.map.image_display == mode)
                                            .on_click(cx.listener(move |me, _, _, cx| {
                                                if me.editor.set_image_display(mode) { me.emit_changed_preserving_view(cx); }
                                            }))
                                    })),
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
                .w(px(296.))
                .max_h(px(620.))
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
                        .pt(px(12.))
                        .pb(px(8.))
                        .border_b_1()
                        .border_color(design::color::border())
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div().flex().items_center().justify_between()
                                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(tr("样式与画布", "Style & Canvas")))
                                .child(Button::ghost("mm-style-close").sized(ButtonSize::Sm).icon("x")
                                    .on_click(cx.listener(|me, _, _, cx| { me.style_open = false; cx.notify(); }))),
                        )
                        .child(
                            div()
                                .p(px(2.))
                                .rounded(px(design::R))
                                .bg(design::color::muted())
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(tab_btn("mm-stab-node", node_tab_label, StyleTab::Node))
                                .child(tab_btn("mm-stab-canvas", tr("画布与布局", "Canvas & Layout").to_string(), StyleTab::Canvas)),
                        ),
                )
                .child(body)
                .into_any_element(),
        )
    }

    fn render_help_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.help_open { return None; }
        let rows = [
            ("Tab / Enter", tr("添加子节点 / 添加同级节点", "Add child / sibling")),
            ("⇧Tab / ⌘]", tr("插入父节点 / 添加 XMind 式概括", "Insert parent / Add summary")),
            ("Space / 直接打字", tr("编辑当前节点文字", "Edit node text")),
            ("Enter / ⇧Enter", tr("编辑确认 / 节点及表格内换行", "Commit edit / newline")),
            ("编辑 ⌘B / I / U / E", tr("局部粗体 / 斜体 / 下划线 / 代码", "Inline bold / italic / underline / code")),
            ("⌥⇧⌘C / ⌥⇧⌘V", tr("文字格式刷复制 / 粘贴局部格式", "Text Format Painter copy / apply")),
            ("⌥⌘C / ⌥⌘V", tr("节点样式刷复制 / 粘贴整节点样式", "Copy / paste node style")),
            ("拖右边缘 / 双击", tr("调整节点宽度 / 双击恢复默认宽", "Resize node width / double-click reset")),
            ("表格 Tab / ⇧Tab", tr("切换下一格 / 上一格（末格增行）", "Next / prev table cell")),
            ("⌫ / ⇧⌫", tr("删除分支（或清空单元格）/ 保留子节点", "Delete / clear cells / keep children")),
            ("⌥↑ / ⌥↓", tr("同级节点上移 / 下移", "Reorder sibling")),
            ("⌘. / 双击圆点", tr("折叠或展开当前分支", "Collapse / expand branch")),
            ("⇧⌘T / ⇧⌘N / ⌘K", tr("待办复选框 / 节点备注 / 超链接", "Todo / Note / Link")),
            ("⌘L / 右键连线", tr("添加或删除跨分支联系线", "Cross-branch relationship")),
            ("⌘V", tr("粘贴大纲 / 图片 / Markdown 表格", "Paste outline, image, or table")),
            ("左键拖拽 / ⌘点击", tr("框选或多选节点 / 表格拖选多格", "Marquee / multi-select")),
            ("双指滑动 / 右键拖拽", tr("平移画布（⌥+左键亦可）", "Pan canvas (or Option+drag)")),
            ("双指捏合 / ⌘± / ⌘0", tr("缩放画布 / 适应画布", "Zoom / fit to view")),
            ("⌘F / ⌥⌘F", tr("搜索节点 / 查找并替换", "Find / Find & Replace")),
            ("⌘D / ⌥⌘L / ⇧⌘F", tr("下钻聚焦 / 节点筛选 / 焦点模式", "Drill down / Filter / Focus")),
            ("⌥1~5 / ⌥0", tr("快速展开到第 1~5 层 / 全部展开", "Expand to level 1–5 / all")),
            ("⌥⌘N / ⇧⌘H", tr("节点内联显示备注 / 隐藏已完成", "Inline notes / Hide completed")),
            ("⇧⌘M / ⇧⌘P", tr("切换大纲模式 / 演示模式", "Outline mode / Present mode")),
            ("⇧⌘C", tr("进入或退出局部挖空模式", "Toggle Cloze review mode")),
            ("挖空 Space / ←→", tr("逐个揭示 / 切换上下挖空", "Cloze: reveal / prev & next")),
            ("挖空 M / R", tr("标为薄弱项 / 重置本轮复习", "Cloze: mark weak / reset session")),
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
                            Toggle::new("mm-find-rep-toggle")
                                .label(tr("替换", "Replace"))
                                .pressed(rep_open)
                                .on_click(cx.listener(|me, _, window, cx| {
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
                            Toggle::new("mm-find-filter-toggle")
                                .label(tr("筛选", "Filter"))
                                .pressed(self.filter_open || self.filter.is_active())
                                .tip(tr("按标签 / 优先级 / 待办筛选节点", "Filter by tag, priority, or todo"), Some("⌥⌘L"))
                                .on_click(cx.listener(|me, _, _, cx| {
                                    me.filter_open = !me.filter_open;
                                    cx.notify();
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
                                Toggle::new("mm-minimap")
                                    .icon("frame")
                                    .pressed(self.minimap_open)
                                    .tip_above(tr("小地图导航", "Minimap"), None)
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.help_open = false;
                                        me.minimap_open = !me.minimap_open;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Toggle::new("mm-help")
                                    .icon("circle-question")
                                    .pressed(self.help_open)
                                    .tip_above(tr("快捷键速查", "Shortcuts"), Some("⌘/"))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.minimap_open = false;
                                        me.help_open = !me.help_open;
                                        cx.notify();
                                    })),
                            ),
                    )
    }

    fn pan_from_minimap(&mut self, pos: Point<Pixels>) {
        let mb = self.minimap_bounds.get();
        let tf = render::minimap_transform(mb, &self.layout);
        let sx = (f32::from(pos.x) - tf.ox) / tf.scale;
        let sy = (f32::from(pos.y) - tf.oy) / tf.scale;
        let b = self.bounds.get();
        self.pan = [f32::from(b.size.width) * 0.5 - sx * self.zoom, f32::from(b.size.height) * 0.5 - sy * self.zoom];
    }

    fn render_minimap(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.minimap_open { return None; }
        let layout = self.layout.clone();
        let theme = self.editor.map.theme;
        let main_bounds = self.bounds.get();
        let main_view = self.view();
        let mm_bounds = self.minimap_bounds.clone();

        Some(
            div()
                .id("mindmap-minimap")
                .absolute()
                .bottom(px(62.))
                .right(px(16.))
                .w(px(184.))
                .h(px(116.))
                .rounded(px(design::R + 2.))
                .bg(design::alpha(design::color::popover(), 0.94))
                .shadow(design::shadow::popover())
                .overflow_hidden()
                .cursor_pointer()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, cx.listener(|me, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    me.minimap_drag = true;
                    me.pan_from_minimap(ev.position);
                    cx.notify();
                }))
                .child(
                    canvas(
                        move |bounds, _, _| { mm_bounds.set(bounds); bounds },
                        move |bounds, _, window, _| { render::paint_minimap(bounds, &layout, theme, main_bounds, main_view, window); },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }

    /// Native Quiet.md WYSIWYG block `Editor` mounted directly over the active Knowledge Card's body band.
    fn render_inline_card_editor(&self, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let ce = self.card_inline_editor.as_ref()?;
        let n = self.layout.node(&ce.node_id)?;
        let b = self.bounds.get();
        let canvas_h = f32::from(b.size.height);
        let top = self.pan[1] + (n.y + n.card_header_h) * self.zoom;
        let natural_h = (n.h - n.card_header_h - 1.) * self.zoom;
        let has_code_block = self
            .editor
            .map
            .find(&ce.node_id)
            .and_then(|nd| nd.note.as_deref())
            .is_some_and(|s| s.contains("```"));
        let est_h = if natural_h < 95. && !has_code_block {
            (natural_h + 14.).max(64.)
        } else {
            let code_extra = if has_code_block { 18. } else { 16. };
            (natural_h * 1.08 + code_extra).max(104.)
        };
        let max_h = (canvas_h - top - 16.).max(140.);
        let height = est_h.min(max_h).max(natural_h.min(max_h));
        let overflows_card = height > natural_h + 2.;
        let (left, width) = if overflows_card {
            (self.pan[0] + n.x * self.zoom, (n.w * self.zoom).max(260.))
        } else {
            (self.pan[0] + (n.x + 2.) * self.zoom, ((n.w - 4.) * self.zoom).max(256.))
        };
        let is_dark = crate::theme::dark();
        let card_bg: Hsla = if is_dark { rgb(0x1c1c1e).into() } else { design::color::popover() };
        let sel_ring: Hsla = rgb(if is_dark { 0x818cf8 } else { 0x4f46e5 }).into();
        let radius = px((10. * self.zoom).max(6.));
        Some(
            div()
                .id("mm-inline-card-editor")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(if overflows_card { height } else { (natural_h - 2.).max(48.) }))
                .rounded_b(radius)
                .bg(card_bg)
                .when(overflows_card, |d| {
                    d.border_2()
                        .border_t_0()
                        .border_color(sel_ring)
                        .shadow(design::shadow::frame())
                })
                .overflow_hidden()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(ce.editor.clone())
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
                    let est_w = if editing_node_id.is_some() { 436. } else { 300. };
                    let anchor_right = canvas_w > 1. && left.max(12.) + est_w > canvas_w - 62.;
                    let inline_pop = self.inline_bar_pop;
                    let (last_fg, last_bg) = self.last_inline_color;
                    let is_dark = crate::theme::dark();
                    let pop_above = !is_table_cell && bar_top >= 180.;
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
                    // Highlighter indicator bar color: active selection highlight or last used (default vivid yellow)
                    let hl_bar_col: Hsla = {
                        let h = sel_st.highlight.or(last_bg).unwrap_or(HighlightColor::Yellow);
                        let hex = match (h, is_dark) {
                            (HighlightColor::Yellow, false) => 0xfacc15u32,
                            (HighlightColor::Yellow, true) => 0xfde047,
                            (HighlightColor::Green, false) => 0x22c55e,
                            (HighlightColor::Green, true) => 0x4ade80,
                            (HighlightColor::Blue, false) => 0x3b82f6,
                            (HighlightColor::Blue, true) => 0x60a5fa,
                            (HighlightColor::Pink, false) => 0xf43f5e,
                            (HighlightColor::Pink, true) => 0xfb7185,
                        };
                        rgb(hex).into()
                    };
                    // Text color indicator bar color: active selection color or last used (default red)
                    let tc_bar_col: Hsla = rgb(sel_st.color.or(last_fg).unwrap_or(InlineColor::Red).hex(is_dark)).into();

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
                                        Button::ghost("mm-inl-b")
                                            .sized(ButtonSize::Sm)
                                            .icon("bold")
                                            .selected(sel_st.bold)
                                            .tip_above(tr("加粗", "Bold"), Some("⌘B"))
                                            .on_click(toggle_action(RichToggle::Bold)),
                                    )
                                    .child(
                                        Button::ghost("mm-inl-i")
                                            .sized(ButtonSize::Sm)
                                            .icon("italic")
                                            .selected(sel_st.italic)
                                            .tip_above(tr("斜体", "Italic"), Some("⌘I"))
                                            .on_click(toggle_action(RichToggle::Italic)),
                                    )
                                    .child(
                                        Button::ghost("mm-inl-u")
                                            .sized(ButtonSize::Sm)
                                            .icon("underline")
                                            .selected(sel_st.underline)
                                            .tip_above(tr("下划线", "Underline"), Some("⌘U"))
                                            .on_click(toggle_action(RichToggle::Underline)),
                                    )
                                    .child(
                                        Button::ghost("mm-inl-s")
                                            .sized(ButtonSize::Sm)
                                            .icon("strikethrough")
                                            .selected(sel_st.strikethrough)
                                            .tip_above(tr("删除线", "Strikethrough"), None)
                                            .on_click(toggle_action(RichToggle::Strikethrough)),
                                    )
                                    .child(
                                        Button::ghost("mm-inl-hl-btn")
                                            .sized(ButtonSize::Sm)
                                            .selected(inline_pop == Some(InlineBarPop::Highlight) || sel_st.highlight.is_some())
                                            .tip_above(tr("背景高亮", "Highlight color"), None)
                                            .on_click(toggle_pop(InlineBarPop::Highlight))
                                            .child(
                                                div()
                                                    .w(px(18.))
                                                    .h(px(18.))
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(1.))
                                                    .child(crate::ui::icon("highlighter", 13., design::color::foreground()))
                                                    .child(div().w(px(13.)).h(px(2.5)).rounded_full().bg(hl_bar_col)),
                                            ),
                                    )
                                    .child(
                                        Button::ghost("mm-inl-tc-btn")
                                            .sized(ButtonSize::Sm)
                                            .selected(inline_pop == Some(InlineBarPop::TextColor) || sel_st.color.is_some())
                                            .tip_above(tr("字体颜色", "Text color"), None)
                                            .on_click(toggle_pop(InlineBarPop::TextColor))
                                            .child(
                                                div()
                                                    .w(px(18.))
                                                    .h(px(18.))
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(0.5))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .line_height(px(13.))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(design::color::foreground())
                                                            .child("A"),
                                                    )
                                                    .child(div().w(px(13.)).h(px(2.5)).rounded_full().bg(tc_bar_col)),
                                            ),
                                    )
                                    .child(
                                        Button::ghost("mm-inl-painter")
                                            .sized(ButtonSize::Sm)
                                            .icon("paintbrush")
                                            .selected(self.text_painter.is_some())
                                            .tip_above(tr("文字格式刷（单击刷一次 / 双击连续刷）", "Text Format Painter (click once / double-click lock)"), Some("⌥⇧⌘C"))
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
                                    .child(
                                        Button::ghost("mm-wrap-cloze")
                                            .sized(ButtonSize::Sm)
                                            .icon("cloze")
                                            .selected(sel_st.cloze)
                                            .tip_above(tr("挖空 / 取消挖空", "Toggle cloze blank"), None)
                                            .on_click(toggle_action(RichToggle::Cloze)),
                                    )
                                    .when_some(nid_todo, |t, nid| {
                                        t.child(
                                            Button::ghost("mm-inl-todo")
                                                .sized(ButtonSize::Sm)
                                                .icon("ft-check")
                                                .selected(node_has_todo)
                                                .tip_above(tr("待办复选框", "Toggle todo"), Some("⇧⌘T"))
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
                                            Button::ghost("mm-inl-note")
                                                .sized(ButtonSize::Sm)
                                                .icon("sticky-note")
                                                .selected(node_has_note)
                                                .tip_above(tr("添加 / 编辑备注", "Add / edit note"), Some("⇧⌘N"))
                                                .on_click(cx.listener(move |me, _, window, cx| {
                                                    me.inline_bar_pop = None;
                                                    me.open_note(&nid, window, cx);
                                                })),
                                        )
                                    })
                                    .when(has_node_actions, |t| {
                                        t.child(
                                            Button::ghost("mm-inl-img")
                                                .sized(ButtonSize::Sm)
                                                .icon("image")
                                                .selected(node_has_image)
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
                                            Button::ghost("mm-inl-link")
                                                .sized(ButtonSize::Sm)
                                                .icon("ft-link")
                                                .selected(node_has_link)
                                                .tip_above(tr("添加 / 编辑链接", "Add / edit link"), Some("⌘K"))
                                                .on_click(cx.listener(move |me, _, window, cx| {
                                                    me.inline_bar_pop = None;
                                                    me.open_link_editor(&nid, window, cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::ghost("mm-inl-more")
                                            .sized(ButtonSize::Sm)
                                            .icon("ellipsis")
                                            .selected(inline_pop == Some(InlineBarPop::More))
                                            .tip_above(tr("更多格式", "More options"), None)
                                            .on_click(toggle_pop(InlineBarPop::More)),
                                    ),
                            )
                            .when_some(inline_pop, |wrap, pop| {
                                let content: AnyElement = match pop {
                                    InlineBarPop::Highlight => Popover::new("mm-inline-hl-panel")
                                        .p(px(6.))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .occlude()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .children(bg_colors.into_iter().enumerate().map(|(i, (hl, tip))| {
                                            let active = sel_st.highlight == hl;
                                            let next = if active && hl.is_some() { None } else { hl };
                                            let fill = hl.map(|h| {
                                                let (hex, a) = h.canvas_bg(is_dark);
                                                design::alpha(rgb(hex).into(), a.max(0.58))
                                            });
                                            div()
                                                .id(("mm-inl-bg", i))
                                                .size(px(24.))
                                                .rounded(px(design::R - 2.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(if active { render::selection_ring_color() } else { design::color::border() })
                                                .when_some(fill, |s, c| s.bg(c))
                                                .when(fill.is_none(), |s| s.bg(design::color::background()))
                                                .hover(|s| s.border_color(design::color::foreground()))
                                                .tip_above(tip, None)
                                                .on_click(apply_colors_action(None, Some(next), true))
                                                .when(fill.is_none(), |s| s.child(crate::ui::icon("x", 12., design::color::muted_foreground())))
                                        }))
                                        .into_any_element(),
                                    InlineBarPop::TextColor => Popover::new("mm-inline-tc-panel")
                                        .p(px(6.))
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .occlude()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .children(text_colors.into_iter().enumerate().map(|(i, (col, tip))| {
                                            let active = sel_st.color == col;
                                            let next = if active && col.is_some() { None } else { col };
                                            let fg: Hsla = match col {
                                                Some(c) => rgb(c.hex(is_dark)).into(),
                                                None => design::color::foreground(),
                                            };
                                            div()
                                                .id(("mm-inl-tc", i))
                                                .size(px(24.))
                                                .rounded(px(design::R - 2.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(if active { render::selection_ring_color() } else { design::color::border() })
                                                .when(active, |s| s.bg(design::alpha(render::selection_ring_color(), 0.12)))
                                                .hover(|s| s.bg(design::color::accent()))
                                                .tip_above(tip, None)
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .on_click(apply_colors_action(Some(next), None, true))
                                                .child("A")
                                        }))
                                        .into_any_element(),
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
                                                MenuItem::new("mm-inl-more-code")
                                                    .icon("code")
                                                    .label(tr("行内代码", "Inline code"))
                                                    .shortcut("⌘E")
                                                    .checked(sel_st.code)
                                                    .on_click(toggle_action(RichToggle::Code)),
                                            )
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
                                        .when(pop_above, |p| p.bottom(px(46.)))
                                        .when(!pop_above, |p| p.top(px(46.)))
                                        .when(pop == InlineBarPop::More, |p| p.right(px(0.)))
                                        .when(pop == InlineBarPop::Highlight, |p| p.left(px(92.)))
                                        .when(pop == InlineBarPop::TextColor, |p| p.left(px(114.)))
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

    fn render_presentation_chrome(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ps = self.present.as_ref()?;
        let total = ps.slides.len().max(1);
        let cur_idx = ps.index.min(total - 1);
        let cur_id = ps.slides.get(cur_idx)?;
        let crumbs = self.editor.map.ancestor_path(cur_id);
        let cur_note = self.editor.map.find(cur_id)
            .filter(|n| n.shape != Some(NodeShape::Card))
            .and_then(|n| n.note.as_deref())
            .map(strip_inline_formatting)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let pct = ((cur_idx + 1) as f32 / total as f32).clamp(0., 1.);
        let counter = format!("{} / {}", cur_idx + 1, total);

        Some(
            div()
                .absolute()
                .inset_0()
                // Top-center breadcrumb trail
                .child(
                    div()
                        .absolute()
                        .top(px(16.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(design::R + 4.))
                                .bg(design::alpha(design::color::popover(), 0.92))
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
                // Optional speaker note card (bottom-left above HUD)
                .when_some(cur_note, |d, note| {
                    d.child(
                        div()
                            .absolute()
                            .bottom(px(74.))
                            .left(px(20.))
                            .max_w(px(320.))
                            .p(px(12.))
                            .rounded(px(design::R + 2.))
                            .bg(design::alpha(design::color::popover(), 0.94))
                            .shadow(design::shadow::popover())
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                            .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::muted_foreground()).child(tr("演讲备注", "Speaker Note")))
                            .child(div().text_size(px(12.5)).text_color(design::color::foreground()).child(note)),
                    )
                })
                // Bottom-center Presentation HUD
                .child(
                    div()
                        .absolute()
                        .bottom(px(18.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .on_mouse_down(MouseButton::Left, cx.listener(|me, _, window, cx| {
                if !me.focus.contains_focused(window, cx) {
                    window.focus(&me.focus, cx);
                }
                cx.stop_propagation();
            }))
                        .child(
                            Toolbar::new("mindmap-present-hud")
                                .child(
                                    Button::ghost("mm-pr-prev")
                                        .sized(ButtonSize::Sm)
                                        .icon("chevron-left")
                                        .disabled(cur_idx == 0)
                                        .tip_above(tr("上一步", "Previous"), Some("←"))
                                        .on_click(cx.listener(|me, _, _, cx| me.step_present(-1, cx))),
                                )
                                .child(
                                    div()
                                        .px(px(10.))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::foreground()).child(counter))
                                        .child(
                                            div()
                                                .w(px(72.))
                                                .h(px(4.))
                                                .rounded_full()
                                                .bg(design::color::muted())
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .w(px(72. * pct))
                                                        .rounded_full()
                                                        .bg(render::selection_ring_color()),
                                                ),
                                        ),
                                )
                                .child(
                                    Button::ghost("mm-pr-next")
                                        .sized(ButtonSize::Sm)
                                        .icon("chevron-right")
                                        .disabled(cur_idx + 1 >= total)
                                        .tip_above(tr("下一步", "Next"), Some("→ / Space"))
                                        .on_click(cx.listener(|me, _, _, cx| me.step_present(1, cx))),
                                )
                                .child(ButtonGroupSeparator::new())
                                .child(
                                    Toggle::new("mm-pr-prog")
                                        .icon("layer-front")
                                        .label(tr("逐级揭示", "Reveal"))
                                        .pressed(ps.progressive)
                                        .tip_above(tr("隐藏未讲到的后续节点，按 → 逐步呈现", "Hide upcoming nodes until stepped"), Some("R"))
                                        .on_click(cx.listener(|me, _, _, cx| me.toggle_present_progressive(cx))),
                                )
                                .child(
                                    Toggle::new("mm-pr-overview")
                                        .icon("expand")
                                        .label(tr("总览", "Overview"))
                                        .pressed(ps.overview)
                                        .tip_above(tr("全图总览", "Toggle overview"), Some("O"))
                                        .on_click(cx.listener(|me, _, _, cx| me.toggle_present_overview(cx))),
                                )
                                .child(
                                    Button::ghost("mm-pr-exit")
                                        .sized(ButtonSize::Sm)
                                        .icon("x")
                                        .label(tr("退出演示", "Exit"))
                                        .tip_above(tr("退出演示模式", "Exit presentation"), Some("Esc"))
                                        .on_click(cx.listener(|me, _, _, cx| me.exit_present(cx))),
                                ),
                        ),
                )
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
        let editing_card_body = self.card_inline_editor.as_ref().map(|c| c.node_id.clone())
            .or_else(|| self.editing.as_ref().and_then(|e| match &e.target { EditTarget::CardBody(id) => Some(id.clone()), _ => None }));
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
        let grid_style = self.editor.map.grid_style;
        let relationships = self.editor.map.relationships.clone();
        let linking = self.linking.clone();
        let images = self.image_cache.clone();
        let cloze_mode = self.cloze_mode;
        let cloze_revealed_set = cloze_mode.then(|| self.cloze_revealed.clone());
        let cloze_cursor = cloze_mode.then(|| self.cloze_cursor.clone()).flatten();
        let cloze_weak_set: Option<HashSet<(NodeId, usize)>> = (!self.editor.map.weak_clozes.is_empty())
            .then(|| self.editor.map.weak_clozes.iter().cloned().collect());
        let cloze_hits = self.cloze_hits.clone();
        let tag_hits = self.tag_hits.clone();
        let card_todo_hits = self.card_todo_hits.clone();
        let card_line_hits = self.card_line_hits.clone();
        let visible_set = self.present_visible_set();
        let active_attachment_id = self.active_attachment_id.clone();
        let zoom = self.zoom;
        let pan = self.pan;
        let fitted = self.fitted;
        let entity = cx.entity().clone();

        let has_recenter = self.recenter_on_resize.is_some();
        let has_bounds_overlay = self.editing.is_some() || self.card_inline_editor.is_some() || self.minimap_open;
        let canvas_el = canvas(
            move |bounds, _window, cx| {
                let prev_w = f32::from(bounds_cell.get().size.width);
                let new_w = f32::from(bounds.size.width);
                bounds_cell.set(bounds);
                let resized = has_bounds_overlay && prev_w > 1. && new_w > 1. && (new_w - prev_w).abs() > 8.;
                if (!fitted && new_w > 1.) || resized || (has_recenter && new_w > 1.) {
                    let ent = entity.clone();
                    cx.defer(move |cx| {
                        ent.update(cx, |me, cx| {
                            if !me.fitted {
                                if let Some(target_id) = me.pending_center.take() {
                                    me.fitted = true;
                                    me.center_on_node(&target_id);
                                } else {
                                    me.fit_to_view();
                                }
                                cx.notify();
                            } else if let Some(target_id) = me.recenter_on_resize.take() {
                                me.center_on_node(&target_id);
                                cx.notify();
                            } else if resized {
                                cx.notify();
                            }
                        });
                    });
                }
                bounds
            },
            move |bounds, _, window, cx| {
                let view = View {
                    zoom,
                    origin: point(bounds.origin.x + px(pan[0]), bounds.origin.y + px(pan[1])),
                };
                let state = PaintState {
                    theme,
                    edge_style,
                    canvas_bg,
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
                    cloze_mode,
                    cloze_revealed: cloze_revealed_set.as_ref(),
                    cloze_cursor: cloze_cursor.as_ref(),
                    cloze_weak: cloze_weak_set.as_ref(),
                    cloze_hits: Some(&cloze_hits),
                    tag_hits: Some(&tag_hits),
                    card_todo_hits: Some(&card_todo_hits),
                    card_line_hits: Some(&card_line_hits),
                    visible_set: visible_set.as_ref(),
                    present_spotlight: present_spotlight.as_deref(),
                    active_attachment_id: active_attachment_id.as_deref(),
                };
                render::paint_mindmap(bounds, &layout, &state, view, window, cx);
            },
        )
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
            .track_focus(&self.focus)
            .relative()
            .size_full()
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
                if me.cloze_mode {
                    me.cloze_space_step(cx);
                } else if !me.selection_cleared {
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
                else if me.cloze_mode { me.cloze_nav(-1, cx); }
                else { me.do_nav(NavDir::Left, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::NavRight, _, cx| {
                if me.present.is_some() { me.step_present(1, cx); }
                else if me.cloze_mode { me.cloze_nav(1, cx); }
                else { me.do_nav(NavDir::Right, cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::MoveUp, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_move_sibling(-1, cx); } }))
            .on_action(cx.listener(|me, _: &keys::MoveDown, _, cx| { if me.present.is_none() && !me.selection_cleared { me.do_move_sibling(1, cx); } }))
            .on_action(cx.listener(|me, _: &keys::Undo, _, cx| { if me.present.is_none() { me.do_undo(cx); } }))
            .on_action(cx.listener(|me, _: &keys::Redo, _, cx| { if me.present.is_none() { me.do_redo(cx); } }))
            .on_action(cx.listener(|me, _: &crate::editor::keymap::Undo, _, cx| { if me.present.is_none() { me.do_undo(cx); } }))
            .on_action(cx.listener(|me, _: &crate::editor::keymap::Redo, _, cx| { if me.present.is_none() { me.do_redo(cx); } }))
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
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleFocus, _, cx| { if me.present.is_none() { me.focus_mode = !me.focus_mode; cx.notify(); } }))
            .on_action(cx.listener(|me, _: &keys::ToggleCloze, window, cx| me.toggle_cloze_mode(window, cx)))
            .on_action(cx.listener(|me, _: &keys::TogglePresent, window, cx| me.toggle_present(window, cx)))
            .on_action(cx.listener(|me, _: &keys::ToggleShowNotes, _, cx| {
                if me.present.is_none() && me.editor.toggle_show_notes() { me.emit_changed(cx); }
            }))
            .on_action(cx.listener(|me, _: &keys::ToggleHideCompleted, _, cx| {
                if me.present.is_none() && me.editor.toggle_hide_completed() { me.emit_changed(cx); }
            }))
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
                if me.present.is_none() {
                    me.close_dropdowns();
                    if me.editor.expand_all() { me.emit_changed(cx); me.fit_to_view(); cx.notify(); }
                }
            }))
            .on_action(cx.listener(|me, _: &keys::ZoomIn, _, cx| { me.camera_anim = None; me.zoom_at(1.18, None, cx); cx.notify(); }))
            .on_action(cx.listener(|me, _: &keys::ZoomOut, _, cx| { me.camera_anim = None; me.zoom_at(0.85, None, cx); cx.notify(); }))
            .on_action(cx.listener(|me, _: &keys::ZoomReset, _, cx| { me.camera_anim = None; me.zoom = 1.0; me.sync_editing_font_scale(cx); cx.notify(); }))
            .on_action(cx.listener(|me, _: &keys::ZoomFit, _, cx| { me.camera_anim = None; me.fit_to_view(); me.sync_editing_font_scale(cx); cx.notify(); }))
            .on_action(cx.listener(|me, _: &keys::Escape, window, cx| {
                if me.pending_import.is_some() { me.pending_import = None; cx.notify(); }
                else if me.lightbox_node.is_some() { me.lightbox_node = None; cx.notify(); }
                else if me.present.is_some() { me.exit_present(cx); }
                else if me.text_painter.is_some() { me.exit_text_painter(cx); }
                else if me.linking.is_some() { me.linking = None; cx.notify(); }
                else if me.context_menu.is_some() || me.more_menu_open { me.close_dropdowns(); cx.notify(); }
                else if me.help_open { me.help_open = false; cx.notify(); }
                else if me.style_open { me.style_open = false; cx.notify(); }
                else if me.card_inline_editor.is_some() { me.commit_inline_card(window, cx); }
                else if me.editing.is_some() { me.commit_edit(false, window, cx); }
                else if me.table_sel.take().is_some() { cx.notify(); }
                else if me.note_editor.is_some() { me.commit_note(true, window, cx); }
                else if me.link_editor.is_some() { me.commit_link(false, window, cx); }
                else if me.search.is_some() { me.close_search(window, cx); }
                else if me.filter_open || me.filter.is_active() { me.filter_open = false; me.filter.clear(); cx.notify(); }
                else if me.cloze_mode { me.toggle_cloze_mode(window, cx); }
                else if me.drill_root.is_some() { me.exit_drill_down(cx); }
                else if me.focus_mode { me.focus_mode = false; cx.notify(); }
                else if me.editor.has_multi_selection() { let keep = me.editor.selected.clone(); me.editor.select(&keep); cx.notify(); }
                else if !me.selection_cleared { me.clear_canvas_selection(); cx.notify(); }
                else { cx.emit(MindMapEvent::Close); }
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
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .on_scroll(cx.listener(|me, ev, _, cx| { me.camera_anim = None; me.on_scroll_wheel(ev, cx); }))
                    .on_pinch(cx.listener(|me, ev: &PinchEvent, _, cx| {
                        if ev.delta.abs() < 1e-5 { return; }
                        me.camera_anim = None;
                        let factor = ev.delta.exp().clamp(0.5, 2.0);
                        me.zoom_at(factor, Some(ev.position), cx);
                        cx.notify();
                    }))
                    .child(canvas_el),
            )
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
            .when(is_presenting, |d| d.children(self.render_presentation_chrome(cx)))
            .when(!is_presenting, |d| {
                d.children(self.render_inline_card_editor(cx))
                    .children(self.render_inline_editor(cx))
                    .children(self.render_table_toolbar(cx))
                    .children(self.render_status_banners(cx))
                    .child(self.render_right_rail(cx))
                    .children(self.render_search_bar(cx))
                    .children(self.render_note_popover(cx))
                    .children(self.render_link_popover(cx))
                    .children(self.render_style_panel(cx))
                    .children(self.render_context_menu(cx))
                    .children(self.render_minimap(cx))
                    .children(self.render_help_overlay(cx))
                    .children(self.render_image_lightbox(cx))
                    .children(self.render_import_dialog(cx))
                    .child(self.render_bottom_controls(cx))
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

        // Pinyin, Chinese, and English keyword filtering (7 items, no Cloze)
        assert_eq!(NODE_SLASH_ITEMS.len(), 7);
        assert_eq!(filter_node_slash("").len(), NODE_SLASH_ITEMS.len());
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("bg")[0]].kind, NodeSlashKind::Table);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("kp")[0]].kind, NodeSlashKind::Card);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("rw")[0]].kind, NodeSlashKind::Todo);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("bz")[0]].kind, NodeSlashKind::Note);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("tp")[0]].kind, NodeSlashKind::Image);
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("lj")[0]].kind, NodeSlashKind::Link);
        assert!(filter_node_slash("wk").is_empty());
        assert!(filter_node_slash("cloze").is_empty());
        assert_eq!(NODE_SLASH_ITEMS[filter_node_slash("pdf")[0]].kind, NodeSlashKind::Attach);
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
