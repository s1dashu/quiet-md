//! A top-level folder's 版本历史 from the library session's side: its changes read from the cloud,
//! a change picked, a file opened at it, undone, or the folder restored or exported as Git.
use crate::app::Workspace;
use crate::history::{Folder, FolderChange, HistoryView, here, writers_named};
use crate::ui::ToastKind;
use fdl_core::history_ops as ops;
use gpui::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use crate::history_folder::{LIMIT, mine};

impl Workspace {
    /// A top-level folder's 版本历史: the drawer, its changes read in the background.
    pub fn open_folder_history(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.store.top_keys_dirs().into_iter().find(|(k, _)| k == key).map(|(_, d)| d) else { return };
        self.close_history(cx);
        self.flush(cx);
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let view = HistoryView {
            id: String::new(), versions: vec![], selected: None, marks: false, named_only: false, delta: HashMap::new(), error: None,
            list_scroll: ScrollHandle::new(), cloud: vec![], cloud_from: None, past: None, authors: HashMap::new(), expanded: HashSet::new(), blocked: None, pending: None,
            folder: Some(Folder { key: key.to_string(), root: root.clone(), name, read: false, changes: vec![], selected: None, busy: false }),
        };
        self.versions.update(cx, |v, _| v.view = Some(view));
        let task = crate::cloud::Cloud::folder_history(key, root, cx);
        let want = key.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let past = match task.await { Ok(p) => Arc::new(p), Err(e) => { let _ = this.update(cx, |w, cx| w.folder_history_failed(&want, e.to_string(), cx)); return } };
            // which files each change touched: a tree compared per change, off the main thread
            let read = cx.background_executor().spawn({ let past = past.clone(); async move { past.log(&mine, LIMIT, None, None, false) } }).await;
            let _ = this.update(cx, |w, cx| w.versions.update(cx, |v, cx| {
                let Some(h) = v.view.as_mut().filter(|h| h.folder.as_ref().is_some_and(|f| f.key == want)) else { return };
                let f = h.folder.as_mut().expect("folder");
                match read {
                    Ok(list) => f.changes = list.into_iter().map(|(i, files)| {
                        let c = &past.commits[i];
                        let round = ops::batches(c).into_iter().map(|b| b.1).next();
                        FolderChange { index: i, commit: c.id.clone(), ms: c.time_ms, who: writers_named(&here(c, ops::who(c))), round, files }
                    }).collect(),
                    Err(e) => h.error = Some(crate::localized_format!("读不到云端版本：{}", "Couldn’t read the cloud versions: {}", e)),
                }
                f.read = true;
                h.past = Some(past);
                cx.notify();
            }));
        }).detach();
        cx.notify();
    }

    fn folder_history_failed(&mut self, key: &str, e: String, cx: &mut Context<Self>) {
        self.versions.update(cx, |v, cx| {
            let Some(h) = v.view.as_mut().filter(|h| h.folder.as_ref().is_some_and(|f| f.key == key)) else { return };
            if let Some(f) = h.folder.as_mut() { f.read = true }
            h.error = Some(crate::localized_format!("读不到云端版本：{}", "Couldn’t read the cloud versions: {}", e));
            cx.notify();
        });
    }

    pub(crate) fn select_folder_change(&mut self, commit: &str, cx: &mut Context<Self>) {
        self.versions.update(cx, |v, cx| {
            let Some(h) = v.view.as_mut() else { return };
            let Some(f) = h.folder.as_mut() else { return };
            f.selected = if f.selected.as_deref() == Some(commit) { None } else { Some(commit.to_string()) };
            h.error = None;
            h.blocked = None;
            cx.notify();
        });
    }

    /// A file of the change clicked: that page, with its 版本历史 open at the change.
    pub(crate) fn open_change_file(&mut self, rel: &str, commit: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.versions.read(cx).view.as_ref().and_then(|h| h.folder.as_ref()).map(|f| f.root.clone()) else { return };
        let full = root.join(rel);
        let Some(id) = self.entries.iter().find(|e| self.store.file_path(&e.id).as_deref() == Some(full.as_path())).map(|e| e.id.clone()) else {
            return self.set_history_error(crate::l10n::tr("这个文件已经不在了", "This file isn’t here any more").to_string(), cx);
        };
        self.close_history(cx);
        self.open(&id, window, cx);
        if self.current.as_deref() == Some(id.as_str()) { self.open_history_at(&id, commit, window, cx) }
    }

    /// The change selected, by commit: its round (when an agent's), its place in the history.
    fn folder_selected(&self, cx: &App) -> Option<(FolderChange, crate::history::Past, std::path::PathBuf)> {
        let h = self.versions.read(cx).view.as_ref()?;
        let f = h.folder.as_ref()?;
        let c = f.changes.iter().find(|c| Some(&c.commit) == f.selected.as_ref())?;
        Some((FolderChange { index: c.index, commit: c.commit.clone(), ms: c.ms, who: c.who.clone(), round: c.round.clone(), files: c.files.clone() }, h.past.clone()?, f.root.clone()))
    }

    fn folder_busy(&mut self, on: bool, cx: &mut Context<Self>) {
        self.versions.update(cx, |v, _| if let Some(f) = v.view.as_mut().and_then(|h| h.folder.as_mut()) { f.busy = on });
        cx.notify();
    }

    /// 撤回这一轮 / 撤回这次改动 for the folder: what the change (or the agent's round) did to its files
    /// undone, later edits kept; nothing written where later edits touch the same blocks, until 仍然撤回.
    pub(crate) fn undo_folder_change(&mut self, round: bool, take: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((c, past, root)) = self.folder_selected(cx) else { return };
        let undo = match (round, c.round.clone()) { (true, Some(b)) => ops::Undo::Batch(b), (true, None) => return, _ => ops::Undo::Change(c.index) };
        self.flush(cx);
        self.folder_busy(true, cx);
        let task = cx.background_executor().spawn(async move {
            let r = past.revert(&undo, &mine, &|_| take)?;
            if r.left.is_empty() { ops::write(&root, &r.writes)? }
            anyhow::Ok(r)
        });
        let who = c.who.split(" · ").next().unwrap_or_default().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| {
                w.folder_busy(false, cx);
                match r {
                    Err(e) => w.set_history_error(e.to_string(), cx),
                    Ok(r) if !r.left.is_empty() => {
                        w.versions.update(cx, |v, _| if let Some(h) = v.view.as_mut() { h.blocked = Some((round, c.commit.clone())) });
                        w.set_history_error(crate::l10n::tr("之后又改过同一段，没能自动撤回", "Edited again since; couldn’t undo it on its own").to_string(), cx)
                    }
                    Ok(r) if r.writes.is_empty() => w.show_toast_kind(ToastKind::Info, crate::l10n::tr("文件已经是撤回后的样子", "The files already read as they did before"), cx),
                    Ok(_) => {
                        w.close_history(cx);
                        let msg = if round { crate::localized_format!("已撤回{}的这一轮", "Undid {}’s round", crate::history::spaced(who.split(" · ").next().unwrap_or(&who))) } else { crate::l10n::tr("已撤回这次改动", "Undid this change").to_string() };
                        w.show_toast_kind(ToastKind::Success, &msg, cx);
                    }
                }
            });
        }).detach();
    }

    /// 恢复到此版本, once asked (`Confirm::RestoreFolder`): the folder's files as they were after the
    /// change, files made since kept; written as an ordinary change, so it can be undone in turn.
    pub(crate) fn restore_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((c, past, root)) = self.folder_selected(cx) else { return };
        self.flush(cx);
        self.folder_busy(true, cx);
        let task = cx.background_executor().spawn(async move {
            let r = past.restore(c.index, &mine, false)?;
            ops::write(&root, &r.writes)?;
            anyhow::Ok(r.writes.len())
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |w, cx| {
                w.folder_busy(false, cx);
                match r {
                    Err(e) => w.set_history_error(e.to_string(), cx),
                    Ok(0) => w.show_toast_kind(ToastKind::Info, crate::l10n::tr("文件已经是那时的样子", "The files already read as they did then"), cx),
                    Ok(_) => { w.close_history(cx); w.show_toast_kind(ToastKind::Success, crate::l10n::tr("已恢复到所选版本", "Restored that version"), cx) }
                }
            });
        }).detach();
    }

    /// 导出为 Git 仓库: the folder's history as a Git repository in a folder picked (named after the folder there).
    pub(crate) fn export_folder_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((past, name)) = self.versions.read(cx).view.as_ref().and_then(|h| Some((h.past.clone()?, h.folder.as_ref()?.name.clone()))) else { return };
        let picked = crate::devtools::take_pick();
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(crate::l10n::tr("导出到这里", "Export Here").into()), extensions: None }));
        cx.spawn_in(window, async move |this, cx| {
            let dir = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
            let Some(dir) = dir.and_then(|d| d.into_iter().next()) else { return };
            let dest = dir.join(&name);
            let _ = this.update(cx, |w, cx| w.folder_busy(true, cx));
            let r = cx.background_executor().spawn({ let dest = dest.clone(); async move { fdl_core::git_export::export(&*past.src, &dest, &fdl_core::git_export::Options::default()) } }).await;
            let _ = this.update(cx, |w, cx| {
                w.folder_busy(false, cx);
                match r {
                    Ok(_) => w.show_toast_kind(ToastKind::Success, &crate::localized_format!("已导出到 {}", "Exported to {}", dest.display()), cx),
                    Err(e) => w.set_history_error(e.to_string(), cx),
                }
            });
        }).detach();
    }

}
