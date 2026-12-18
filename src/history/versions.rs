//! The open page's 版本历史 as its own state: the drawer's list, the version shown in the page's
//! place and the one being named; the cloud's versions read beside the ones kept here and what one
//! did undone. Each tab holds one (`TabState`). What only the window does (saving what's typed first,
//! writing a version back, opening a copy) stays the window's (app/versions.rs), which calls in here
//! with the page's editor and the library.
use super::{CLOUD, HistoryView, Preview, VersionRename, cloud_commit, same_save};
#[cfg(not(target_family = "wasm"))]
use super::{here, spaced, writers_named};
use crate::editor::view::Editor;
use crate::editor_ui::ToastKind;
use crate::design::Input;
use crate::input::TextFieldEvent;
use crate::shared_store::SharedStore;
use fdl_core::changes::Change;
use fdl_core::editor::core::Core;
use fdl_core::model::BlockId;
use fdl_core::object_model::FileVersion;
use gpui::*;
use std::collections::{HashMap, HashSet};

/// What the drawer reads from cloud sync, a layer above it: given by the window (`app::versions`).
pub(crate) struct CloudReads {
    /// Whether top-level folder `key` syncs.
    pub(crate) syncs: fn(&str, &App) -> bool,
    /// A file's versions in the cloud, newest first.
    pub(crate) history: fn(&str, &str, &mut App) -> Task<anyhow::Result<Vec<FileVersion>>>,
    /// One version's contents, by its blob.
    pub(crate) version: fn(&str, &str, &mut App) -> Task<anyhow::Result<Vec<u8>>>,
    /// The folder's history: who made each version, the rounds to undo.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) folder_history: fn(&str, std::path::PathBuf, &mut App) -> Task<anyhow::Result<fdl_core::history_ops::Hist>>,
}
impl Global for CloudReads {}

fn toast(window: AnyWindowHandle, kind: ToastKind, msg: &str, cx: &mut App) {
    crate::design::toast::show(window, crate::design::Toast::new(kind, msg.to_string()), cx);
}

/// A page's 版本历史: none open, or its list and what the page shows of it.
#[derive(Default)]
pub(crate) struct Versions {
    pub(crate) view: Option<HistoryView>,
    /// The version in the page's place; what the editor held before.
    pub(crate) preview: Option<Preview>,
    pub(crate) rename: Option<VersionRename>,
}

impl Versions {
    /// The drawer over `id`'s versions, the newest shown. `false`: there are none.
    pub(crate) fn open(&mut self, id: &str, store: &SharedStore, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let versions = store.versions(id);
        let mut delta = HashMap::new();
        for (i, v) in versions.iter().enumerate() {
            let Some(older) = versions.get(i + 1) else { continue };
            if let Ok(lines) = store.version_diff(id, &v.name, Some(&older.name)) {
                delta.insert(v.name.clone(), fdl_core::diff::counts(&lines));
            }
        }
        let first = versions.first().map(|v| v.name.clone());
        self.view = Some(HistoryView {
            id: id.to_string(),
            versions,
            selected: None,
            marks: true,
            named_only: false,
            delta,
            error: None,
            list_scroll: ScrollHandle::new(),
            cloud: vec![],
            cloud_from: None,
            past: None,
            authors: HashMap::new(),
            expanded: HashSet::new(),
            blocked: None,
            folder: None,
            pending: None,
        });
        self.read_cloud_versions(id, store, ed, window, cx);
        mark_drawer(ed, true, cx);
        match first {
            Some(name) => { self.preview(&name, store, ed, window, cx); true }
            None => { self.preview = None; cx.notify(); false }
        }
    }

    /// Show a snapshot in the page, read-only. The first call remembers what
    /// the editor held so 返回当前 can put it back untouched.
    pub(crate) fn preview(&mut self, name: &str, store: &SharedStore, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.view.as_ref() else { return };
        if let Some(commit) = cloud_commit(name) { return self.preview_cloud(commit.to_string(), ed, window, cx) }
        let id = h.id.clone();
        let marks_on = h.marks;
        let Some(index) = h.versions.iter().position(|v| v.name == name) else { return };
        let previous = h.versions.get(index + 1).map(|v| v.name.clone());
        let doc = match store.version_document(&id, name) {
            Ok(d) => d,
            Err(e) => return self.set_error(e.to_string(), cx),
        };
        // Marks must come from *this* parse: block ids are minted per parse,
        // so a separately parsed copy would tint nothing.
        let marks: HashMap<BlockId, Change> = match previous.filter(|_| marks_on) {
            Some(prev) => store.version_document(&id, &prev).ok()
                .map(|older| fdl_core::changes::block_changes(&older, &doc))
                .unwrap_or_default().into_iter().collect(),
            None => HashMap::new(),
        };
        if self.preview.is_none() && let Some(ed) = ed {
            let e = ed.read(cx);
            self.preview = Some(Preview { core: e.core.clone(), reading: e.read_only, name: name.to_string() });
        }
        if let Some(ed) = ed {
            ed.update(cx, |e, cx| {
                if e.table_file { e.reset_tables(); }
                e.receive_document(&Core::new(doc), cx);
                e.set_read_only(true, cx);
                e.set_preview(true, cx);
                e.diff_marks = (!marks.is_empty()).then_some(marks);
                // A much older version is often shorter: start at its top
                // instead of leaving the view past the end.
                e.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
                cx.notify();
            });
        }
        if let Some(p) = self.preview.as_mut() { p.name = name.to_string() }
        if let Some(h) = self.view.as_mut() {
            h.selected = Some(name.to_string());
            h.error = None;
        }
        cx.notify();
    }

    /// Back to the live document: the exact editor state from before.
    pub(crate) fn exit_preview(&mut self, ed: Option<&Entity<Editor>>, cx: &mut Context<Self>) {
        let Some(p) = self.preview.take() else { return };
        if let Some(ed) = ed {
            ed.update(cx, |e, cx| {
                if e.table_file { e.reset_tables(); }
                e.receive_document(&p.core, cx);
                e.diff_marks = None;
                e.set_preview(false, cx);
                e.set_read_only(p.reading || e.locked, cx);
                cx.notify();
            });
        }
        if let Some(h) = self.view.as_mut() { h.selected = None }
        cx.notify();
    }

    pub(crate) fn close(&mut self, ed: Option<&Entity<Editor>>, cx: &mut Context<Self>) {
        self.exit_preview(ed, cx);
        self.view = None;
        self.rename = None;
        mark_drawer(ed, false, cx);
        cx.notify();
    }

    /// Flip 显示改动 without reloading the page: only the tints change.
    pub(crate) fn toggle_marks(&mut self, store: &SharedStore, ed: Option<&Entity<Editor>>, cx: &mut Context<Self>) {
        let Some(h) = self.view.as_mut() else { return };
        h.marks = !h.marks;
        let on = h.marks;
        let Some(name) = h.selected.clone() else { return };
        let (id, versions) = (h.id.clone(), h.versions.clone());
        let previous = versions.iter().position(|v| v.name == name).and_then(|i| versions.get(i + 1).map(|v| v.name.clone()));
        // The snapshot on screen is the one the ids must match, so compare
        // against the editor's own document rather than a fresh parse.
        let shown = ed.map(|ed| ed.read(cx).core.doc.clone());
        let marks: HashMap<BlockId, Change> = match (previous.filter(|_| on), shown) {
            (Some(prev), Some(shown)) => store.version_document(&id, &prev).ok()
                .map(|older| fdl_core::changes::block_changes(&older, &shown))
                .unwrap_or_default().into_iter().collect(),
            _ => HashMap::new(),
        };
        if let Some(ed) = ed {
            ed.update(cx, |e, cx| {
                e.diff_marks = (!marks.is_empty()).then_some(marks);
                cx.notify();
            });
        }
        cx.notify();
    }

    pub(crate) fn set_named(&mut self, named: bool, cx: &mut Context<Self>) {
        if let Some(h) = self.view.as_mut() && h.named_only != named { h.named_only = named; cx.notify(); }
    }

    /// 保存当前版本 (what's typed saved first, by the window): bypasses the interval; identical text still adds nothing.
    pub(crate) fn save_now(&mut self, store: &SharedStore, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.view.as_ref() else { return };
        let to = window.window_handle();
        match store.save_version_now(&h.id) {
            Ok(true) => toast(to, ToastKind::Success, crate::l10n::tr("已保存当前版本", "Saved a version"), cx),
            // Identical text never adds a snapshot; say so rather than let the
            // click look broken.
            Ok(false) => toast(to, ToastKind::Info, crate::l10n::tr("与最新版本相同", "Same as the newest version"), cx),
            Err(e) => return self.set_error(e.to_string(), cx),
        }
        self.refresh(store, ed, window, cx);
    }

    pub(crate) fn delete_selected(&mut self, store: &SharedStore, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name)) = self.selected() else { return };
        if let Err(e) = store.delete_version(&id, &name) { return self.set_error(e.to_string(), cx) }
        self.refresh(store, ed, window, cx);
    }

    /// The page's id and the version picked in the drawer.
    pub(crate) fn selected(&self) -> Option<(String, String)> {
        self.view.as_ref().and_then(|h| h.selected.clone().map(|n| (h.id.clone(), n)))
    }

    /// Re-read the list, keeping the preview where it is (or on the newest).
    fn refresh(&mut self, store: &SharedStore, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.view.as_ref() else { return };
        let id = h.id.clone();
        let keep = h.selected.clone();
        let versions = store.versions(&id);
        let mut delta = HashMap::new();
        for (i, v) in versions.iter().enumerate() {
            let Some(older) = versions.get(i + 1) else { continue };
            if let Ok(lines) = store.version_diff(&id, &v.name, Some(&older.name)) {
                delta.insert(v.name.clone(), fdl_core::diff::counts(&lines));
            }
        }
        // Only follow a version if the page was already showing one: 保存当前
        // 版本 from the live document must leave the user on the live document.
        let was_previewing = self.preview.is_some();
        let target = keep
            .filter(|k| versions.iter().any(|v| &v.name == k))
            .or_else(|| was_previewing.then(|| versions.first().map(|v| v.name.clone())).flatten());
        if let Some(h) = self.view.as_mut() {
            h.versions = versions;
            h.delta = delta;
            h.error = None;
        }
        match target {
            Some(name) => self.preview(&name, store, ed, window, cx),
            None => {
                // The last version went away: the page must not stay on it.
                if was_previewing { self.exit_preview(ed, cx) }
                if let Some(h) = self.view.as_mut() { h.selected = None }
                cx.notify();
            }
        }
    }

    /// 命名版本: the row turns into an input; Enter or clicking away saves. `back`: where the keys
    /// go once it is done (the window's).
    pub(crate) fn start_rename(&mut self, name: &str, store: &SharedStore, back: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(label) = self.view.as_ref().and_then(|h| h.versions.iter().find(|v| v.name == name)).map(|v| v.label.clone().unwrap_or_default()) else { return };
        let field = cx.new(|cx| {
            let mut f = Input::new(crate::l10n::tr("给这个版本起个名字", "Name this version"), window, cx);
            f.set_text(&label, cx);
            f.select_all_text(cx);
            f
        });
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
        let (s1, s2, b1, b2) = (store.clone(), store.clone(), back.clone(), back);
        let subs = vec![
            cx.subscribe_in(&field, window, move |v, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Submit => v.finish_rename(true, &s1, &b1, window, cx),
                TextFieldEvent::Cancel => v.finish_rename(false, &s1, &b1, window, cx),
                _ => {}
            }),
            cx.on_blur(&focus, window, move |v, window, cx| v.finish_rename(true, &s2, &b2, window, cx)),
        ];
        self.rename = Some(VersionRename { name: name.to_string(), field, _subs: subs });
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, store: &SharedStore, back: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rename.take() else { return };
        let Some(h) = self.view.as_ref() else { return };
        let id = h.id.clone();
        let text = if save { r.field.read(cx).text.clone() } else { String::new() };
        let label = (!text.trim().is_empty()).then(|| text.trim().to_string());
        if store.set_version_label(&id, &r.name, label.as_deref()).is_err() {
            return self.set_error(crate::l10n::tr("重命名失败", "Could not rename").to_string(), cx);
        }
        if let Some(v) = self.view.as_mut().and_then(|h| h.versions.iter_mut().find(|v| v.name == r.name)) {
            v.label = label;
        }
        window.focus(back, cx);
        cx.notify();
    }

    pub(crate) fn set_error(&mut self, msg: String, cx: &mut Context<Self>) {
        if let Some(h) = self.view.as_mut() { h.error = Some(msg) }
        cx.notify();
    }
}

/// Tell the editor whether Esc belongs to the drawer.
fn mark_drawer(ed: Option<&Entity<Editor>>, on: bool, cx: &mut App) {
    if let Some(ed) = ed {
        ed.update(cx, |e, cx| {
            e.history_drawer = on;
            cx.notify();
        });
    }
}

// ---- cloud versions (cloud sync): the drawer lists the file's versions in the cloud beside the
// snapshots kept here, each with the computer it came from; one previews like a snapshot, and
// restoring writes it back as an ordinary edit (⌘Z takes it back, sync sends it on).
impl Versions {
    /// Read the file's cloud versions in the background, if its folder syncs.
    fn read_cloud_versions(&mut self, id: &str, store: &SharedStore, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reads) = cx.try_global::<CloudReads>() else { return };
        let (syncs, history) = (reads.syncs, reads.history);
        #[cfg(not(target_family = "wasm"))]
        let folder_history = reads.folder_history;
        let Some(key) = store.top_of(id) else { return };
        if !syncs(&key, cx) { return }
        let (Some(file), Some(dir)) = (store.file_path(id), store.top_keys_dirs().into_iter().find(|(k, _)| *k == key).map(|(_, d)| d)) else { return };
        let Some(rel) = file.strip_prefix(&dir).ok().map(|r| r.to_string_lossy().replace('\\', "/")) else { return };
        if let Some(h) = self.view.as_mut() { h.cloud_from = Some((key.clone(), rel.clone())); }
        let task = history(&key, &rel, cx);
        let (want, ed) = (id.to_string(), ed.cloned());
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |v, window, cx| {
                let Some(h) = v.view.as_mut().filter(|h| h.id == want) else { return };
                match r {
                    // a version that removed the file has nothing to show
                    Ok(list) => h.cloud = list.into_iter().filter(|v| v.sha.is_some()).collect(),
                    Err(e) => h.error = Some(crate::localized_format!("读不到云端版本：{}", "Couldn’t read the cloud versions: {}", e)),
                }
                // a snapshot shown that is listed as its cloud version now: that version, as its row is
                let merged_away = h.selected.as_deref().filter(|s| cloud_commit(s).is_none())
                    .and_then(|s| h.versions.iter().find(|v| v.name == s && v.label.is_none()))
                    .and_then(|v| h.cloud.iter().find(|c| same_save(v, c)));
                let shown = h.pending.take().and_then(|c| h.cloud.iter().find(|v| v.commit == c)).or(merged_away).map(|v| v.commit.clone());
                if let Some(commit) = shown { v.preview_cloud(commit, ed.as_ref(), window, cx) }
                cx.notify();
            });
        }).detach();
        #[cfg(not(target_family = "wasm"))]
        {
            let task = folder_history(&key, dir, cx);
            let want = id.to_string();
            cx.spawn_in(window, async move |this, cx| {
                let Ok(past) = task.await else { return };
                let _ = this.update(cx, |v, cx| {
                    let Some(h) = v.view.as_mut().filter(|h| h.id == want) else { return };
                    use fdl_core::history_ops as ops;
                    h.authors = past.commits.iter().map(|c| {
                        let round = ops::batches(c).into_iter().find(|b| b.2.iter().any(|p| p == &rel || ops::under(&rel, p))).map(|b| b.1);
                        (c.id.clone(), (here(c, ops::who_of(c, &rel)), round))
                    }).collect();
                    h.past = Some(std::sync::Arc::new(past));
                    cx.notify();
                });
            }).detach();
        }
    }

    /// A cloud version on the page, read-only, as a snapshot is shown.
    fn preview_cloud(&mut self, commit: String, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(version) = cx.try_global::<CloudReads>().map(|r| r.version) else { return };
        let Some((key, rel)) = self.view.as_ref().and_then(|h| h.cloud_from.clone()) else { return };
        let name = format!("{CLOUD}{commit}");
        // Its contents, and the cloud version before it for the block marks (newest first, as the cloud lists them).
        let Some((sha, older)) = self.view.as_mut().and_then(|h| {
            h.selected = Some(name.clone()); h.error = None; h.blocked = None;
            let i = h.cloud.iter().position(|c| c.commit == commit)?;
            Some((h.cloud[i].sha.clone()?, h.cloud.get(i + 1).and_then(|c| c.sha.clone()).filter(|_| h.marks)))
        }) else { return };
        let task = version(&key, &sha, cx);
        let before = older.map(|o| version(&key, &o, cx));
        let ed = ed.cloned();
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let older = match before { Some(t) => t.await.ok(), None => None };
            let _ = this.update(cx, |v, cx| {
                if v.view.as_ref().and_then(|h| h.selected.as_deref()) != Some(name.as_str()) { return }
                let kind = fdl_core::merge_file::Kind::of_name(&rel);
                let doc = r.ok().and_then(|b| fdl_core::merge_file::parse_doc(&b, kind));
                let Some(doc) = doc else { return v.set_error(crate::l10n::tr("这个版本打不开", "This version can’t be opened").to_string(), cx) };
                let marks: HashMap<BlockId, Change> = older.and_then(|b| fdl_core::merge_file::parse_doc(&b, kind))
                    .map(|o| fdl_core::changes::block_changes(&o, &doc)).unwrap_or_default().into_iter().collect();
                if v.preview.is_none() && let Some(ed) = &ed {
                    let e = ed.read(cx);
                    v.preview = Some(Preview { core: e.core.clone(), reading: e.read_only, name: name.clone() });
                }
                if let Some(ed) = &ed {
                    ed.update(cx, |e, cx| {
                        e.receive_document(&Core::new(doc), cx);
                        e.set_read_only(true, cx);
                        e.set_preview(true, cx);
                        e.diff_marks = (!marks.is_empty()).then_some(marks);
                        e.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
                        cx.notify();
                    });
                }
                if let Some(p) = v.preview.as_mut() { p.name = name.clone() }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// 恢复此版本 on a cloud version: back to the live page, then the version written over it as one edit.
    pub(crate) fn restore_cloud(&mut self, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = ed.filter(|_| self.preview.is_some()) else { return };
        let doc = ed.read(cx).core.doc.clone();
        self.close(Some(ed), cx);
        ed.update(cx, |e, cx| { e.core.replace_document(doc); e.changed(window, cx); });
        toast(window.window_handle(), ToastKind::Success, crate::l10n::tr("已恢复到所选版本", "Restored that version"), cx);
    }

    /// 撤回这一轮 / 撤回这次改动 on the selected cloud version: what it changed in this page undone,
    /// later edits kept (history_ops::revert, as `quiet revert`); written back as one edit, so ⌘Z takes it back.
    /// Where later edits touch the same blocks nothing is written until 仍然撤回 (`take`). The window has
    /// left the preview and saved what's typed first (`app::versions`): the page as it is now is what's merged with.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn undo_cloud(&mut self, round: bool, take: bool, ed: Option<&Entity<Editor>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.cloud_undo(round) else { return };
        let Some(h) = self.view.as_ref() else { return };
        let (Some(past), Some((_, rel))) = (h.past.clone(), h.cloud_from.clone()) else { return };
        let (undo, commit, author) = undo;
        let want = h.id.clone();
        let ed = ed.cloned();
        let task = cx.background_executor().spawn({ let rel = rel.clone(); async move { past.revert(&undo, &|p| p == rel, &|_| take) } });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |v, window, cx| {
                if v.view.as_ref().map(|h| h.id.as_str()) != Some(want.as_str()) { return }
                let r = match r { Ok(r) => r, Err(e) => return v.set_error(e.to_string(), cx) };
                if !r.left.is_empty() {
                    if let Some(h) = v.view.as_mut() { h.blocked = Some((round, commit)); }
                    return v.set_error(crate::l10n::tr("之后又改过同一段，没能自动撤回", "Edited again since; couldn’t undo it on its own").to_string(), cx);
                }
                let to = window.window_handle();
                let Some((_, bytes)) = r.writes.into_iter().find(|(p, _)| *p == rel) else {
                    return toast(to, ToastKind::Info, crate::l10n::tr("这一页已经是撤回后的样子", "This page already reads as it did before"), cx);
                };
                let Some(doc) = bytes.and_then(|b| fdl_core::merge_file::parse_doc(&b, fdl_core::merge_file::Kind::of_name(&rel))) else {
                    return v.set_error(crate::l10n::tr("这一页是那次新建的，撤回会把它删掉；要删请在文档菜单里删", "This page was made then; undoing would delete it — delete it from the page’s menu").to_string(), cx);
                };
                v.close(ed.as_ref(), cx);
                if let Some(ed) = &ed { ed.update(cx, |e, cx| { e.core.replace_document(doc); e.changed(window, cx); }); }
                let who = author.map(|a| writers_named(&a.0)).unwrap_or_default();
                let msg = if round { crate::localized_format!("已撤回{}的这一轮", "Undid {}’s round", spaced(who.split(" · ").next().unwrap_or(&who))) } else { crate::l10n::tr("已撤回这次改动", "Undid this change").to_string() };
                toast(to, ToastKind::Success, &msg, cx);
            });
        }).detach();
    }

    /// What undoing the selected cloud version would undo: its round, or the change; none when
    /// there is nothing to undo (`undo_cloud` checks this before the window saves).
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn cloud_undo(&self, round: bool) -> Option<(fdl_core::history_ops::Undo, String, Option<(String, Option<String>)>)> {
        use fdl_core::history_ops as ops;
        let h = self.view.as_ref()?;
        let (past, at) = (h.past.as_ref()?, h.selected.as_deref().and_then(cloud_commit)?);
        h.cloud_from.as_ref()?;
        let commit = h.cloud.iter().find(|c| c.commit == at)?.commit.clone();
        let author = h.authors.get(&commit).cloned();
        let undo = match (round, author.as_ref().and_then(|a| a.1.clone())) {
            (true, Some(b)) => ops::Undo::Batch(b),
            (true, None) => return None,
            _ => ops::Undo::Change(past.commits.iter().position(|c| c.id == commit)?),
        };
        Some((undo, commit, author))
    }

    /// 仍然撤回: the blocked undo, selected again; `(round, …)` to undo with later edits dropped.
    pub(crate) fn take_blocked(&mut self) -> Option<bool> {
        let (round, commit) = self.view.as_mut().and_then(|h| h.blocked.take())?;
        if let Some(h) = self.view.as_mut() { h.selected = Some(format!("{CLOUD}{commit}")); h.error = None; }
        Some(round)
    }

    /// 展开 / 收起 a round's versions.
    pub(crate) fn flip_round(&mut self, round: &str) {
        if let Some(h) = self.view.as_mut() && !h.expanded.remove(round) { h.expanded.insert(round.to_string()); }
    }
}
