//! 思维导图 block & standalone `.mindmap` file bridge inside `Editor`,
//! mirroring `editor/board.rs`: a standalone `.mindmap` file opens straight into
//! `MindMapView` filling the note pane, supports lossless switching to Quiet.md's
//! native `Editor` Outline mode (`⇧⌘M`) while preserving canvas undo/redo history,
//! and saves back through `Core::set_mindmap`.

use super::render::R;
use super::view::{Editor, EditorEvent};
use crate::design::{Button, ButtonSize};
use crate::editor_theme::Theme;
use crate::mindmap::{MindMapEvent, MindMapView, keys::SwitchOutline};
use crate::model::{Block, BlockId, BlockKind};
use crate::ui::TipExt;
use fdl_core::editor::core::{Pos, Selection, TITLE};
use fdl_core::mindmap::{
    MindMap, MindMapHistory, NodeId, OutlineMapping, mindmap_to_outline_doc, sync_outline_to_mindmap,
    sync_outline_to_mindmap_with_focus,
};
use gpui::*;
use std::sync::Arc;

struct OutlineSession {
    block_id: BlockId,
    editor: Entity<Editor>,
    base_map: MindMap,
    mapping: OutlineMapping,
    _sub: Subscription,
}

#[derive(Default)]
pub struct MindMapUi {
    open: Option<(BlockId, Entity<MindMapView>, Subscription)>,
    outline: Option<OutlineSession>,
    /// Last focused node ID so switching MindMap <-> Outline lands directly on the same topic.
    focused_node: Option<NodeId>,
    /// Preserved canvas undo/redo history while temporarily viewing Outline mode for the same block.
    saved_history: Option<(BlockId, MindMap, MindMapHistory)>,
    saved_once: bool,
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
        let open_btn = Button::outline(("mindmap-open", id.0))
            .sized(ButtonSize::Tool)
            .absolute()
            .top(px(10.))
            .right(px(10.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .icon("mindmap")
            .label(crate::l10n::label("编辑"))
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
        let restore_focus = self.mindmaps.focused_node.take();
        let restore_history = self.mindmaps.saved_history.take().filter(|(bid, _, _)| *bid == id);
        let standalone = self.mindmap_file;
        let read_only = self.read_only;
        let view = cx.new(|cx| {
            let mut v = if let Some((_, prev_map, history)) = restore_history {
                let mut v = MindMapView::new(Arc::new(prev_map), window, cx);
                v.restore_history(history);
                v.apply_outline_sync((*mm).clone(), restore_focus.as_deref(), cx);
                v
            } else {
                MindMapView::new(mm, window, cx)
            };
            v.set_standalone_file(standalone);
            v.set_external_read_only(read_only, cx);
            if let Some(nid) = restore_focus {
                v.focus_and_center_node(&nid, cx);
            }
            v
        });
        let sub = cx.subscribe_in(&view, window, move |e, view, ev: &MindMapEvent, window, cx| match ev {
            MindMapEvent::Close => {
                let map = view.read(cx).mindmap();
                e.close_mindmap(Some(map), window, cx);
            }
            MindMapEvent::Changed => {
                let map = view.read(cx).mindmap_with_draft(cx);
                let Some(id) = e.mindmaps.open.as_ref().map(|o| o.0) else { return };
                e.commit_mindmap_update(id, Arc::unwrap_or_clone(map), window, cx);
            }
            MindMapEvent::SwitchToOutline => {
                let map = view.read(cx).mindmap();
                let history = view.read(cx).history();
                e.mindmaps.focused_node = Some(view.read(cx).selected_node_id());
                let Some(id) = e.mindmaps.open.as_ref().map(|o| o.0) else { return };
                e.mindmaps.saved_history = Some((id, (*map).clone(), history));
                e.commit_mindmap_update(id, Arc::unwrap_or_clone(map), window, cx);
                cx.defer_in(window, move |e, window, cx| e.open_mindmap_outline(id, window, cx));
            }
        });
        self.mindmaps.saved_once = false;
        self.menu = None;
        self.slash = None;
        view.update(cx, |v, cx| v.focus(window, cx));
        self.mindmaps.open = Some((id, view, sub));
        cx.notify();
    }

    /// Open Quiet.md's native `Editor` as a lossless Outline view onto `MindMap` block `id`.
    pub(super) fn open_mindmap_outline(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::MindMap(mm)) = self.core.block(id).map(|b| b.kind.clone()) else { return };
        self.mindmaps.open = None;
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
        let read_only = self.read_only || base_map.is_unsupported_version();
        let child = cx.new(|cx| {
            let mut e = Editor::new(doc, modified, page_width, window, cx);
            e.cat_pinned = false;
            if read_only {
                e.set_read_only(true, cx);
            }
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
        let target_focus = child.read(cx).focus.clone();
        self.mindmaps.outline = Some(OutlineSession {
            block_id: id,
            editor: child,
            base_map,
            mapping,
            _sub: sub,
        });
        window.focus(&target_focus, cx);
        cx.notify();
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
        self.mindmaps.saved_history = None;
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
        let existing_unsupported = self.core.block(id).is_some_and(|b| matches!(&b.kind, BlockKind::MindMap(m) if m.is_unsupported_version()));
        if self.read_only || existing_unsupported || map.is_unsupported_version() {
            return;
        }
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

    /// Sync any live in-progress MindMap edit draft (node title, table cell, note)
    /// into `core.doc` before `Workspace::flush()` writes to disk, without closing the active editor.
    pub fn flush_mindmap_pending(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((id, view, _)) = &self.mindmaps.open else { return false };
        let id = *id;
        let map = Arc::unwrap_or_clone(view.read(cx).mindmap_with_draft(cx));
        if map.is_unsupported_version() {
            return false;
        }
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
        self.mindmaps.saved_history = None;
        let Some((id, ..)) = self.mindmaps.open.take() else { return };
        let read_only = self.core.block(id).is_some_and(|b| matches!(&b.kind, BlockKind::MindMap(m) if m.is_unsupported_version()));
        if !read_only
            && let Some(mm) = map
            && !mm.is_unsupported_version()
            && self.core.set_mindmap(id, Arc::unwrap_or_clone(mm), self.mindmaps.saved_once)
        {
            self.changed_preserving_viewport(window, cx);
        }
        if self.mindmap_file {
            cx.emit(EditorEvent::Leave);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn sync_mindmap_read_only(&mut self, cx: &mut Context<Self>) {
        let ro = self.read_only;
        if let Some((_, view, _)) = &self.mindmaps.open {
            let view = view.clone();
            view.update(cx, |v, cx| v.set_external_read_only(ro, cx));
        }
        if let Some(sess) = &self.mindmaps.outline {
            let child = sess.editor.clone();
            let unsupported = sess.base_map.is_unsupported_version();
            child.update(cx, |e, cx| e.set_read_only(ro || unsupported, cx));
        }
    }

    pub fn mindmap_open(&self) -> bool { self.mindmaps.open.is_some() || self.mindmaps.outline.is_some() }

    /// Header state for an open MindMap or Outline view: `(in_outline, embedded, floating_count)`.
    pub fn mindmap_header_state(&self) -> Option<(bool, bool, usize)> {
        if self.mindmaps.open.is_some() {
            Some((false, !self.mindmap_file, 0))
        } else {
            self.mindmaps.outline.as_ref().map(|sess| (true, !self.mindmap_file, sess.base_map.floating.len()))
        }
    }

    /// Switch an open MindMap session between canvas (`outline = false`) and Outline (`outline = true`).
    pub fn set_mindmap_outline_mode(&mut self, outline: bool, window: &mut Window, cx: &mut Context<Self>) {
        if outline {
            let Some((id, view, _)) = &self.mindmaps.open else { return };
            let id = *id;
            let view = view.clone();
            view.update(cx, |v, cx| v.finish_pending(window, cx));
            let map = view.read(cx).mindmap();
            let history = view.read(cx).history();
            self.mindmaps.focused_node = Some(view.read(cx).selected_node_id());
            self.mindmaps.saved_history = Some((id, (*map).clone(), history));
            self.commit_mindmap_update(id, Arc::unwrap_or_clone(map), window, cx);
            self.open_mindmap_outline(id, window, cx);
        } else if self.mindmaps.outline.is_some() {
            self.switch_outline_to_mindmap(window, cx);
        }
    }

    /// Close an embedded MindMap canvas or Outline view back to the parent document.
    pub fn close_mindmap_embedded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mindmaps.outline.is_some() {
            self.close_mindmap_outline(window, cx);
        } else if let Some((_, view, _)) = &self.mindmaps.open {
            let view = view.clone();
            view.update(cx, |v, cx| v.finish_pending(window, cx));
            let map = view.read(cx).mindmap();
            self.close_mindmap(Some(map), window, cx);
        }
    }

    #[allow(dead_code)]
    pub fn mindmap_busy(&self, cx: &App) -> bool {
        self.mindmaps.open.as_ref().is_some_and(|o| o.1.read(cx).busy())
    }

    pub fn mindmap_view(&self) -> Option<Entity<MindMapView>> { self.mindmaps.open.as_ref().map(|o| o.1.clone()) }

    pub fn mindmap_holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.mindmaps.open.as_ref().is_some_and(|(_, mv, _)| mv.read(cx).holds_focus(window, cx))
            || self.mindmaps.outline.as_ref().is_some_and(|s| s.editor.read(cx).holds_focus(window, cx))
    }

    pub fn open_mindmap_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((_, view, _)) = &self.mindmaps.open else { return false };
        view.update(cx, |v, cx| v.open_search_external(replace, window, cx));
        true
    }

    pub(super) fn mindmap_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some((_, view, _)) = &self.mindmaps.open {
            return Some(
                div()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .on_action(cx.listener(|e, _: &super::keymap::Undo, _, cx| {
                        if let Some(v) = e.mindmap_view() { v.update(cx, |v, cx| v.undo_if_not_presenting(cx)); }
                    }))
                    .on_action(cx.listener(|e, _: &super::keymap::Redo, _, cx| {
                        if let Some(v) = e.mindmap_view() { v.update(cx, |v, cx| v.redo_if_not_presenting(cx)); }
                    }))
                    .child(view.clone())
                    .into_any_element(),
            );
        }
        let sess = self.mindmaps.outline.as_ref()?;
        let outline_host = div()
            .id("mindmap-outline-host")
            .key_context("MindMapOutline")
            .relative()
            .size_full()
            .on_action(cx.listener(|e, _: &SwitchOutline, window, cx| e.switch_outline_to_mindmap(window, cx)))
            .child(div().size_full().child(sess.editor.clone()))
            .into_any_element();

        Some(outline_host)
    }
}
