//! Settings › Sync › a synced folder's 镜像到 Git 仓库 (docs/design/history-and-sync.md §6.2, as
//! `quiet sync mirror`): its ⋯ opens a form under the folder's row (the repository's https address,
//! the branch, an access token kept in the keychain); saved, it pushes, and from then on a line under
//! the row says where to and when it last pushed, with 立即推送. A sync that moved the folder pushes it
//! again, at most once a minute; a push that failed waits for the next change or 重试. One way only:
//! nothing comes back from the repository. Desktop only (`cloud::desktop` keeps the mirrors).

use crate::cloud::Cloud;
use crate::design::{Button, ButtonSize, Spinner, color, geo};
use crate::design::Input;
use crate::l10n::tr;
use fdl_core::git_export::OtherHistory;
use fdl_core::git_push::{Diverged, Refused};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// At most one push a minute after syncs (GitHub asks for no more than 6 a minute).
const AFTER_SYNC_MS: u64 = 60_000;

#[derive(Default)]
pub struct Mirrors {
    pub(crate) form: Option<Form>,
    pub(crate) busy: HashSet<String>,
    /// Waiting out the minute before a push after a sync.
    pub(crate) waiting: HashSet<String>,
    /// The cloud commit each folder last tried to push from: a sync that didn't move it pushes nothing.
    tried: HashMap<String, String>,
    pub(crate) failed: HashMap<String, Failure>,
    /// Files left out of the last push (over GitHub's 100 MB).
    pub(crate) too_big: HashMap<String, usize>,
}
impl Global for Mirrors {}

pub(crate) struct Failure { pub(crate) text: String, pub(crate) force: bool }

pub(crate) struct Form {
    pub(crate) key: String,
    pub(crate) url: Entity<Input>,
    pub(crate) branch: Entity<Input>,
    pub(crate) token: Entity<Input>,
    pub(crate) existing: bool,
    pub(crate) error: Option<String>,
    pub(crate) _subs: Vec<Subscription>,
}

/// `https://github.com/a/b.git` as people read it: `github.com/a/b`.
pub(crate) fn short(url: &str) -> String { url.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches(".git").to_string() }

fn failure(e: &anyhow::Error) -> Failure {
    if e.downcast_ref::<Diverged>().is_some() {
        Failure { text: tr("远端分支上有不是从这里推的提交。可以换一个分支，或者覆盖它。", "The remote branch has commits that weren’t pushed from here. Use another branch, or overwrite it.").into(), force: true }
    } else if e.downcast_ref::<OtherHistory>().is_some() {
        Failure { text: tr("这个文件夹的历史和上次镜像的对不上了。可以换一个分支，或者覆盖远端分支重新推。", "This folder’s history no longer matches what was mirrored. Use another branch, or overwrite the remote branch and start over.").into(), force: true }
    } else if let Some(r) = e.downcast_ref::<Refused>() {
        Failure { text: match r {
            Refused::Login(_) => tr("仓库拒绝了这个令牌。检查令牌有没有过期、能不能写这个仓库。", "The repository refused the token. Check that it hasn’t expired and can write to this repository."),
            Refused::NotFound => tr("找不到这个仓库：地址不对，或者令牌看不到它。", "Repository not found: the address is wrong, or the token can’t see it."),
        }.into(), force: false }
    } else {
        Failure { text: crate::localized_format!("没推上去：{}", "Couldn’t push: {}", crate::l10n::diagnostic(&format!("{e:#}"))), force: false }
    }
}

/// Folder `key` synced (`cloud::desktop`): with a mirror and a commit not pushed from yet, push it,
/// a minute after the last push at the soonest.
pub fn synced(key: &str, cx: &mut App) {
    let Some(place) = Cloud::mirror_place(cx) else { return };
    let Some(m) = place.get(key) else { return };
    let head = Cloud::synced_commit(key, cx);
    let st = cx.default_global::<Mirrors>();
    if head.is_some() && st.tried.get(key) == head.as_ref() { return }
    if st.busy.contains(key) || !st.waiting.insert(key.to_string()) { return }
    let wait = (m.pushed_at + AFTER_SYNC_MS).saturating_sub(fdl_core::time::now_ms());
    let key = key.to_string();
    cx.spawn(async move |cx| {
        if wait > 0 { cx.background_executor().timer(Duration::from_millis(wait)).await; }
        cx.update(|cx| { cx.default_global::<Mirrors>().waiting.remove(&key); push(&key, false, cx) });
    }).detach();
}

/// Push folder `key`'s mirror now; the line under its row follows.
pub(crate) fn push(key: &str, force: bool, cx: &mut App) {
    let Some(root) = cx.global::<crate::shared_store::SharedStore>().shown_tops().into_iter().find(|t| t.0 == key).map(|t| t.2) else { return };
    let head = Cloud::synced_commit(key, cx);
    {
        let st = cx.default_global::<Mirrors>();
        if !st.busy.insert(key.to_string()) { return }
        if let Some(h) = head { st.tried.insert(key.to_string(), h); }
    }
    let task = Cloud::mirror_push(key, root, force, cx);
    let key = key.to_string();
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let r = task.await;
        cx.update(|cx| {
            let st = cx.default_global::<Mirrors>();
            st.busy.remove(&key);
            match r {
                Ok(r) => { st.failed.remove(&key); st.too_big.insert(key, r.too_big.len()); }
                Err(e) => { st.failed.insert(key, failure(&e)); }
            }
            cx.refresh_windows();
        });
    }).detach();
}

/// A mirror's line under its folder's row, drawn from this alone (the 组件库 panel shows each state).
pub struct Line {
    /// `github.com/a/b · main`
    pub place: String,
    pub busy: bool,
    /// When it last pushed (ms); 0: not yet.
    pub pushed_at: u64,
    /// Why the last push failed, and whether overwriting the remote branch would do.
    pub failed: Option<(String, bool)>,
    pub too_big: usize,
}

/// 立即推送 / 重试 (false) or 覆盖远端分支 (true).
pub type OnPush = std::rc::Rc<dyn Fn(bool, &mut Window, &mut App)>;

pub fn line(key: &str, l: &Line, on: OnPush) -> AnyElement {
    let g = geo();
    let text = if l.busy { crate::localized_format!("正在推送到 {}…", "Pushing to {}…", l.place) }
        else if l.pushed_at == 0 { crate::localized_format!("镜像到 {} · 还没推送", "Mirrored to {} · not pushed yet", l.place) }
        else { crate::localized_format!("镜像到 {} · {}推送", "Mirrored to {} · pushed {}", l.place, crate::cloud::ui::ago(l.pushed_at)) };
    let id = |s: &str| SharedString::from(format!("mirror-{s}-{key}"));
    let small = |s: &str| div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).child(crate::ui::ui_para(SharedString::from(s.to_string())));
    let act = |force: bool| { let on = on.clone(); move |_: &ClickEvent, window: &mut Window, cx: &mut App| on(force, window, cx) };
    div().w_full().px(px(g.item_px)).pb(px(g.item_py)).flex().flex_col().gap(px(6.))
        .child(div().w_full().flex().items_center().gap(px(8.))
            .when(l.busy, |d| d.child(Spinner::new(12.).id(id("spin"))))
            .child(div().flex_1().min_w_0().text_color(color::muted_foreground()).child(small(&text)))
            .when(!l.busy && l.failed.is_none(), |d| d.child(Button::outline(id("now")).sized(ButtonSize::Xs).label(tr("立即推送", "Push Now")).on_click(act(false)))))
        .when(l.too_big > 0, |d| d.child(div().text_color(color::muted_foreground()).child(small(&crate::localized_count!(l.too_big, "{} 个文件超过 100 MB，没有推送", "{} file over 100 MB was left out", "{} files over 100 MB were left out", l.too_big)))))
        .when_some(l.failed.clone().filter(|_| !l.busy), |d, (text, force)| d
            .child(div().text_color(color::destructive()).child(small(&text)))
            .child(div().flex().gap(px(8.))
                .child(Button::outline(id("retry")).sized(ButtonSize::Xs).label(tr("重试", "Try Again")).on_click(act(false)))
                .when(force, |d| d.child(Button::destructive(id("force")).sized(ButtonSize::Xs).label(tr("覆盖远端分支", "Overwrite Remote Branch")).on_click(act(true))))))
        .into_any_element()
}

/// A failure as the line says it (the 组件库 panel's samples).
pub fn sample_failure(diverged: bool) -> (String, bool) {
    let e: anyhow::Error = if diverged { Diverged { remote: "0".repeat(40) }.into() } else { Refused::Login(401).into() };
    let f = failure(&e);
    (f.text, f.force)
}
