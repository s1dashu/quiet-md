//! 批量操作 (批量管理): the rows checked in the sidebar and on a folder's page, one selection the
//! two share. An entity of its own: the window makes it and hands the same one to both.
use crate::sidebar::BATCH_LIMIT;
use crate::store::Entry;

#[derive(Default)]
pub(crate) struct Batch {
    /// On: the checked rows, in check order.
    pub(crate) ids: Option<Vec<String>>,
    /// The top-level folder 批量管理 was entered from (its heading's "…"): only its rows check.
    /// None: every row (a folder page's 批量管理, Shift-click outside any).
    pub(crate) top: Option<String>,
}

impl Batch {
    pub(crate) fn on(&self) -> bool { self.ids.is_some() }
    pub(crate) fn has(&self, id: &str) -> bool { self.ids.as_ref().is_some_and(|b| b.iter().any(|x| x == id)) }
    pub(crate) fn len(&self) -> usize { self.ids.as_ref().map_or(0, |b| b.len()) }

    /// A row 批量管理 can check: not a heading, and in the top-level folder it was entered from.
    pub(crate) fn in_scope(&self, id: &str, entries: &[Entry]) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        if self.ids.is_none() { return true; }
        self.top.as_ref().is_none_or(|k| entries.iter().any(|e| e.id == id && &e.top == k))
    }

    /// A card's or a page row's checkbox while 批量管理 is on (`entries`: the library's).
    pub(crate) fn card_check(&self, e: &Entry, entries: &[Entry]) -> Option<crate::design::Checkbox> {
        use crate::sidebar::{Check, checkbox};
        let sel = self.ids.as_ref().filter(|_| self.in_scope(&e.id, entries))?;
        let on = sel.contains(&e.id);
        Some(checkbox(if on { Check::On } else { Check::Off }, !on && sel.len() >= BATCH_LIMIT))
    }

    /// Check or uncheck a row (entering 批量操作 if needed); false when the 50-page limit blocks it.
    pub(crate) fn toggle(&mut self, id: &str) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        if self.ids.is_none() { self.top = None; }
        let sel = self.ids.get_or_insert_with(Vec::new);
        if let Some(i) = sel.iter().position(|x| x == id) {
            sel.remove(i);
        } else if sel.len() < BATCH_LIMIT {
            sel.push(id.to_string());
        } else {
            return false;
        }
        true
    }

    /// The checked rows, in list order.
    pub(crate) fn checked(&self, entries: &[Entry]) -> Vec<String> {
        let Some(sel) = &self.ids else { return vec![] };
        entries.iter().filter(|e| sel.contains(&e.id)).map(|e| e.id.clone()).collect()
    }
}
