//! A directory on a remote machine over the system's ssh (SSH 目录): 添加远程目录…
//! pulls its `.md` files into a working copy under the system temp dir and
//! opens that folder as a top-level one, so everything about a library — the
//! sidebar, listing, editing, search — works as usual; Quiet edits Markdown
//! files natively (`Meta::markdown`). Each saved Markdown file is written back
//! to its remote directory off the window's thread. The mirror is session-only:
//! it is never written to `folders.json`, so a later launch cannot see or edit
//! it, and the OS may reclaim the temp folder. Only `.md` files sync: a Quiet
//! document created in a mirrored folder stays local.

use crate::app::Workspace;
use crate::input::TextField;
use crate::settings::tr;
use crate::ui::ToastKind;
use fdl_core::remote_ssh::{self, RemoteRef};
use gpui::*;
use std::path::{Path, PathBuf};

/// The 添加远程目录… dialog: which host, which directory there.
pub struct RemoteDialog {
    pub(crate) host: Entity<TextField>,
    pub(crate) dir: Entity<TextField>,
    /// Host aliases from ~/.ssh/config, offered as one-click picks.
    pub(crate) aliases: Vec<String>,
}

impl Workspace {
    /// 添加远程目录…: host alias and remote path; the pull runs once both are in.
    pub(crate) fn open_remote_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.row_menu = None;
        let host = cx.new(|cx| TextField::new(tr("主机（~/.ssh/config 里的名字）", "Host (a name from ~/.ssh/config)"), cx));
        let dir = cx.new(|cx| TextField::new(tr("远程目录，如 ~/project/docs", "Remote directory, e.g. ~/project/docs"), cx));
        let focus = host.focus_handle(cx);
        window.focus(&focus, cx);
        self.remote_dialog = Some(RemoteDialog { host, dir, aliases: remote_ssh::host_aliases() });
        cx.notify();
    }

    pub(crate) fn close_remote_dialog(&mut self, cx: &mut Context<Self>) {
        if self.remote_dialog.take().is_some() { cx.notify(); }
    }

    pub(crate) fn submit_remote_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.remote_dialog else { return };
        let alias = d.host.read(cx).text.trim().to_string();
        let dir = d.dir.read(cx).text.trim().to_string();
        if alias.is_empty() || dir.is_empty() { return; }
        self.remote_dialog = None;
        self.add_remote_folder(RemoteRef { alias, dir }, window, cx);
        cx.notify();
    }

    /// Pull `remote` into a fresh cache folder, then open that folder as a
    /// top-level one and remember what it mirrors.
    pub(crate) fn add_remote_folder(&mut self, remote: RemoteRef, window: &mut Window, cx: &mut Context<Self>) {
        // The same host + directory is already mounted: switch to it rather
        // than pulling a second working copy.
        let dup = self.store.top_folders().into_iter().find_map(|(key, name, _, _)| {
            match self.store.remote_of(&key) {
                Some(r) if r.alias.trim_end_matches('/') == remote.alias.trim_end_matches('/')
                    && r.dir.trim_end_matches('/') == remote.dir.trim_end_matches('/') => Some((key, name)),
                _ => None,
            }
        });
        if let Some((key, name)) = dup {
            if self.store.set_active_top(&key) { cx.defer(crate::settings::top_switched); }
            let msg = format!("{} · {}", tr("已添加过这个远程目录，已切换到它", "This remote folder was already added; switched to it"), name);
            self.show_toast_kind(ToastKind::Info, &msg, cx);
            return;
        }
        let cache = cache_dir(&remote);
        let pull = { let (r, c) = (remote.clone(), cache.clone()); cx.background_spawn(async move { pull(&r, &c) }) };
        cx.spawn_in(window, async move |this, cx| {
            let pulled = pull.await;
            let _ = this.update_in(cx, |w, window, cx| match pulled {
                Ok((n, failed)) => w.remote_pulled(remote, cache, n, failed, window, cx),
                Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("拉取远程目录失败", "Pulling the remote directory failed"))
                    .description(crate::settings::diagnostic(&e.to_string())), cx),
            });
        }).detach();
    }

    /// The pull is done: the cache folder joins the sidebar with its remote
    /// recorded; a toast says what came over, listing what did not.
    fn remote_pulled(&mut self, remote: RemoteRef, cache: PathBuf, n: usize, failed: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        match self.store.add_remote_folder(&cache, remote.clone()) {
            Ok(key) => {
                // The connection joins the globe menu's recent list.
                remote_ssh::remember(&remote);
                self.folder_added(&key, window, cx);
                let mut t = crate::design::Toast::new(ToastKind::Info, crate::localized_format!("已从「{}」拉取 {} 个 Markdown 文件", "Pulled {} Markdown files from “{}”", n, remote.alias));
                if !failed.is_empty() {
                    t = t.description(crate::localized_format!("{} 个文件没有拉到：{}", "{} files did not come over: {}", failed.len(), failed.join("、")));
                }
                self.show_toast_with(t, cx);
            }
            Err(e) => self.add_failed(e, cx),
        }
    }

    /// A disconnected entry's right-click menu: reconnect, or drop the record.
    pub(crate) fn render_remote_entry_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (remote, pos) = self.remote_row_menu.clone()?;
        let (r_connect, r_forget) = (remote.clone(), remote.clone());
        let menu = crate::design::Popover::new("remote-entry-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.remote_row_menu = None; cx.notify(); }))
            .child(crate::design::MenuItem::new("remote-entry-connect").icon("globe").label(tr("连接", "Connect"))
                .on_click(cx.listener(move |w, _, window, cx| { w.remote_row_menu = None; w.add_remote_folder(r_connect.clone(), window, cx); })))
            .child(crate::design::MenuItem::new("remote-entry-forget").icon("bin").label(tr("移除记录", "Forget")).destructive(true)
                .on_click(cx.listener(move |w, _, _, cx| { w.remote_row_menu = None; remote_ssh::forget(&r_forget); cx.notify(); })));
        let corner = Anchor::TopLeft;
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu.fit(crate::design::room(pos, corner)))).with_priority(2).into_any_element())
    }

    /// The 添加远程目录 dialog, while it is up.
    pub(crate) fn render_remote_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.remote_dialog.as_ref()?;
        let ws = cx.entity().downgrade();
        let field = |id: &'static str, label: SharedString, f: &Entity<TextField>| crate::design::Field::new(id)
            .child(crate::design::Label::new(label))
            .child(f.clone());
        let footer = div().flex().justify_end().gap(px(8.))
            .child(crate::design::Button::primary("remote-folder-add").label(tr("添加", "Add"))
                .on_click(cx.listener(|w, _, window, cx| w.submit_remote_dialog(window, cx))));
        let picked = d.host.read(cx).text.trim().to_string();
        let aliases = if d.aliases.is_empty() { None } else {
            let host = d.host.clone();
            let g = crate::design::geo();
            Some(div().mt(px(g.label_gap)).flex().flex_wrap().gap(px(6.))
                .child(div().text_size(px(g.text_xs)).text_color(crate::design::color::muted_foreground()).child(tr("可选", "Pick")))
                .children(d.aliases.iter().map(|a| {
                    let (a, host) = (a.clone(), host.clone());
                    let on = picked == a;
                    crate::design::Button::outline(format!("remote-alias-{a}"))
                        .sized(crate::design::ButtonSize::Xs)
                        .label(a.clone())
                        .selected(on)
                        .on_click(cx.listener(move |_, _, _, cx| host.update(cx, |f, cx| f.set_text(&a, cx))))
                })))
        };
        let form = div().flex().flex_col().gap(px(crate::design::geo().popover_gap))
            .child(div().flex().flex_col()
                .child(field("remote-host", tr("主机", "Host").into(), &d.host))
                .children(aliases))
            .child(field("remote-dir", tr("远程目录", "Remote directory").into(), &d.dir));
        let dialog = crate::design::Dialog::new("remote-folder")
            .keys(&self.dialog_focus,
                {
                    let ws = ws.clone();
                    move |_, cx| { let _ = ws.update(cx, |w, cx| w.close_remote_dialog(cx)); }
                },
                {
                    let ws = ws.clone();
                    Some(move |window: &mut Window, cx: &mut App| { let _ = ws.update(cx, |w, cx| w.submit_remote_dialog(window, cx)); })
                })
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(tr("添加远程目录", "Add a Remote Folder"))
            .description(tr("主机来自 ~/.ssh/config。目录里的 Markdown 文件拉到本地打开，和普通文件夹一样编辑；保存时写回远程。", "The host comes from ~/.ssh/config. The directory's Markdown files are pulled local and edited like any folder; saving writes them back."))
            .closable(cx.listener(|w, _, _, cx| w.close_remote_dialog(cx)))
            .child(form)
            .footer(footer);
        Some(deferred(crate::design::scrim().id("remote-folder-mask").on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| w.close_remote_dialog(cx))).child(dialog))
            .with_priority(3).into_any_element())
    }
}

/// The working copy's folder, under the system temp dir so nothing is kept in
/// the app's data folder and the OS may reclaim it. Stable per host + directory
/// so reconnecting reuses one folder instead of piling up `-2`, `-3`, ….
fn cache_dir(remote: &RemoteRef) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (remote.alias.as_str(), remote.dir.as_str()).hash(&mut h);
    std::env::temp_dir().join("quiet-md-remote").join(format!("{:016x}", h.finish()))
}

/// The remote directory's `.md` files into `cache`: how many came over, and
/// the paths that failed. Blocks; runs on a background thread.
fn pull(remote: &RemoteRef, cache: &Path) -> anyhow::Result<(usize, Vec<String>)> {
    let files = remote_ssh::list_markdown(remote)?;
    // Reconnecting re-pulls: start from an empty working copy so files removed
    // on the remote since the last session do not linger here.
    if cache.exists() { std::fs::remove_dir_all(cache)?; }
    std::fs::create_dir_all(cache)?;
    let mut ok = 0;
    let mut failed = vec![];
    for rel in &files {
        match remote_ssh::read_file(remote, rel) {
            Ok(bytes) => {
                let p = cache.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
                if let Some(parent) = p.parent() { let _ = std::fs::create_dir_all(parent); }
                match std::fs::write(&p, &bytes) { Ok(()) => ok += 1, Err(_) => failed.push(rel.clone()) }
            }
            Err(_) => failed.push(rel.clone()),
        }
    }
    Ok((ok, failed))
}

/// After a save landed: a Markdown file of a mirrored folder goes back to its
/// remote directory. A failure is a toast; the local copy keeps the edit.
pub(crate) fn push_if_remote(w: &Workspace, id: &str, cx: &mut Context<Workspace>) {
    let Some(key) = w.store.top_of(id) else { return };
    let Some(remote) = w.store.remote_of(&key) else { return };
    if !w.store.is_markdown(id) { return; }
    let Some(path) = w.store.file_path(id) else { return };
    let Some((_, _, top, _)) = w.store.top_folders().into_iter().find(|r| r.0 == key) else { return };
    let Ok(rel) = path.strip_prefix(&top) else { return };
    let Ok(bytes) = std::fs::read(&path) else { return };
    let rel = rel.to_string_lossy().replace('\\', "/");
    let push = cx.background_spawn(async move { remote_ssh::write_file(&remote, &rel, &bytes) });
    cx.spawn(async move |this, cx| {
        if let Err(e) = push.await {
            // The local edit and the session stay as they are; only the remote
            // copy is behind. The toast says so rather than dropping the change.
            let _ = this.update(cx, |w, cx| w.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("未同步：写回远程失败", "Not synced: writing back to the remote failed"))
                .description(crate::settings::diagnostic(&e.to_string())), cx));
        }
    }).detach();
}
