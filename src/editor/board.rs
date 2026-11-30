//! 画板 block: a static thumbnail in the page (the scene fit into the
//! block, painted by `board::render`); 编辑 or a double click opens the
//! board in the document's place (`crate::board::BoardView`), under the
//! app's header, whose breadcrumb leads back to the document. Closing writes
//! a changed scene back as one document step (`Core::set_board`). A
//! standalone `.excalidraw` file opens straight into the board.

use super::render::R;
use super::view::{Editor, EditorEvent};
use crate::board::render::{Painter, canvas_color, paint_fit};
use crate::board::{BoardEvent, BoardView};
use crate::editor_theme::Theme;
use crate::ui::TipExt;
use crate::model::{Block, BlockId, BlockKind};
use crate::whiteboard::Board;
use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Default)]
pub struct BoardUi {
    /// The open board: its block and view.
    open: Option<(BlockId, Entity<BoardView>, Subscription)>,
    /// The open board has written a change back (later ones join its undo step).
    saved_once: bool,
    /// Thumbnail painters by block (their caches key on element versions).
    thumbs: RefCell<HashMap<BlockId, Rc<RefCell<Painter>>>>,
}

/// Room around the drawing in a thumbnail.
const PAD: f32 = 16.;

impl R<'_> {
    pub(super) fn board_block(&self, b: &Block, bd: &Arc<Board>, cx: &mut Context<Editor>) -> AnyElement {
        let id = b.id;
        let painter = self.ed.boards.thumbs.borrow_mut().entry(id).or_default().clone();
        let board = bd.clone();
        let empty = bd.elements.is_empty();
        let group = SharedString::from(format!("board-{}", id.0));
        // under the open board the thumbnail isn't seen: don't paint it every frame
        let covered = self.ed.boards.open.as_ref().is_some_and(|o| o.0 == id);
        let thumb = canvas(|_, _, _| {}, move |bounds, _, window, cx| if !covered { paint_fit(&mut painter.borrow_mut(), &board, bounds, PAD, window, cx) }).absolute().size_full();
        let open_btn = crate::design::Button::outline(("board-open", id.0))
            .sized(crate::design::ButtonSize::Tool)
            .absolute().top(px(10.)).right(px(10.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .icon("whiteboard")
            .label(crate::settings::label("编辑"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, window, cx| e.open_board(id, window, cx)));
        div()
            .id(("board", id.0))
            .group(group)
            .relative()
            .w_full()
            .h(px(bd.height))
            .rounded(px(8.))
            .border_1()
            .border_color(Theme::line_border())
            .bg(canvas_color(bd))
            .overflow_hidden()
            .child(thumb)
            .when(empty, |d| d.child(div().absolute().size_full().flex().items_center().justify_center()
                .text_size(px(13.)).text_color(Theme::text_placeholder()).child(crate::settings::label("空画板"))))
            .child(open_btn)
            .tip_above("双击打开画板", None)
            .on_click(cx.listener(move |e, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 { e.open_board(id, window, cx); }
            }))
            .into_any_element()
    }
}

use gpui::prelude::FluentBuilder;

impl Editor {
    pub(super) fn open_board(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::Board(bd)) = self.core.block(id).map(|b| b.kind.clone()) else { return };
        let view = cx.new(|cx| BoardView::new(bd, window, cx));
        let sub = cx.subscribe_in(&view, window, move |e, view, ev: &BoardEvent, window, cx| match ev {
            BoardEvent::Close => {
                let board = view.read(cx).board();
                e.close_board(Some(board), window, cx);
            }
            // saved as it's edited: the block (one undo step per session) and the file
            BoardEvent::Changed => {
                let board = view.read(cx).board();
                let Some(id) = e.boards.open.as_ref().map(|o| o.0) else { return };
                if e.core.set_board(id, Arc::unwrap_or_clone(board), e.boards.saved_once) {
                    e.boards.saved_once = true;
                    e.changed_preserving_viewport(window, cx);
                }
            }
            BoardEvent::Export(kind) => e.export_board(*kind, window, cx),
            // the window's toast (the document's isn't drawn over the board),
            // once this editor is no longer being updated (the workspace clears its toast)
            BoardEvent::Toast(msg) => {
                let (ws, msg) = (window.root::<crate::app::Workspace>().flatten(), msg.clone());
                cx.defer(move |cx| { if let Some(ws) = ws { ws.update(cx, |ws, cx| ws.show_toast_kind(crate::editor_ui::ToastKind::Info, &msg, cx)); } });
            }
        });
        self.boards.saved_once = false;
        self.menu = None;
        self.slash = None;
        view.update(cx, |v, cx| v.focus(window, cx));
        self.boards.open = Some((id, view, sub));
        cx.notify();
    }

    /// The board menu's 导出 PNG / 导出 PDF: the selected elements (a frame's
    /// contents and bound text included) or the whole board, at the content's
    /// size. The raster is 2× with the long edge capped at 4096 px; the PDF is
    /// one page of that size. The SVG is built on the UI thread (the text
    /// system shapes it), the rasterizing and the write run in the background.
    pub(super) fn export_board(&mut self, kind: crate::board::export::Kind, window: &mut Window, cx: &mut Context<Self>) {
        use crate::board::export as board_export;
        let Some((id, view, _)) = &self.boards.open else { return };
        let (id, view) = (*id, view.clone());
        if view.read(cx).exporting { return }
        // Pending text joins the export (and saves, as on leaving the board).
        view.update(cx, |v, cx| v.finish_pending(window, cx));
        let board = {
            let b = view.read(cx);
            let all: Vec<crate::board::types::Element> = b.scene.non_deleted_elements().cloned().collect();
            let selected: Vec<_> = if b.app.selected_element_ids.is_empty() { all } else {
                crate::board::selection::get_selected_elements(&all, &b.app.selected_element_ids,
                    crate::board::selection::SelectedOpts { include_bound_text_element: true, include_elements_in_frames: true }).into_iter().cloned().collect()
            };
            if selected.is_empty() { None } else {
                let used: rustc_hash::FxHashSet<&str> = selected.iter().filter_map(|e| e.image().and_then(|i| i.file_id.as_deref())).collect();
                let files = b.files.iter().filter(|(fid, _)| used.contains(fid.as_str())).map(|(fid, f)| (fid.clone(), f.clone())).collect();
                Some(Arc::new(Board { elements: selected, files, app: b.app.for_export(), height: b.height }))
            }
        };
        let Some(board) = board else {
            board_toast_kind(window, cx, crate::editor_ui::ToastKind::Info, crate::settings::tr("没有可导出的内容", "Nothing to export"));
            return;
        };
        let title = self.core.doc.title.plain_text().trim().to_string();
        let stem = if title.is_empty() { crate::settings::tr("画板", "Board").to_string() } else { title };
        let name = format!("{stem}.{}", kind.extension());
        let root = crate::store::Store::active_dir();
        view.update(cx, |v, cx| { v.exporting = true; cx.notify(); });
        let picked = crate::devtools::take_pick();
        // An empty pick is a scripted cancel (no dialog to answer).
        let canceled = picked.as_ref().is_some_and(|p| p.is_empty());
        let picked = picked.and_then(|p| p.into_iter().next());
        let prompt = (!canceled && picked.is_none()).then(|| cx.prompt_for_new_path(&dirs::download_dir().unwrap_or_default(), Some(&name)));
        cx.spawn_in(window, async move |this, cx| {
            let picked = if canceled { None } else { match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked } };
            let Some(target) = picked else {
                let _ = this.update_in(cx, |_, window, cx| {
                    view.update(cx, |v, cx| { v.exporting = false; cx.notify(); });
                    board_toast_kind(window, cx, crate::editor_ui::ToastKind::Info, crate::settings::tr("已取消导出", "Export canceled"));
                });
                return;
            };
            let target = target.with_extension(kind.extension());
            // The SVG needs the window's text system; the raster is CPU work.
            let svg = this.update_in(cx, |e, window, _| {
                e.boards.open.as_ref().is_some_and(|o| o.0 == id).then(|| board_export::svg(&board, &root, crate::theme::dark(), window))
            }).ok().flatten();
            let Some(svg) = svg else {
                let _ = this.update_in(cx, |_, window, cx| {
                    view.update(cx, |v, cx| { v.exporting = false; cx.notify(); });
                    board_toast_kind(window, cx, crate::editor_ui::ToastKind::Error, crate::settings::tr("画板已关闭，导出已取消", "The board was closed; export canceled"));
                });
                return;
            };
            let result = cx.background_executor().spawn(async move {
                let raster = board_export::png(&svg)?;
                let bytes = match kind { board_export::Kind::Png => raster.bytes, board_export::Kind::Pdf => board_export::pdf(&raster.bytes, raster.scale)? };
                std::fs::write(&target, bytes)?;
                Ok::<_, anyhow::Error>((target, raster.width, raster.height))
            }).await;
            let _ = this.update_in(cx, |_, window, cx| {
                view.update(cx, |v, cx| { v.exporting = false; cx.notify(); });
                match result {
                    Ok((path, width, height)) => {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        board_toast_kind(window, cx, crate::editor_ui::ToastKind::Success, &crate::localized_format!("已导出 {}（{}×{}）", "Exported {} ({}×{})", name, width, height));
                    }
                    Err(error) => {
                        crate::logging::write(&format!("画板导出失败：{error:#}"));
                        board_toast_kind(window, cx, crate::editor_ui::ToastKind::Error, &crate::localized_format!("导出失败：{}", "Export failed: {}", format!("{error:#}")));
                    }
                }
            });
        }).detach();
    }

    /// A standalone 画板: open its board at once (the file holds just the one).
    pub fn open_board_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.board_file || self.boards.open.is_some() { return }
        if let Some(id) = self.core.doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::Board(_))).map(|b| b.id) {
            self.open_board(id, window, cx);
        }
    }

    /// Leaves the board, writing `board` back when it changed (one undo step);
    /// a standalone file is left altogether.
    pub(super) fn close_board(&mut self, board: Option<Arc<Board>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, ..)) = self.boards.open.take() else { return };
        if let Some(bd) = board && self.core.set_board(id, Arc::unwrap_or_clone(bd), self.boards.saved_once) {
            self.changed_preserving_viewport(window, cx);
        }
        if self.board_file {
            cx.emit(EditorEvent::Leave);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// The open board is in the middle of something (a drag, a text): a
    /// change from outside waits.
    pub fn board_busy(&self, cx: &App) -> bool { self.boards.open.as_ref().is_some_and(|o| o.1.read(cx).busy()) }

    /// The document was replaced (a change from outside, 重新载入, a sibling
    /// window's edit): the open board follows its block, keeping where it
    /// looks. `at`: the open board's place among the old document's boards,
    /// for when the block's id changed with the reading.
    pub(super) fn follow_open_board(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some((id, view, _)) = &mut self.boards.open else { return };
        let boards = self.core.units().iter().filter_map(|u| match self.core.block(u.id).map(|b| &b.kind) { Some(BlockKind::Board(bd)) => Some((u.id, bd.clone())), _ => None }).collect::<Vec<_>>();
        let found = boards.iter().find(|b| b.0 == *id).or_else(|| at.and_then(|i| boards.get(i))).cloned();
        match found {
            Some((now, bd)) => { *id = now; view.update(cx, |v, cx| v.reload(&bd, cx)); }
            // its block is gone: back to the document (a standalone file always has its board)
            None => self.boards.open = None,
        }
    }

    /// The open board's place among the document's boards.
    pub(super) fn open_board_at(&self) -> Option<usize> {
        let (id, ..) = self.boards.open.as_ref()?;
        self.core.units().iter().filter(|u| matches!(self.core.block(u.id).map(|b| &b.kind), Some(BlockKind::Board(_)))).position(|u| u.id == *id)
    }

    /// A board is open (in place of the document).
    pub fn board_open(&self) -> bool { self.boards.open.is_some() }

    /// The open board's view (the harness drops files on it; `holds_focus` asks whether it has the keys).
    pub fn board_view(&self) -> Option<Entity<BoardView>> { self.boards.open.as_ref().map(|o| o.1.clone()) }

    /// The open board, filling the note pane under the app's header.
    pub(super) fn board_el(&self) -> Option<AnyElement> {
        let (_, view, _) = self.boards.open.as_ref()?;
        Some(view.clone().into_any_element())
    }

    /// Leaves the open board for the document it's in (the header's
    /// breadcrumb); a standalone file has nothing to go back to.
    pub fn close_open_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.board_file { return }
        let Some((_, view, _)) = self.boards.open.as_ref() else { return };
        let view = view.clone();
        view.update(cx, |v, cx| v.finish_pending(window, cx));
        let board = view.read(cx).board();
        self.close_board(Some(board), window, cx);
    }

    /// The open board belongs to the document (not a standalone file).
    pub fn board_block_open(&self) -> bool { self.boards.open.is_some() && !self.board_file }
}

fn board_toast_kind(window: &mut Window, cx: &mut Context<Editor>, kind: crate::editor_ui::ToastKind, msg: &str) {
    let (ws, msg) = (window.root::<crate::app::Workspace>().flatten(), msg.to_string());
    cx.defer(move |cx| { if let Some(ws) = ws { ws.update(cx, |ws, cx| ws.show_toast_kind(kind, &msg, cx)); } });
}
