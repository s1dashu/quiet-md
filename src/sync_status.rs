//! Which backend syncs a top-level folder, as the sidebar and the pages ask: a
//! bucket where the folder was linked to one, the cloud where it is the
//! account's, nothing where neither (docs/design/s3-sync.md §6).
//!
//! One place to ask, so a folder's name, mark and tooltip do not care which
//! service keeps the other copy.

use fdl_core::remote::cloud::status::FolderSync;
use gpui::*;

/// Folder `key`'s sync. A bucket that keeps it answers first: a folder is in
/// one service at a time (`sync.md` D13).
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub fn folder(key: &str, cx: &App) -> Option<FolderSync> {
    crate::s3::folder(key, cx).filter(|f| f.library.is_some()).or_else(|| crate::cloud::Cloud::folder(key, cx).cloned())
}

#[cfg(any(target_family = "wasm", target_os = "ios"))]
pub fn folder(key: &str, cx: &App) -> Option<FolderSync> { crate::cloud::Cloud::folder(key, cx).cloned() }

/// The mark beside a folder's name: the cloud's own (with its explanation), or
/// the bucket's, which opens 设置 › 同步 › 第三方存储.
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
impl crate::app::Workspace {
    pub(crate) fn sync_mark(&self, key: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(f) = crate::s3::folder(key, cx).filter(|f| f.library.is_some()) {
            let me = cx.entity().downgrade();
            return crate::cloud::ui::sidebar::mark(&f, move |_, _, cx| {
                let _ = me.update(cx, |w, cx| w.open_settings(crate::settings::Page::Sync, cx));
            })
        }
        self.cloud_mark(key, cx)
    }
}

#[cfg(any(target_family = "wasm", target_os = "ios"))]
impl crate::app::Workspace {
    pub(crate) fn sync_mark(&self, key: &str, cx: &mut Context<Self>) -> Option<AnyElement> { self.cloud_mark(key, cx) }
}
