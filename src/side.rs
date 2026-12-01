//! 在右侧打开: a second document beside the page, read-only, to read one page while writing
//! another. A sidebar row's 「…」 opens it. The pane never writes and sets no save baseline:
//! its document is read from disk as a preview's is, follows what other programs and windows
//! write to its file, and leaves with its document. A link followed in the pane opens there;
//! opened on the page, the pane's document takes the page's document's place there (E, 开始编辑
//! and 移到左侧 do the same). A link to the page's own document opens on the page; a 数据库,
//! a 画板 or a page not a document never shows there. The pane stands beside a folder's page as
//! beside a document's, that walking the folders does not take it away. Not remembered, like
//! 专注模式: kept but hidden in 专注模式 and where the window is too narrow for both. See
//! docs/design/SIDE_PANE.md.
use crate::app::{DOC_MIN_W, HEADER_ACTIONS_GAP, HEADER_H, Workspace, View};
use crate::editor::view::{Editor, EditorEvent};
use crate::settings::display_title;
use crate::theme::Theme;
use crate::ui::{TipExt, TitleBarExt, ToastKind, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// The pane's share of the note until its edge is dragged, and the least it keeps; the page
/// keeps `DOC_MIN_W`.
const SHARE: f32 = 0.4;
pub const MIN_W: f32 = 320.;
/// The strip over the page's and the pane's edge that drags it: 3px over the page, 6px over
/// the pane.
const SASH: f32 = 9.;
/// How often the pane's file is looked at, as often as the page's.
const POLL: Duration = Duration::from_secs(2);

/// A note `note` wide with the pane: (page, pane). None where there is no room for the pane.
pub fn split(note: f32, wanted: f32) -> Option<(f32, f32)> {
    if note < DOC_MIN_W + MIN_W { return None }
    let side = wanted.clamp(MIN_W, note - DOC_MIN_W);
    Some((note - side, side))
}

/// A window's pane: its document, read-only, and the watch on its file.
pub struct Side {
    pub id: String,
    pub editor: Entity<Editor>,
    /// The edge between the page and the pane is being dragged.
    drag: bool,
    /// Held as long as the pane is: dropped with it, the watch ends.
    _watch: Task<()>,
    _sub: Subscription,
}

/// A file's modification time and length, as the window's own watch reads them.
async fn stamp(bg: &BackgroundExecutor, path: Option<PathBuf>) -> Option<(PathBuf, SystemTime, u64)> {
    bg.spawn(async move {
        let path = path?;
        let meta = fdl_core::vfs::metadata(&path).ok()?;
        Some((path, meta.modified().ok()?, meta.len()))
    }).await
}

impl Workspace {
    /// The page `id` stands for in the pane: a document (a folder's 正文 opens as that page, as
    /// `open` opens it). Not a 数据库 or 画板 file, whose view writes as it is edited.
    pub(crate) fn side_doc(&self, id: &str) -> Option<String> {
        let e = self.entries.iter().find(|e| e.id == id)?;
        if let Some(note) = &e.note { return self.side_doc(note) }
        (e.meta.folder.is_none() && e.meta.kind == crate::store::DocKind::Doc).then(|| id.to_string())
    }

    /// 在右侧打开 is offered for `id`: a document, and neither of the two shown.
    pub(crate) fn can_open_side(&self, id: &str) -> bool {
        let Some(id) = self.side_doc(id) else { return false };
        !self.current.as_ref().is_some_and(|c| self.store.same_file(c, &id))
            && !self.side.as_ref().is_some_and(|s| self.store.same_file(&s.id, &id))
    }

    /// Show `id` in the pane. None: not a page for the pane (a 数据库 or 画板 file, or one still
    /// in iCloud, which the page downloads as it opens); Some(false): it could not be read. A
    /// document shown there gives way. The keys stay where they are, and a window too narrow for
    /// both is widened, as opening the sidebar widens it.
    pub fn open_side(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<bool> {
        let id = self.side_doc(id)?;
        // The page's own document: the pane is for another one. Callers that come from the
        // pane's links open it on the page instead (`side_link`).
        if self.current.as_ref().is_some_and(|c| self.store.same_file(c, &id)) { return None }
        if self.store.cloud_only(&id).is_some() { return None }
        // Not `load_for_edit`: that sets the save baseline, and a later change written by another
        // program would then be taken as already seen by an editor of this file. Read before the
        // pane shown gives way: a file that cannot be read leaves the pane as it was.
        let doc = match self.store.load(&id) {
            Ok(d) => d,
            Err(e) => {
                self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("打开文档失败", "Opening the document failed")).description(crate::settings::diagnostic(&e.to_string())), cx);
                cx.notify();
                return Some(false);
            }
        };
        let keys = self.side_in_keys(window, cx);
        self.drop_side(cx);
        let meta = self.entries.iter().find(|e| e.id == id).map(|e| e.meta.clone());
        let top = self.store.scroll_top(&id);
        let editor = cx.new(|cx| {
            let mut e = Editor::new(doc, meta.as_ref().map_or_else(crate::time::now, |m| m.modified), meta.as_ref().map(|m| m.width).unwrap_or_default(), window, cx);
            e.cat_pinned = meta.as_ref().is_some_and(|m| !m.catalogue_closed);
            e.markdown = meta.as_ref().is_some_and(|m| m.markdown);
            if let Some(m) = &meta { e.created = m.created; e.info = m.info; }
            e.restore_top = top;
            e.reference = true;
            e.set_read_only(true, cx);
            e
        });
        // Another window showing it: its live state, unsaved edits and all.
        if let Some(peer) = self.document_peers(&id, window, cx).first() {
            let core = peer.read(cx).core.clone();
            editor.update(cx, |e, cx| e.receive_document(&core, cx));
        }
        let from = editor.entity_id();
        let sub = cx.subscribe_in(&editor, window, move |this, _, ev: &EditorEvent, window, cx| {
            // An event of the document the pane showed before.
            if !this.side.as_ref().is_some_and(|s| s.editor.entity_id() == from) { return }
            this.side_event(ev, window, cx);
        });
        self.side = Some(Side { id, editor, drag: false, _watch: Self::watch_side(cx), _sub: sub });
        if keys && let Some(ed) = self.side_editor() { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
        // Only where the pane shows at all (`side_split` is None here for the views without it
        // and 专注模式 too, and the window is not to move for a pane kept but hidden).
        if matches!(self.view, View::Doc | View::Folder) && !self.focus_mode.on() && self.side_split(window).is_none() && !window.is_fullscreen() && !cfg!(target_family = "wasm") {
            let vs = window.viewport_size();
            window.resize(size(px(DOC_MIN_W + MIN_W + if self.sidebar_open { self.sidebar_w(window) } else { 0. }), vs.height));
        }
        cx.notify();
        Some(true)
    }

    pub(crate) fn side_editor(&self) -> Option<Entity<Editor>> { self.side.as_ref().map(|s| s.editor.clone()) }

    /// The keys are in the pane's document.
    pub(crate) fn side_in_keys(&self, window: &Window, cx: &App) -> bool {
        self.side.as_ref().is_some_and(|s| s.editor.read(cx).focus.is_focused(window))
    }

    /// 关闭右侧: the pane goes, where it was read remembered as a page's is; the keys were in it,
    /// they go to the page.
    pub(crate) fn close_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys = self.side_in_keys(window, cx);
        self.drop_side(cx);
        if keys && let Some(ed) = &self.editor { let f = ed.read(cx).focus.clone(); window.focus(&f, cx); }
    }

    pub(crate) fn drop_side(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.side.take() {
            self.store.remember_scroll(&s.id, s.editor.read(cx).scroll_top());
            self.schedule_view_state(cx);
        }
    }

    /// 移到左侧: the pane's document opens on the page, to edit. What was there takes its place
    /// in the pane (`follow_side`).
    pub(crate) fn side_to_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.side.as_ref().map(|s| s.id.clone()) { self.open(&id, window, cx); }
    }

    /// The page went from `left` to `id` (`try_open`) and the pane showed `id`: `left` is shown
    /// there now, so the two are never one document.
    pub(crate) fn follow_side(&mut self, left: Option<String>, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side.as_ref().is_some_and(|s| self.store.same_file(&s.id, id)) { return }
        self.close_side(window, cx);
        if let Some(left) = left.filter(|l| !self.store.same_file(l, id)) { self.open_side(&left, window, cx); }
    }

    /// The note's width: the window's, less the sidebar's.
    fn note_w(&self, window: &Window) -> f32 {
        f32::from(window.viewport_size().width) - if self.sidebar_open { self.sidebar_w(window) } else { 0. }
    }

    /// The note split (page, pane) while the pane is shown: not off a document's or a folder's
    /// page, in 专注模式, or where the window is too narrow for both (kept, as the sidebar is kept).
    pub(crate) fn side_split(&self, window: &Window) -> Option<(f32, f32)> {
        self.side.as_ref()?;
        if !matches!(self.view, View::Doc | View::Folder) || self.focus_mode.on() { return None }
        let note = self.note_w(window);
        split(note, self.side_width.unwrap_or(note * SHARE))
    }

    /// What the pane takes of the window beside the page and the sidebar (0 while it is not
    /// shown): opening the sidebar keeps room for both, or widens the window, as for the page.
    /// Where the window is too narrow for both, the pane alone gives way — it reports 0, that
    /// the sidebar does not go for a pane that is not shown.
    pub(crate) fn side_need(&self, window: &Window) -> f32 {
        if self.side.is_none() || !matches!(self.view, View::Doc | View::Folder) || self.focus_mode.on() { return 0. }
        let note = self.note_w(window);
        split(note, self.side_width.unwrap_or(note * SHARE)).map_or(0., |(_, side)| side)
    }

    /// The pane beside a page `page_w` wide: the edge that drags it, then a header of its own
    /// (the document's name, 移到左侧 and 关闭) over its document. On the page's colour, with the
    /// shade that parts the note from the sidebar along its edge.
    pub(crate) fn render_side(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let side = self.side.as_ref()?;
        let title = display_title(&side.editor.read(cx).core.doc.title.text);
        let dragging = side.drag;
        Some(div().flex_1().min_w_0().h_full().relative().flex().flex_col()
                .bg(crate::editor_theme::Theme::bg_body()).shadow(crate::design::shadow::plane())
                .child(
                    div().id("side-edge").absolute().top_0().bottom_0().left(px(-3.)).w(px(SASH)).group("side-edge").cursor(CursorStyle::ResizeLeftRight)
                        .child(
                            // the accent under the pointer and while dragging
                            div().absolute().top_0().bottom_0().left(px(3.)).w(px(1.)).group_hover("side-edge", |s| s.bg(Theme::primary()))
                                .when(dragging, |d| d.w(px(2.)).bg(Theme::primary())),
                        )
                        .on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.side_drag(true, cx); })),
                )
                .child(
                    div().id("side-bar").h(px(HEADER_H)).flex_none().flex().items_center().pl(px(18.)).pr(px(crate::ui::header_right_inset())).gap(px(HEADER_ACTIONS_GAP)).title_bar()
                        .child(
                            div().flex_1().min_w_0().h(px(20.)).overflow_hidden().whitespace_nowrap().text_ellipsis()
                                .text_size(px(crate::ui::CRUMB_SIZE)).line_height(px(20.))
                                // the document's name, as the header names the page
                                .text_color(crate::ui::crumb_page())
                                .child(ui_text(title).optical()),
                        )
                        .child(
                            crate::ui::header_icon("side-swap", "arrow-left").relative().children(crate::devtools::anchor_probe("side-swap"))
                                .tip(crate::settings::tr("移到左侧", "Move to the left"), Some("E"))
                                .on_click(cx.listener(|w, _, window, cx| w.side_to_main(window, cx))),
                        )
                        .child(
                            crate::ui::header_icon("side-close", "x").relative().children(crate::devtools::anchor_probe("side-close"))
                                .tip(crate::settings::text("关闭"), None)
                                .on_click(cx.listener(|w, _, window, cx| w.close_side(window, cx))),
                        ),
                )
                .child(side.editor.clone())
                .into_any_element())
    }

    /// While the edge is dragged, a transparent layer over the window keeps the resize cursor
    /// and follows the pointer.
    pub(crate) fn render_side_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.side.as_ref().is_some_and(|s| s.drag) { return None }
        let end = |ws: &mut Workspace, cx: &mut Context<Workspace>| ws.side_drag(false, cx);
        Some(
            deferred(
                div().id("side-resize-overlay").absolute().inset_0().occlude().cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(move |ws, ev: &MouseMoveEvent, window, cx| {
                        // The release can land before this layer exists.
                        if ev.pressed_button != Some(MouseButton::Left) { return end(ws, cx) }
                        ws.drag_side(f32::from(ev.position.x), window);
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(move |ws, _, _, cx| end(ws, cx)))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(move |ws, _, _, cx| end(ws, cx))),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    pub(crate) fn side_drag(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(s) = self.side.as_mut() { s.drag = on; }
        cx.notify();
    }

    /// Dragging the edge: the pane runs from the pointer to the window's right edge, as wide as
    /// either keeps.
    fn drag_side(&mut self, x: f32, window: &Window) {
        self.side_width = Some(f32::from(window.viewport_size().width) - x);
        if let Some((_, side)) = self.side_split(window) { self.side_width = Some(side); }
    }

    /// Every couple of seconds the pane's file, as the window watches the page's: shown again
    /// from disk once another program or window wrote to it. Ends with the pane.
    fn watch_side(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            // (the pane's document, its file) while the pane is open.
            let open = |cx: &mut AsyncApp| this.update(cx, |w, _| w.side.as_ref().map(|s| (s.id.clone(), w.store.file_path(&s.id)))).ok().flatten();
            let mut last = match open(cx) { Some((_, path)) => stamp(&bg, path).await, None => return };
            loop {
                bg.timer(POLL).await;
                let Some((id, path)) = open(cx) else { break };
                let file = stamp(&bg, path).await;
                if file == last { continue }
                match this.update(cx, |w, cx| w.refresh_side(&id, file.is_none(), cx)) {
                    Ok(true) => last = file,
                    Ok(false) => last = None,
                    Err(_) => break,
                }
            }
        })
    }

    /// The pane's file changed: its document shown again from disk, once the edits any window
    /// still holds of that file are on it (a file caught half written is read again next time).
    /// True once up to date.
    fn refresh_side(&mut self, id: &str, gone: bool, cx: &mut Context<Self>) -> bool {
        if !self.side.as_ref().is_some_and(|s| s.id == id) { return true }
        // Deleted or trashed, here or in another window.
        if gone && !self.entries.iter().any(|e| e.id == id) { self.drop_side(cx); cx.notify(); return true }
        let pending = self.store.file_task_busy() || self.tree_writes_pending()
            || Self::other_workspaces(cx).into_iter().any(|p| p.read(cx).unsaved && p.read(cx).current.as_ref().is_some_and(|c| self.store.same_file(c, id)));
        if pending { return false }
        let Ok(doc) = self.store.load(id) else { return false };
        let core = crate::editor::core::Core::new(doc);
        if let Some(ed) = self.side_editor() { ed.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
        cx.notify();
        true
    }

    /// What the pane's document asks of the window, as the page's own events do (`try_open`);
    /// those of editing, saving and leaving it has none.
    fn side_event(&mut self, ev: &EditorEvent, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.side.as_ref().map(|s| s.id.clone());
        match ev {
            // Read-only: an edit a click managed goes back, with the reminder.
            EditorEvent::Changed => { if let Some(ed) = self.side_editor() { ed.update(cx, |e, cx| e.reject_read_only_edit(cx)); } }
            // E or 开始编辑: to the page.
            EditorEvent::Mode(false) => self.side_to_main(window, cx),
            EditorEvent::OpenDoc(id) => self.side_link(id, None, window, cx),
            EditorEvent::OpenDocAt(id, block) => self.side_link(id, Some(*block), window, cx),
            EditorEvent::OpenRelative(url) => self.open_relative_side(url, window, cx),
            EditorEvent::OpenFile(path) => self.open_in_own_window(path, window, cx),
            EditorEvent::Search(q) => {
                self.open_search(window, cx);
                self.search.update(cx, |s, cx| s.set_text(q, cx));
                self.search_sel = self.default_search_sel(cx);
            }
            EditorEvent::Info(info) => { if let Some(id) = id { self.set_info_row_of(&id, *info); } }
            EditorEvent::Catalogue(pinned) => {
                if let Some(id) = id {
                    if let Some(e) = self.entries.edit().iter_mut().find(|e| e.id == id) { e.meta.catalogue_closed = !pinned; }
                    let _ = self.store.set_catalogue(&id, *pinned);
                }
            }
            EditorEvent::HideRefs => { if let Some(id) = id { self.ask_refs(false, Some(id), cx); } }
            EditorEvent::Duplicate => { if let Some(id) = id { self.duplicate_doc(&id, window, cx); } }
            _ => {}
        }
    }

    /// A link followed in the pane (to the `block` of a page, when it is one): a document opens
    /// there, anything else on the page. The page's own document opens on the page (`open_side`
    /// refuses it) — where a link into it goes.
    fn side_link(&mut self, id: &str, block: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        // The document already there: only where a link into it goes.
        if self.side.as_ref().is_some_and(|s| self.store.same_file(&s.id, id)) { return self.side_scroll(block, cx) }
        match self.open_side(id, window, cx) {
            Some(true) => self.side_scroll(block, cx),
            // It could not be read: the pane is as it was; nothing to go to.
            Some(false) => {}
            None => self.open_at(id, block.unwrap_or(0), window, cx),
        }
    }

    fn side_scroll(&mut self, block: Option<usize>, cx: &mut Context<Self>) {
        let Some((n, ed)) = block.zip(self.side_editor()) else { return };
        ed.update(cx, |e, cx| {
            let mut k = 0;
            let mut target = None;
            e.core.doc.for_each_block(|b| { if k == n { target = Some(b.id); } k += 1; });
            if let Some(b) = target { e.scroll_to_block(b, cx); }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{MIN_W, split};
    use crate::app::DOC_MIN_W;

    #[test]
    fn the_split_keeps_the_page_and_the_panes_least_widths() {
        assert_eq!(split(DOC_MIN_W + MIN_W - 1., 400.), None);
        assert_eq!(split(1100., 440.), Some((660., 440.)));
        // asked for more than the pane may take: the page keeps its least; for less, the pane keeps its
        assert_eq!(split(1100., 900.), Some((DOC_MIN_W, 620.)));
        assert_eq!(split(1100., 100.), Some((780., MIN_W)));
    }

    /// What the pane says, by its Chinese key.
    #[test]
    fn the_pane_speaks_every_language() {
        const TEXTS: [&str; 5] = ["在右侧打开", "移到左侧", "右侧文档为只读", "移到左侧编辑", "关闭"];
        for l in crate::settings::Lang::ALL.into_iter().filter(|l| !matches!(l, crate::settings::Lang::Zh | crate::settings::Lang::En)) {
            for k in TEXTS { assert!(crate::l10n::get(l, k).is_some(), "{l:?}: {k}"); }
        }
    }
}
