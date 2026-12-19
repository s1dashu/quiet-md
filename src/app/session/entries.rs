//! The library's rows as every window holds them: one list, shared, each window taking the new one
//! when the library lists again or a row changes.
use crate::store::Entry;
use std::sync::Arc;

impl crate::app::Workspace {
    /// A change the library made to a row (a visit, `touch`): made once, and every other window
    /// holding the same list takes the new one, so they keep sharing it instead of each window
    /// copying the whole list for one row. Theirs after this update (one may be updating now).
    pub(crate) fn edit_rows_everywhere(&mut self, cx: &mut gpui::Context<Self>, f: impl FnOnce(&mut Vec<Entry>)) {
        let old = self.entries.shared();
        // (this window's and `old`: no other window holds it)
        if Arc::strong_count(&old) <= 2 { drop(old); return f(self.entries.edit()) }
        f(self.entries.edit());
        share_rows(cx, old, self.entries.shared());
    }
}

/// Every window takes `rows` (the library listed again), after this update, unless it holds them already.
pub(crate) fn share_with_all(cx: &mut gpui::App, rows: Arc<Vec<Entry>>) {
    cx.defer(move |cx| for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
        let _ = handle.update(cx, |ws, _, cx| if !Arc::ptr_eq(&ws.entries.shared(), &rows) { ws.entries.set(rows.clone()); ws.sort(cx); cx.notify(); });
    });
}

/// Every window holding `old` takes `rows` instead, after this update: windows on the same
/// library then hold one list (`edit_rows_everywhere`, a window opened, `loading::begin`).
pub(crate) fn share_rows(cx: &mut gpui::App, old: Arc<Vec<Entry>>, rows: Arc<Vec<Entry>>) {
    cx.defer(move |cx| {
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
            let _ = handle.update(cx, |ws, _, cx| if Arc::ptr_eq(&ws.entries.shared(), &old) { ws.entries.set(rows.clone()); ws.sort(cx); cx.notify(); });
        }
    });
}
