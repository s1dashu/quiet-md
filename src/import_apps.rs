//! 从其他应用导入…: a dialog listing the apps notes come in from, and their folders found on this
//! computer (looked for meanwhile, off the main thread). What it imports goes into its `parent`;
//! an Obsidian vault asks first whether to use it where it is or copy it in. The window does the
//! importing (`ImportAsk`).

use crate::design::{Dialog, MenuItem, MenuLabel, scrim};
use crate::import_sources::{Found, ImportKind, Source};
use crate::transfer::Choice;
use gpui::*;
use std::path::PathBuf;

/// What the panel asks the window: each ends it.
pub(crate) enum ImportAsk {
    Close,
    /// Pick what to import of `kind` into `parent`; a folder that is an Obsidian vault asks first when `ask`.
    Kind { kind: ImportKind, parent: Option<String>, ask: bool },
    /// This folder copied into `parent`, under `name`.
    Folder { path: PathBuf, name: Option<String>, parent: Option<String> },
    /// This SiYuan workspace, notebook or `.sy.zip` copied into `parent`.
    SiYuan { path: PathBuf, parent: Option<String> },
    /// This folder opened where it is, as a top-level folder.
    AddFolder(PathBuf),
    /// Pick a folder to open where it is.
    PickFolder,
}

pub(crate) struct ImportApps {
    parent: Option<String>,
    /// Where its imports land, by name.
    place: String,
    /// The folders of other apps found on this computer (None while still looking).
    found: Option<Vec<Found>>,
    pub(crate) choose: Option<Choice>,
    /// The window's dialog keys (`Workspace::dialog_focus`), which this one holds while open.
    keys: FocusHandle,
}

impl EventEmitter<ImportAsk> for ImportApps {}

impl ImportApps {
    /// Looking for other apps' folders at once, never one in `skip` (a folder already open here),
    /// nor one around or inside it.
    pub(crate) fn new(parent: Option<String>, place: String, skip: Vec<PathBuf>, keys: FocusHandle, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { crate::import_sources::discover(&skip) }).await;
            let _ = this.update(cx, |a, cx| { a.found = Some(found); cx.notify(); });
        }).detach();
        ImportApps { parent, place, found: None, choose: None, keys }
    }

    /// An app picked in the panel: its own file picker, then its import.
    fn from_source(&mut self, source: Source, cx: &mut Context<Self>) {
        // Obsidian: first, where it is or a copy.
        if source == Source::Obsidian { return self.toggle(Choice::Pick, cx) }
        cx.emit(ImportAsk::Kind { kind: source.kind(), parent: self.parent.clone(), ask: true });
    }

    /// A found folder picked in the panel: straight in, under the name it showed.
    fn found(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(f) = self.found.as_ref().and_then(|f| f.get(i)) else { return cx.emit(ImportAsk::Close) };
        if f.source() == Source::Obsidian { let c = Choice::At(f.path.clone(), f.name.clone()); return self.toggle(c, cx) }
        let parent = self.parent.clone();
        cx.emit(match f.source().kind() {
            ImportKind::SiYuan => ImportAsk::SiYuan { path: f.path.clone(), parent },
            _ => ImportAsk::Folder { path: f.path.clone(), name: Some(f.name.clone()), parent },
        });
    }

    fn toggle(&mut self, c: Choice, cx: &mut Context<Self>) {
        self.choose = if self.choose.as_ref() == Some(&c) { None } else { Some(c) };
        cx.notify();
    }

    /// The vault asked about: used where it is (打开, recommended: Obsidian goes on using it), or copied in (导入).
    fn choose_vault(&mut self, in_place: bool, cx: &mut Context<Self>) {
        let parent = self.parent.clone();
        cx.emit(match (self.choose.clone(), in_place) {
            (Some(Choice::Pick), true) => ImportAsk::PickFolder,
            (Some(Choice::Pick), false) => ImportAsk::Kind { kind: ImportKind::Folder, parent, ask: false },
            (Some(Choice::At(p, _)), true) => ImportAsk::AddFolder(p),
            (Some(Choice::At(p, name)), false) => ImportAsk::Folder { path: p, name: Some(name), parent },
            (None, _) => ImportAsk::Close,
        });
    }

    /// What 原位打开 and 导入一份副本 do, as two rows under the vault they are about. Android can
    /// only copy a picked folder in, so there 原位打开 is left out (#740).
    fn vault_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let in_place = !cfg!(target_os = "android");
        in_place.then(|| MenuItem::new("vault-in-place").icon("folder").label(crate::l10n::tr("原位打开（推荐）", "Open where it is (recommended)"))
                .description(crate::l10n::tr("和 Obsidian 共用同一份文件", "Shared with Obsidian"))
                .ml(px(24.)).on_click(cx.listener(|a, _, _, cx| a.choose_vault(true, cx))).into_any_element()).into_iter().chain([
            MenuItem::new("vault-copy").icon("copy").label(crate::l10n::tr("导入一份副本", "Import a copy"))
                .description(crate::localized_format!("复制到「{}」", "Copies into “{}”", self.place))
                .ml(px(24.)).on_click(cx.listener(|a, _, _, cx| a.choose_vault(false, cx))).into_any_element(),
        ]).collect()
    }
}

impl Render for ImportApps {
    /// A `Dialog`: each app with what to pick, then what was found here.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chevron = || crate::design::icon("chevron-right", 16., crate::design::color::muted_foreground());
        let mut sources: Vec<AnyElement> = vec![];
        for s in Source::ALL {
            sources.push(MenuItem::new(SharedString::from(format!("import-app-{}", s.key()))).icon(s.icon()).label(s.name()).description(s.hint())
                .child(chevron()).on_click(cx.listener(move |a, _, _, cx| a.from_source(s, cx))).into_any_element());
            if s == Source::Obsidian && self.choose == Some(Choice::Pick) { sources.extend(self.vault_rows(cx)); }
        }
        // A vault picked through 导入文件夹… and not among those found: asked about above the list.
        let asked = match &self.choose { Some(Choice::At(p, name)) if !self.found.as_ref().is_some_and(|f| f.iter().any(|f| &f.path == p)) => Some(name.clone()), _ => None };
        let asked = asked.map(|name| crate::table::style::inset_list("import-vault-ask")
            .child(MenuLabel::new(crate::localized_format!("「{}」是一个 Obsidian 库", "“{}” is an Obsidian vault", name)))
            .children(self.vault_rows(cx)));
        let found = self.found.as_ref().filter(|f| !f.is_empty()).map(|found| {
            // the shared scrollbar in its own lane, as the table's inset lists keep it
            crate::design::scroll::make_room(crate::table::style::inset_list("import-found-list").max_h(px(220.)).overflow_y_scroll().track_scroll(&crate::design::scroll::handle("import-found-list")), "import-found-list", crate::design::menu::PAD)
                .child(MenuLabel::new(crate::l10n::tr("在这台电脑上找到", "Found on this computer")))
                .children(found.iter().enumerate().flat_map(|(i, f)| {
                    let row = MenuItem::new(("import-found", i)).icon(f.source().icon()).label(f.title()).description(f.desc())
                        .child(chevron()).on_click(cx.listener(move |a, _, _, cx| a.found(i, cx))).into_any_element();
                    let open = matches!(&self.choose, Some(Choice::At(p, _)) if *p == f.path);
                    std::iter::once(row).chain(if open { self.vault_rows(cx) } else { vec![] })
                }).collect::<Vec<_>>())
                .child(crate::design::scroll::bar("import-found-list", &crate::design::scroll::handle("import-found-list"), crate::design::geo().menu_r))
        });
        let this = cx.entity().downgrade();
        let dialog = Dialog::new("import-apps")
            .keys_on(&self.keys, move |_, cx| { let _ = this.update(cx, |_, cx| cx.emit(ImportAsk::Close)); }, None::<fn(&mut Window, &mut App)>)
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(crate::l10n::tr("从其他应用导入", "Import from Another App"))
            .description(crate::localized_format!("笔记来自哪个应用？导入的是副本，放进「{}」，原来的文件不会被改动。", "Which app are your notes in? Imports are copies, put in “{}”; your files stay as they are.", self.place))
            .closable(cx.listener(|_, _, _, cx| cx.emit(ImportAsk::Close)))
            .children(asked)
            .child(crate::table::style::inset_list("import-app-list").children(sources))
            .children(found);
        deferred(scrim().id("import-apps-mask").on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(ImportAsk::Close))).child(dialog))
            .with_priority(crate::design::layer::DIALOG)
    }
}
