//! 模板 (#603) in the window: 新建 › 从模板新建 (the templates of the top-level folder the new
//! page goes to, then 打开模板文件夹), and 存为模板 in a page's and a row's menus. A templates
//! folder is an ordinary folder at the top of a top-level folder, named 模板 / Templates
//! (`fdl_core::template`), so templates are edited, synced and kept as any page is; what
//! placeholders a template may hold and how a copy fills them is the core's.

use crate::l10n::tr;

/// What a templates folder is called when Quiet makes one: one of `template::FOLDER_NAMES`.
pub(crate) fn folder_name() -> &'static str { tr("模板", "Templates") }

/// Weekdays in Chinese for a Chinese interface.
pub(crate) fn zh() -> bool { matches!(crate::l10n::lang(), crate::l10n::Lang::Zh | crate::l10n::Lang::ZhTw) }

use crate::design::MenuItem;
use crate::entries::Entries;
use crate::shared_store::SharedStore;
use crate::shell::{Ask, Changed, Then, ask};
use crate::ui::ToastKind;
use gpui::*;
use std::rc::Rc;

/// The templates for a page made in `parent`: (id, title, kind's mark).
pub(crate) fn templates_in(store: &SharedStore, entries: &Entries, parent: Option<&str>) -> Vec<(String, String, &'static str)> {
    let (_, ids) = store.templates_for(parent);
    ids.into_iter().filter_map(|id| {
        let e = entries.iter().find(|e| e.id == id)?;
        let kind = if e.meta.folder.is_some() && e.note.is_none() { "folder" } else if e.meta.kind == fdl_core::doc_kind::DocKind::Board { "board" }
            else if e.meta.kind == fdl_core::doc_kind::DocKind::MindMap { "mindmap" }
            else if e.meta.kind == fdl_core::doc_kind::DocKind::Table { "datatable" } else if e.meta.markdown { "markdown" } else { "doc" };
        let title = if e.meta.folder.is_some() { e.meta.folder.clone().unwrap_or_default() } else { e.title.clone() };
        Some((id, crate::l10n::display_title(&title), kind))
    }).collect()
}

/// 从模板新建's submenu: each template, then 打开模板文件夹. `close` closes the menus first.
pub(crate) fn items(store: &SharedStore, entries: &Entries, parent: Option<String>, window: AnyWindowHandle, close: Rc<dyn Fn(&mut Window, &mut App)>) -> Vec<MenuItem> {
    let list = templates_in(store, entries, parent.as_deref());
    let empty = list.is_empty();
    let mut rows: Vec<MenuItem> = list.into_iter().enumerate().map(|(i, (id, title, kind))| {
        let (parent, store, close) = (parent.clone(), store.clone(), close.clone());
        MenuItem::new(("create-template", i)).leading(img(format!("illus/kinds/{kind}.svg")).flex_none().size(px(18.))).label(title)
            .on_click(move |_, w, cx| { close(w, cx); new_from(&store, &id, parent.clone(), window, cx) })
    }).collect();
    let open = MenuItem::new("create-template-folder").icon("folder").label(tr("打开模板文件夹", "Open Templates Folder"));
    let open = if empty { open.description(tr("还没有模板，先把文档存为模板", "No templates yet")) } else { open };
    let store = store.clone();
    rows.push(open.on_click(move |_, w, cx| { close(w, cx); open_folder(&store, parent.clone(), window, cx) }));
    rows
}

/// 从模板新建: a copy of template `id` in `parent`, its placeholders filled, opened.
pub(crate) fn new_from(store: &SharedStore, id: &str, parent: Option<String>, window: AnyWindowHandle, cx: &mut App) {
    let (store, id) = (store.clone(), id.to_string());
    ask(window, Ask::WhenSaved { loaded: true, track: tr("从模板新建", "New from template"), then: Then(Rc::new(move |_, cx| {
        let mut store = store.clone();
        let mut c = Changed { remember: true, ..Changed::default() };
        match store.from_template(&id, parent.as_deref(), fdl_core::time::now(), zh()) {
            Ok(new) => { c.list = true; c.made = true; c.expand = parent.clone(); c.open = Some(new); }
            Err(e) => crate::design::toast::show(window, crate::design::Toast::new(ToastKind::Error, crate::localized_format!("从模板新建失败：{}", "Could not make a page from the template: {}", crate::l10n::diagnostic(&e.to_string()))), cx),
        }
        c
    })) }, cx);
}

/// 打开模板文件夹: the templates folder of the top-level folder `parent` is in, made if there is none.
pub(crate) fn open_folder(store: &SharedStore, parent: Option<String>, window: AnyWindowHandle, cx: &mut App) {
    let store = store.clone();
    ask(window, Ask::WhenSaved { loaded: true, track: tr("新建文件夹", "New folder"), then: Then(Rc::new(move |_, cx| {
        let made = store.templates_folder(parent.as_deref(), None).ok().flatten().is_none();
        let mut c = Changed { remember: true, ..Changed::default() };
        match store.templates_folder(parent.as_deref(), Some(folder_name())) {
            Ok(Some(t)) => { c.list = true; c.open = Some(t); }
            Ok(None) => {}
            Err(e) => crate::design::toast::show(window, crate::design::Toast::new(ToastKind::Error, crate::l10n::diagnostic(&e.to_string())), cx),
        }
        c.remember = made;
        c
    })) }, cx);
}

/// 存为模板: a copy of `id` (a page or a folder) in its top-level folder's templates folder.
pub(crate) fn save_as(store: &SharedStore, id: &str, window: AnyWindowHandle, cx: &mut App) {
    let (store, id) = (store.clone(), id.to_string());
    ask(window, Ask::WhenSaved { loaded: false, track: tr("存为模板", "Save as template"), then: Then(Rc::new(move |_, cx| {
        let mut store = store.clone();
        let mut c = Changed { remember: true, ..Changed::default() };
        match store.save_as_template(&id, folder_name()) {
            Ok(_) => {
                c.list = true;
                crate::design::toast::show(window, crate::design::Toast::new(ToastKind::Success, tr("已存为模板，在「新建 › 从模板新建」里使用", "Saved as a template: find it under New › From Template")), cx);
            }
            Err(e) => crate::design::toast::show(window, crate::design::Toast::new(ToastKind::Error, crate::localized_format!("存为模板失败：{}", "Could not save as a template: {}", crate::l10n::diagnostic(&e.to_string()))), cx),
        }
        c
    })) }, cx);
}

/// Whether `id` can be saved as a template: a page or a folder, not a PDF or code, a templates folder or a top-level folder's row.
pub(crate) fn can_save_as(entries: &Entries, id: &str) -> bool {
    if crate::shared_store::top_of_row(id).is_some() { return false }
    entries.iter().find(|e| e.id == id).is_some_and(|e| !e.meta.raw() && !(e.meta.folder.as_deref().is_some_and(fdl_core::template::is_folder_name) && e.meta.parent.as_deref().is_none_or(|p| crate::shared_store::top_of_row(p).is_some())))
}
