//! The layers what floats is painted on: the `deferred(…).with_priority(…)` of every overlay, as one
//! ladder from the document up to the window's edge. A higher step paints over a lower one, whatever
//! the tree; within one step, the later in the tree is on top. Pick a step by what has to stay over
//! what, never write a number: `tools/dsm/dsm.py --check` counts a priority outside this file
//! (`raw_priorities`, held at none). Gaps are left so a step can go in between without moving the rest.

/// 0, a deferred's own: over the cells round it, under every popup (a table's fill handle).
pub const GROUND: usize = 0;
/// 1: a popup inside the document's column (the insert menu, the block menu's), under the window's.
pub const DOC: usize = 1;
/// 2: menus, popovers, dropdowns and the cards that float over the window (the update card).
pub const MENU: usize = 2;
/// 3: dialogs over their scrim, drawers and sheets, and the menus that must clear a MENU's surface
/// (a right-click's, the crumbs', 新建's, the board's, a comment's).
pub const DIALOG: usize = 3;
/// 4: over a dialog: what is being dragged (blocks, columns, the sidebar's edge), the forced update,
/// and what opens on a DIALOG's surface (the board's colour picker and right-click, a record's menus).
pub const LIFT: usize = 4;
/// 5: a page over the window's dialogs (a record, a table's popup, the board's help) and the
/// sidebar's drags (cards, pins, folders).
pub const PAGE: usize = 5;
/// 6: a list on a PAGE (a popup form's select boxes) and the fill handle's menu.
pub const PAGE_MENU: usize = 6;
/// 7: a question over a PAGE (a table's 删除字段, the notes a removal takes).
pub const PAGE_ASK: usize = 7;
/// 10: what takes the whole window (the picture viewer, the countdown's dialog, the masonry viewer).
pub const VIEWER: usize = 10;
/// 11: a list on a VIEWER (the countdown's dropdown).
pub const VIEWER_MENU: usize = 11;
/// 15: the agent panel's bar, over everything a page opens.
pub const AGENT: usize = 15;
/// 20: toasts, and the cover that holds the window while a file task runs.
pub const TOAST: usize = 20;
/// 30: the window's own resize edges, over everything.
pub const EDGE: usize = 30;
