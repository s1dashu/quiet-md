//! The window's side of `restore` (its `impl Workspace`): moved here from src/restore.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace;
use crate::quick_note::Frame;
use gpui::*;
use std::hash::{Hash, Hasher};
use crate::restore::{DELAY, Tree, remember_caret, set_hash};

impl Tree {
    fn of(w: &Workspace, cx: &App) -> Tree {
        // only what is still listed: a folder deleted or gone with its top-level folder isn't carried on
        let sb = w.sidebar.read(cx);
        let mut expanded: Vec<String> = sb.expanded.iter().filter(|id| w.entries.iter().any(|e| &e.id == *id)).cloned().collect();
        let mut folded_tops: Vec<String> = sb.folded_tops.iter().cloned().collect();
        expanded.sort(); folded_tops.sort();
        Tree { expanded, folded_tops, folded: sb.folded }
    }
}

impl Workspace {
    /// The main window's sidebar as it was left, back (`open_start`, before the page it starts on).
    /// False when none was written (a first launch: the guides' folders open, the user's own stay
    /// folded, as ever).
    pub(crate) fn restore_tree(&mut self, cx: &mut App) -> bool {
        if self.frame != Frame::Main || cfg!(target_family = "wasm") { return false }
        let Some(tree) = self.store.settings().sidebar_tree.and_then(|v| serde_json::from_value::<Tree>(v).ok()) else { return false };
        self.sidebar.update(cx, |s, _| {
            s.expanded = tree.expanded.into_iter().collect();
            s.folded_tops = tree.folded_tops.into_iter().collect();
            s.folded = tree.folded;
        });
        true
    }

    /// The caret written down for `id`, if any.
    pub(crate) fn saved_caret(&self, id: &str) -> Option<[u32; 4]> {
        self.store.settings().carets.into_iter().find(|(d, _)| d == id).map(|(_, c)| c)
    }

    /// Each frame: the place in front changed since the last frame is written down once it has stood
    /// still a moment. The first frame only takes note, as does a window still listing its pages.
    pub(crate) fn note_place(&mut self, cx: &mut Context<Self>) {
        if self.tabs.window_closed || self.starting() { return }
        let mut h = std::hash::DefaultHasher::new();
        if let (Some(id), Some(ed)) = (&self.current, &self.editor) {
            let e = ed.read(cx);
            id.hash(&mut h);
            e.scroll_top().map(|(ix, y)| (ix, y.to_bits())).hash(&mut h);
            let s = e.core.sel;
            (s.anchor.block.0, s.anchor.offset, s.head.block.0, s.head.offset).hash(&mut h);
        }
        if self.frame == Frame::Main {
            let sb = self.sidebar.read(cx);
            (set_hash(sb.expanded.iter()), set_hash(sb.folded_tops.iter()), sb.folded).hash(&mut h);
        }
        let now = h.finish();
        let was = self.place_seen.replace(now);
        if was.is_none() || was == Some(now) { return }
        self.place_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            let _ = this.update(cx, |w, cx| w.save_place(cx));
        }));
    }

    /// The place written down now: the 阅读位置 and the caret of each page open (the tabs behind
    /// too), and the main window's sidebar.
    pub(crate) fn save_place(&mut self, cx: &mut Context<Self>) {
        self.place_task = None;
        if self.starting() { return }
        // 阅读位置 (the library's: it goes with the page to the other devices)
        for (id, ed) in self.parked_pages_open() { self.store.remember_scroll(&id, ed.read(cx).scroll_top()); }
        if let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) { self.store.remember_scroll(&id, ed.read(cx).scroll_top()); }
        self.flush_view_state();
        // the caret and the sidebar (this computer's own)
        let mut s = self.store.settings();
        let before = (s.carets.clone(), s.sidebar_tree.clone());
        let mut pages = self.parked_pages_open();
        if let (Some(id), Some(ed)) = (self.current.clone(), self.editor.clone()) { pages.push((id, ed)); }
        for (id, ed) in pages { let at = ed.read(cx).caret_place(); remember_caret(&mut s.carets, &id, at); }
        if self.frame == Frame::Main && !self.tabs.window_closed && !self.entries.is_empty() { s.sidebar_tree = serde_json::to_value(Tree::of(self, cx)).ok(); }
        if (s.carets.clone(), s.sidebar_tree.clone()) == before { return }
        if let Err(e) = self.store.save_settings(&s) { crate::logging::write(&format!("Could not save the window's place: {e:#}")); }
    }
}
