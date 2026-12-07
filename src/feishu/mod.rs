//! Feishu (Lark) sync on the desktop (docs/design/feishu-sync.md §6.3, §7): one [`Feishu`]
//! global the interface reads ([`Feishu::view`]) and asks things of; the runtime behind it
//! (signing in, a sync thread per connected folder, file watching, Feishu's events) is
//! [`runtime`]. The engine, the client and the format are `fdl_core::remote::feishu`.
//!
//! The interface never talks to Feishu: it reads the view (redrawn when it changes) and calls
//! the actions below, which return at once and report through the view.
//!
//! `QUIET_FEISHU_FAKE=<dir>` runs everything against an in-memory Feishu (`fake::FakeFeishu`)
//! with a made-up wiki: connecting takes a moment and needs no code, syncs are real ones into
//! the library. Lines written to `<dir>/cmd` play someone editing on Feishu (`runtime::fake_cmds`),
//! for harness scripts. `QUIET_FEISHU_FAKE=<state>` without a folder (`connected`, `connecting`,
//! `attention`) only fills the view, for looking at the interface.

#[cfg(not(target_family = "wasm"))]
mod runtime;
pub mod ui;

use fdl_core::remote::feishu::state::{Reason, SyncState};
use fdl_core::remote::feishu::{Brand, Link};
use gpui::{App, Global};

/// Where a folder syncs on Feishu, as the add-sync dialog chose it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A wiki space (`node` empty: its top) or a node of it; `path`: how it reads (空间 / 节点).
    Wiki { space: String, node: String, path: String, url: String },
    /// A folder of My Space ("" = its top).
    Folder { token: String, path: String, url: String },
}

impl Target {
    pub fn path(&self) -> &str { match self { Target::Wiki { path, .. } | Target::Folder { path, .. } => path } }
}

/// Connecting under way: what the person is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connecting {
    /// The page to confirm on (also as a QR code); empty while it is being asked for.
    pub url: String,
    /// 1: making Quiet's app in the person's Feishu; 2: signing in to it; 0: their own app's page in the browser.
    pub step: u8,
}

/// One folder (or a folder's lone documents) syncing with Feishu.
#[derive(Clone, Debug, PartialEq)]
pub struct Conn {
    /// The top-level folder's key.
    pub key: String,
    pub name: String,
    /// Where on Feishu, as it reads (知识空间 / 节点); empty for lone documents.
    pub place: String,
    pub url: String,
    pub state: SyncState,
    pub paused: bool,
    pub conflicts: usize,
    /// Documents linked one by one (从飞书链接新建), when the folder isn't connected as a whole.
    pub docs: usize,
}

/// Everything the interface shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// Signed in as; None: not connected.
    pub account: Option<Link>,
    /// The account's picture as a local file.
    pub avatar: Option<String>,
    pub connecting: Option<Connecting>,
    /// Why the last connecting didn't go.
    pub error: Option<String>,
    /// The sign-in ran out (重新连接飞书); the account stays shown.
    pub expired: bool,
    /// Signed in, but allowed less than Quiet asks for now (a sign-in from an older version): 数据表 wait for 重新授权.
    pub rescope: bool,
    /// The next 连接飞书 goes to Lark (the international service).
    pub lark: bool,
    pub connections: Vec<Conn>,
    /// The runtime has read what was kept (the account) and can act.
    pub ready: bool,
}

impl View {
    pub fn conn(&self, key: &str) -> Option<&Conn> { self.connections.iter().find(|c| c.key == key) }
    /// What 「设备」 is on a conflict bar for Feishu's side.
    pub fn device_name() -> &'static str { crate::settings::tr("飞书", "Feishu") }
}

pub struct Feishu {
    view: View,
    /// Made up (`QUIET_FEISHU_FAKE=<state>`): actions only change the view.
    shown_only: bool,
}

impl Global for Feishu {}

pub fn init(cx: &mut App) {
    let fake = std::env::var("QUIET_FEISHU_FAKE").ok().filter(|s| !s.is_empty());
    let shown_only = fake.as_deref().is_some_and(|s| !s.contains('/'));
    let view = if shown_only { sample(fake.as_deref().unwrap_or_default()) } else { View::default() };
    cx.set_global(Feishu { view, shown_only });
    #[cfg(not(target_family = "wasm"))]
    if !shown_only { runtime::init(fake.map(std::path::PathBuf::from), cx) }
}

macro_rules! real {
    ($cx:expr, $body:expr) => {{
        #[cfg(not(target_family = "wasm"))]
        if $cx.has_global::<Feishu>() && !$cx.global::<Feishu>().shown_only { $body; }
    }};
}

impl Feishu {
    pub fn view(cx: &App) -> &View { static NONE: std::sync::OnceLock<View> = std::sync::OnceLock::new(); if cx.has_global::<Feishu>() { &cx.global::<Feishu>().view } else { NONE.get_or_init(View::default) } }
    pub fn available(cx: &App) -> bool { cx.has_global::<Feishu>() && !cfg!(target_family = "wasm") }

    pub(crate) fn set(cx: &mut App, view: View) {
        if cx.global::<Feishu>().view != view { cx.global_mut::<Feishu>().view = view; cx.refresh_windows(); }
    }
    fn edit(cx: &mut App, f: impl FnOnce(&mut View)) { let mut v = Self::view(cx).clone(); f(&mut v); Self::set(cx, v) }

    /// 连接飞书: Feishu makes Quiet's app in the person's own Feishu, then they sign in to it (route B).
    pub fn connect(cx: &mut App) {
        if cx.global::<Feishu>().shown_only { return Self::set(cx, sample("connected")) }
        real!(cx, runtime::connect(None, cx));
    }
    /// 使用自己的飞书应用 (route C): its id and secret, then signing in in the browser.
    pub fn connect_own(app_id: String, secret: String, cx: &mut App) { #[cfg(target_family = "wasm")] let _ = (app_id, secret, cx); #[cfg(not(target_family = "wasm"))] real!(cx, runtime::connect(Some((app_id, secret)), cx)); }
    pub fn cancel_connect(cx: &mut App) {
        if cx.global::<Feishu>().shown_only { return Self::edit(cx, |v| v.connecting = None) }
        real!(cx, runtime::cancel_connect(cx));
    }
    pub fn set_lark(lark: bool, cx: &mut App) { Self::edit(cx, |v| v.lark = lark); real!(cx, runtime::set_lark(lark, cx)); }
    /// 断开飞书: signed out here; every folder stops syncing, its files stay.
    pub fn disconnect(cx: &mut App) {
        if cx.global::<Feishu>().shown_only { return Self::set(cx, sample("")) }
        real!(cx, runtime::disconnect(cx));
    }
    /// 添加同步: top-level folder `key` syncs with `target` from now on (a first sync at once).
    pub fn add_sync(key: &str, target: Target, cx: &mut App) { #[cfg(target_family = "wasm")] let _ = (key, target, cx); #[cfg(not(target_family = "wasm"))] real!(cx, runtime::add_sync(key, target, cx)); }
    /// Stops a folder's sync (its files and Feishu's documents stay).
    pub fn unlink(key: &str, cx: &mut App) { real!(cx, runtime::unlink(key, cx)); let _ = key; }
    pub fn sync_now(key: Option<&str>, cx: &mut App) { real!(cx, runtime::sync_now(key, cx)); let _ = key; }
    pub fn pause(key: &str, paused: bool, cx: &mut App) {
        if cx.global::<Feishu>().shown_only { let k = key.to_string(); return Self::edit(cx, |v| if let Some(c) = v.connections.iter_mut().find(|c| c.key == k) { c.paused = paused }) }
        real!(cx, runtime::pause(key, paused, cx));
    }
    /// 从飞书链接新建: what the pasted link points at (its link to keep, its title), asked of Feishu.
    pub fn resolve_link(url: &str, cx: &mut App) -> gpui::Task<Result<(fdl_core::remote::feishu::state::PageLink, String), String>> {
        #[cfg(not(target_family = "wasm"))]
        if !cx.global::<Feishu>().shown_only { return runtime::resolve_link(url, cx) }
        let _ = (url, cx);
        gpui::Task::ready(Err(crate::settings::tr("还没有连接飞书", "Feishu isn’t connected").to_string()))
    }
    /// A document was linked here (从飞书链接新建): its folder gets a worker, and it comes down now.
    pub fn linked(cx: &mut App) { real!(cx, runtime::linked(cx)); }
    /// 立即同步 for one document.
    pub fn sync_doc(top: &str, id: &str, cx: &mut App) { real!(cx, runtime::sync_doc(top, id, cx)); let _ = (top, id); }
    /// A pick on a conflict bar from Feishu: the held blocks go up now.
    pub fn resolved(top: &str, path: &str, cx: &mut App) { real!(cx, runtime::resolved(top, path, cx)); let _ = (top, path); }

    /// Wiki spaces, for the add-sync dialog.
    pub fn spaces(cx: &mut App) -> gpui::Task<Result<Vec<(String, String)>, String>> {
        #[cfg(not(target_family = "wasm"))]
        if !cx.global::<Feishu>().shown_only { return runtime::spaces(cx) }
        gpui::Task::ready(Ok(vec![("s".into(), crate::settings::tr("产品知识库", "Product wiki").into())]))
    }
    /// The children of a node (or a folder), for the dialog's tree: (token, title, has children, url).
    pub fn children(target: &Target, cx: &mut App) -> gpui::Task<Result<Vec<ui::Node>, String>> {
        #[cfg(not(target_family = "wasm"))]
        if !cx.global::<Feishu>().shown_only { return runtime::children(target.clone(), cx) }
        let _ = target;
        gpui::Task::ready(Ok(vec![]))
    }
    /// How many documents are under `target`, for the dialog's preview.
    pub fn count(target: &Target, cx: &mut App) -> gpui::Task<Result<usize, String>> {
        #[cfg(not(target_family = "wasm"))]
        if !cx.global::<Feishu>().shown_only { return runtime::count(target.clone(), cx) }
        let _ = target;
        gpui::Task::ready(Ok(12))
    }
}

/// Made-up views for the 组件库 panel and `QUIET_FEISHU_FAKE=<state>`.
pub fn sample(state: &str) -> View {
    let now = fdl_core::remote::cloud::now();
    let account = Some(Link { brand: Brand::Feishu, tenant: String::new(), user_open_id: "ou_fake".into(), user_name: "韩梅梅".into(), app: fdl_core::remote::feishu::AppSource::Registered { app_id: "cli_fake".into() } });
    let conn = |key: &str, name: &str, place: &str, state: SyncState| Conn { key: key.into(), name: name.into(), place: place.into(), url: "https://example.feishu.cn/wiki/x".into(), state, paused: false, conflicts: 0, docs: 0 };
    match state {
        "connecting" => View { connecting: Some(Connecting { url: "https://open.feishu.cn/page/cli?user_code=ABCD-EFGH".into(), step: 1 }), ready: true, ..Default::default() },
        "connected" => View { account, ready: true, connections: vec![
            conn("k1", "Quiet.md", "产品知识库", SyncState::Synced { at: now - 120_000 }),
            Conn { ..conn("k2", "Notes", "产品知识库 / 周报", SyncState::Syncing { done: 12, total: 80, wait: None }) },
        ], ..Default::default() },
        "attention" => View { account, ready: true, expired: true, connections: vec![
            conn("k1", "Quiet.md", "产品知识库", SyncState::Attention(Reason::SignIn)),
            conn("k2", "Notes", "我的空间 / 笔记", SyncState::Attention(Reason::ReadOnly)),
            conn("k3", "Archive", "产品知识库 / 归档", SyncState::Offline),
        ], ..Default::default() },
        _ => View { ready: true, ..Default::default() },
    }
}
