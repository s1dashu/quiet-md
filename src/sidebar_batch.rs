//! 批量操作 (批量管理): the rows checked in the sidebar and on a folder's page, one selection the
//! two share. An entity of its own: the window makes it and hands the same one to both.
use std::rc::Rc;
use rustc_hash::FxHashSet;
use crate::store::Entry;

#[derive(Default)]
pub(crate) struct Batch {
    /// Shared by the tree and cards, including rows outside the viewport.
    pub(crate) ids: Option<Rc<FxHashSet<String>>>,
    pub(crate) tree_focus: bool,
    /// The top-level folder 批量管理 was entered from (its heading's "…"): only its rows check.
    /// None: every row (a folder page's 批量管理, Shift-click outside any).
    pub(crate) top: Option<String>,
}

impl Batch {
    pub(crate) fn on(&self) -> bool { self.ids.is_some() }
    pub(crate) fn has(&self, id: &str) -> bool { self.ids.as_ref().is_some_and(|b| b.contains(id)) }
    pub(crate) fn len(&self) -> usize { self.ids.as_ref().map_or(0, |b| b.len()) }

    /// A row 批量管理 can check: not a heading, and in the top-level folder it was entered from.
    pub(crate) fn in_scope(&self, id: &str, entries: &[Entry]) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        if self.ids.is_none() { return true; }
        self.top.as_ref().is_none_or(|k| entries.iter().any(|e| e.id == id && &e.top == k))
    }

    pub(crate) fn accepts(&self, e: &Entry) -> bool {
        crate::shared_store::top_of_row(&e.id).is_none() && (!self.on() || self.top.as_ref().is_none_or(|k| k == &e.top))
    }

    pub(crate) fn select(&mut self, ids: Vec<String>) {
        if !self.on() { self.top = None; }
        self.ids = Some(Rc::new(ids.into_iter().collect()));
    }

    pub(crate) fn card_check(&self, e: &Entry) -> Option<crate::design::Checkbox> {
        use crate::sidebar::{Check, checkbox};
        let sel = self.ids.as_ref().filter(|_| self.accepts(e))?;
        Some(checkbox(if sel.contains(&e.id) { Check::On } else { Check::Off }, false))
    }

    /// Check or uncheck a row (entering 批量操作 if needed); headings cannot be checked.
    pub(crate) fn toggle(&mut self, id: &str) -> bool {
        if crate::shared_store::top_of_row(id).is_some() { return false; }
        if self.ids.is_none() { self.top = None; }
        let sel = Rc::make_mut(self.ids.get_or_insert_with(Default::default));
        if !sel.remove(id) { sel.insert(id.to_string()); }
        true
    }

    /// The checked rows, in list order.
    pub(crate) fn checked(&self, entries: &[Entry]) -> Vec<String> {
        let Some(sel) = &self.ids else { return vec![] };
        entries.iter().filter(|e| sel.contains(&e.id)).map(|e| e.id.clone()).collect()
    }
}
