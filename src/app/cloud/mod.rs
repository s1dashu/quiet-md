use crate::app::Workspace;
use crate::cloud::{Ask, Cloud, Confirm};
use gpui::{AnyWindowHandle, App, AppContext, Context, SharedString, Window};
use std::rc::Rc;

/// What sync asks of the windows (`cloud::Ask`): the front one shows, every one saves and lists; one
/// asked of a window of its own (`Ask::In`) is done there, once what is under way is.
pub fn answer(ask: Ask, cx: &mut App) -> bool {
    let all: Vec<_> = crate::app::workspaces(cx).into_iter().collect();
    if let Ask::In(at, ask) = ask {
        let Some(at) = crate::app::Win::of(at, cx) else { return false };
        cx.defer(move |cx| { answer_in(at, all, *ask, cx); });
        return true
    }
    let Some(&front) = all.first() else { return false };
    answer_in(front, all, ask, cx);
    true
}

fn answer_in(front: crate::app::Win, all: Vec<crate::app::Win>, ask: Ask, cx: &mut App) {
    match ask {
        Ask::Open | Ask::In(..) => {}
        Ask::Toast(t) => crate::design::toast::show(front.handle(), t, cx),
        Ask::Flush { in_use } => for h in all { let _ = h.update(cx, |w, _, cx| if !w.store.file_task_busy() && !w.tree_writes_pending() { if in_use { w.flush_in_use(cx); } else { w.flush(cx); } }); },
        Ask::DropRemoved(key) => { let _ = front.update(cx, |w, window, cx| w.drop_removed_folder(&key, window, cx)); }
        Ask::AddDownload(into) => { let _ = front.update(cx, |w, window, cx| w.add_download_folder(&into, window, cx)); }
        Ask::RenameTop { key, name } => { let _ = front.update(cx, |w, window, cx| { w.tops_changed(cx); w.rename_folder_top(&key, &name, window, cx) }); }
        Ask::TopRenamed(key) => for h in all { let _ = h.update(cx, |w, _, cx| w.top_renamed(&key, cx)); },
        Ask::OpenSync => { let _ = front.update(cx, |w, window, cx| w.open_settings(Some(crate::settings::Page::Sync), window, cx)); }
        Ask::ClearBrowser(shown) => { let _ = front.update(cx, |w, _, cx| { w.confirm = Some(crate::app::Confirm::ClearBrowser(shown)); cx.notify() }); }
        Ask::Loaded(entries) => for h in all { let entries = entries.clone(); let _ = h.update(cx, |w, window, cx| w.loaded(entries, window, cx)); },
        Ask::OpenFolder(key) => { let _ = front.update(cx, |w, window, cx| { w.open_folder(&crate::shared_store::top_row(&key), window, cx); }); }
        Ask::Acted => { let _ = front.update(cx, |w, _, cx| { w.row_menu = None; cx.notify() }); }
        Ask::SignInEmail { link } => { let _ = front.update(cx, |w, window, cx| open_email(w, link, window, cx)); }
        Ask::RecoverWords => { let _ = front.update(cx, open_recover); }
        Ask::Confirm(c) => { let _ = front.update(cx, |w, _, cx| {
            use crate::app::Confirm as C;
            w.confirm = Some(match c {
                Confirm::Space(a) => C::Space(a),
                Confirm::DeleteAccount(email) => C::DeleteAccount(email),
                Confirm::RemoveFromCloud(key, name) => C::RemoveFromCloud(key, name),
                Confirm::RemoveHere(key, name) => C::RemoveFolder(key, name),
                Confirm::RotateKey => C::RotateKey,
                Confirm::EmptyTrashOf(key, name) => { let n = w.trash.iter().filter(|t| w.store.trash_top(&t.id).as_deref() == Some(key.as_str())).count(); C::EmptyTrashOf(key, name, n) }
            });
            cx.notify()
        }); }
        Ask::ShowSync { open, sub } => { let _ = front.update(cx, |w, window, cx| {
            if open { w.open_settings(Some(crate::settings::Page::Sync), window, cx) } else { w.settings.update(cx, |s, _| s.pref_menu = None) }
            Cloud::set_view(cx, |v| v.sub = sub);
            // 云端空间 counts the space as it opens, and what this device has unused
            if sub == Some(crate::cloud::ui::page::Sub::Space) { Cloud::load_space(cx); find_unused_for_space(w, cx) }
            w.settings.read(cx).settings_scroll.set_offset(Default::default());
            cx.notify()
        }); }
        Ask::Update => { let _ = front.update(cx, |w, window, cx| {
            use crate::update::State;
            match crate::update::state(cx) {
                State::Ready(..) => crate::update::install(cx),
                State::Available(_) => crate::update::download(cx),
                State::Downloading(_) | State::Installing(_) | State::Checking => {}
                _ => crate::update::check(true, cx),
            }
            w.open_settings(Some(crate::settings::Page::About), window, cx);
        }); }
        Ask::Menu { id, at, items, danger } => { let _ = front.update(cx, |w, _, cx| {
            let open = w.settings.read(cx).pref_menu.as_ref().is_some_and(|m| m.id() == &id);
            if open { w.settings.update(cx, |s, cx| { s.pref_menu = None; cx.notify() }) } else {
                w.settings.read(cx).pref_anchors.borrow_mut().insert(id.clone(), at);
                // what was picked runs as a click would, in this window (a menu's pick has none)
                let n = items.len();
                let (labels, acts): (Vec<SharedString>, Vec<crate::cloud::ui::Act>) = items.into_iter().map(|(l, a)| (SharedString::from(l), a)).unzip();
                let h: AnyWindowHandle = front.handle();
                let menu = crate::settings::view::PrefMenu::actions(id, labels, danger.then(|| n.saturating_sub(1)), Rc::new(move |_, i, cx| {
                    if let Some(a) = acts.get(i).cloned() { cx.defer(move |cx| { let _ = h.update(cx, |_, window, cx| crate::cloud::ui::act::act(a, window, cx)); }); }
                }));
                w.settings.update(cx, |s, cx| { s.pref_menu = Some(menu); cx.notify() });
            }
            cx.notify()
        }); }
        Ask::OpenFile { key, path } => { let _ = front.update(cx, |w, window, cx| open_file(w, &key, &path, window, cx)); }
        Ask::OpenConflict { key, path } => { let _ = front.update(cx, |w, window, cx| {
            open_file(w, &key, &path, window, cx);
            w.conflicts_for = None;
            w.sync_conflicts(cx);
            if let Some(ed) = w.editor.clone() { ed.update(cx, |e, cx| e.reveal_first_cloud_bar(cx)) }
        }); }
        Ask::Settled => { let _ = front.update(cx, |w, _, cx| if let Some(id) = w.current.clone() { w.refresh_conflict_bars(&id, cx) }); }
        Ask::Mirror(key) => { let _ = front.update(cx, |w, window, cx| w.settings.update(cx, |s, cx| s.open_mirror(&key, window, cx))); }
        Ask::CheckUnused(dir) => { let _ = front.update(cx, |w, _, cx| w.check_unused(dir, cx)); }
    }
}

/// The file at `path` in top-level folder `key` opens in the window `w`.
fn open_file(w: &mut Workspace, key: &str, path: &str, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some((_, dir)) = w.store.top_keys_dirs().into_iter().find(|(k, _)| k == key) else { return };
    let p = dir.join(path);
    // a file under a top-level folder that is inside another one (Quiet Notes and Quiet Notes/Han Meimei) has
    // a row in each: the one of `key`'s, where its records and bars are
    let ids: Vec<String> = w.entries.iter().map(|e| e.id.clone()).filter(|id| w.store.file_path(id).is_some_and(|f| f == p)).collect();
    let id = ids.iter().find(|id| w.store.top_of(id).as_deref() == Some(key)).or(ids.first()).cloned();
    match id { Some(id) => w.open(&id, window, cx), None => w.show_toast_kind(crate::ui::ToastKind::Info, crate::l10n::tr("这个文件不在文档列表里", "That file isn’t in your documents"), cx) }
}

/// 管理空间 opened: each synced folder in the window `w` is checked for unused pictures and attachments off
/// the UI thread (as 检查未使用资源), so 快速释放 can say how much they take. Not on the web.
fn find_unused_for_space(w: &mut Workspace, cx: &mut Context<Workspace>) {
    if crate::platform::web_client() { return }
    let dirs = w.store.top_keys_dirs();
    let linked: Vec<(String, String, std::path::PathBuf)> = Cloud::status(cx).folders.iter()
        .filter_map(|f| { let lib = f.library.clone().filter(|l| !l.is_empty())?; let dir = dirs.iter().find(|(k, _)| *k == f.key)?.1.clone(); Some((lib, f.key.clone(), dir)) }).collect();
    for (lib, key, dir) in linked {
        let (live, outside) = w.sweep_inputs(cx);
        cx.spawn(async move |_, cx| {
            let found = cx.background_executor().spawn(async move { crate::store::Store::unused_assets_at(dir, live, outside) }).await;
            // a sweep that couldn't read everything offers nothing
            let files = found.unwrap_or_default();
            cx.update(|cx| Cloud::note_unused(&lib, &key, files, cx));
        }).detach();
    }
}

/// 用邮箱登录 (`link`: 添加邮箱) over the window `w`, a layer of its own.
pub(crate) fn open_email(w: &mut Workspace, link: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    let view = cx.new(|cx| crate::cloud::ui::email::EmailLogin::new(link, window, cx));
    w.email_login = Some(w.layer_on(view, |w| &mut w.email_login, Workspace::ask, window, cx));
    cx.notify();
}

/// 输入恢复码 over the window `w`, a layer of its own.
pub(crate) fn open_recover(w: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let view = cx.new(|cx| crate::cloud::ui::e2ee::Form::new(window, cx));
    w.e2ee_recover = Some(w.layer_on(view, |w| &mut w.e2ee_recover, Workspace::ask, window, cx));
    cx.notify();
}
