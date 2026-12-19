//! 锁定 in the window (the library's side is `store::Locked`): 锁定 / 解锁 in the 「…」 menus of a
//! page, a folder and a top-level folder; the open page read-only while locked, with a lock by
//! its title that unlocks it in one click; and 已锁定, with a way to unlock, for a change it
//! refuses (editing, renaming, moving, deleting, adding to a locked folder). A page locked
//! through its folder says so and unlocks the folder.

use crate::design::{MenuItem, Toast};
use crate::l10n::tr;
use crate::shared_store::SharedStore;
use crate::shell::{Ask, ask};
use crate::store::{Locked, LockedBy};
use crate::ui::{TipExt, ToastKind};
use gpui::*;

/// What a refused change says, in the interface's language: the library's `Locked`, or `None`
/// for any other error.
pub(crate) fn message(e: &anyhow::Error) -> Option<String> {
    let l = e.chain().find_map(|e| e.downcast_ref::<Locked>())?;
    Some(match l.by {
        LockedBy::Own => crate::localized_format!("「{}」已锁定，解锁后才能修改", "“{}” is locked. Unlock it to make changes.", l.title),
        LockedBy::Folder(_) | LockedBy::Top => crate::localized_format!("「{}」所在的文件夹「{}」已锁定，解锁后才能修改", "“{}” is in the locked folder “{}”. Unlock the folder to make changes.", l.title, l.folder),
    })
}

/// What unlocks `id`: itself, the folder holding it, or its top-level folder's row.
fn unlocks(store: &SharedStore, id: &str, by: &LockedBy) -> String {
    match by {
        LockedBy::Own => id.to_string(),
        LockedBy::Folder(f) => f.clone(),
        LockedBy::Top => store.top_of(id).map(|k| crate::shared_store::top_row(&k)).unwrap_or_else(|| id.to_string()),
    }
}

/// A 「…」 menu's row: 锁定, or 解锁. One locked through its folder shows 解锁 greyed, saying why.
pub(crate) fn lock_row(key: &'static str, id: &str, store: &SharedStore, window: AnyWindowHandle) -> MenuItem {
    let by = store.lock_of(id);
    let row = MenuItem::new(key).icon(if by.is_some() { "lock-open" } else { "lock" }).label(crate::l10n::label(if by.is_some() { tr("解锁", "Unlock") } else { tr("锁定", "Lock") }));
    match by {
        Some(LockedBy::Own) | None => { let (id, on) = (id.to_string(), by.is_none()); row.on_click(move |_, _, cx| ask(window, Ask::SetLocked { id: id.clone(), on }, cx)) }
        Some(_) => row.disabled(true).description(tr("随所在的文件夹锁定", "Locked with its folder")),
    }
}

/// 已锁定 for a change to `id`, with what unlocks it; true when it is locked (the change stops).
pub(crate) fn refuse(store: &SharedStore, id: &str, window: AnyWindowHandle, cx: &mut App) -> bool {
    let Some(by) = store.lock_of(id) else { return false };
    let target = unlocks(store, id, &by);
    let (desc, label) = match by {
        LockedBy::Own => (tr("解锁后才能编辑、重命名、移动或删除", "Unlock it to edit, rename, move or delete it"), tr("解锁", "Unlock")),
        _ => (tr("所在的文件夹已锁定，解锁文件夹后才能修改", "Its folder is locked. Unlock the folder to change it"), tr("解锁文件夹", "Unlock Folder")),
    };
    crate::design::toast::show(window, Toast::new(ToastKind::Info, tr("已锁定", "Locked")).description(desc)
        .action(label, move |_, cx| ask(window, Ask::SetLocked { id: target.clone(), on: false }, cx)), cx);
    true
}

/// `refuse` for adding to folder `parent` (`None`: the top-level folder in front).
pub(crate) fn refuse_folder(store: &SharedStore, parent: Option<&str>, window: AnyWindowHandle, cx: &mut App) -> bool {
    let at = match parent { Some(p) => p.to_string(), None => match store.active_top() { Some(k) => crate::shared_store::top_row(&k), None => return false } };
    refuse(store, &at, window, cx)
}

/// `refuse` for deleting `id`: also a folder holding something locked of its own.
pub(crate) fn refuse_delete(store: &SharedStore, id: &str, window: AnyWindowHandle, cx: &mut App) -> bool {
    if refuse(store, id, window, cx) { return true }
    let inside = store.with(Some(id), |s| Ok(s.ensure_none_locked_in(id))).ok().and_then(|r| r.err());
    match inside {
        Some(e) => { crate::design::toast::show(window, Toast::new(ToastKind::Info, message(&e).unwrap_or_default()), cx); true }
        None => false,
    }
}

/// The lock by the open page's title (`id`): there while it is locked; a click unlocks it (or tells
/// what holds it, and unlocks that).
pub(crate) fn lock_button(id: &str, store: &SharedStore, window: AnyWindowHandle) -> Option<AnyElement> {
    let by = store.lock_of(id)?;
    let own = by == LockedBy::Own;
    let (id, store) = (id.to_string(), store.clone());
    Some(crate::design::Button::ghost("doc-lock").sized(crate::design::ButtonSize::Xs).icon("lock")
        .tip(if own { tr("已锁定，点击解锁", "Locked — click to unlock") } else { tr("随所在的文件夹锁定", "Locked with its folder") }, None)
        .on_click(move |_, _, cx| if own { ask(window, Ask::SetLocked { id: id.clone(), on: false }, cx) } else { refuse(&store, &id, window, cx); })
        .into_any_element())
}
