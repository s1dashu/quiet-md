//! 版本历史 of a whole top-level folder (its 「…」 menus): the same drawer as a page's, listing the
//! folder's changes newest first — who made each and which files it touched — read from the
//! folder's history (`history_ops`, the cloud's for a synced folder). A change selected shows its
//! files (one opens that page with its 版本历史 at that change) and offers 撤回这一轮 / 撤回这次改动
//! (what it did undone, later edits kept) and 恢复到此版本 (the folder's files as they were then,
//! files made since kept, after asking). 导出为 Git 仓库 writes the history as a Git repository.
//! Desktop only: on the web and phones the menus don't offer it.

 

/// How many of the folder's changes the drawer lists.
mod drawer;
pub(crate) use drawer::drawer;

pub(crate) const LIMIT: usize = 200;

/// The folder's own files, not the library's bookkeeping under `.quiet/` (as `quiet log` without --all).
pub(crate) fn mine(p: &str) -> bool { !p.starts_with(".quiet/") }
