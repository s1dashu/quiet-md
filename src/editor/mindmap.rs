//! 思维导图 block & standalone `.mindmap` file bridge inside `Editor`,
//! mirroring `editor/board.rs`: a standalone `.mindmap` file opens straight into
//! `MindMapView` filling the note pane, supports lossless switching to Quiet.md's
//! native `Editor` Outline mode (`⇧⌘M`) with synchronized inline Cloze study mode (`⇧⌘C`),
//! and saves back through `Core::set_mindmap`.

use super::render::R;
use super::view::{Editor, EditorEvent};
use crate::design::{self, Button, ButtonGroupSeparator, ButtonSize, Toggle, Toolbar};
use crate::editor_theme::Theme;
use crate::input::{TextField, TextFieldEvent};
use crate::mindmap::{
    MindMapEvent, MindMapView,
    attachment::{
        LibraryNoteEntry, PdfPageCache, create_library_note_from_doc, crop_pdf_page_to_node_image,
        import_external_attachment, list_library_notes, load_drawer_prefs, load_library_note, pdf_page_count,
        render_pdf_page, resolve_attachment_path, save_drawer_prefs, save_library_note,
    },
    keys::{Escape, SwitchOutline, ToggleCloze},
    render::branch_color,
};
use crate::model::{Block, BlockId, BlockKind};
use crate::settings::tr;
use crate::theme::dark;
use crate::ui::TipExt;
use fdl_core::editor::core::{Pos, Selection, TITLE};
use fdl_core::mindmap::{
    CardBulletKind, MapAttachmentKind, MindMap, MindNode, NodeId, NodeShape, NodeTable,
    OutlineMapping, ParsedInlineText, card_node_to_doc,
    doc_to_card_node_fields, inline_cloze_count, mindmap_to_outline_doc, parse_card_body,
    parse_inline_rich, sync_outline_to_mindmap, sync_outline_to_mindmap_with_focus,
};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

struct OutlineSession {
    block_id: BlockId,
    editor: Entity<Editor>,
    base_map: MindMap,
    mapping: OutlineMapping,
    cloze_focus: FocusHandle,
    _sub: Subscription,
}

/// On-demand native Quiet.md `Editor` docked on the right side for rich Markdown editing of a single Knowledge Card.
/// Destroyed immediately on close so idle memory overhead stays zero.
struct CardDrawerSession {
    node_id: NodeId,
    editor: Entity<Editor>,
    coalesce_undo: bool,
    _sub: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum DrawerSide {
    #[default]
    Left,
    Right,
}

struct AttachmentNoteSession {
    editor: Entity<Editor>,
    _sub: Subscription,
}

/// On-demand docked split-pane session for previewing external files (PDF/image/etc.)
/// and internal Quiet.md library notes alongside the MindMap canvas.
/// Dropped completely on close so idle memory overhead stays zero.
struct AttachmentDrawerSession {
    active_id: Option<String>,
    page: u32,
    page_count: Option<u32>,
    pdf_zoom: f32,
    pdf_cache: PdfPageCache,
    note_session: Option<AttachmentNoteSession>,
    show_switcher: bool,
    show_note_picker: bool,
    library_notes: Vec<LibraryNoteEntry>,
    show_linked_nodes: bool,
    page_jump: Option<(Entity<TextField>, Subscription)>,
    pdf_crop_mode: bool,
    pdf_crop_drag: Option<([f32; 2], [f32; 2])>,
    pdf_page_bounds: Rc<Cell<Bounds<Pixels>>>,
    pdf_focus: FocusHandle,
}

impl AttachmentDrawerSession {
    fn new(cx: &mut Context<Editor>) -> Self {
        Self {
            active_id: None,
            page: 1,
            page_count: None,
            pdf_zoom: 1.0,
            pdf_cache: PdfPageCache::default(),
            note_session: None,
            show_switcher: false,
            show_note_picker: false,
            library_notes: vec![],
            show_linked_nodes: false,
            page_jump: None,
            pdf_crop_mode: false,
            pdf_crop_drag: None,
            pdf_page_bounds: Rc::new(Cell::new(Bounds::default())),
            pdf_focus: cx.focus_handle(),
        }
    }
}

pub struct MindMapUi {
    open: Option<(BlockId, Entity<MindMapView>, Subscription)>,
    outline: Option<OutlineSession>,
    card_drawer: Option<CardDrawerSession>,
    att_drawer: Option<AttachmentDrawerSession>,
    att_side: DrawerSide,
    att_width: f32,
    att_resizing: Option<(f32, f32)>,
    att_follow: bool,
    /// Shared Cloze study mode & revealed inline blanks preserved across MindMap <-> Outline switches.
    cloze_mode: bool,
    cloze_revealed: HashSet<(NodeId, usize)>,
    /// Last focused node ID so switching MindMap <-> Outline lands directly on the same topic.
    focused_node: Option<NodeId>,
    saved_once: bool,
}

impl Default for MindMapUi {
    fn default() -> Self {
        let prefs = load_drawer_prefs();
        Self {
            open: None,
            outline: None,
            card_drawer: None,
            att_drawer: None,
            att_side: if prefs.dock_right { DrawerSide::Right } else { DrawerSide::Left },
            att_width: prefs.width,
            att_resizing: None,
            att_follow: true,
            cloze_mode: false,
            cloze_revealed: HashSet::new(),
            focused_node: None,
            saved_once: false,
        }
    }
}

impl R<'_> {
    pub(super) fn mindmap_block(&self, b: &Block, mm: &Arc<MindMap>, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        let map = mm.clone();
        let group = SharedString::from(format!("mindmap-{}", id.0));
        let covered = self.ed.mindmaps.open.as_ref().is_some_and(|o| o.0 == id)
            || self.ed.mindmaps.outline.as_ref().is_some_and(|o| o.block_id == id);
        let thumb = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                if !covered { crate::mindmap::render::paint_fit(bounds, &map, 16., window, cx); }
            },
        )
        .absolute()
        .size_full();
        let open_btn = crate::design::Button::outline(("mindmap-open", id.0))
            .sized(crate::design::ButtonSize::Tool)
            .absolute()
            .top(px(10.))
            .right(px(10.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .icon("mindmap")
            .label(crate::settings::label("编辑"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, window, cx| e.open_mindmap(id, window, cx)));
        div()
            .id(("mindmap", id.0))
            .group(group)
            .relative()
            .w_full()
            .h(px(360.))
            .rounded(px(8.))
            .border_1()
            .border_color(Theme::line_border())
            .bg(crate::mindmap::render::canvas_bg())
            .overflow_hidden()
            .child(thumb)
            .child(open_btn)
            .tip_above("双击打开思维导图", None)
            .on_click(cx.listener(move |e, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 { e.open_mindmap(id, window, cx); }
            }))
            .into_any_element()
    }
}

impl Editor {
    pub(super) fn open_mindmap(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::MindMap(mm)) = self.core.block(id).map(|b| b.kind.clone()) else { return };
        self.mindmaps.outline = None;
        self.mindmaps.card_drawer = None;
        self.mindmaps.att_resizing = None;
        let restore_cloze = self.mindmaps.cloze_mode;
        let restore_revealed = self.mindmaps.cloze_revealed.clone();
        let restore_focus = self.mindmaps.focused_node.take();
        let restore_active_att = self.mindmaps.att_drawer.as_ref().and_then(|d| d.active_id.clone());
        let view = cx.new(|cx| {
            let mut v = MindMapView::new(mm, window, cx);
            if restore_cloze || !restore_revealed.is_empty() {
                v.restore_cloze_state(restore_cloze, restore_revealed, cx);
            }
            if let Some(aid) = restore_active_att {
                v.set_active_attachment(Some(aid), cx);
            }
            if let Some(nid) = restore_focus {
                v.focus_and_center_node(&nid, cx);
            }
            v
        });
        let sub = cx.subscribe_in(&view, window, move |e, view, ev: &MindMapEvent, window, cx| match ev {
            MindMapEvent::Close => {
                if e.mindmaps.card_drawer.is_some() {
                    e.close_card_drawer(window, cx);
                    return;
                }
                if e.mindmaps.att_drawer.is_some() {
                    e.close_attachment_drawer(window, cx);
                    return;
                }
                let map = view.read(cx).mindmap();
                e.close_mindmap(Some(map), window, cx);
            }
            MindMapEvent::Changed => {
                let map = view.read(cx).mindmap_with_draft(cx);
                if let Some(drawer) = &e.mindmaps.card_drawer
                    && map.find(&drawer.node_id).is_none()
                {
                    e.mindmaps.card_drawer = None;
                }
                if let Some(att_d) = &mut e.mindmaps.att_drawer
                    && let Some(aid) = att_d.active_id.as_deref()
                    && map.attachment(aid).is_none()
                {
                    att_d.active_id = map.attachments.first().map(|a| a.id.clone());
                    att_d.note_session = None;
                    att_d.page = 1;
                    att_d.page_count = None;
                }
                let Some(id) = e.mindmaps.open.as_ref().map(|o| o.0) else { return };
                e.commit_mindmap_update(id, Arc::unwrap_or_clone(map), window, cx);
            }
            MindMapEvent::SwitchToOutline => {
                e.mindmaps.card_drawer = None;
                e.mindmaps.att_resizing = None;
                if let Some(dr) = &mut e.mindmaps.att_drawer {
                    dr.pdf_crop_mode = false;
                    dr.pdf_crop_drag = None;
                }
                let map = view.read(cx).mindmap();
                let (cloze_on, cloze_rev) = view.read(cx).cloze_state();
                e.mindmaps.cloze_mode = cloze_on;
                e.mindmaps.cloze_revealed = cloze_rev;
                e.mindmaps.focused_node = Some(view.read(cx).selected_node_id());
                let Some(id) = e.mindmaps.open.as_ref().map(|o| o.0) else { return };
                e.commit_mindmap_update(id, Arc::unwrap_or_clone(map), window, cx);
                cx.defer_in(window, move |e, window, cx| e.open_mindmap_outline(id, window, cx));
            }
            MindMapEvent::EditCard(nid) => {
                let nid = nid.clone();
                cx.defer_in(window, move |e, window, cx| e.open_card_drawer(nid, window, cx));
            }
            MindMapEvent::ToggleAttachments => {
                cx.defer_in(window, |e, window, cx| e.toggle_attachment_drawer(window, cx));
            }
            MindMapEvent::OpenAttachment { attachment_id, page } => {
                let aid = attachment_id.clone();
                let pg = *page;
                cx.defer_in(window, move |e, window, cx| e.open_attachment_in_drawer(aid, pg, window, cx));
            }
            MindMapEvent::SelectionChanged(nid) => {
                if e.mindmaps.att_follow && e.mindmaps.att_drawer.is_some() {
                    let nid = nid.clone();
                    cx.defer_in(window, move |e, window, cx| e.follow_node_attachment(&nid, window, cx));
                }
            }
            MindMapEvent::ExtractCardToDoc(nid) => {
                let nid = nid.clone();
                cx.defer_in(window, move |e, window, cx| e.extract_card_to_library_doc(nid, window, cx));
            }
        });
        self.mindmaps.saved_once = false;
        self.menu = None;
        self.slash = None;
        view.update(cx, |v, cx| v.focus(window, cx));
        self.mindmaps.open = Some((id, view, sub));
        cx.notify();
    }

    /// Open a single on-demand native Quiet.md `Editor` drawer on the right side for editing
    /// a MarginNote-style Knowledge Card with full Markdown blocks, slash commands, and lists.
    fn open_card_drawer(&mut self, node_id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        if self.mindmaps.att_drawer.take().is_some()
            && let Some((_, view, _)) = &self.mindmaps.open
        {
            view.update(cx, |v, cx| v.set_active_attachment(None, cx));
        }
        if let Some(existing) = &self.mindmaps.card_drawer
            && existing.node_id == node_id
        {
            let fh = existing.editor.read(cx).focus.clone();
            window.focus(&fh, cx);
            return;
        }
        let Some(mm_view) = self.mindmaps.open.as_ref().map(|o| o.1.clone()) else { return };
        let map = mm_view.read(cx).mindmap();
        let Some(node) = map.find(&node_id) else { return };
        let doc = card_node_to_doc(node);
        let modified = self.modified;
        let child = cx.new(|cx| {
            let mut ed = Editor::new(doc, modified, crate::store::PageWidth::Full, window, cx);
            ed.cat_pinned = false;
            ed.mindmap_cloze = true;
            if let Some(first_body) = ed.core.doc.blocks.first().map(|b| b.id)
                && let Some(rt) = ed.core.text_of(first_body)
            {
                let len = rt.len();
                ed.core.sel = Selection::caret(Pos::new(first_body, len));
            }
            ed
        });
        let nid_sub = node_id.clone();
        let mm_view_sub = mm_view.clone();
        let sub = cx.subscribe_in(&child, window, move |parent, child_ed, ev: &EditorEvent, _window, cx| match ev {
            EditorEvent::Changed => {
                let (title, body) = doc_to_card_node_fields(&child_ed.read(cx).core.doc);
                let coalesce = parent.mindmaps.card_drawer.as_ref().is_some_and(|d| d.coalesce_undo);
                let changed = mm_view_sub.update(cx, |v, cx| {
                    v.apply_card_drawer_edit(&nid_sub, title, body, coalesce, cx)
                });
                if changed && let Some(d) = &mut parent.mindmaps.card_drawer {
                    d.coalesce_undo = true;
                }
            }
            EditorEvent::Save => cx.emit(EditorEvent::Save),
            _ => {}
        });
        let fh = child.read(cx).focus.clone();
        self.mindmaps.card_drawer = Some(CardDrawerSession {
            node_id,
            editor: child,
            coalesce_undo: false,
            _sub: sub,
        });
        self.schedule_center_selected(window, cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    fn close_card_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mindmaps.card_drawer.take().is_none() { return; }
        if let Some((_, view, _)) = &self.mindmaps.open {
            view.update(cx, |v, cx| v.focus(window, cx));
        }
        cx.notify();
    }

    fn active_map_for_drawer(&self, cx: &App) -> Option<Arc<MindMap>> {
        if let Some((_, view, _)) = &self.mindmaps.open {
            Some(view.read(cx).mindmap())
        } else {
            self.current_outline_mindmap(cx).map(Arc::new)
        }
    }

    fn schedule_center_selected(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.mindmaps.open.as_ref().map(|o| o.1.clone()) else { return };
        cx.defer_in(window, move |_e, _window, cx| {
            view.update(cx, |v, cx| v.center_selected_in_viewport(cx));
        });
    }

    /// Add an attachment to whichever view is active (MindMap or Outline) and persist immediately.
    fn register_attachment_in_active_map(
        &mut self,
        name: String,
        path: String,
        kind: MapAttachmentKind,
        page: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some((_, view, _)) = &self.mindmaps.open {
            let v = view.clone();
            return Some(v.update(cx, |mv, cx| {
                mv.add_and_link_attachment(name, path, kind, true, page, cx)
            }));
        }
        let block_id = self.mindmaps.outline.as_ref()?.block_id;
        let att_id = {
            let sess = self.mindmaps.outline.as_mut()?;
            if let Some(existing) = sess.base_map.attachments.iter().find(|a| a.path == path) {
                existing.id.clone()
            } else {
                let mut idx = sess.base_map.attachments.len() + 1;
                let id = loop {
                    let cand = format!("att{idx}");
                    if sess.base_map.attachments.iter().all(|a| a.id != cand) { break cand; }
                    idx += 1;
                };
                sess.base_map.attachments.push(fdl_core::mindmap::MapAttachment {
                    id: id.clone(),
                    name,
                    path,
                    kind,
                });
                id
            }
        };
        if let Some(synced) = self.current_outline_mindmap(cx)
            && self.core.set_mindmap(block_id, synced, self.mindmaps.saved_once)
        {
            self.mindmaps.saved_once = true;
            self.changed_preserving_viewport(window, cx);
        }
        Some(att_id)
    }

    fn remove_attachment_in_active_map(&mut self, att_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, view, _)) = &self.mindmaps.open {
            let v = view.clone();
            v.update(cx, |mv, cx| { mv.remove_attachment(att_id, cx); });
            return;
        }
        let Some(block_id) = self.mindmaps.outline.as_ref().map(|s| s.block_id) else { return };
        if let Some(sess) = &mut self.mindmaps.outline {
            fn clean(n: &mut MindNode, id: &str) {
                n.attachments.retain(|r| r.attachment_id != id);
                for c in &mut n.children { clean(c, id); }
            }
            sess.base_map.attachments.retain(|a| a.id != att_id);
            clean(&mut sess.base_map.root, att_id);
            for f in &mut sess.base_map.floating { clean(&mut f.root, att_id); }
        }
        if let Some(d) = &mut self.mindmaps.att_drawer
            && d.active_id.as_deref() == Some(att_id)
        {
            d.active_id = self.mindmaps.outline.as_ref().and_then(|s| s.base_map.attachments.first().map(|a| a.id.clone()));
            d.note_session = None;
            d.page = 1;
            d.page_count = None;
        }
        if let Some(synced) = self.current_outline_mindmap(cx)
            && self.core.set_mindmap(block_id, synced, self.mindmaps.saved_once)
        {
            self.mindmaps.saved_once = true;
            self.changed_preserving_viewport(window, cx);
        }
        cx.notify();
    }

    fn toggle_attachment_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mindmaps.att_drawer.is_some() {
            self.close_attachment_drawer(window, cx);
            return;
        }
        self.mindmaps.card_drawer = None;
        let Some(map) = self.active_map_for_drawer(cx) else { return };
        let sel_att = self.mindmaps.open.as_ref().and_then(|(_, view, _)| {
            let sel_id = view.read(cx).selected_node_id();
            map.find(&sel_id).and_then(|n| n.attachments.first()).map(|r| (r.attachment_id.clone(), r.page))
        });
        let first_att = map.attachments.first().map(|a| (a.id.clone(), None));
        self.mindmaps.att_drawer = Some(AttachmentDrawerSession::new(cx));
        self.schedule_center_selected(window, cx);
        if let Some((aid, pg)) = sel_att.or(first_att) {
            self.select_attachment_in_drawer(aid, pg, window, cx);
        } else {
            cx.notify();
        }
    }

    fn open_attachment_in_drawer(&mut self, attachment_id: String, page: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.mindmaps.card_drawer = None;
        let was_closed = self.mindmaps.att_drawer.is_none();
        if was_closed {
            self.mindmaps.att_drawer = Some(AttachmentDrawerSession::new(cx));
        }
        self.select_attachment_in_drawer(attachment_id, page, window, cx);
        if was_closed {
            self.schedule_center_selected(window, cx);
        }
    }

    fn follow_node_attachment(&mut self, node_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.mindmaps.open.as_ref().map(|o| o.1.clone()) else { return };
        let target = {
            let map = view.read(cx).mindmap();
            map.find(node_id).and_then(|n| n.attachments.first()).map(|r| (r.attachment_id.clone(), r.page))
        };
        if let Some((aid, pg)) = target {
            let same = self.mindmaps.att_drawer.as_ref().is_some_and(|d| {
                d.active_id.as_deref() == Some(aid.as_str()) && pg.is_none_or(|p| d.page == p)
            });
            if !same {
                self.select_attachment_in_drawer(aid, pg, window, cx);
            }
        }
    }

    fn select_attachment_in_drawer(&mut self, attachment_id: String, page: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(map) = self.active_map_for_drawer(cx) else { return };
        let Some(att) = map.attachment(&attachment_id).cloned() else { return };

        let abs_path = resolve_attachment_path(&att.path);
        let is_pdf = super::file::kind_of(&att.name) == super::file::Kind::Pdf;
        let is_note_doc = att.kind == MapAttachmentKind::LibraryNote
            || matches!(
                PathBuf::from(&att.name).extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase().as_str(),
                "md" | "markdown" | "xml" | "txt"
            );

        let same_att = self.mindmaps.att_drawer.as_ref()
            .is_some_and(|d| d.active_id.as_deref() == Some(att.id.as_str()));
        let mut new_note_session = None;
        if is_note_doc && !same_att
            && let Some(p) = abs_path.as_deref()
            && let Ok(loaded) = load_library_note(p)
        {
            let doc = loaded.doc.clone();
            let loaded_arc = Arc::new(loaded);
            let loaded_sub = loaded_arc.clone();
            let modified = self.modified;
            let child = cx.new(|cx| {
                let mut ed = Editor::new(doc, modified, crate::store::PageWidth::Full, window, cx);
                ed.cat_pinned = false;
                ed
            });
            let sub = cx.subscribe_in(&child, window, move |_parent, child_ed, ev: &EditorEvent, _window, cx| match ev {
                EditorEvent::Changed => {
                    let _ = save_library_note(&loaded_sub, &child_ed.read(cx).core.doc);
                }
                EditorEvent::Save => cx.emit(EditorEvent::Save),
                _ => {}
            });
            new_note_session = Some(AttachmentNoteSession {
                editor: child,
                _sub: sub,
            });
        }

        let pdf_count = if is_pdf {
            abs_path.as_deref().and_then(pdf_page_count)
        } else {
            None
        };

        if let Some(d) = &mut self.mindmaps.att_drawer {
            d.show_switcher = false;
            d.show_note_picker = false;
            d.show_linked_nodes = false;
            d.page_jump = None;
            d.pdf_crop_mode = false;
            d.pdf_crop_drag = None;
            d.active_id = Some(att.id.clone());
            if !same_att {
                d.pdf_cache.clear();
                d.note_session = new_note_session;
                d.page = page.unwrap_or(1).max(1);
                d.page_count = pdf_count;
            } else {
                if let Some(pg) = page {
                    d.page = pg.max(1);
                }
                if d.page_count.is_none() {
                    d.page_count = pdf_count;
                }
            }
            if let Some(cnt) = d.page_count {
                d.page = d.page.clamp(1, cnt.max(1));
            }
        }
        if let Some((_, view, _)) = &self.mindmaps.open {
            view.update(cx, |v, cx| v.set_active_attachment(Some(att.id.clone()), cx));
        }
        if is_pdf && let Some(p) = abs_path {
            self.request_active_pdf_pages(&p, cx);
        }
        cx.notify();
    }

    fn close_attachment_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mindmaps.att_drawer.take().is_none() { return; }
        self.mindmaps.att_resizing = None;
        if let Some((_, view, _)) = &self.mindmaps.open {
            view.update(cx, |v, cx| {
                v.set_active_attachment(None, cx);
                v.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn pdf_target_width_px(&self) -> u32 {
        let zoom = self.mindmaps.att_drawer.as_ref().map_or(1.0, |d| d.pdf_zoom);
        let raw = ((self.mindmaps.att_width - 36.).max(260.) * zoom * 2.0).round() as u32;
        ((raw + 32) / 64 * 64).clamp(448, 1600)
    }

    fn request_active_pdf_pages(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let Some(d) = &mut self.mindmaps.att_drawer else { return };
        let cur = d.page.max(1);
        let max_p = d.page_count.unwrap_or(cur);
        let tw = ((self.mindmaps.att_width - 36.).max(260.) * d.pdf_zoom * 2.0).round() as u32;
        let tw = ((tw + 32) / 64 * 64).clamp(448, 1600);
        let mut to_render = vec![cur];
        if cur < max_p {
            to_render.push(cur + 1);
        }
        for pg in to_render {
            let key = (path.to_path_buf(), pg, tw);
            if d.pdf_cache.mark_in_flight(key.clone()) {
                let p_bg = path.to_path_buf();
                let key_done = key;
                cx.spawn(async move |this, cx| {
                    let rendered = cx
                        .background_executor()
                        .spawn(async move { render_pdf_page(&p_bg, pg, tw) })
                        .await;
                    let _ = this.update(cx, |e, cx| {
                        if let Some(dr) = &mut e.mindmaps.att_drawer {
                            dr.pdf_cache.insert(key_done, rendered);
                            cx.notify();
                        }
                    });
                }).detach();
            }
        }
    }

    fn jump_pdf_page(&mut self, target_page: u32, cx: &mut Context<Self>) {
        let Some(map) = self.active_map_for_drawer(cx) else { return };
        let att_id = {
            let Some(d) = &mut self.mindmaps.att_drawer else { return };
            let Some(aid) = d.active_id.clone() else { return };
            let max_p = d.page_count.unwrap_or(1).max(1);
            let np = target_page.clamp(1, max_p);
            d.page_jump = None;
            if np == d.page {
                cx.notify();
                return;
            }
            d.page = np;
            aid
        };
        if let Some(att) = map.attachment(&att_id)
            && let Some(p) = resolve_attachment_path(&att.path)
        {
            self.request_active_pdf_pages(&p, cx);
        }
        cx.notify();
    }

    fn begin_pdf_page_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur_page = self.mindmaps.att_drawer.as_ref().map_or(1, |d| d.page.max(1));
        let field = cx.new(|cx| {
            let mut f = TextField::new("", cx);
            f.size = 11.5;
            f.line_height = 16.;
            f.color = design::color::foreground();
            let s = cur_page.to_string();
            f.set_text(&s, cx);
            f.select_range(0..s.len(), cx);
            f
        });
        let sub = cx.subscribe_in(&field, window, |e, field, ev: &TextFieldEvent, _window, cx| match ev {
            TextFieldEvent::Submit => {
                let txt = field.read(cx).text.trim().to_string();
                if let Ok(pg) = txt.parse::<u32>() {
                    e.jump_pdf_page(pg, cx);
                } else if let Some(d) = &mut e.mindmaps.att_drawer {
                    d.page_jump = None;
                    cx.notify();
                }
            }
            TextFieldEvent::Cancel => {
                if let Some(d) = &mut e.mindmaps.att_drawer {
                    d.page_jump = None;
                    cx.notify();
                }
            }
            _ => {}
        });
        let fh = field.read(cx).focus_handle(cx);
        if let Some(d) = &mut self.mindmaps.att_drawer {
            d.page_jump = Some((field, sub));
        }
        window.focus(&fh, cx);
        cx.notify();
    }

    fn step_pdf_page(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next_p = {
            let Some(d) = &self.mindmaps.att_drawer else { return };
            let max_p = d.page_count.unwrap_or(1).max(1);
            (d.page as i32 + delta).clamp(1, max_p as i32) as u32
        };
        self.jump_pdf_page(next_p, cx);
    }

    fn step_pdf_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        let Some(map) = self.active_map_for_drawer(cx) else { return };
        let att_id = {
            let Some(d) = &mut self.mindmaps.att_drawer else { return };
            let nz = (d.pdf_zoom + delta).clamp(0.75, 1.75);
            if (nz - d.pdf_zoom).abs() < 0.01 { return; }
            d.pdf_zoom = (nz * 100.).round() / 100.;
            d.active_id.clone()
        };
        if let Some(aid) = att_id
            && let Some(att) = map.attachment(&aid)
            && let Some(p) = resolve_attachment_path(&att.path)
        {
            self.request_active_pdf_pages(&p, cx);
        }
        cx.notify();
    }

    fn finish_pdf_crop(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.mindmaps.open.as_ref().map(|o| o.1.clone()) else { return };
        let Some(d) = &mut self.mindmaps.att_drawer else { return };
        let Some((a, b)) = d.pdf_crop_drag.take() else { return };
        let bounds = d.pdf_page_bounds.get();
        let bw = f32::from(bounds.size.width);
        let bh = f32::from(bounds.size.height);
        if bw < 20. || bh < 20. {
            cx.notify();
            return;
        }
        let ox = f32::from(bounds.origin.x);
        let oy = f32::from(bounds.origin.y);
        let norm = [
            ((a[0] - ox) / bw).clamp(0., 1.),
            ((a[1] - oy) / bh).clamp(0., 1.),
            ((b[0] - ox) / bw).clamp(0., 1.),
            ((b[1] - oy) / bh).clamp(0., 1.),
        ];
        if (norm[2] - norm[0]).abs() < 0.02 || (norm[3] - norm[1]).abs() < 0.02 {
            cx.notify();
            return;
        }
        let Some(aid) = d.active_id.clone() else { return };
        let page = d.page.max(1);
        d.pdf_crop_mode = false;
        let map = view.read(cx).mindmap();
        let Some(att) = map.attachment(&aid).cloned() else { return };
        let Some(abs_path) = resolve_attachment_path(&att.path) else { return };
        let stem = PathBuf::from(&att.name).file_stem().and_then(|s| s.to_str()).unwrap_or(&att.name).to_string();
        let title = format!("{stem} · P.{page}");

        cx.spawn(async move |this, cx| {
            let cropped = cx
                .background_executor()
                .spawn(async move { crop_pdf_page_to_node_image(&abs_path, page, norm) })
                .await;
            if let Some(img) = cropped {
                let _ = this.update(cx, |e, cx| {
                    if let Some((_, v, _)) = &e.mindmaps.open {
                        v.update(cx, |mv, cx| {
                            mv.add_card_with_image_and_attachment(title, img, &aid, Some(page), cx);
                        });
                    }
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }

    fn handle_dropped_attachments(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let mut last_opened: Option<(String, Option<u32>)> = None;
        for src in paths {
            if !src.is_file() { continue; }
            let Ok((name, rel_path)) = import_external_attachment(src) else { continue };
            let page = if super::file::kind_of(&name) == super::file::Kind::Pdf { Some(1) } else { None };
            if let Some(att_id) = self.register_attachment_in_active_map(name, rel_path, MapAttachmentKind::External, page, window, cx) {
                last_opened = Some((att_id, page));
            }
        }
        if let Some((aid, pg)) = last_opened {
            self.open_attachment_in_drawer(aid, pg, window, cx);
        }
    }

    fn pick_external_attachment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择要关联的外部文件（PDF / 图片 / 文档等）", "Choose attachment file").into()),
            extensions: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(src) = paths.into_iter().next() else { return };
            let Ok((name, rel_path)) = import_external_attachment(&src) else { return };
            let is_pdf = super::file::kind_of(&name) == super::file::Kind::Pdf;
            let _ = this.update_in(cx, |e, window, cx| {
                let page = if is_pdf { Some(1) } else { None };
                if let Some(att_id) = e.register_attachment_in_active_map(name, rel_path, MapAttachmentKind::External, page, window, cx) {
                    e.open_attachment_in_drawer(att_id, page, window, cx);
                }
            });
        }).detach();
    }

    fn attach_library_note(&mut self, entry: LibraryNoteEntry, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(att_id) = self.register_attachment_in_active_map(entry.name, entry.rel_path, MapAttachmentKind::LibraryNote, None, window, cx) {
            self.open_attachment_in_drawer(att_id, None, window, cx);
        }
    }

    fn extract_card_to_library_doc(&mut self, node_id: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mm_view) = self.mindmaps.open.as_ref().map(|o| o.1.clone()) else { return };
        let map = mm_view.read(cx).mindmap();
        let Some(node) = map.find(&node_id) else { return };
        let doc = card_node_to_doc(node);
        let title = fdl_core::mindmap::strip_inline_formatting(&node.text);
        if let Ok(entry) = create_library_note_from_doc(&title, &doc) {
            self.attach_library_note(entry, window, cx);
        }
    }

    /// Open Quiet.md's native `Editor` as a lossless Outline view onto `MindMap` block `id`.
    pub(super) fn open_mindmap_outline(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::MindMap(mm)) = self.core.block(id).map(|b| b.kind.clone()) else { return };
        self.mindmaps.open = None;
        self.mindmaps.card_drawer = None;
        self.mindmaps.att_resizing = None;
        let base_map = (*mm).clone();
        let (doc, mapping) = mindmap_to_outline_doc(&base_map);
        let initial_block = self.mindmaps.focused_node.take().and_then(|nid| {
            if nid == base_map.root.id {
                Some(TITLE)
            } else {
                mapping.block_for_node(&nid)
            }
        });
        let modified = self.modified;
        let page_width = self.page_width;
        let child = cx.new(|cx| {
            let mut e = Editor::new(doc, modified, page_width, window, cx);
            e.cat_pinned = false;
            e.mindmap_cloze = true;
            if let Some(bid) = initial_block
                && let Some(rt) = e.core.text_of(bid)
            {
                let len = rt.len();
                e.core.sel = Selection::caret(Pos::new(bid, len));
            }
            e
        });
        let sub = cx.subscribe_in(&child, window, |parent, child_ed, ev: &EditorEvent, window, cx| match ev {
            EditorEvent::Changed => {
                let (block_id, synced) = {
                    let Some(sess) = parent.mindmaps.outline.as_ref() else { return };
                    let doc = &child_ed.read(cx).core.doc;
                    (sess.block_id, sync_outline_to_mindmap(&sess.base_map, doc, &sess.mapping))
                };
                parent.commit_mindmap_update(block_id, synced, window, cx);
            }
            EditorEvent::Save => cx.emit(EditorEvent::Save),
            _ => {}
        });
        let cloze_focus = cx.focus_handle();
        let target_focus = if self.mindmaps.cloze_mode {
            cloze_focus.clone()
        } else {
            child.read(cx).focus.clone()
        };
        self.mindmaps.outline = Some(OutlineSession {
            block_id: id,
            editor: child,
            base_map,
            mapping,
            cloze_focus,
            _sub: sub,
        });
        window.focus(&target_focus, cx);
        cx.notify();
    }

    /// Current up-to-date `MindMap` snapshot for the active Outline session.
    fn current_outline_mindmap(&self, cx: &App) -> Option<MindMap> {
        let sess = self.mindmaps.outline.as_ref()?;
        let doc = &sess.editor.read(cx).core.doc;
        Some(sync_outline_to_mindmap(&sess.base_map, doc, &sess.mapping))
    }

    fn toggle_outline_cloze(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = &self.mindmaps.outline else { return };
        self.mindmaps.cloze_mode = !self.mindmaps.cloze_mode;
        let target_focus = if self.mindmaps.cloze_mode {
            sess.cloze_focus.clone()
        } else {
            sess.editor.read(cx).focus.clone()
        };
        window.focus(&target_focus, cx);
        cx.notify();
    }

    /// Toggle inline cloze styling on the current text selection in the Outline `Editor`
    /// using Quiet.md's native warm-orange highlight + underline marks (zero literal `{{` / `}}`,
    /// zero edits to Markdown/Editor internals).
    fn wrap_outline_cloze_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mindmaps.cloze_mode { return; }
        let Some(child) = self.mindmaps.outline.as_ref().map(|s| s.editor.clone()) else { return };
        child.update(cx, |ed, cx| ed.toggle_cloze_selection(window, cx));
    }

    /// Switch seamlessly from Outline mode back into `MindMapView`, syncing any pending edits
    /// and preserving focus on whichever topic the user was editing in Outline mode.
    pub(super) fn switch_outline_to_mindmap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = self.mindmaps.outline.take() else { return };
        let (synced, focus_node) = {
            let child = sess.editor.read(cx);
            let cur_block = child.core.sel.head.block;
            let (map, resolved) = sync_outline_to_mindmap_with_focus(&sess.base_map, &child.core.doc, &sess.mapping, Some(cur_block));
            let focus = if cur_block == TITLE {
                Some(map.root.id.clone())
            } else {
                resolved
            };
            (map, focus)
        };
        self.mindmaps.focused_node = focus_node;
        self.commit_mindmap_update(sess.block_id, synced, window, cx);
        self.open_mindmap(sess.block_id, window, cx);
    }

    fn close_mindmap_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mindmaps.att_drawer = None;
        self.mindmaps.att_resizing = None;
        let Some(sess) = self.mindmaps.outline.take() else { return };
        let synced = {
            let doc = &sess.editor.read(cx).core.doc;
            sync_outline_to_mindmap(&sess.base_map, doc, &sess.mapping)
        };
        self.commit_mindmap_update(sess.block_id, synced, window, cx);
        if self.mindmap_file {
            cx.emit(EditorEvent::Leave);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn commit_mindmap_update(&mut self, id: BlockId, map: MindMap, window: &mut Window, cx: &mut Context<Self>) {
        let prev_root = self.core.block(id).and_then(|b| match &b.kind {
            BlockKind::MindMap(m) => Some(fdl_core::mindmap::strip_inline_formatting(&m.root.text)),
            _ => None,
        });
        let prev_clean = prev_root.as_deref()
            .and_then(|s| s.lines().next())
            .map(str::trim)
            .unwrap_or("");
        let next_root = fdl_core::mindmap::strip_inline_formatting(&map.root.text)
            .lines().next().unwrap_or("").trim().to_string();
        if self.core.set_mindmap(id, map, self.mindmaps.saved_once) {
            self.mindmaps.saved_once = true;
            if self.mindmap_file && !next_root.is_empty() && next_root != prev_clean {
                self.core.doc.title.text = next_root;
            }
            self.changed_preserving_viewport(window, cx);
        }
    }

    /// Sync any live in-progress MindMap edit draft (card body, node title, table cell, note)
    /// into `core.doc` before `Workspace::flush()` writes to disk, without closing the active editor.
    pub fn flush_mindmap_pending(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((id, view, _)) = &self.mindmaps.open else { return false };
        let id = *id;
        let map = Arc::unwrap_or_clone(view.read(cx).mindmap_with_draft(cx));
        if self.core.set_mindmap(id, map, self.mindmaps.saved_once) {
            self.mindmaps.saved_once = true;
            return true;
        }
        false
    }

    /// A standalone `.mindmap` file: open straight into `MindMapView`.
    pub fn open_mindmap_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mindmap_file || self.mindmaps.open.is_some() || self.mindmaps.outline.is_some() { return; }
        if let Some(id) = self.core.doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::MindMap(_))).map(|b| b.id) {
            self.open_mindmap(id, window, cx);
        }
    }

    pub(super) fn close_mindmap(&mut self, map: Option<Arc<MindMap>>, window: &mut Window, cx: &mut Context<Self>) {
        self.mindmaps.card_drawer = None;
        self.mindmaps.att_drawer = None;
        self.mindmaps.att_resizing = None;
        let Some((id, ..)) = self.mindmaps.open.take() else { return };
        if let Some(mm) = map && self.core.set_mindmap(id, Arc::unwrap_or_clone(mm), self.mindmaps.saved_once) {
            self.changed_preserving_viewport(window, cx);
        }
        if self.mindmap_file {
            cx.emit(EditorEvent::Leave);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub fn mindmap_open(&self) -> bool { self.mindmaps.open.is_some() || self.mindmaps.outline.is_some() }

    #[allow(dead_code)]
    pub fn mindmap_busy(&self, cx: &App) -> bool {
        self.mindmaps.open.as_ref().is_some_and(|o| o.1.read(cx).busy())
    }

    pub fn mindmap_view(&self) -> Option<Entity<MindMapView>> { self.mindmaps.open.as_ref().map(|o| o.1.clone()) }

    pub fn mindmap_holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.mindmaps.open.as_ref().is_some_and(|(_, mv, _)| mv.read(cx).holds_focus(window, cx))
            || self.mindmaps.outline.as_ref().is_some_and(|s| {
                s.editor.read(cx).holds_focus(window, cx) || s.cloze_focus.contains_focused(window, cx)
            })
            || self.mindmaps.card_drawer.as_ref().is_some_and(|d| d.editor.read(cx).holds_focus(window, cx))
            || self.mindmaps.att_drawer.as_ref().is_some_and(|a| {
                a.pdf_focus.contains_focused(window, cx)
                    || a.note_session.as_ref().is_some_and(|n| n.editor.read(cx).holds_focus(window, cx))
                    || a.page_jump.as_ref().is_some_and(|(tf, _)| tf.focus_handle(cx).contains_focused(window, cx))
            })
    }

    pub fn open_mindmap_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((_, view, _)) = &self.mindmaps.open else { return false };
        view.update(cx, |v, cx| v.open_search_external(replace, window, cx));
        true
    }

    /// Clean read-only Cloze study overlay rendered inside the Outline host (zero edits to `Editor` text rendering).
    fn render_outline_cloze_overlay(&self, map: &MindMap, focus: &FocusHandle, cx: &mut Context<Self>) -> AnyElement {
        struct FlatRow {
            id: NodeId,
            text: String,
            is_card: bool,
            note: Option<String>,
            table: Option<NodeTable>,
            callout: Option<String>,
            boundary: Option<String>,
            summary: Option<String>,
            depth: usize,
            branch_index: usize,
            todo: Option<bool>,
            number: Option<String>,
            note_cloze_base: usize,
            table_cloze_base: usize,
            callout_cloze_base: usize,
            boundary_cloze_base: usize,
            summary_cloze_base: usize,
        }
        fn flatten(
            node: &MindNode,
            depth: usize,
            branch_index: usize,
            num_labels: &std::collections::HashMap<String, String>,
            hide_completed: bool,
            out: &mut Vec<FlatRow>,
        ) {
            if depth > 0 && hide_completed && node.todo == Some(true) { return; }
            let number = if depth > 0 { num_labels.get(&node.id).cloned() } else { None };
            let note_cloze_base = node.text_cloze_count();
            let table_cloze_base = note_cloze_base + node.note_cloze_count();
            let callout_cloze_base = table_cloze_base + node.table_cloze_count();
            let boundary_cloze_base = callout_cloze_base + node.callout_cloze_count();
            let summary_cloze_base = boundary_cloze_base + node.boundary_cloze_count();
            out.push(FlatRow {
                id: node.id.clone(),
                text: node.text.clone(),
                is_card: node.shape == Some(NodeShape::Card),
                note: node.note.clone(),
                table: node.table.clone(),
                callout: node.callout.clone(),
                boundary: node.boundary.clone(),
                summary: node.summary.clone(),
                depth,
                branch_index,
                todo: node.todo,
                number,
                note_cloze_base,
                table_cloze_base,
                callout_cloze_base,
                boundary_cloze_base,
                summary_cloze_base,
            });
            if node.collapsed { return; }
            for (i, c) in node.children.iter().enumerate() {
                let bidx = if depth == 0 { i } else { branch_index };
                flatten(c, depth + 1, bidx, num_labels, hide_completed, out);
            }
        }

        let mut rows = vec![];
        let num_labels = map.computed_number_labels();
        flatten(&map.root, 0, 0, &num_labels, map.hide_completed, &mut rows);

        let is_dark = dark();
        let revealed_fg: Hsla = rgb(if is_dark { 0x34d399 } else { 0x059669 }).into();
        let next_id_seed = Cell::new(1usize);
        let alloc_seed = || {
            let s = next_id_seed.get();
            next_id_seed.set(s + 1);
            s
        };

        let render_parsed_line = |seed: usize, nid: &str, parsed: &ParsedInlineText, cloze_base: usize, font_size: f32, is_title: bool, done: bool, muted: bool, accent: Hsla, empty_ph: Option<&str>, cx: &mut Context<Self>| -> AnyElement {
            if parsed.plain.is_empty() {
                return div()
                    .text_size(px(font_size))
                    .text_color(design::color::muted_foreground())
                    .child(empty_ph.unwrap_or("").to_string())
                    .into_any_element();
            }
            let base_fg = if done {
                design::alpha(design::color::foreground(), 0.50)
            } else if muted {
                design::color::muted_foreground()
            } else {
                design::color::foreground()
            };
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(2.))
                .gap_y(px(3.))
                .children(parsed.spans.iter().enumerate().map(|(si, sp)| {
                    let seg = parsed.plain[sp.start..sp.end].to_string();
                    if let Some(local_cidx) = sp.style.cloze_index {
                        let key = (nid.to_string(), cloze_base + local_cidx);
                        let is_rev = self.mindmaps.cloze_revealed.contains(&key);
                        let key_click = key.clone();
                        // Indigo blank-line color measured from user reference screenshot (`#5856d5` light / `#7d7aff` dark).
                        let cloze_col: Hsla = rgb(if is_dark { 0x7d7aff } else { 0x5856d5 }).into();
                        if is_rev {
                            div()
                                .id(("mm-oclz", seed * 256 + si))
                                .px(px(2.))
                                .border_b_2()
                                .border_color(design::alpha(cloze_col, 0.55))
                                .text_size(px(font_size))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cloze_col)
                                .cursor_pointer()
                                .hover(|s| s.bg(design::alpha(cloze_col, 0.08)))
                                .on_click(cx.listener(move |e, _, _, cx| {
                                    e.mindmaps.cloze_revealed.remove(&key_click);
                                    cx.notify();
                                }))
                                .child(seg)
                                .into_any_element()
                        } else {
                            div()
                                .id(("mm-oclz", seed * 256 + si))
                                .min_w(px(28.))
                                .px(px(2.))
                                .border_b_2()
                                .border_color(cloze_col)
                                .text_size(px(font_size))
                                .text_color(transparent_black())
                                .cursor_pointer()
                                .hover(|s| s.bg(design::alpha(cloze_col, 0.08)))
                                .on_click(cx.listener(move |e, _, _, cx| {
                                    e.mindmaps.cloze_revealed.insert(key_click.clone());
                                    cx.notify();
                                }))
                                .child(seg)
                                .into_any_element()
                        }
                    } else if sp.style.is_tag {
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded_full()
                            .bg(design::alpha(accent, if is_dark { 0.22 } else { 0.12 }))
                            .text_size(px((font_size * 0.86).max(11.)))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent)
                            .child(seg)
                            .into_any_element()
                    } else {
                        let fg = if let Some(col) = sp.style.color {
                            let c: Hsla = rgb(col.hex(is_dark)).into();
                            if done { design::alpha(c, 0.52) } else { c }
                        } else {
                            base_fg
                        };
                        let weight = if is_title || sp.style.bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
                        div()
                            .text_size(px(font_size))
                            .font_weight(weight)
                            .text_color(fg)
                            .when(sp.style.italic, |d| d.italic())
                            .when(sp.style.underline, |d| d.underline())
                            .when(done || sp.style.strikethrough, |d| d.line_through())
                            .when_some(sp.style.highlight, |d, hc| {
                                let (hex, a) = hc.canvas_bg(dark());
                                d.px(px(3.)).rounded(px(3.)).bg(design::alpha(rgb(hex).into(), a))
                            })
                            .child(seg)
                            .into_any_element()
                    }
                }))
                .into_any_element()
        };

        let render_note_block = |row: &FlatRow, accent: Hsla, cx: &mut Context<Self>| -> Option<AnyElement> {
            let nt = row.note.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
            let mut body_children: Vec<AnyElement> = vec![];
            if row.is_card {
                for bl in parse_card_body(nt) {
                    let seed = alloc_seed();
                    if bl.bullet == CardBulletKind::Divider {
                        body_children.push(div().my(px(4.)).h(px(1.)).bg(design::color::border()).into_any_element());
                        continue;
                    }
                    let indent = (bl.indent_level as f32) * 14.;
                    let (fs, is_head) = match bl.bullet {
                        CardBulletKind::Heading(1) => (14.5, true),
                        CardBulletKind::Heading(2) => (13.5, true),
                        CardBulletKind::Heading(_) => (13., true),
                        _ => (12.5, false),
                    };
                    let is_done = bl.bullet == CardBulletKind::Todo(true);
                    let line_el = render_parsed_line(
                        seed, &row.id, &bl.parsed, row.note_cloze_base, fs, is_head, is_done,
                        bl.bullet == CardBulletKind::Quote, accent, None, cx,
                    );
                    let prefix: Option<AnyElement> = match bl.bullet {
                        CardBulletKind::Dot => Some(div().mt(px(7.)).size(px(4.5)).rounded_full().bg(design::color::muted_foreground()).into_any_element()),
                        CardBulletKind::Diamond => Some(div().text_size(px(10.)).text_color(design::color::muted_foreground()).child("◆").into_any_element()),
                        CardBulletKind::Ordered(n) => Some(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::muted_foreground()).child(format!("{n}.")).into_any_element()),
                        CardBulletKind::Todo(true) => Some(div().text_size(px(12.)).text_color(revealed_fg).child("☑").into_any_element()),
                        CardBulletKind::Todo(false) => Some(div().text_size(px(12.)).text_color(design::color::muted_foreground()).child("☐").into_any_element()),
                        _ => None,
                    };
                    body_children.push(
                        div()
                            .pl(px(indent))
                            .when(bl.bullet == CardBulletKind::Quote, |d| d.pl(px(indent + 8.)).border_l_2().border_color(design::color::border()))
                            .when(bl.bullet == CardBulletKind::Code, |d| d.px(px(6.)).py(px(2.)).rounded(px(4.)).bg(design::color::muted()))
                            .flex()
                            .items_start()
                            .gap(px(6.))
                            .children(prefix)
                            .child(div().flex_1().min_w_0().child(line_el))
                            .into_any_element(),
                    );
                }
            } else {
                let mut cur_base = row.note_cloze_base;
                for line in nt.lines() {
                    let seed = alloc_seed();
                    let parsed = parse_inline_rich(line);
                    let cnt = inline_cloze_count(line);
                    body_children.push(render_parsed_line(seed, &row.id, &parsed, cur_base, 12.5, false, false, true, accent, None, cx));
                    cur_base += cnt;
                }
            }
            Some(
                div()
                    .mt(px(4.))
                    .pl(px(10.))
                    .border_l_2()
                    .border_color(if row.is_card { design::alpha(accent, 0.55) } else { design::color::border() })
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .children(body_children)
                    .into_any_element(),
            )
        };

        let render_table_block = |row: &FlatRow, accent: Hsla, cx: &mut Context<Self>| -> Option<AnyElement> {
            let tbl = row.table.as_ref()?;
            let mut cell_base = row.table_cloze_base;
            let mut row_els: Vec<AnyElement> = vec![];
            for (ri, r) in tbl.rows.iter().enumerate() {
                let mut cell_els: Vec<AnyElement> = vec![];
                for (ci, cell) in r.iter().enumerate() {
                    if cell.is_covered() { continue; }
                    let this_base = cell_base;
                    if cell.text.contains("{{") {
                        cell_base += inline_cloze_count(&cell.text);
                    }
                    let seed = alloc_seed();
                    let is_head = (tbl.header_row && ri == 0) || (tbl.header_col && ci == 0);
                    let parsed = parse_inline_rich(&cell.text);
                    let el = render_parsed_line(seed, &row.id, &parsed, this_base, 12., is_head, false, false, accent, Some(" "), cx);
                    cell_els.push(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(7.))
                            .py(px(4.))
                            .when(is_head, |d| d.bg(design::color::muted()))
                            .when(ci > 0, |d| d.border_l_1().border_color(design::color::border()))
                            .child(el)
                            .into_any_element(),
                    );
                }
                row_els.push(
                    div()
                        .flex()
                        .w_full()
                        .when(ri > 0, |d| d.border_t_1().border_color(design::color::border()))
                        .children(cell_els)
                        .into_any_element(),
                );
            }
            Some(
                div()
                    .mt(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(design::color::border())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(row_els)
                    .into_any_element(),
            )
        };

        let render_extras = |row: &FlatRow, accent: Hsla, cx: &mut Context<Self>| -> Option<AnyElement> {
            let mut pills: Vec<AnyElement> = vec![];
            let items: [(&str, Option<&str>, usize); 3] = [
                ("标注", row.callout.as_deref(), row.callout_cloze_base),
                ("外框", row.boundary.as_deref(), row.boundary_cloze_base),
                ("概要", row.summary.as_deref(), row.summary_cloze_base),
            ];
            for (lbl, txt_opt, base) in items {
                let Some(txt) = txt_opt.map(str::trim).filter(|s| !s.is_empty()) else { continue };
                let seed = alloc_seed();
                let parsed = parse_inline_rich(txt);
                pills.push(
                    div()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(5.))
                        .bg(design::alpha(accent, if is_dark { 0.14 } else { 0.08 }))
                        .border_1()
                        .border_color(design::alpha(accent, 0.35))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(accent).child(lbl))
                        .child(render_parsed_line(seed, &row.id, &parsed, base, 12., false, false, false, accent, None, cx))
                        .into_any_element(),
                );
            }
            if pills.is_empty() { None } else {
                Some(div().mt(px(4.)).flex().flex_wrap().gap(px(6.)).children(pills).into_any_element())
            }
        };

        let mut list_items: Vec<AnyElement> = Vec::with_capacity(rows.len());
        for row in rows {
            let accent = branch_color(map.theme, row.branch_index);
            let done = row.todo == Some(true);
            let title_seed = alloc_seed();
            let parsed_title = parse_inline_rich(&row.text);
            let note_el = render_note_block(&row, accent, cx);
            let table_el = render_table_block(&row, accent, cx);
            let extras_el = render_extras(&row, accent, cx);
            if row.depth == 0 {
                let title_el = render_parsed_line(title_seed, &row.id, &parsed_title, 0, 24., true, done, false, design::color::primary(), Some(tr("主题", "Topic")), cx);
                list_items.push(
                    div()
                        .mb(px(18.))
                        .flex()
                        .flex_col()
                        .child(title_el)
                        .children(note_el)
                        .children(table_el)
                        .children(extras_el)
                        .into_any_element(),
                );
            } else {
                let indent = ((row.depth - 1) as f32) * 24.;
                let fs = if row.depth == 1 { 15. } else { 14. };
                let line_el = render_parsed_line(title_seed, &row.id, &parsed_title, 0, fs, row.depth == 1, done, false, accent, Some(tr("主题", "Topic")), cx);
                let marker = match row.todo {
                    Some(true) => div()
                        .mt(px(4.))
                        .size(px(13.))
                        .rounded(px(3.))
                        .bg(accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(9.5))
                        .text_color(rgb(0xffffff))
                        .child("✓")
                        .into_any_element(),
                    Some(false) => div()
                        .mt(px(4.))
                        .size(px(13.))
                        .rounded(px(3.))
                        .border_1()
                        .border_color(accent)
                        .into_any_element(),
                    None => div()
                        .mt(px(8.))
                        .size(px(5.5))
                        .rounded_full()
                        .bg(design::alpha(accent, if row.depth == 1 { 0.9 } else { 0.55 }))
                        .into_any_element(),
                };
                let num_el = row.number.map(|num| {
                    div()
                        .text_size(px(fs))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .child(num)
                });
                list_items.push(
                    div()
                        .pl(px(indent))
                        .py(px(if row.depth == 1 { 6. } else { 4. }))
                        .flex()
                        .items_start()
                        .gap(px(9.))
                        .child(marker)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .children(num_el)
                                        .child(line_el),
                                )
                                .children(note_el)
                                .children(table_el)
                                .children(extras_el),
                        )
                        .into_any_element(),
                );
            }
        }

        // Cross-branch relationship labels containing clozes
        let rel_cloze_rows: Vec<AnyElement> = map.relationships.iter().filter_map(|rel| {
            let lbl = rel.label.as_deref().map(str::trim).filter(|s| s.contains("{{"))?;
            let seed = alloc_seed();
            let key_id = MindMap::rel_cloze_key(&rel.id);
            let parsed = parse_inline_rich(lbl);
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().text_size(px(11.5)).text_color(design::color::muted_foreground()).child("⇢"))
                    .child(render_parsed_line(seed, &key_id, &parsed, 0, 12.5, false, false, false, design::color::primary(), None, cx))
                    .into_any_element(),
            )
        }).collect();
        if !rel_cloze_rows.is_empty() {
            list_items.push(
                div()
                    .mt(px(14.))
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(design::color::border())
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(design::color::muted_foreground()).child(tr("关联连线挖空", "Relationship Clozes")))
                    .children(rel_cloze_rows)
                    .into_any_element(),
            );
        }

        div()
            .id("mm-outline-cloze-scroll")
            .key_context("MindMapOutlineCloze")
            .track_focus(focus)
            .size_full()
            .overflow_y_scroll()
            .bg(design::color::background())
            .on_action(cx.listener(|e, _: &Escape, window, cx| {
                if e.mindmaps.cloze_mode {
                    e.toggle_outline_cloze(window, cx);
                }
            }))
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .pt(px(64.))
                    .pb(px(96.))
                    .px(px(40.))
                    .flex()
                    .flex_col()
                    .children(list_items),
            )
            .into_any_element()
    }

    fn render_attachment_drawer(&self, map: &Arc<MindMap>, view: Option<&Entity<MindMapView>>, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = &self.mindmaps.att_drawer else { return div().into_any_element(); };
        let sel_node_id = view.map(|v| v.read(cx).selected_node_id());
        let active_att = d.active_id.as_deref().and_then(|id| map.attachment(id)).cloned();
        let side = self.mindmaps.att_side;
        let drawer_w = self.mindmaps.att_width;
        let follow = self.mindmaps.att_follow;

        let active_title = active_att.as_ref().map(|a| {
            let cnt = a.name.chars().count();
            if cnt <= 20 { a.name.clone() } else { format!("{}…", a.name.chars().take(19).collect::<String>()) }
        }).unwrap_or_else(|| tr("附件与库内笔记", "Attachments & Notes").to_string());
        let active_icon = active_att.as_ref().map_or("ft-attach", |a| {
            if a.kind == MapAttachmentKind::LibraryNote { "file-text" } else { "ft-attach" }
        });

        let linked_nodes = active_att.as_ref()
            .map(|a| map.nodes_for_attachment(&a.id, None))
            .unwrap_or_default();
        let linked_count = linked_nodes.len();

        let is_pdf = active_att.as_ref().is_some_and(|a| super::file::kind_of(&a.name) == super::file::Kind::Pdf);
        let current_page_anchor = if is_pdf { Some(d.page.max(1)) } else { None };
        let already_linked_to_sel = active_att.as_ref().is_some_and(|a| {
            sel_node_id.as_deref().and_then(|sid| map.find(sid)).is_some_and(|n| {
                n.attachments.iter().any(|r| r.attachment_id == a.id && r.page == current_page_anchor)
            })
        });

        let abs_path = active_att.as_ref().and_then(|a| resolve_attachment_path(&a.path));

        // 1. Compact 40px header bar
        let header = div()
            .h(px(40.))
            .flex_none()
            .px(px(10.))
            .border_b_1()
            .border_color(design::color::border())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        Button::ghost("mm-att-switcher")
                            .sized(ButtonSize::Sm)
                            .icon(active_icon)
                            .label(format!("{active_title} ▾"))
                            .tip(tr("切换附件或添加外部文件 / 库内笔记", "Switch or add attachment / library note"), None)
                            .on_click(cx.listener(|e, _, _, cx| {
                                if let Some(dr) = &mut e.mindmaps.att_drawer {
                                    dr.show_switcher = !dr.show_switcher;
                                    dr.show_note_picker = false;
                                    dr.show_linked_nodes = false;
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .when(active_att.is_some(), |r| {
                        r.child(
                            Toggle::new("mm-att-linked-nodes")
                                .label(format!("{} {linked_count}", tr("关联", "Refs")))
                                .pressed(d.show_linked_nodes)
                                .tip(tr("查看并跳转所有关联到此附件的导图节点", "View & jump to nodes linked to this attachment"), None)
                                .on_click(cx.listener(|e, _, _, cx| {
                                    if let Some(dr) = &mut e.mindmaps.att_drawer {
                                        dr.show_linked_nodes = !dr.show_linked_nodes;
                                        dr.show_switcher = false;
                                        dr.show_note_picker = false;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        Toggle::new("mm-att-follow")
                            .icon(if follow { "pin-filled" } else { "pin" })
                            .pressed(follow)
                            .tip(tr("跟随选中节点自动切换关联附件与页码", "Follow selected node's attachment & page"), None)
                            .on_click(cx.listener(|e, _, window, cx| {
                                e.mindmaps.att_follow = !e.mindmaps.att_follow;
                                if e.mindmaps.att_follow
                                    && let Some((_, v, _)) = &e.mindmaps.open
                                {
                                    let sel = v.read(cx).selected_node_id();
                                    e.follow_node_attachment(&sel, window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::ghost("mm-att-dock-side")
                            .sized(ButtonSize::Sm)
                            .icon(if side == DrawerSide::Left { "arrow-right" } else { "arrow-left" })
                            .tip(
                                if side == DrawerSide::Left {
                                    tr("移至右侧停靠", "Dock to right side")
                                } else {
                                    tr("移至左侧停靠", "Dock to left side")
                                },
                                None,
                            )
                            .on_click(cx.listener(|e, _, _, cx| {
                                e.mindmaps.att_side = match e.mindmaps.att_side {
                                    DrawerSide::Left => DrawerSide::Right,
                                    DrawerSide::Right => DrawerSide::Left,
                                };
                                save_drawer_prefs(e.mindmaps.att_side == DrawerSide::Right, e.mindmaps.att_width);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::ghost("mm-att-close")
                            .sized(ButtonSize::Sm)
                            .icon("x")
                            .tip(tr("关闭附件抽屉（立即释放预览缓存）", "Close drawer (releases cache)"), None)
                            .on_click(cx.listener(|e, _, window, cx| e.close_attachment_drawer(window, cx))),
                    ),
            );

        // 2. Sub-toolbar for active attachment (PDF page nav / zoom / link-to-node / new card)
        let sub_bar = active_att.as_ref().map(|att| {
            let aid_bind = att.id.clone();
            let aid_card = att.id.clone();
            let att_name_card = att.name.clone();
            let pg_anchor = current_page_anchor;
            let abs_ql = abs_path.clone();
            let page_cur = d.page.max(1);
            let page_tot = d.page_count.unwrap_or(1).max(1);
            let zoom_pct = (d.pdf_zoom * 100.).round() as u32;
            div()
                .h(px(34.))
                .flex_none()
                .px(px(10.))
                .border_b_1()
                .border_color(design::color::border())
                .bg(design::alpha(design::color::secondary(), 0.45))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .when(is_pdf, |b| {
                            let jump_field = d.page_jump.as_ref().map(|(f, _)| f.clone());
                            b.child(
                                Button::ghost("mm-pdf-prev")
                                    .sized(ButtonSize::Sm)
                                    .label("‹")
                                    .disabled(page_cur <= 1)
                                    .on_click(cx.listener(|e, _, _, cx| e.step_pdf_page(-1, cx))),
                            )
                            .child(if let Some(jf) = jump_field {
                                div()
                                    .w(px(46.))
                                    .h(px(22.))
                                    .px(px(4.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(design::color::ring())
                                    .bg(design::color::background())
                                    .flex()
                                    .items_center()
                                    .child(jf)
                                    .into_any_element()
                            } else {
                                div()
                                    .id("mm-pdf-page-btn")
                                    .px(px(5.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .hover(|s| s.bg(design::color::accent()))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(design::color::foreground())
                                    .tip(tr("点击输入页码快速跳转", "Click to jump to page number"), None)
                                    .on_click(cx.listener(|e, _, window, cx| e.begin_pdf_page_jump(window, cx)))
                                    .child(format!("P.{page_cur}/{page_tot}"))
                                    .into_any_element()
                            })
                            .child(
                                Button::ghost("mm-pdf-next")
                                    .sized(ButtonSize::Sm)
                                    .label("›")
                                    .disabled(page_cur >= page_tot)
                                    .on_click(cx.listener(|e, _, _, cx| e.step_pdf_page(1, cx))),
                            )
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Button::ghost("mm-pdf-zout")
                                    .sized(ButtonSize::Sm)
                                    .label("−")
                                    .on_click(cx.listener(|e, _, _, cx| e.step_pdf_zoom(-0.15, cx))),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(design::color::muted_foreground())
                                    .child(format!("{zoom_pct}%")),
                            )
                            .child(
                                Button::ghost("mm-pdf-zin")
                                    .sized(ButtonSize::Sm)
                                    .label("+")
                                    .on_click(cx.listener(|e, _, _, cx| e.step_pdf_zoom(0.15, cx))),
                            )
                        })
                        .when(!is_pdf && att.kind == MapAttachmentKind::LibraryNote, |b| {
                            b.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(design::color::muted_foreground())
                                    .child(tr("库内笔记 · 实时同步", "Library note · Live sync")),
                            )
                        })
                        .when(!is_pdf && att.kind == MapAttachmentKind::External, |b| {
                            b.when_some(abs_ql, |b2, p| {
                                b2.child(
                                    Button::ghost("mm-att-ql")
                                        .sized(ButtonSize::Sm)
                                        .icon("eye")
                                        .label("Quick Look")
                                        .on_click(move |_, _, _| super::file::quick_look(&p)),
                                )
                            })
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(is_pdf && view.is_some(), |r| {
                            r.child(
                                Toggle::new("mm-pdf-crop-mode")
                                    .icon("image")
                                    .label(tr("框选", "Crop"))
                                    .pressed(d.pdf_crop_mode)
                                    .tip(tr("在 PDF 页面上拖拽框选截图，自动生成知识卡片并绑定当前页码", "Drag a box on the PDF to crop a visual excerpt into a new Study Card"), None)
                                    .on_click(cx.listener(|e, _, _, cx| {
                                        if let Some(dr) = &mut e.mindmaps.att_drawer {
                                            dr.pdf_crop_mode = !dr.pdf_crop_mode;
                                            dr.pdf_crop_drag = None;
                                            cx.notify();
                                        }
                                    })),
                            )
                        })
                        .when_some(view.cloned(), |r, view_l| {
                            let view_c = view_l.clone();
                            r.child(
                                Button::ghost("mm-att-bind-node")
                                    .sized(ButtonSize::Sm)
                                    .icon("ft-link")
                                    .label(if already_linked_to_sel {
                                        tr("已绑定", "Linked")
                                    } else if pg_anchor.is_some() {
                                        tr("绑此页", "Link page")
                                    } else {
                                        tr("绑节点", "Link node")
                                    })
                                    .tip(tr("将当前附件/页码绑定到导图选中节点（再次点击取消绑定）", "Link/unlink current attachment & page on selected node"), None)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        view_l.update(cx, |v, cx| {
                                            if already_linked_to_sel {
                                                v.unlink_selected_attachment(&aid_bind, pg_anchor, cx);
                                            } else {
                                                v.link_selected_to_attachment(&aid_bind, pg_anchor, cx);
                                            }
                                        });
                                    })),
                            )
                            .child(
                                Button::outline("mm-att-new-card")
                                    .sized(ButtonSize::Sm)
                                    .icon("sticky-note")
                                    .label(tr("+ 建卡片", "+ Card"))
                                    .tip(tr("在选中节点下新建知识卡片并自动关联当前附件与页码", "Create a new Study Card child linked to this attachment/page"), None)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        let base_stem = PathBuf::from(&att_name_card)
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or(&att_name_card)
                                            .to_string();
                                        let title = match pg_anchor {
                                            Some(p) => format!("{base_stem} · P.{p}"),
                                            None => base_stem,
                                        };
                                        view_c.update(cx, |v, cx| {
                                            v.add_card_from_attachment(title, None, &aid_card, pg_anchor, cx);
                                        });
                                    })),
                            )
                        }),
                )
        });

        // 3. Optional inline dropdown overlay (Switcher / Library Note Picker / Reverse-linked Nodes)
        let dropdown: Option<AnyElement> = if d.show_switcher {
            let atts = map.attachments.clone();
            let active_id_cur = d.active_id.clone();
            Some(
                div()
                    .id("mm-att-switcher-panel")
                    .border_b_1()
                    .border_color(design::color::border())
                    .bg(design::color::popover())
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Button::outline("mm-att-add-ext")
                                    .sized(ButtonSize::Sm)
                                    .icon("ft-attach")
                                    .label(tr("+ 外部文件", "+ External file"))
                                    .on_click(cx.listener(|e, _, window, cx| e.pick_external_attachment(window, cx))),
                            )
                            .child(
                                Button::outline("mm-att-add-lib")
                                    .sized(ButtonSize::Sm)
                                    .icon("file-text")
                                    .label(tr("+ 库内笔记", "+ Library note"))
                                    .on_click(cx.listener(|e, _, _, cx| {
                                        if let Some(dr) = &mut e.mindmaps.att_drawer {
                                            dr.library_notes = list_library_notes();
                                            dr.show_switcher = false;
                                            dr.show_note_picker = true;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .when(!atts.is_empty(), |col| {
                        col.child(
                            div()
                                .id("mm-att-list-scroll")
                                .max_h(px(220.))
                                .overflow_y_scroll()
                                .mt(px(4.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .children(atts.into_iter().enumerate().map(|(i, a)| {
                                    let is_cur = active_id_cur.as_deref() == Some(a.id.as_str());
                                    let aid_sel = a.id.clone();
                                    let aid_rm = a.id.clone();
                                    let ref_cnt = map.nodes_for_attachment(&a.id, None).len();
                                    let ic = if a.kind == MapAttachmentKind::LibraryNote { "file-text" } else { "ft-attach" };
                                    div()
                                        .id(("mm-att-row", i))
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded(px(6.))
                                        .bg(if is_cur { design::color::accent() } else { transparent_black() })
                                        .hover(|s| s.bg(design::color::accent()))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |e, _, window, cx| {
                                            e.select_attachment_in_drawer(aid_sel.clone(), None, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(crate::ui::icon(ic, 13., design::color::muted_foreground()))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(12.))
                                                        .text_color(design::color::foreground())
                                                        .truncate()
                                                        .child(a.name),
                                                )
                                                .when(ref_cnt > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(5.))
                                                            .rounded_full()
                                                            .bg(design::color::secondary())
                                                            .text_size(px(10.5))
                                                            .text_color(design::color::muted_foreground())
                                                            .child(format!("{ref_cnt}")),
                                                    )
                                                }),
                                        )
                                        .child(
                                            Button::ghost(("mm-att-rm", i))
                                                .sized(ButtonSize::Sm)
                                                .icon("x")
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .on_click(cx.listener(move |e, _, window, cx| {
                                                    e.remove_attachment_in_active_map(&aid_rm, window, cx);
                                                })),
                                        )
                                })),
                        )
                    })
                    .into_any_element(),
            )
        } else if d.show_note_picker {
            let notes = d.library_notes.clone();
            Some(
                div()
                    .id("mm-att-note-picker")
                    .border_b_1()
                    .border_color(design::color::border())
                    .bg(design::color::popover())
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(design::color::muted_foreground())
                                    .child(tr("选择库内笔记关联到当前节点", "Pick a library note to link")),
                            )
                            .child(
                                Button::ghost("mm-att-np-back")
                                    .sized(ButtonSize::Sm)
                                    .icon("x")
                                    .on_click(cx.listener(|e, _, _, cx| {
                                        if let Some(dr) = &mut e.mindmaps.att_drawer {
                                            dr.show_note_picker = false;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(if notes.is_empty() {
                        div()
                            .py(px(12.))
                            .text_center()
                            .text_size(px(12.))
                            .text_color(design::color::muted_foreground())
                            .child(tr("当前知识库还没有可关联的 Markdown / 文档笔记", "No Markdown or document notes in this library yet"))
                            .into_any_element()
                    } else {
                        div()
                            .id("mm-att-np-scroll")
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(notes.into_iter().enumerate().map(|(i, entry)| {
                                let name = entry.name.clone();
                                let rel = entry.rel_path.clone();
                                div()
                                    .id(("mm-att-np-item", i))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .hover(|s| s.bg(design::color::accent()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .on_click(cx.listener(move |e, _, window, cx| {
                                        e.attach_library_note(entry.clone(), window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(crate::ui::icon("file-text", 13., design::color::muted_foreground()))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(12.))
                                                    .text_color(design::color::foreground())
                                                    .truncate()
                                                    .child(name),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(design::color::muted_foreground())
                                            .child(rel),
                                    )
                            }))
                            .into_any_element()
                    })
                    .into_any_element(),
            )
        } else if d.show_linked_nodes {
            let v_jump = view.cloned();
            let cur_pg = current_page_anchor;
            Some(
                div()
                    .id("mm-att-refs-panel")
                    .border_b_1()
                    .border_color(design::color::border())
                    .bg(design::color::popover())
                    .p(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(design::color::muted_foreground())
                            .child(tr("点击节点定位（高亮为当前页关联节点）", "Click a node to locate (highlighted = current page)")),
                    )
                    .child(if linked_nodes.is_empty() {
                        div()
                            .py(px(10.))
                            .text_size(px(12.))
                            .text_color(design::color::muted_foreground())
                            .child(tr("暂无节点绑定此附件，可点击下方「绑节点 / 绑此页」", "No nodes linked yet — use Link node below"))
                            .into_any_element()
                    } else {
                        div()
                            .id("mm-att-refs-scroll")
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(linked_nodes.into_iter().enumerate().map(|(i, (nid, title, pg))| {
                                let v_click = v_jump.clone();
                                let nid_click = nid.clone();
                                let active_pg_jump = pg;
                                let aid_jump = active_att.as_ref().map(|a| a.id.clone());
                                let is_cur_page_ref = cur_pg.is_some() && pg == cur_pg;
                                div()
                                    .id(("mm-att-ref-row", i))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .bg(if is_cur_page_ref { design::alpha(design::color::primary(), 0.10) } else { transparent_black() })
                                    .hover(|s| s.bg(design::color::accent()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .on_click(cx.listener(move |e, _, window, cx| {
                                        if let Some(v) = &v_click {
                                            v.update(cx, |v, cx| v.focus_and_center_node(&nid_click, cx));
                                        }
                                        if let (Some(aid), Some(p)) = (aid_jump.clone(), active_pg_jump) {
                                            e.select_attachment_in_drawer(aid, Some(p), window, cx);
                                        }
                                        if let Some(dr) = &mut e.mindmaps.att_drawer {
                                            dr.show_linked_nodes = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(12.))
                                            .font_weight(if is_cur_page_ref { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                                            .text_color(design::color::foreground())
                                            .truncate()
                                            .child(title),
                                    )
                                    .when_some(pg, |r, p| {
                                        r.child(
                                            div()
                                                .px(px(5.))
                                                .rounded(px(4.))
                                                .bg(if is_cur_page_ref { design::color::primary() } else { design::color::secondary() })
                                                .text_size(px(10.5))
                                                .text_color(if is_cur_page_ref { design::color::primary_foreground() } else { design::color::muted_foreground() })
                                                .child(format!("P.{p}")),
                                        )
                                    })
                            }))
                            .into_any_element()
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        // 4. Main lazy-loaded preview viewport
        let body: AnyElement = if let Some(att) = &active_att {
            if let Some(note_sess) = &d.note_session {
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(note_sess.editor.clone())
                    .into_any_element()
            } else if is_pdf {
                if let Some(p) = &abs_path {
                    let tw = self.pdf_target_width_px();
                    let key = (p.clone(), d.page.max(1), tw);
                    let rendered = d.pdf_cache.peek(&key);
                    let loading = d.pdf_cache.is_loading(&key);
                    let disp_w = ((drawer_w - 28.).max(240.) * d.pdf_zoom).round();
                    let pdf_fh = d.pdf_focus.clone();
                    let pdf_fh_click = pdf_fh.clone();
                    div()
                        .id("mm-att-pdf-scroll")
                        .track_focus(&pdf_fh)
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .bg(design::alpha(design::color::secondary(), if dark() { 0.35 } else { 0.65 }))
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.focus(&pdf_fh_click, cx);
                            cx.stop_propagation();
                        })
                        .on_key_down(cx.listener(|e, ev: &KeyDownEvent, window, cx| {
                            if e.mindmaps.att_drawer.as_ref().is_some_and(|d| d.page_jump.is_some()) {
                                return;
                            }
                            match ev.keystroke.key.as_str() {
                                "left" | "pageup" => {
                                    e.step_pdf_page(-1, cx);
                                    cx.stop_propagation();
                                }
                                "right" | "pagedown" => {
                                    e.step_pdf_page(1, cx);
                                    cx.stop_propagation();
                                }
                                "escape" => {
                                    if let Some(dr) = &mut e.mindmaps.att_drawer
                                        && dr.pdf_crop_mode
                                    {
                                        dr.pdf_crop_mode = false;
                                        dr.pdf_crop_drag = None;
                                        cx.notify();
                                    } else {
                                        e.close_attachment_drawer(window, cx);
                                    }
                                    cx.stop_propagation();
                                }
                                _ => {}
                            }
                        }))
                        .child(if let Some(ri) = rendered {
                            let sz = ri.size(0);
                            let aspect = if sz.width.0 > 0 { sz.height.0 as f32 / sz.width.0 as f32 } else { 1.414 };
                            let disp_h = (disp_w * aspect).round();
                            let crop_on = d.pdf_crop_mode;
                            let crop_drag = d.pdf_crop_drag;
                            let page_bounds_cell = d.pdf_page_bounds.clone();
                            let crop_overlay = crop_drag.and_then(|(a, b)| {
                                let pb = page_bounds_cell.get();
                                let ox = f32::from(pb.origin.x);
                                let oy = f32::from(pb.origin.y);
                                let x = (a[0].min(b[0]) - ox).max(0.);
                                let y = (a[1].min(b[1]) - oy).max(0.);
                                let w = (a[0] - b[0]).abs();
                                let h = (a[1] - b[1]).abs();
                                (w > 2. && h > 2.).then(|| {
                                    div()
                                        .absolute()
                                        .left(px(x))
                                        .top(px(y))
                                        .w(px(w))
                                        .h(px(h))
                                        .border_2()
                                        .border_color(design::color::primary())
                                        .bg(design::alpha(design::color::primary(), 0.14))
                                        .rounded(px(3.))
                                })
                            });
                            div()
                                .id("mm-att-pdf-page-box")
                                .relative()
                                .w(px(disp_w))
                                .h(px(disp_h))
                                .bg(gpui::white())
                                .rounded(px(4.))
                                .border_1()
                                .border_color(if crop_on { design::color::primary() } else { design::color::border() })
                                .shadow(design::shadow::frame())
                                .overflow_hidden()
                                .when(crop_on, |el| el.cursor(CursorStyle::Crosshair))
                                .child(img(ri).size_full().object_fit(ObjectFit::Contain))
                                .child(
                                    canvas(
                                        move |bounds, _, _| { page_bounds_cell.set(bounds); },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                                .children(crop_overlay)
                                .when(crop_on, |el| {
                                    el.on_mouse_down(MouseButton::Left, cx.listener(|e, ev: &MouseDownEvent, _, cx| {
                                        if let Some(dr) = &mut e.mindmaps.att_drawer {
                                            let pt = [f32::from(ev.position.x), f32::from(ev.position.y)];
                                            dr.pdf_crop_drag = Some((pt, pt));
                                            cx.notify();
                                        }
                                        cx.stop_propagation();
                                    }))
                                    .on_mouse_move(cx.listener(|e, ev: &MouseMoveEvent, _, cx| {
                                        if let Some(dr) = &mut e.mindmaps.att_drawer
                                            && let Some((a, _)) = dr.pdf_crop_drag
                                        {
                                            dr.pdf_crop_drag = Some((a, [f32::from(ev.position.x), f32::from(ev.position.y)]));
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_up(MouseButton::Left, cx.listener(|e, _, _, cx| {
                                        e.finish_pdf_crop(cx);
                                    }))
                                })
                                .into_any_element()
                        } else {
                            div()
                                .w(px(disp_w))
                                .h(px((disp_w * 1.35).min(560.)))
                                .bg(design::color::background())
                                .rounded(px(4.))
                                .border_1()
                                .border_color(design::color::border())
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(8.))
                                .text_size(px(12.5))
                                .text_color(design::color::muted_foreground())
                                .child(if loading {
                                    tr("正在渲染 PDF 页面…", "Rendering PDF page…")
                                } else {
                                    tr("此平台暂不支持内嵌 PDF 渲染，可点击 Quick Look 或系统打开", "Inline PDF preview unavailable — open with Quick Look")
                                })
                                .into_any_element()
                        })
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p(px(20.))
                        .text_size(px(12.5))
                        .text_color(design::color::muted_foreground())
                        .child(tr("找不到本地附件文件（可能已被移动或删除）", "Attachment file not found"))
                        .into_any_element()
                }
            } else if super::file::kind_of(&att.name) == super::file::Kind::Image
                && let Some(p) = abs_path.clone()
            {
                div()
                    .id("mm-att-img-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .bg(design::alpha(design::color::secondary(), 0.5))
                    .p(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(p).max_w_full().rounded(px(6.)).border_1().border_color(design::color::border()))
                    .into_any_element()
            } else {
                let kind = super::file::kind_of(&att.name);
                let sz_label = abs_path.as_ref()
                    .and_then(|p| std::fs::metadata(p).ok())
                    .map(|m| super::file::format_size(m.len()))
                    .unwrap_or_default();
                let p_ql = abs_path.clone();
                let p_open = abs_path.clone();
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(super::file::type_icon(kind, 44.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(design::color::foreground())
                            .text_center()
                            .child(att.name.clone()),
                    )
                    .when(!sz_label.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(design::color::muted_foreground())
                                .child(sz_label),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .mt(px(4.))
                            .when_some(p_ql, |r, p| {
                                r.child(
                                    Button::outline("mm-att-card-ql")
                                        .sized(ButtonSize::Sm)
                                        .icon("eye")
                                        .label(tr("Quick Look 预览", "Quick Look"))
                                        .on_click(move |_, _, _| super::file::quick_look(&p)),
                                )
                            })
                            .when_some(p_open, |r, p| {
                                r.child(
                                    Button::ghost("mm-att-card-open")
                                        .sized(ButtonSize::Sm)
                                        .label(tr("默认应用打开", "Open with system"))
                                        .on_click(cx.listener(move |e, _, _, cx| e.open_file(Some(&p), cx))),
                                )
                            }),
                    )
                    .into_any_element()
            }
        } else {
            // Calm Quiet.md empty state
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p(px(24.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(crate::ui::icon("ft-attach", 28., design::color::muted_foreground()))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(design::color::foreground())
                        .child(tr("同屏对照附件与库内笔记", "Reference Attachments & Library Notes")),
                )
                .child(
                    div()
                        .max_w(px(280.))
                        .text_center()
                        .text_size(px(12.))
                        .text_color(design::color::muted_foreground())
                        .child(tr("挂接 PDF / 图片 / 文档或库内已有笔记，与导图节点及页码双向联动定位。", "Attach PDFs, images, files, or library notes and link them directly to mind map nodes & pages.")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mt(px(4.))
                        .child(
                            Button::outline("mm-att-empty-ext")
                                .sized(ButtonSize::Sm)
                                .icon("ft-attach")
                                .label(tr("+ 添加外部文件", "+ External file"))
                                .on_click(cx.listener(|e, _, window, cx| e.pick_external_attachment(window, cx))),
                        )
                        .child(
                            Button::outline("mm-att-empty-lib")
                                .sized(ButtonSize::Sm)
                                .icon("file-text")
                                .label(tr("+ 关联库内笔记", "+ Library note"))
                                .on_click(cx.listener(|e, _, _, cx| {
                                    if let Some(dr) = &mut e.mindmaps.att_drawer {
                                        dr.library_notes = list_library_notes();
                                        dr.show_note_picker = true;
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .into_any_element()
        };

        div()
            .id("mm-att-drawer")
            .w(px(drawer_w))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .when(side == DrawerSide::Left, |el| el.border_r_1())
            .when(side == DrawerSide::Right, |el| el.border_l_1())
            .border_color(design::color::border())
            .bg(design::color::background())
            .shadow(design::shadow::plane())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drop(cx.listener(|e, paths: &ExternalPaths, window, cx| {
                e.handle_dropped_attachments(paths.paths(), window, cx);
            }))
            .child(header)
            .children(sub_bar)
            .children(dropdown)
            .child(body)
            .into_any_element()
    }

    fn wrap_with_attachment_drawer(
        &self,
        main_pane: AnyElement,
        map: &Arc<MindMap>,
        view: Option<&Entity<MindMapView>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let side = self.mindmaps.att_side;
        let drawer_el = self.render_attachment_drawer(map, view, cx);
        let resize_handle = div()
            .id("mm-att-resize-handle")
            .w(px(5.))
            .flex_none()
            .h_full()
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(|s| s.bg(design::alpha(design::color::primary(), 0.22)))
            .on_mouse_down(MouseButton::Left, cx.listener(|e, ev: &MouseDownEvent, _, cx| {
                e.mindmaps.att_resizing = Some((f32::from(ev.position.x), e.mindmaps.att_width));
                cx.stop_propagation();
            }));
        let content_pane = div().flex_1().min_w_0().h_full().overflow_hidden().child(main_pane);
        let mut split = div()
            .id("mm-att-drawer-split")
            .size_full()
            .flex()
            .flex_row()
            .overflow_hidden()
            .on_mouse_move(cx.listener(|e, ev: &MouseMoveEvent, _, cx| {
                if let Some((start_x, start_w)) = e.mindmaps.att_resizing {
                    let dx = f32::from(ev.position.x) - start_x;
                    let signed = if e.mindmaps.att_side == DrawerSide::Left { dx } else { -dx };
                    e.mindmaps.att_width = (start_w + signed).clamp(340., 740.);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|e, _, _, cx| {
                if e.mindmaps.att_resizing.take().is_some() {
                    save_drawer_prefs(e.mindmaps.att_side == DrawerSide::Right, e.mindmaps.att_width);
                    if let Some(m) = e.active_map_for_drawer(cx)
                        && let Some(aid) = e.mindmaps.att_drawer.as_ref().and_then(|d| d.active_id.clone())
                        && let Some(att) = m.attachment(&aid)
                        && super::file::kind_of(&att.name) == super::file::Kind::Pdf
                        && let Some(p) = resolve_attachment_path(&att.path)
                    {
                        e.request_active_pdf_pages(&p, cx);
                    }
                    cx.notify();
                }
            }));
        split = match side {
            DrawerSide::Left => split.child(drawer_el).child(resize_handle).child(content_pane),
            DrawerSide::Right => split.child(content_pane).child(resize_handle).child(drawer_el),
        };
        split.into_any_element()
    }

    pub(super) fn mindmap_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some((_, view, _)) = &self.mindmaps.open {
            if self.mindmaps.att_drawer.is_some() {
                let map = view.read(cx).mindmap();
                return Some(self.wrap_with_attachment_drawer(view.clone().into_any_element(), &map, Some(view), cx));
            }
            if let Some(drawer) = &self.mindmaps.card_drawer {
                return Some(
                    div()
                        .id("mm-card-drawer-split")
                        .size_full()
                        .flex()
                        .flex_row()
                        .overflow_hidden()
                        .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(view.clone()))
                        .child(
                            div()
                                .id("mm-card-drawer")
                                .w(px(480.))
                                .flex_none()
                                .h_full()
                                .flex()
                                .flex_col()
                                .border_l_1()
                                .border_color(design::color::border())
                                .bg(design::color::background())
                                .shadow(design::shadow::plane())
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .h(px(40.))
                                        .flex_none()
                                        .px(px(14.))
                                        .border_b_1()
                                        .border_color(design::color::border())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(design::color::foreground())
                                                .child(crate::ui::icon("doc-md", 14., design::color::muted_foreground()))
                                                .child(tr("知识卡片 · Markdown 精编", "Study Card · Markdown Editor")),
                                        )
                                        .child(
                                            Button::ghost("mm-card-drawer-close")
                                                .sized(ButtonSize::Sm)
                                                .icon("x")
                                                .label(tr("完成", "Done"))
                                                .tip(tr("关闭精编抽屉（已实时同步到画布）", "Close drawer (changes sync live)"), None)
                                                .on_click(cx.listener(|e, _, window, cx| e.close_card_drawer(window, cx))),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .overflow_hidden()
                                        .child(drawer.editor.clone()),
                                ),
                        )
                        .into_any_element(),
                );
            }
            return Some(view.clone().into_any_element());
        }
        let sess = self.mindmaps.outline.as_ref()?;
        let embedded = !self.mindmap_file;
        let floating_count = sess.base_map.floating.len();
        let att_count = sess.base_map.attachments.len();
        let att_open = self.mindmaps.att_drawer.is_some();
        let cloze_on = self.mindmaps.cloze_mode;
        let live_map = cloze_on.then(|| self.current_outline_mindmap(cx)).flatten();
        let (cloze_total, cloze_rev_n) = live_map.as_ref().map(|m| {
            let items = m.inline_cloze_items();
            let rev = items.iter().filter(|k| self.mindmaps.cloze_revealed.contains(*k)).count();
            (items.len(), rev)
        }).unwrap_or((0, 0));

        let outline_host = div()
            .id("mindmap-outline-host")
            .key_context("MindMapOutline")
            .relative()
            .size_full()
            .on_action(cx.listener(|e, _: &SwitchOutline, window, cx| e.switch_outline_to_mindmap(window, cx)))
            .on_action(cx.listener(|e, _: &ToggleCloze, window, cx| e.toggle_outline_cloze(window, cx)))
            .child(if let Some(map) = &live_map {
                self.render_outline_cloze_overlay(map, &sess.cloze_focus, cx)
            } else {
                div().size_full().child(sess.editor.clone()).into_any_element()
            })
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(20.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Toolbar::new("mm-outline-bar")
                            .child({
                                let t = Toggle::new("mm-outline-att")
                                    .icon("ft-attach")
                                    .pressed(att_open)
                                    .tip(tr("同屏对照附件与库内笔记（与导图共享分屏）", "Toggle attachments & library notes split pane"), None)
                                    .on_click(cx.listener(|e, _, window, cx| e.toggle_attachment_drawer(window, cx)));
                                if att_count > 0 { t.label(att_count.to_string()) } else { t }
                            })
                            .child(ButtonGroupSeparator::new())
                            .when(floating_count > 0 && !cloze_on, |t| t.child(
                                div()
                                    .id("mm-outline-flt-hint")
                                    .px(px(6.))
                                    .text_size(px(11.5))
                                    .text_color(design::color::muted_foreground())
                                    .tip(tr("自由主题已无损保留，切回思维导图可见", "Floating topics are preserved in Mind Map view"), None)
                                    .child(format!("{} {floating_count} {}", tr("含", "Includes"), tr("个自由主题", "floating"))),
                            ))
                            .when(!cloze_on, |t| t.child(
                                Button::ghost("mm-outline-wrap-cloze")
                                    .sized(ButtonSize::Sm)
                                    .icon("pen-line")
                                    .label(tr("挖空选区", "Cloze selection"))
                                    .tip(tr("将大纲中选中的文字标记/取消挖空（暖橙底色+下划线）", "Mark or unmark selected words as cloze"), None)
                                    .on_click(cx.listener(|e, _, window, cx| e.wrap_outline_cloze_selection(window, cx))),
                            ))
                            .when(cloze_on, |t| {
                                let status = if cloze_total == 0 {
                                    tr("退出挖空后用 {{关键词}} 标记空白", "Mark words with {{word}} to study").to_string()
                                } else {
                                    format!("{} {cloze_rev_n}/{cloze_total}", tr("已揭示", "Revealed"))
                                };
                                t.child(
                                    div()
                                        .px(px(6.))
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(design::color::muted_foreground())
                                        .child(status),
                                )
                                .when(cloze_total > 0, |t2| t2
                                    .child(
                                        Button::ghost("mm-oclz-all")
                                            .sized(ButtonSize::Sm)
                                            .icon("eye-open")
                                            .label(tr("全显", "Reveal all"))
                                            .on_click(cx.listener(|e, _, _, cx| {
                                                if let Some(m) = e.current_outline_mindmap(cx) {
                                                    e.mindmaps.cloze_revealed = m.inline_cloze_items().into_iter().collect();
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::ghost("mm-oclz-reset")
                                            .sized(ButtonSize::Sm)
                                            .icon("restore")
                                            .label(tr("重置", "Reset"))
                                            .on_click(cx.listener(|e, _, _, cx| {
                                                e.mindmaps.cloze_revealed.clear();
                                                cx.notify();
                                            })),
                                    ))
                            })
                            .child(
                                Toggle::new("mm-outline-cloze")
                                    .icon("cloze-mode")
                                    .label(tr("挖空", "Cloze"))
                                    .pressed(cloze_on)
                                    .tip(tr("切换大纲挖空背诵模式（与导图进度同步）", "Toggle outline cloze study mode"), Some("⇧⌘C"))
                                    .on_click(cx.listener(|e, _, window, cx| e.toggle_outline_cloze(window, cx))),
                            )
                            .child(ButtonGroupSeparator::new())
                            .child(
                                Button::primary("mm-back-to-map")
                                    .sized(ButtonSize::Sm)
                                    .icon("mindmap")
                                    .label(tr("思维导图", "Mind Map"))
                                    .tip(tr("切换回思维导图视图", "Switch to Mind Map"), Some("⇧⌘M"))
                                    .on_click(cx.listener(|e, _, window, cx| e.switch_outline_to_mindmap(window, cx))),
                            )
                            .when(embedded, |t| t.child(
                                Button::ghost("mm-outline-close")
                                    .sized(ButtonSize::Sm)
                                    .icon("x")
                                    .tip(tr("返回笔记", "Return to note"), None)
                                    .on_click(cx.listener(|e, _, window, cx| e.close_mindmap_outline(window, cx))),
                            )),
                    ),
            )
            .into_any_element();

        if self.mindmaps.att_drawer.is_some() {
            let map = self.current_outline_mindmap(cx).map(Arc::new).unwrap_or_else(|| Arc::new(sess.base_map.clone()));
            return Some(self.wrap_with_attachment_drawer(outline_host, &map, None, cx));
        }
        Some(outline_host)
    }
}
