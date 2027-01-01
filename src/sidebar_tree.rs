//! The sidebar's tree, an entity of its own: which folders are open, which sections and
//! top-level folders are folded, the keyboard's cursor, the row carried and the rows' springs, where
//! files dragged in would land. The window makes it, reads it and changes it through `update`.
use gpui::*;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct Sidebar {
    /// A row carried, the rows' springs and fades, 置顶's drag (`sidebar_drag`).
    pub(crate) drag: crate::sidebar_drag::SidebarDrag,
    /// Expanded pages of the 我的文档 tree.
    pub(crate) expanded: HashSet<String>,
    /// Folded sidebar sections: 置顶, then two unused (我的文档 never folds, #421; 本机文件 is gone).
    pub(crate) folded: [bool; 3],
    /// Top-level folder folders folded shut in the sidebar, by key.
    pub(crate) folded_tops: HashSet<String>,
    /// The tree's keyboard cursor (`tree_keys`), and the row its ring is on this frame.
    pub(crate) cursor: Option<String>,
    pub(crate) lit: Option<String>,
    /// The folded folder the sidebar marks for an open page hidden in it (`here_row`), worked out
    /// once a frame, and what it was worked out from.
    pub(crate) here: Option<String>,
    pub(crate) here_from: Option<(crate::shell::View, Option<String>, Option<String>, u64, HashSet<String>)>,
    /// Where a drag from the Finder would land.
    pub(crate) drop: Option<crate::sidebar_drop::SidebarDropAt>,
    /// The list's scroll and its scrollbars (owned per window so open windows never share state).
    pub(crate) list_scroll: ScrollHandle,
    pub(crate) list_bar: Rc<crate::design::ScrollBar>,
    pub(crate) pinned_bar: Rc<crate::design::ScrollBar>,
    /// Last-frame bounds of the row menu's 下载 submenu.
    pub(crate) row_sub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Sidebar {
    /// Something dragged in from outside over the tree, landing at `target`: a folder it would go
    /// into bounces as it is reached. Whether anything changed.
    pub(crate) fn hover_drop(&mut self, target: Option<crate::sidebar_drop::SidebarDropAt>) -> bool {
        if target == self.drop { return false }
        if let Some(f) = target.as_ref().filter(|t| t.slot.is_none()).and_then(|t| t.parent.as_ref()) { self.drag.kick(f, 3.2); }
        self.drop = target;
        true
    }

    /// The folder that took a drop opens and bounces.
    pub(crate) fn landed_in(&mut self, folder: &str) {
        self.expanded.insert(folder.to_string());
        self.drag.kick(folder, 4.5);
    }

    /// The row the keyboard's cursor is on, among `rows`: where it was, else the open page's
    /// (`current`) or folder's, else none.
    pub(crate) fn cursor_at(&self, rows: &[(String, usize)], current: &Option<String>, folder: &Option<String>) -> Option<usize> {
        let pick = |id: &Option<String>| id.as_ref().and_then(|id| rows.iter().position(|r| &r.0 == id));
        pick(&self.cursor).or_else(|| pick(current)).or_else(|| pick(folder))
    }
}

pub(crate) mod rows;
pub(crate) mod row_menu;
pub(crate) mod footer;
pub mod host_rows;

#[cfg(test)]
mod tests {
    use super::Sidebar;
    use std::rc::Rc;

    #[test]
    fn each_sidebar_owns_its_own_scrollbars() {
        let (a, b) = (Sidebar::default(), Sidebar::default());
        assert!(!Rc::ptr_eq(&a.list_bar, &b.list_bar));
        assert!(!Rc::ptr_eq(&a.pinned_bar, &b.pinned_bar));
    }
}
