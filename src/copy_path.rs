//! 复制路径 / 复制相对路径 (#549), as VS Code's Copy Path / Copy Relative Path:
//! the file or folder on disk, for an AI tool (or the `quiet` CLI, which takes
//! both) to open directly. A document is its own file (`.xml`, `.md`, `.excalidraw`,
//! `.sqlite`…); a folder with a 正文 (#357) is shown as that document, so it is
//! the 正文's file too; any other folder is the folder; a top-level folder's row
//! is the top-level folder. Relative: from the top-level folder holding it.
use crate::shared_store::SharedStore;
use gpui::*;
use std::path::{Path, PathBuf};

use crate::platform::shown_path as shown;

/// Where row `id` is on disk (see the module comment).
pub(crate) fn disk_path(store: &SharedStore, id: &str) -> Option<PathBuf> {
    if let Some(key) = crate::shared_store::top_of_row(id) { return store.top_path(key); }
    let doc = store.listed(|tops| tops.iter().flat_map(|(_, rows)| rows).find(|e| e.id == id).and_then(|e| e.note.clone())).unwrap_or_else(|| id.to_string());
    store.file_path(&doc).or_else(|| store.folder_dir(Some(id)))
}

/// Row `id`'s path from its top-level folder (`None` for the top-level folder itself).
pub(crate) fn relative_path(store: &SharedStore, id: &str) -> Option<PathBuf> {
    let path = disk_path(store, id)?;
    let top = store.top_path(&store.top_of(id)?)?;
    path.strip_prefix(&top).ok().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
}

/// 复制路径 (`relative`: 复制相对路径) of row `id`, plain text on the clipboard.
pub(crate) fn copy(id: &str, relative: bool, window: &Window, cx: &mut App) {
    let store = cx.global::<SharedStore>().clone();
    let Some(p) = (if relative { relative_path(&store, id) } else { disk_path(&store, id) }) else { return };
    // scripted runs keep off the system clipboard
    let text = shown(&p);
    match crate::clipboard::FAKE_CLIPBOARD.lock().unwrap().as_mut() {
        Some(f) => { f.text = text; f.html = None; }
        None => cx.write_to_clipboard(ClipboardItem::new_string(text)),
    }
    crate::ui::toast(window, crate::ui::ToastKind::Success, if relative { crate::l10n::tr("已复制相对路径", "Relative path copied") } else { crate::l10n::tr("已复制路径", "Path copied") }, cx);
}

/// The two menu items, for a row menu (`relative`: whether 复制相对路径 is offered); `close` shuts the menu.
/// None on the web, nor on a phone: their paths are the browser's or the app's own, nothing another program can open.
pub(crate) fn items(id: &str, relative: bool, close: impl Fn(&mut App) + Clone + 'static) -> Vec<crate::design::MenuItem> {
    if cfg!(any(target_family = "wasm", mobile)) { return vec![] }
    let item = |key: &'static str, label: &'static str, rel: bool| {
        let (id, close) = (id.to_string(), close.clone());
        crate::design::MenuItem::new(key).icon("copy").label(label).on_click(move |_, window, cx| { close(cx); copy(&id, rel, window, cx) })
    };
    let mut out = vec![item("rm-copy-path", crate::l10n::tr("复制路径", "Copy Path"), false)];
    if relative { out.push(item("rm-copy-rel", crate::l10n::tr("复制相对路径", "Copy Relative Path"), true)); }
    out
}
