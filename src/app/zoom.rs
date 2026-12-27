//! The window's side of `zoom` (its `impl Workspace`): moved here from src/zoom.rs,
//! which keeps the feature's own types and logic.
use crate::app::Workspace;
use crate::themes;
use gpui::*;

impl Workspace {
    /// One step up (`Some(true)`), down (`Some(false)`) or back to the theme's size (`None`).
    pub fn zoom_text(&mut self, up: Option<bool>, cx: &mut Context<Self>) {
        // a PDF in front is sized itself, wherever the keyboard is
        if self.view == crate::shell::View::Doc && self.editor.as_ref().is_some_and(|e| e.update(cx, |e, cx| e.zoom_pdf(up, cx))) { return }
        let body = themes::active().num("page.size");
        let pt = themes::doc_size_pt(&crate::prefs::prefs().doc_size, body);
        let next = match up { Some(up) => themes::doc_zoom_step(pt, body, up), None => body };
        let pct = (next / body * 100.).round() as u32;
        if next != pt {
            if let Some(ed) = &self.editor {
                ed.update(cx, |e, _| e.start_zoom(pt, next));
            }
            self.set_doc_size_soon(themes::doc_pref_for(next, body), cx);
        }
        match &self.editor {
            Some(ed) => ed.update(cx, |e, cx| e.show_zoom_badge(pct, cx)),
            None => self.show_toast(&format!("{pct}%"), cx),
        }
    }
}
