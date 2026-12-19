//! 导出为压缩包… in a folder's "…" (a top-level folder's, a folder's in the sidebar or on its page):
//! the folder as one `.zip` where the user picks, its pictures and attachments inside wherever
//! the library keeps them (`fdl_core::zip_export`), so it opens with them anywhere once unpacked.
//! Made off the main thread; a toast says where it went, with 在访达中显示.

use crate::l10n::tr;
#[cfg(not(target_family = "wasm"))]
use gpui::*;
#[cfg(not(target_family = "wasm"))]
use std::path::PathBuf;

/// Whether this system can save one: not the web, not a phone (no save panel, no file manager).
pub(crate) fn offered() -> bool { !cfg!(any(target_family = "wasm", mobile)) }

/// The menu item's words.
pub(crate) fn label() -> &'static str { tr("导出为压缩包…", "Export as .zip…") }

#[cfg(not(target_family = "wasm"))]
/// Where to save: the system save panel in Downloads, or a scripted answer (`pick`).
pub(crate) fn save_path(name: &str, cx: &mut App) -> impl std::future::Future<Output = Option<PathBuf>> + use<> {
    let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
    let downloads = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
    let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&downloads, Some(name)));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

/// 导出为压缩包… for the folder `dir` on disk (a top-level folder, or a folder in one), saying in
/// `window` how it went.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn export(store: &crate::shared_store::SharedStore, dir: PathBuf, window: &Window, cx: &mut App) {
    use crate::design::toast;
    use crate::ui::ToastKind;
    let h = window.window_handle();
    let top = store.folder_of_path(&dir).and_then(|k| store.top_path(&k)).unwrap_or_else(|| dir.clone());
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Quiet".into());
    let path = save_path(&format!("{name}.zip"), cx);
    cx.spawn(async move |cx| {
        let Some(mut out) = path.await else { return };
        if out.extension().is_none_or(|e| !e.eq_ignore_ascii_case("zip")) { out.set_extension("zip"); }
        let busy = tr("正在导出压缩包…", "Exporting .zip…");
        cx.update(|cx| toast::show(h, toast::Toast::new(ToastKind::Info, busy), cx));
        let done = cx.background_spawn(async move { fdl_core::zip_export::export(&top, &dir, &out) }).await;
        cx.update(|cx| {
            toast::dismiss_where(h, |tone, t| tone == ToastKind::Info && t == busy, cx);
            match done {
                Ok(e) => {
                    let file = e.zip.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let mut t = toast::Toast::new(ToastKind::Success, crate::localized_format!("已导出到「{}」", "Exported to “{}”", file));
                    let missing = e.missing.len();
                    if missing > 0 {
                        t = t.description(crate::localized_count!(missing, "{missing} 个图片或附件没有找到", "{missing} picture or attachment wasn't found", "{missing} pictures or attachments weren't found"));
                    }
                    if crate::local_files::can_reveal() {
                        let zip = e.zip.clone();
                        t = t.action(crate::local_files::show_in_files(), move |_, cx| cx.reveal_path(&zip));
                    }
                    toast::show(h, t, cx);
                }
                Err(err) => {
                    log::warn!("export as zip: {err:#}");
                    toast::show(h, toast::Toast::new(ToastKind::Error, crate::l10n::text("导出失败，请重试")), cx);
                }
            }
        });
    })
    .detach();
}

#[cfg(target_family = "wasm")]
pub(crate) fn export(_: &crate::shared_store::SharedStore, _: std::path::PathBuf, _: &gpui::Window, _: &mut gpui::App) {}
