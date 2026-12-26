//! 电子表格 block: an inline `leaf-sheet` spreadsheet shown as a static thumbnail
//! (like the board block); clicking it opens the sheet in an editing view over
//! the editor pane, and closing writes the edits back to the block.
//!
//! The page preview keeps no `SheetState` entity: one cached `SheetPreviewData`
//! per block paints the thumbnail, so a document with many sheets stays light.
//! Only the sheet being edited has a `SheetState` (and its input handler).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::*;

use super::render::{Env, R};
use super::view::{Editor, EditorEvent};
use crate::design::{Button, ButtonSize};
use crate::editor_theme::Theme;
use crate::model::{Block, BlockKind, BlockId, SheetBlock, SheetCell};
use crate::ui::TipExt;
use leaf_sheet::{Cell, Pos, SheetData, SheetEvent, SheetPreview, SheetPreviewData, SheetState};

/// Height of the thumbnail in the page.
pub const SHEET_PREVIEW_H: f32 = 260.;

struct OpenSheet {
    id: BlockId,
    state: Entity<SheetState>,
    /// The snapshot the block and the sheet state last agreed on.
    synced: SheetBlock,
    _sub: Subscription,
}

/// The open sheet (if one is being edited) and the cached static previews.
#[derive(Default)]
pub struct SheetUi {
    open: Option<OpenSheet>,
    /// The open sheet has written a change back; later ones join its undo step.
    saved_once: bool,
    /// Thumbnails by block: its snapshot and the painted data; rebuilt when the block changes.
    thumbs: RefCell<HashMap<BlockId, (SheetBlock, Rc<SheetPreviewData>)>>,
}

/// Convert a `leaf-sheet` sheet into the document snapshot.
pub fn snapshot(sheet: &SheetData) -> SheetBlock {
    let cells = sheet
        .cells()
        .iter()
        .map(|(p, c)| SheetCell {
            col: p.col,
            row: p.row,
            input: c.input.to_string(),
            style: (c.style != leaf_sheet::Style::default())
                .then(|| serde_json::to_value(c.style).ok())
                .flatten(),
            image: c.image.as_ref().map(|s| s.to_string()),
        })
        .collect();
    let widths = sheet.widths().iter().map(|(c, w)| (*c, *w)).collect();
    SheetBlock { cols: sheet.cols(), rows: sheet.rows(), header: sheet.header, widths, cells }
}

/// Convert a document snapshot into a `leaf-sheet` sheet.
pub fn sheet_data(block: &SheetBlock) -> SheetData {
    let mut sheet = SheetData::default();
    sheet.header = block.header;
    for (col, width) in &block.widths {
        sheet.set_width(*col, *width);
    }
    for cell in &block.cells {
        let style = cell
            .style
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        sheet.put(
            Pos::new(cell.col, cell.row),
            Cell { input: cell.input.as_str().into(), style, image: cell.image.as_deref().map(Into::into) },
        );
    }
    sheet
}

impl Editor {
    /// Follow document changes while a sheet is open (undo, reload): push the
    /// block's new snapshot into the sheet state, or close when it is gone.
    pub(crate) fn sync_sheet_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut id) = self.sheets.open.as_ref().map(|o| o.id) else { return };
        if !matches!(self.core.block(id).map(|b| &b.kind), Some(BlockKind::Sheet(_))) {
            if self.sheet_file {
                // A standalone file after a version preview or a reload: its sheet is the first block.
                let Some(first) = self.core.doc.blocks.iter().find_map(|b| match &b.kind { BlockKind::Sheet(_) => Some(b.id), _ => None }) else {
                    self.close_sheet(window, cx);
                    return;
                };
                if let Some(o) = self.sheets.open.as_mut() { o.id = first; }
                id = first;
            } else {
                self.close_sheet(window, cx);
                return;
            }
        }
        let Some(BlockKind::Sheet(sh)) = self.core.block(id).map(|b| b.kind.clone()) else { self.close_sheet(window, cx); return };
        let Some(open) = self.sheets.open.as_ref() else { return };
        if sh != open.synced {
            let current = snapshot(open.state.read(cx).sheet());
            if current != sh {
                let data = sheet_data(&sh);
                let state = open.state.clone();
                state.update(cx, |s, cx| s.set_sheet(data, window, cx));
            }
            if let Some(o) = self.sheets.open.as_mut() {
                o.synced = sh;
            }
        }
    }

    /// Open the 电子表格 block `id` in the editing view.
    pub(super) fn open_sheet(&mut self, id: BlockId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BlockKind::Sheet(sh)) = self.core.block(id).map(|b| b.kind.clone()) else { return };
        let data = sheet_data(&sh);
        let state = cx.new(|cx| SheetState::with_sheet(data, window, cx));
        let sub = cx.subscribe_in(&state, window, move |this: &mut Editor, state, ev: &SheetEvent, window, cx| match ev {
            SheetEvent::Changed => {
                // The block the open sheet belongs to (a reload may have given it a new id).
                let Some(id) = this.sheets.open.as_ref().map(|o| o.id) else { return };
                let next = snapshot(state.read(cx).sheet());
                if this.core.set_sheet(id, next.clone(), this.sheets.saved_once) {
                    this.sheets.saved_once = true;
                    if let Some(o) = this.sheets.open.as_mut().filter(|o| o.id == id) {
                        o.synced = next;
                    }
                    this.changed_preserving_viewport(window, cx);
                }
            }
            // Esc with nothing left to cancel: back to the document (like a board's Close).
            SheetEvent::Close => this.close_sheet(window, cx),
        });
        self.sheets.saved_once = false;
        self.menu = None;
        self.slash = None;
        let focus = state.read(cx).focus().clone();
        window.focus(&focus, cx);
        self.sheets.open = Some(OpenSheet { id, state, synced: sh, _sub: sub });
        cx.notify();
    }

    /// Leave the sheet editing view, writing any pending edit back. Called by Esc
    /// (the sheet emits `SheetEvent::Close` once nothing is left to cancel) or by the host;
    /// a standalone file is left altogether.
    pub fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.sheets.open.take() else { return };
        let next = snapshot(open.state.read(cx).sheet());
        if self.core.set_sheet(open.id, next, self.sheets.saved_once) {
            self.changed_preserving_viewport(window, cx);
        }
        self.sheets.saved_once = false;
        if self.sheet_file { cx.emit(EditorEvent::Leave); } else { window.focus(&self.focus, cx); }
        cx.notify();
    }

    /// A standalone 电子表格: its one sheet fills the pane at once.
    pub fn open_sheet_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sheet_file || self.sheets.open.is_some() { return }
        if let Some(id) = self.core.doc.blocks.iter().find(|b| matches!(b.kind, BlockKind::Sheet(_))).map(|b| b.id) {
            self.open_sheet(id, window, cx);
        }
    }

    /// Whether a 电子表格 is open in the editing view.
    pub fn sheet_open(&self) -> bool {
        self.sheets.open.is_some()
    }

    /// The open sheet, filling the editor pane. Esc with nothing left to cancel returns
    /// to the page (closes it), or leaves a standalone file.
    pub(super) fn sheet_el(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = self.sheets.open.as_ref() else { return div().into_any_element() };
        let state = open.state.clone();
        let sheet = leaf_sheet::Sheet::new(&state)
            .toolbar(true)
            .formula_bar(true)
            .scrollbars(true)
            .context_menu(true)
            .images(false)
            .lightbox(false);
        div().size_full().bg(Theme::bg_body()).child(sheet).into_any_element()
    }
}

impl R<'_> {
    pub(super) fn sheet_block(&self, b: &Block, sh: &SheetBlock, _env: Env, cx: &mut Context<Editor>) -> AnyElement {
        let _ = cx;
        let id = b.id;
        let data = {
            let mut cache = self.ed.sheets.thumbs.borrow_mut();
            let stale = cache.get(&id).is_none_or(|(s, _)| s != sh);
            if stale {
                cache.insert(id, (sh.clone(), Rc::new(SheetPreviewData::new(sheet_data(sh)))));
            }
            cache.get(&id).map(|(_, d)| d.clone()).unwrap()
        };
        let group = SharedString::from(format!("sheet-preview-{}", id.0));
        let edit_btn = Button::outline(("sheet-open", id.0))
            .sized(ButtonSize::Tool)
            .absolute()
            .top(px(10.))
            .right(px(10.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .icon("table")
            .label(crate::l10n::label("编辑"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |e, _, window, cx| e.open_sheet(id, window, cx)));
        div()
            .id(("sheet-block", id.0))
            .group(group)
            .relative()
            .w_full()
            .h(px(SHEET_PREVIEW_H))
            .rounded(px(8.))
            .border_1()
            .border_color(Theme::line_border())
            .bg(Theme::bg_body())
            .overflow_hidden()
            .cursor_pointer()
            .child(SheetPreview::new(&data))
            .child(edit_btn)
            .tip_above("点击编辑电子表格", None)
            .on_click(cx.listener(move |e, _, window, cx| e.open_sheet(id, window, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{sheet_data, snapshot};
    use crate::editor::view::Editor;
    use crate::model::{Block, BlockKind, Document, RichText, SheetBlock, SheetCell};
    use gpui::{px, size, AppContext, TestAppContext};
    use leaf_sheet::Pos;

    fn sample() -> SheetBlock {
        SheetBlock {
            cols: 26,
            rows: 200,
            header: true,
            widths: vec![(0, 140.0)],
            cells: vec![
                SheetCell { col: 0, row: 0, input: "Item".into(), style: None, image: None },
                SheetCell { col: 0, row: 1, input: "Apples".into(), style: None, image: None },
                SheetCell { col: 1, row: 0, input: "Qty".into(), style: None, image: None },
                SheetCell { col: 1, row: 1, input: "3".into(), style: None, image: None },
                SheetCell { col: 1, row: 2, input: "=B2+2".into(), style: None, image: None },
            ],
        }
    }

    #[test]
    fn snapshot_round_trips_through_leaf_sheet() {
        let block = sample();
        let data = sheet_data(&block);
        assert!(data.header);
        assert_eq!(data.input(Pos::new(1, 2)), "=B2+2");
        assert_eq!(data.width(0), 140.0);
        assert_eq!(snapshot(&data), block);
    }

    #[gpui::test]
    fn a_sheet_file_opens_and_edits(cx: &mut TestAppContext) {
        let doc = fdl_core::sheet::parse_file(&serde_json::to_string(&sample()).unwrap(), "预算").unwrap();
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| {
            let mut e = Editor::new(doc, 0, None, window, cx);
            e.sheet_file = true;
            e
        }));
        vcx.simulate_resize(size(px(1000.), px(800.)));
        vcx.update(|window, cx| editor.update(cx, |e, cx| e.open_sheet_file(window, cx)));
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        assert!(editor.read_with(&vcx, |e, _| e.sheet_open()), "the standalone sheet opens at once");
        let sheet = editor.read_with(&vcx, |e, _| e.sheets.open.as_ref().map(|o| o.state.clone())).expect("sheet open");
        vcx.update(|window, cx| { sheet.update(cx, |s, cx| { s.command("bold", window, cx); }); });
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        let id = editor.read_with(&vcx, |e, _| e.core.doc.blocks[0].id);
        let stored = editor.read_with(&vcx, |e, _| match &e.core.block(id).unwrap().kind { BlockKind::Sheet(sh) => sh.clone(), _ => panic!("not a sheet") });
        assert!(stored.cells.iter().any(|c| c.col == 0 && c.row == 0 && c.style.is_some()), "the edit reaches the block: {stored:?}");
        // Esc closes the editing view (a standalone file then leaves, as a board or table file does).
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!editor.read_with(&vcx, |e, _| e.sheet_open()));
    }

    #[gpui::test]
    fn sheet_block_previews_and_edits_write_back(cx: &mut TestAppContext) {
        let block = Block::new(BlockKind::Sheet(sample()), RichText::default());
        let id = block.id;
        let doc = Document { title: RichText::plain("sheet"), blocks: vec![block], ..Default::default() };
        let (editor, mut vcx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| Editor::new(doc, 0, None, window, cx)));
        vcx.simulate_resize(size(px(1000.), px(800.)));
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        // The page preview is a cached thumbnail, no SheetState is made yet.
        assert!(editor.read_with(&vcx, |e, _| e.sheets.thumbs.borrow().contains_key(&id)));
        assert!(!editor.read_with(&vcx, |e, _| e.sheet_open()));
        // Open the editing view (as clicking the thumbnail does).
        vcx.update(|window, cx| editor.update(cx, |e, cx| e.open_sheet(id, window, cx)));
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        let sheet = editor.read_with(&vcx, |e, _| e.sheets.open.as_ref().map(|o| o.state.clone())).expect("sheet open");
        // Edit in the sheet: bold cell A1. The sheet marks itself dirty and its next render emits Changed.
        vcx.update(|window, cx| { sheet.update(cx, |s, cx| { s.command("bold", window, cx); }); });
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        vcx.run_until_parked();
        let stored = editor.read_with(&vcx, |e, _| match &e.core.block(id).unwrap().kind { BlockKind::Sheet(sh) => sh.clone(), _ => panic!("not a sheet") });
        let bold = stored.cells.iter().find(|c| c.col == 0 && c.row == 0).and_then(|c| c.style.clone()).and_then(|v| v.get("bold").and_then(|b| b.as_bool())).unwrap_or(false);
        assert!(bold, "the sheet edit reaches the document block: {stored:?}");
        // Esc with nothing left to cancel closes the editing view and comes back to the page.
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        vcx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        assert!(!editor.read_with(&vcx, |e, _| e.sheet_open()));
    }
}
