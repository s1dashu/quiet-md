//! The runtime behind [`super::Feishu`] (feishu-sync.md §6.3): the account and connecting,
//! a thread per connected top-level folder that decides when to sync and runs the engine
//! (never on the main thread), a file watcher per folder, Feishu's event feed, and a pump on
//! the main thread that turns what the threads report into the [`View`].
//!
//! When a folder syncs: 5 s after its files stop changing; when Feishu's feed says a document
//! changed; a document opened is looked at at once; every 60 s while a window is in front, every
//! 10 minutes otherwise; at start, on waking and after reconnecting; again after a failure,
//! backing off. Before each round the windows save what they hold.
//!
//! What stays where: the account (who, which app) in the Feishu home shared with the CLI
//! (`remote::feishu::local::Home`: `account.json`, secrets in the keychain or, for scripted runs and
//! `QUIET_CLOUD_HOME`, a file beside it); a sync holds the CLI's lock for the same connection; which
//! folder syncs with which node in the folder's own metadata (`store::feishu_connection`), so it
//! follows the folder to other devices; each device's bases in the library's `.quiet/local/`.

use super::{Conn, Connecting, Feishu, Target, View};
use fdl_core::feishu_pages::StorePages;
use fdl_core::remote::cloud::conflict;
use fdl_core::remote::feishu::api::{Api, Clock, Limiter, SystemClock};
use fdl_core::remote::feishu::auth::{self, App as FApp, MemorySecrets, Secrets, Session};
use fdl_core::remote::feishu::engine::{self, Assets, DocOptions, FolderAssets, LocalDoc, Page, Pages, TreeOptions};
use fdl_core::remote::feishu::fake::FakeFeishu;
use fdl_core::remote::feishu::local;
use fdl_core::remote::feishu::state::{Connection, PageLink, Reason, SavedParent, StateDir, SyncState};
use fdl_core::remote::feishu::{AppSource, Brand, Error, FeishuDoc, FeishuMedia, FeishuTree, Link, NodeKind, Parent, Result};
use fdl_core::remote::Http;
use fdl_core::store::Store;
use gpui::{App, AppContext as _, Global, Task};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// After the last change (§6.3: the same pause as cloud sync's, a little longer).
const QUIET: Duration = Duration::from_secs(5);
const MOST: Duration = Duration::from_secs(30);
const FRONT: Duration = Duration::from_secs(60);
const BACK: Duration = Duration::from_secs(600);
/// A pump tick this much later than the last: the computer slept.
const WOKE: Duration = Duration::from_secs(30);

pub fn log(s: &str) { crate::logging::write(s) }
fn background(name: &str, f: impl FnOnce() + Send + 'static) { let _ = std::thread::Builder::new().name(name.into()).spawn(f); }

// ------------------------------------------------------------ the client

/// Feishu as the threads use it: the real one over its API, or the in-memory one.
#[derive(Clone)]
pub struct Client {
    pub doc: Arc<dyn FeishuDoc + Send + Sync>,
    pub tree: Arc<dyn FeishuTree + Send + Sync>,
    pub media: Arc<dyn FeishuMedia + Send + Sync>,
    /// Whiteboards and bases (the real one only: the fake leaves 画板 and 数据表 as they are).
    extras: Option<Arc<fdl_core::remote::feishu::local::Extras>>,
    kind: Kind,
}

#[derive(Clone)]
enum Kind { Real { tree: Arc<fdl_core::remote::feishu::tree::Tree> }, Fake(Arc<FakeFeishu>) }

impl Client {
    fn real(brand: Brand, user: &str, http: Arc<dyn Http + Send + Sync>, session: Arc<Session>, limiter: Arc<Limiter>, clock: Arc<dyn Clock>) -> Client {
        let api = Arc::new(Api::new(brand, http, session, limiter, clock));
        let tree = Arc::new(fdl_core::remote::feishu::tree::Tree::new(api.clone()));
        Client { doc: Arc::new(fdl_core::remote::feishu::doc::DocsAi::new(api.clone())), tree: tree.clone(), media: Arc::new(fdl_core::remote::feishu::media::Media::new(api.clone())), extras: Some(Arc::new(fdl_core::remote::feishu::local::Extras::new(api, user))), kind: Kind::Real { tree } }
    }
    fn fake(f: Arc<FakeFeishu>) -> Client { Client { doc: f.clone(), tree: f.clone(), media: f.clone(), extras: None, kind: Kind::Fake(f) } }

    fn spaces(&self) -> Result<Vec<(String, String)>> {
        match &self.kind {
            Kind::Real { tree } => Ok(tree.spaces()?.into_iter().map(|s| (s.id, s.name)).collect()),
            Kind::Fake(_) => Ok(vec![(FAKE_SPACE.into(), crate::settings::tr("产品知识库", "Product wiki").into())]),
        }
    }

    /// A pasted link's document: (node token or "", document id, title, url).
    fn resolve(&self, url: &str) -> Result<(String, String, String, String)> {
        let path = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
        let mut parts = path.rsplit('/');
        let token = parts.next().unwrap_or_default().to_string();
        let kind = parts.next().unwrap_or_default();
        if token.is_empty() { return Err(Error::Other("not a Feishu link".into())) }
        match (&self.kind, kind) {
            (Kind::Real { tree }, "wiki") => { let (_, n) = tree.wiki_node(&token)?; if n.kind != NodeKind::Docx { return Err(Error::Other("not a document".into())) } Ok((n.token, n.obj, n.title, n.url)) }
            (Kind::Real { .. }, "docx") => Ok((String::new(), token, String::new(), url.into())),
            (Kind::Fake(f), _) => {
                let n = f.all_nodes(&fake_root()).into_iter().find(|n| n.token == token || n.obj == token).ok_or_else(|| Error::NotFound(token.clone()))?;
                Ok((n.token, n.obj, n.title, n.url))
            }
            _ => Err(Error::Other("not a Feishu document link".into())),
        }
    }
}

/// `go` with Feishu's whiteboards and bases when the client has them; `dir` the round's state.
fn rich<T>(c: &Client, root: &Path, dir: &StateDir, go: impl FnOnce(Option<engine::BoardSync<'_>>, Option<engine::TableSync<'_>>) -> T) -> T {
    match &c.extras { Some(x) => x.with(root, dir, |b, t| go(Some(b), Some(t))), None => go(None, None) }
}

const FAKE_SPACE: &str = "s";
fn fake_root() -> Parent { Parent::Wiki { space: FAKE_SPACE.into(), node: String::new() } }

/// The made-up wiki a fake run starts with.
fn seed(f: &FakeFeishu) {
    let root = fake_root();
    let mk = |parent: &str, title: &str, ps: &[&str]| {
        let n = FeishuTree::create(f, &root, parent, title).unwrap();
        if let Some(t) = f.tagged(&n.obj) && !ps.is_empty() {
            let _ = f.other(&n.obj, &[fdl_core::remote::feishu::Op::Insert { at: fdl_core::remote::feishu::Anchor::Start(t.doc_id), xml: ps.iter().map(|p| format!("<p>{p}</p>")).collect() }]);
        }
        n
    };
    let plan = mk("", "产品规划", &["今年的三件事：同步、协作、移动端。", "每月一次回顾。"]);
    mk(&plan.token, "季度目标", &["Q1：飞书同步上线。"]);
    mk("", "会议纪要", &["周一例会：讨论发版节奏。"]);
    f.add_other(&root, "", "预算表", NodeKind::Sheet);
}

// ------------------------------------------------------------ what is kept

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    link: Option<Link>,
    #[serde(default)]
    lark: bool,
    /// How each connected folder's place reads (知识空间 / 节点), by key.
    #[serde(default)]
    places: BTreeMap<String, String>,
    /// Folders whose loss list was seen.
    #[serde(default)]
    seen_losses: BTreeSet<String>,
    /// The losses still to show, by key.
    #[serde(default)]
    losses: BTreeMap<String, Vec<String>>,
}

struct Rt {
    dir: PathBuf,
    home: local::Home,
    http: Arc<dyn Http + Send + Sync>,
    secrets: Arc<dyn Secrets>,
    clock: Arc<dyn Clock>,
    limiter: Arc<Limiter>,
    fake: Option<(Arc<FakeFeishu>, PathBuf)>,
    saved: Saved,
    client: Option<Client>,
    connecting: Option<(Arc<AtomicBool>, Connecting)>,
    error: Option<String>,
    expired: bool,
    ready: bool,
    workers: HashMap<String, Worker>,
    states: HashMap<String, SyncState>,
    conflicts: HashMap<String, usize>,
    /// Lone linked documents per folder, as last counted.
    docs: HashMap<String, usize>,
    events: Sender<Ev>,
    front: Arc<AtomicBool>,
    feed: Option<Arc<AtomicBool>>,
    /// The document last seen in front, by (top, id).
    opened: Option<(String, String)>,
}

impl Global for Rt {}

fn the(cx: &mut App) -> Option<&mut Rt> { if cx.has_global::<Rt>() { Some(cx.global_mut::<Rt>()) } else { None } }

impl Rt {
    fn save(&self) {
        // merged into what is there: the CLI keeps its own keys in the same file
        let p = self.dir.join("account.json");
        let _ = std::fs::create_dir_all(&self.dir);
        let mut m: serde_json::Map<String, serde_json::Value> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if let Ok(serde_json::Value::Object(mine)) = serde_json::to_value(&self.saved) { m.extend(mine) }
        if self.saved.link.is_none() { m.remove("link"); }
        let tmp = p.with_extension("part");
        if let Err(e) = std::fs::write(&tmp, serde_json::to_vec_pretty(&m).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, &p)) { log(&format!("feishu: {}: {e}", p.display())) }
    }
}

/// What the threads tell the main thread.
enum Ev {
    Shown(Connecting),
    Connected(std::result::Result<(Link, Client), String>),
    State(String, SyncState),
    Conflicts(String, usize),
    Losses(String, Vec<String>),
    Docs(String, usize),
    Expired,
    /// Something changed on Feishu: every folder looks.
    Remote,
    Flush(Sender<()>),
}

// ------------------------------------------------------------ start, and the pump

pub fn init(fake: Option<PathBuf>, cx: &mut App) {
    let (tx, rx) = channel();
    let home = match &fake { Some(f) => local::Home::at(&f.join("data")), None => local::Home::new() };
    let dir = home.dir.clone();
    let secrets: Arc<dyn Secrets> = if fake.is_some() { Arc::new(MemorySecrets::default()) } else { home.secrets() };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::default());
    let saved: Saved = std::fs::read(dir.join("account.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let fake = fake.map(|d| { let f = Arc::new(FakeFeishu::new()); seed(&f); (f, d) });
    let rt = Rt {
        dir, home, http: fdl_core::remote::cloud::local::http_for("https://open.feishu.cn", None), secrets, limiter: Limiter::new(clock.clone()), clock, fake, saved, client: None,
        connecting: None, error: None, expired: false, ready: false, workers: HashMap::new(), states: HashMap::new(), conflicts: HashMap::new(), docs: HashMap::new(),
        events: tx, front: Arc::new(AtomicBool::new(true)), feed: None, opened: None,
    };
    cx.set_global(rt);
    resume(cx);
    cx.spawn(async move |cx| {
        let mut last = Instant::now();
        let mut ticks = 0u32;
        loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let woke = last.elapsed() > WOKE;
            last = Instant::now();
            ticks = ticks.wrapping_add(1);
            let evs: Vec<Ev> = rx.try_iter().collect();
            cx.update(|cx| {
                for e in evs { apply(e, cx) }
                if woke { sync_now(None, cx) }
                look_at_windows(cx);
                fake_cmds(cx);
                if ticks.is_multiple_of(8) { reconcile(cx) }
                rebuild(cx);
            });
        }
    }).detach();
    cx.on_app_quit(|cx| { if let Some(rt) = the(cx) { rt.workers.clear(); if let Some(f) = rt.feed.take() { f.store(true, Ordering::SeqCst) } } async {} }).detach();
}

/// The account kept from before, signed in again off the main thread.
fn resume(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    if let Some((f, _)) = &rt.fake {
        if rt.saved.link.is_some() { rt.client = Some(Client::fake(f.clone())) }
        rt.ready = true;
        return
    }
    let Some(link) = rt.saved.link.clone() else { rt.ready = true; return };
    let (http, clock, secrets, limiter, tx) = (rt.http.clone(), rt.clock.clone(), rt.secrets.clone(), rt.limiter.clone(), rt.events.clone());
    background("feishu-resume", move || {
        let r = match Session::resume(http.clone(), clock.clone(), secrets, link.clone()) {
            Ok(Some(s)) => Ok((link.clone(), Client::real(link.brand, &link.user_open_id, http, Arc::new(s), limiter, clock))),
            Ok(None) => Err("expired".to_string()),
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(Ev::Connected(r.map_err(|_| "expired".to_string())));
    });
}

fn apply(e: Ev, cx: &mut App) {
    if let Ev::Flush(ack) = e {
        for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
            let _ = h.update(cx, |w, _, cx| if !w.store.file_task_busy() && !w.tree_writes_pending() { w.flush(cx); });
        }
        let _ = ack.send(());
        return
    }
    let Some(rt) = the(cx) else { return };
    match e {
        Ev::Shown(c) => if let Some((_, s)) = &mut rt.connecting { *s = c },
        Ev::Connected(Ok((link, client))) => {
            let fresh = rt.saved.link.as_ref() != Some(&link) || rt.connecting.is_some();
            rt.connecting = None;
            rt.error = None;
            rt.expired = false;
            rt.ready = true;
            rt.saved.link = Some(link);
            rt.client = Some(client);
            rt.save();
            start_feed(rt);
            reconcile(cx);
            if fresh { sync_now(None, cx) }
        }
        Ev::Connected(Err(m)) => {
            rt.ready = true;
            let had = rt.connecting.take().is_some();
            if m == "expired" && rt.saved.link.is_some() { rt.expired = true }
            else if m != "cancelled" && had { rt.error = Some(m) }
        }
        Ev::State(k, s) => { rt.states.insert(k, s); }
        Ev::Conflicts(k, n) => { rt.conflicts.insert(k, n); }
        Ev::Docs(k, n) => { rt.docs.insert(k, n); }
        Ev::Losses(k, l) => if !rt.saved.seen_losses.contains(&k) && !l.is_empty() { rt.saved.losses.insert(k, l); rt.save() },
        Ev::Expired => { rt.expired = true; for w in rt.workers.values() { w.blocked.store(true, Ordering::SeqCst) } }
        Ev::Remote => for w in rt.workers.values() { let _ = w.tx.send(Cmd::Pull); },
        Ev::Flush(_) => {}
    }
}

/// The view from the runtime, the folders and their metadata.
fn rebuild(cx: &mut App) {
    let tops = cx.global::<crate::shared_store::SharedStore>().shown_tops();
    let Some(rt) = the(cx) else { return };
    let mut connections = vec![];
    for (key, name, _path, _) in &tops {
        let Some(w) = rt.workers.get(key) else { continue };
        let state = if rt.expired { SyncState::Attention(Reason::SignIn) } else { rt.states.get(key).cloned().unwrap_or(SyncState::Syncing { done: 0, total: 0, wait: None }) };
        connections.push(Conn {
            key: key.clone(), name: name.clone(), place: rt.saved.places.get(key).cloned().unwrap_or_default(), url: w.url.clone(), state,
            paused: w.paused.load(Ordering::SeqCst), conflicts: rt.conflicts.get(key).copied().unwrap_or(0), losses: rt.saved.losses.get(key).cloned().unwrap_or_default(),
            docs: if w.whole { 0 } else { rt.docs.get(key).copied().unwrap_or(0) },
        });
    }
    let view = View {
        account: rt.saved.link.clone().filter(|_| rt.client.is_some() || rt.expired), avatar: None, connecting: rt.connecting.as_ref().map(|c| c.1.clone()),
        error: rt.error.clone(), expired: rt.expired, lark: rt.saved.lark, connections, ready: rt.ready,
    };
    Feishu::set(cx, view);
}

/// The document in front of each window: one opened is looked at now; whether a window is in front.
fn look_at_windows(cx: &mut App) {
    let mut front = false;
    let mut current = None;
    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
        let _ = h.update(cx, |w, window, _| {
            front |= window.is_window_active();
            if current.is_none() && let Some(id) = w.current.clone() && let Some(top) = w.store.top_of(&id) { current = Some((top, id)) }
        });
    }
    let Some(rt) = the(cx) else { return };
    rt.front.store(front, Ordering::Relaxed);
    if current != rt.opened {
        rt.opened = current.clone();
        if let Some((top, id)) = current { opened(&top, &id, cx) }
    }
}

/// A worker for each top-level folder connected (or holding documents linked one by one); none for the rest.
fn reconcile(cx: &mut App) {
    let tops = cx.global::<crate::shared_store::SharedStore>().top_keys_dirs();
    let Some(rt) = the(cx) else { return };
    let Some(client) = rt.client.clone() else { rt.workers.clear(); return };
    let me = rt.saved.link.as_ref().map(|l| l.user_open_id.clone()).unwrap_or_default();
    rt.workers.retain(|k, _| tops.iter().any(|(t, _)| t == k));
    for (key, dir) in tops {
        if rt.workers.contains_key(&key) { continue }
        let conn = fdl_core::store::feishu_connection(&dir);
        // A folder another account connected stays with that account.
        if conn.as_ref().is_some_and(|c| !c.user_open_id.is_empty() && !me.is_empty() && c.user_open_id != me) { continue }
        let linked = conn.is_none() && has_links(&dir);
        if conn.is_none() && !linked { continue }
        let ctx = Ctx { key: key.clone(), dir, home: rt.home.clone(), client: client.clone(), events: rt.events.clone(), front: rt.front.clone() };
        rt.workers.insert(key, Worker::start(ctx, conn));
    }
}

/// Any document here linked to Feishu on its own (cheap: the metadata only).
fn has_links(dir: &Path) -> bool {
    let p = dir.join(fdl_core::store::INTERNAL).join("meta");
    fn walk(p: &Path, n: &mut usize) -> bool {
        let Ok(rd) = std::fs::read_dir(p) else { return false };
        for e in rd.flatten() {
            *n += 1;
            if *n > 4000 { return false }
            let path = e.path();
            if path.is_dir() { if walk(&path, n) { return true } } else if std::fs::read(&path).is_ok_and(|b| b.windows(9).any(|w| w == b"\"feishu\":")) { return true }
        }
        false
    }
    walk(&p, &mut 0)
}

// ------------------------------------------------------------ connecting

pub fn set_lark(lark: bool, cx: &mut App) { if let Some(rt) = the(cx) { rt.saved.lark = lark; rt.save() } }

/// Route B (no app given): Feishu registers Quiet's app in the person's Feishu (a page they
/// confirm on), then they sign in to it; an app kept from before skips the first step. Route C:
/// their own app, signed in through the browser.
pub fn connect(own: Option<(String, String)>, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    if let Some((c, _)) = rt.connecting.take() { c.store(true, Ordering::SeqCst) }
    let cancel = Arc::new(AtomicBool::new(false));
    rt.error = None;
    rt.connecting = Some((cancel.clone(), Connecting { url: String::new(), step: if own.is_some() { 0 } else { 1 } }));
    let tx = rt.events.clone();
    if let Some((f, _)) = &rt.fake {
        let f = f.clone();
        background("feishu-connect", move || {
            let _ = tx.send(Ev::Shown(Connecting { url: "https://open.feishu.cn/page/cli?user_code=FAKE-CODE".into(), step: 1 }));
            for _ in 0..12 { if cancel.load(Ordering::SeqCst) { let _ = tx.send(Ev::Connected(Err("cancelled".into()))); return } std::thread::sleep(Duration::from_millis(100)) }
            let link = Link { brand: Brand::Feishu, tenant: String::new(), user_open_id: "ou_fake".into(), user_name: "韩梅梅".into(), app: AppSource::Registered { app_id: "cli_fake".into() } };
            let _ = tx.send(Ev::Connected(Ok((link, Client::fake(f)))));
        });
        return
    }
    let brand = if rt.saved.lark { Brand::Lark } else { Brand::Feishu };
    let (http, clock, secrets, limiter) = (rt.http.clone(), rt.clock.clone(), rt.secrets.clone(), rt.limiter.clone());
    let kept = rt.saved.link.as_ref().and_then(|l| match &l.app { AppSource::Registered { app_id } if l.brand == brand => auth::kept_app(&*secrets, brand, app_id), _ => None });
    let opener = tx.clone();
    background("feishu-connect", move || {
        let stop = || cancel.load(Ordering::SeqCst);
        let r = (|| -> Result<(Link, Client)> {
            let (app, source, grant) = match own {
                Some((id, secret)) => {
                    let app = FApp { brand, id: id.trim().into(), secret: secret.trim().into() };
                    let b = auth::Browser::begin(&app, auth::SCOPES, auth::PORT)?;
                    let _ = opener.send(Ev::Shown(Connecting { url: b.url.clone(), step: 0 }));
                    let grant = b.wait(&*http, &*clock, &stop)?;
                    auth::keep_app(&*secrets, &app)?;
                    let source = AppSource::Custom { app_id: app.id.clone() };
                    (app, source, grant)
                }
                None => {
                    let app = match kept {
                        Some(a) => a,
                        None => {
                            let mut reg = auth::Registration::begin(&*http, brand)?;
                            let _ = opener.send(Ev::Shown(Connecting { url: reg.shown.url.clone(), step: 1 }));
                            let exp = reg.shown.expires_in;
                            let done = auth::wait(&*clock, exp, &stop, || { let i = reg.interval; reg.poll(&*http).map(|p| (p, i)) })?;
                            auth::keep_app(&*secrets, &done.app)?;
                            done.app
                        }
                    };
                    let mut flow = auth::DeviceFlow::begin(&*http, &app, auth::SCOPES)?;
                    let _ = opener.send(Ev::Shown(Connecting { url: flow.shown.url.clone(), step: 2 }));
                    let exp = flow.shown.expires_in;
                    let grant = auth::wait(&*clock, exp, &stop, || { let i = flow.interval; let now = clock.unix(); flow.poll(&*http, now).map(|p| (p, i)) })?;
                    let source = AppSource::Registered { app_id: app.id.clone() };
                    (app, source, grant)
                }
            };
            let user = auth::user_info(&*http, app.brand, &grant.access)?;
            let link = Link { brand: app.brand, tenant: user.tenant, user_open_id: user.open_id, user_name: user.name, app: source };
            let session = Session::start(http.clone(), clock.clone(), secrets, link.clone(), auth::Refresher::App(app), grant)?;
            Ok((link.clone(), Client::real(link.brand, &link.user_open_id, http, Arc::new(session), limiter, clock)))
        })();
        let _ = tx.send(Ev::Connected(r.map_err(|e| if stop() { "cancelled".into() } else { e.to_string() })));
    });
    // The page opens by itself once it's known (`connecting_url`); the dialog shows it as a code too.
}

pub fn cancel_connect(cx: &mut App) { if let Some(rt) = the(cx) && let Some((c, _)) = rt.connecting.take() { c.store(true, Ordering::SeqCst) } }

/// 断开飞书: the sign-in forgotten here (the app's secret stays, so connecting again is one step);
/// every folder stops syncing, its files and its link to Feishu stay.
pub fn disconnect(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    rt.workers.clear();
    if let Some(f) = rt.feed.take() { f.store(true, Ordering::SeqCst) }
    if let Some(link) = rt.saved.link.take() { rt.secrets.delete(&auth::grant_key(&link)) }
    rt.client = None;
    rt.expired = false;
    rt.states.clear();
    rt.save();
}

/// Feishu's event feed (route B/C apps: a long connection of the app's own): a document changed → every folder looks.
fn start_feed(rt: &mut Rt) {
    if rt.fake.is_some() || rt.feed.is_some() { return }
    let Some(link) = &rt.saved.link else { return };
    let (AppSource::Registered { app_id } | AppSource::Custom { app_id }) = &link.app else { return };
    let Some(app) = auth::kept_app(&*rt.secrets, link.brand, app_id) else { return };
    let stop = Arc::new(AtomicBool::new(false));
    rt.feed = Some(stop.clone());
    let tx = rt.events.clone();
    local::listen(rt.http.clone(), app, stop, move |_| { let _ = tx.send(Ev::Remote); });
}

// ------------------------------------------------------------ folders

fn top_dir(key: &str, cx: &App) -> Option<PathBuf> { cx.global::<crate::shared_store::SharedStore>().top_keys_dirs().into_iter().find(|(k, _)| k == key).map(|(_, d)| d) }

pub fn add_sync(key: &str, target: Target, cx: &mut App) {
    let Some(dir) = top_dir(key, cx) else { return };
    let Some(rt) = the(cx) else { return };
    let Some(link) = rt.saved.link.clone() else { return };
    let (root, url) = match &target {
        Target::Wiki { space, node, url, .. } => (SavedParent::Wiki { space: space.clone(), node: node.clone() }, url.clone()),
        Target::Folder { token, url, .. } => (SavedParent::Folder { token: token.clone() }, url.clone()),
    };
    let c = Connection { brand: link.brand, root: Some(root), url, delete_on_feishu: false, user_open_id: link.user_open_id.clone() };
    if let Err(e) = fdl_core::store::save_feishu_connection(&dir, Some(&c)) { log(&format!("feishu: connecting {}: {e:#}", dir.display())); return }
    rt.saved.places.insert(key.into(), target.path().to_string());
    rt.saved.seen_losses.remove(key);
    rt.save();
    rt.workers.remove(key);
    rt.states.insert(key.into(), SyncState::Syncing { done: 0, total: 0, wait: None });
    // What Feishu can't hold, listed once (§7 损失提示).
    let (k, d, tx) = (key.to_string(), dir.clone(), rt.events.clone());
    background("feishu-losses", move || { let (_, _, l) = local_losses(&d); let _ = tx.send(Ev::Losses(k, l.into_iter().map(|(t, n)| crate::localized_format!("{}（{}）", "{} ({})", t, n)).collect())); });
    reconcile(cx);
}

pub fn unlink(key: &str, cx: &mut App) {
    let dir = top_dir(key, cx);
    let Some(rt) = the(cx) else { return };
    rt.workers.remove(key);
    rt.states.remove(key);
    rt.saved.places.remove(key);
    rt.saved.losses.remove(key);
    rt.save();
    if let Some(dir) = dir {
        if let Err(e) = fdl_core::store::save_feishu_connection(&dir, None) { log(&format!("feishu: {e:#}")) }
        let me = fdl_core::store::device().id;
        let _ = StateDir::new(&dir, &me, key).forget();
    }
}

pub fn sync_now(key: Option<&str>, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    for (k, w) in &rt.workers { if key.is_none_or(|x| x == k) { w.blocked.store(false, Ordering::SeqCst); let _ = w.tx.send(Cmd::Now); } }
}

pub fn pause(key: &str, paused: bool, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    if let Some(w) = rt.workers.get(key) { w.paused.store(paused, Ordering::SeqCst); if !paused { let _ = w.tx.send(Cmd::Now); } }
}

pub fn dismiss_losses(key: &str, cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    rt.saved.losses.remove(key);
    rt.saved.seen_losses.insert(key.into());
    rt.save();
}

pub fn opened(top: &str, id: &str, cx: &mut App) { if let Some(rt) = the(cx) && let Some(w) = rt.workers.get(top) { let _ = w.tx.send(Cmd::Doc(id.into())); } }
pub fn sync_doc(top: &str, id: &str, cx: &mut App) { opened(top, id, cx) }
pub fn resolved(top: &str, path: &str, cx: &mut App) { if let Some(rt) = the(cx) && let Some(w) = rt.workers.get(top) { let _ = w.tx.send(Cmd::Resolved(path.into())); } }

fn client(cx: &mut App) -> std::result::Result<Client, String> { the(cx).and_then(|rt| rt.client.clone()).ok_or_else(|| crate::settings::tr("还没有连接飞书", "Feishu isn’t connected").to_string()) }

pub fn spaces(cx: &mut App) -> Task<std::result::Result<Vec<(String, String)>, String>> {
    let c = match client(cx) { Ok(c) => c, Err(e) => return Task::ready(Err(e)) };
    cx.background_spawn(async move { c.spaces().map_err(|e| super::ui::error_text(&e)) })
}

fn parent_of(t: &Target) -> (Parent, String) {
    match t {
        Target::Wiki { space, node, .. } => (Parent::Wiki { space: space.clone(), node: String::new() }, node.clone()),
        Target::Folder { token, .. } => (Parent::Folder(token.clone()), String::new()),
    }
}

pub fn children(t: Target, cx: &mut App) -> Task<std::result::Result<Vec<super::ui::Node>, String>> {
    let c = match client(cx) { Ok(c) => c, Err(e) => return Task::ready(Err(e)) };
    cx.background_spawn(async move {
        let (root, parent) = parent_of(&t);
        let nodes = c.tree.children(&root, &parent).map_err(|e| super::ui::error_text(&e))?;
        Ok(nodes.into_iter().filter(|n| matches!(n.kind, NodeKind::Docx | NodeKind::Folder) || n.has_child).map(|n| super::ui::Node { token: n.token, title: n.title, has_child: n.has_child || n.kind == NodeKind::Folder, url: n.url, folder: n.kind == NodeKind::Folder }).collect())
    })
}

pub fn count(t: Target, cx: &mut App) -> Task<std::result::Result<usize, String>> {
    let c = match client(cx) { Ok(c) => c, Err(e) => return Task::ready(Err(e)) };
    cx.background_spawn(async move {
        let (root, top) = parent_of(&t);
        let mut n = 0;
        let mut queue = vec![top];
        while let Some(p) = queue.pop() {
            for k in c.tree.children(&root, &p).map_err(|e| super::ui::error_text(&e))? {
                if k.kind == NodeKind::Docx { n += 1 }
                if k.has_child || k.kind == NodeKind::Folder { queue.push(k.token) }
                if n > 5000 { return Ok(n) }
            }
        }
        Ok(n)
    })
}

/// 从飞书链接新建: the pasted link's document, as a link to keep and its title.
pub fn resolve_link(url: &str, cx: &mut App) -> Task<std::result::Result<(PageLink, String), String>> {
    let c = match client(cx) { Ok(c) => c, Err(e) => return Task::ready(Err(e)) };
    let url = url.trim().to_string();
    cx.background_spawn(async move {
        let (node, obj, title, url) = c.resolve(&url).map_err(|e| super::ui::error_text(&e))?;
        Ok((PageLink { node, obj, url }, title))
    })
}

pub fn linked(cx: &mut App) { reconcile(cx); sync_now(None, cx) }

/// What Feishu can't hold of the folder's documents: how many documents, and each kind of loss with how many have it.
pub fn local_losses(dir: &Path) -> (usize, usize, Vec<(String, usize)>) {
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    let (mut docs, mut lossy) = (0, 0);
    let Ok(mut store) = Store::open_for_tools(dir.to_path_buf()) else { return (0, 0, vec![]) };
    for e in store.list() {
        if e.meta.folder.is_some() || e.meta.local() || !e.meta.kind.is_doc() { continue }
        docs += 1;
        let Ok(d) = store.load(&e.id) else { continue };
        let l = fdl_core::remote::feishu::lens::losses(&d);
        if !l.is_empty() { lossy += 1 }
        for x in l { *by.entry(super::ui::loss_text(x)).or_default() += 1 }
    }
    (docs, lossy, by.into_iter().collect())
}

// ------------------------------------------------------------ a folder's thread

enum Cmd { Dirty, Pull, Now, Doc(String), Resolved(String), Stop }

struct Worker {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    blocked: Arc<AtomicBool>,
    url: String,
    /// The folder syncs as a whole (else only its documents linked one by one).
    whole: bool,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for Worker { fn drop(&mut self) { self.stop.store(true, Ordering::SeqCst); let _ = self.tx.send(Cmd::Stop); } }

#[derive(Clone)]
struct Ctx { key: String, dir: PathBuf, home: local::Home, client: Client, events: Sender<Ev>, front: Arc<AtomicBool> }

impl Worker {
    fn start(ctx: Ctx, conn: Option<Connection>) -> Worker {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let blocked = Arc::new(AtomicBool::new(false));
        let watcher = watch(&ctx.dir, tx.clone());
        let url = conn.as_ref().map(|c| c.url.clone()).unwrap_or_default();
        let whole = conn.as_ref().is_some_and(|c| c.root.is_some());
        { let (stop, paused, blocked) = (stop.clone(), paused.clone(), blocked.clone()); background("feishu-sync", move || sync_loop(ctx, conn, rx, stop, paused, blocked)); }
        Worker { tx, stop, paused, blocked, url, whole, _watcher: watcher }
    }
}

/// A watcher on the folder: a document changed (the folder's own `.quiet/` aside).
fn watch(root: &Path, tx: Sender<Cmd>) -> Option<notify::RecommendedWatcher> {
    use notify::Watcher;
    let mut w = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        let Ok(e) = r else { let _ = tx.send(Cmd::Dirty); return };
        if matches!(e.kind, notify::EventKind::Access(_)) { return }
        if e.paths.iter().all(|p| p.components().any(|c| c.as_os_str() == fdl_core::store::INTERNAL)) { return }
        let _ = tx.send(Cmd::Dirty);
    }).ok()?;
    w.watch(root, notify::RecursiveMode::Recursive).ok()?;
    Some(w)
}

/// The pages, stopping the round (as if offline) once paused.
struct Pausable<'a> { pages: &'a StorePages, paused: &'a AtomicBool }

impl Pausable<'_> {
    fn go(&self) -> Result<()> { if self.paused.load(Ordering::SeqCst) { Err(Error::Offline("paused".into())) } else { Ok(()) } }
}

impl Pages for Pausable<'_> {
    fn list(&self) -> Result<Vec<Page>> { self.go()?; self.pages.list() }
    fn read(&self, id: &str) -> Result<Option<Vec<u8>>> { self.go()?; self.pages.read(id) }
    fn write(&self, id: &str, bytes: &[u8]) -> Result<()> { self.go()?; self.pages.write(id, bytes) }
    fn create(&self, parent: &str, title: &str, bytes: &[u8]) -> Result<String> { self.go()?; self.pages.create(parent, title, bytes) }
    fn create_external(&self, parent: &str, title: &str, kind: &NodeKind, url: &str) -> Result<String> { self.go()?; self.pages.create_external(parent, title, kind, url) }
    fn create_table(&self, parent: &str, title: &str, base: &fdl_core::table::Base) -> Result<Option<(String, PathBuf)>> { self.go()?; self.pages.create_table(parent, title, base) }
    fn create_folder(&self, parent: &str, title: &str) -> Result<String> { self.go()?; self.pages.create_folder(parent, title) }
    fn rename(&self, id: &str, title: &str) -> Result<()> { self.go()?; self.pages.rename(id, title) }
    fn move_to(&self, id: &str, parent: &str) -> Result<()> { self.go()?; self.pages.move_to(id, parent) }
    fn trash(&self, id: &str) -> Result<()> { self.go()?; self.pages.trash(id) }
    fn set_link(&self, id: &str, link: Option<&PageLink>) -> Result<()> { self.pages.set_link(id, link) }
}

struct PageDoc<'a> { pages: &'a StorePages, id: String }
impl LocalDoc for PageDoc<'_> {
    fn read(&self) -> Result<Option<Vec<u8>>> { self.pages.read(&self.id) }
    fn write(&self, bytes: &[u8]) -> Result<()> { self.pages.write(&self.id, bytes) }
}

/// Asks the main thread to save the windows' edits; waits up to 2 s.
fn flush(events: &Sender<Ev>) {
    let (tx, rx) = channel();
    if events.send(Ev::Flush(tx)).is_ok() { let _ = rx.recv_timeout(Duration::from_secs(2)); }
}

fn token() -> String { uuid::Uuid::new_v4().to_string() }

fn sync_loop(ctx: Ctx, conn: Option<Connection>, rx: Receiver<Cmd>, stop: Arc<AtomicBool>, paused: Arc<AtomicBool>, blocked: Arc<AtomicBool>) {
    let key = ctx.key.clone();
    let report = |s: SyncState| { let _ = ctx.events.send(Ev::State(key.clone(), s)); };
    let me = fdl_core::store::device().id;
    let whole = conn.as_ref().and_then(|c| c.root.as_ref()).map(Parent::from);
    let dir = StateDir::new(&ctx.dir, &me, &key);
    // a lone document's bases by its entry, as the CLI keeps them
    let lone = |id: &str| StateDir::new(&ctx.dir, &me, id);
    let cloud = fdl_core::remote::cloud::local::Home::new().data;
    let mut due = true;
    let (mut first, mut last_change): (Option<Instant>, Option<Instant>) = (None, None);
    let mut looked = Instant::now();
    let mut retry: Option<Instant> = None;
    let mut failures = 0u32;
    let mut one: Option<String> = None;
    // Files this round wrote: their watcher events are its own.
    let mut quiet_until = Instant::now();
    let subscribed = local::Subscriptions::default();
    loop {
        if stop.load(Ordering::SeqCst) { return }
        let now = Instant::now();
        let every = if ctx.front.load(Ordering::Relaxed) { FRONT } else { BACK };
        let mut wake = [Some(looked + every), retry, last_change.map(|t| t + QUIET), first.map(|t| t + MOST)].into_iter().flatten().min().unwrap_or(now + every);
        if due || one.is_some() { wake = now }
        match rx.recv_timeout(wake.saturating_duration_since(now).min(Duration::from_secs(5))) {
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Dirty) => if Instant::now() > quiet_until { let t = Instant::now(); first.get_or_insert(t); last_change = Some(t) },
            Ok(Cmd::Pull) => due = true,
            Ok(Cmd::Now) => { due = true; failures = 0; retry = None }
            Ok(Cmd::Doc(id)) => one = Some(id),
            Ok(Cmd::Resolved(path)) => {
                // the held blocks of that page go up now
                if let Ok(mut s) = Store::open_for_tools_as(ctx.dir.clone(), &key)
                    && let Some(e) = s.list().into_iter().find(|e| e.meta.rel == path) && let Some(l) = &e.meta.feishu {
                    let _ = engine::release(&dir, &l.obj);
                    let _ = engine::release(&lone(&e.id), &l.obj);
                }
                due = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::SeqCst) { return }
        let now = Instant::now();
        let settled = last_change.is_some_and(|t| now >= t + QUIET) || first.is_some_and(|t| now >= t + MOST);
        let go = due || settled || retry.is_some_and(|t| now >= t) || now >= looked + every || one.is_some();
        if !go || paused.load(Ordering::SeqCst) || blocked.load(Ordering::SeqCst) { if paused.load(Ordering::SeqCst) { one = None } continue }
        flush(&ctx.events);
        let only = one.take().filter(|_| !due && !settled);
        (due, first, last_change, retry) = (false, None, None, None);
        looked = now;
        let store = match Store::open_for_tools_as(ctx.dir.clone(), &key) { Ok(s) => s, Err(e) => { report(SyncState::Attention(Reason::Local { message: e.to_string() })); continue } };
        let pages = StorePages::new(store);
        let assets_local = FolderAssets { root: ctx.dir.clone() };
        let assets = Some(Assets { feishu: &*ctx.client.media, local: &assets_local });
        let nowms = fdl_core::remote::cloud::now();
        let last_report = Mutex::new(Instant::now() - Duration::from_secs(1));
        let progress = |done: u64, total: u64| {
            let mut l = last_report.lock().unwrap_or_else(|e| e.into_inner());
            if l.elapsed() < Duration::from_millis(150) && done < total { return }
            *l = Instant::now();
            report(SyncState::Syncing { done, total, wait: None });
        };
        // the CLI's lock for the same connection (`<top key>-<connection key>`): when it is syncing, this round leaves it be
        let held = |conn: &str| ctx.home.lock(&format!("{key}-{conn}"), false);
        let mut conflicts = vec![];
        let mut failed: Vec<String> = vec![];
        let r: Result<()> = (|| {
            // One document (opened, or 立即同步): only it.
            let docs: Vec<Page> = pages.list()?.into_iter().filter(|p| p.link.as_ref().is_some_and(|l| !l.obj.is_empty()) && !p.external).collect();
            if let Some(id) = &only && let Some(p) = docs.iter().find(|p| &p.id == id) {
                let mine = lone(&p.id);
                let Some(_held) = held(if whole.is_some() { key.as_str() } else { p.id.as_str() })? else { return Ok(()) };
                let keep = if whole.is_some() { &dir } else { &mine };
                let o = rich(&ctx.client, &ctx.dir, keep, |boards, tables| engine::sync_doc(&*ctx.client.doc, &PageDoc { pages: &pages, id: p.id.clone() }, keep, &p.link.as_ref().unwrap().obj, &DocOptions { path: &p.path, now: nowms, token: &token, assets, boards, tables }))?;
                conflicts.extend(o.conflict);
                return Ok(())
            }
            if only.is_some() { return Ok(()) }
            match &whole {
                Some(root) => {
                    let Some(_held) = held(&key)? else { return Ok(()) };
                    let o = rich(&ctx.client, &ctx.dir, &dir, |boards, tables| engine::sync_tree(&*ctx.client.tree, &*ctx.client.doc, &Pausable { pages: &pages, paused: &paused }, &dir, root, &TreeOptions { now: nowms, token: &token, progress: &progress, delete_on_feishu: conn.as_ref().is_some_and(|c| c.delete_on_feishu), assets, boards, tables }))?;
                    conflicts.extend(o.conflicts);
                    failed.extend(o.failed.into_iter().map(|(p, why)| format!("{p}：{}", super::ui::failure_text(&why))));
                }
                None => {
                    let _ = ctx.events.send(Ev::Docs(key.clone(), docs.len()));
                    for (i, p) in docs.iter().enumerate() {
                        if paused.load(Ordering::SeqCst) { break }
                        progress(i as u64, docs.len() as u64);
                        let Some(_held) = held(&p.id)? else { continue };
                        let keep = lone(&p.id);
                        match rich(&ctx.client, &ctx.dir, &keep, |boards, tables| engine::sync_doc(&*ctx.client.doc, &PageDoc { pages: &pages, id: p.id.clone() }, &keep, &p.link.as_ref().unwrap().obj, &DocOptions { path: &p.path, now: nowms, token: &token, assets, boards, tables })) {
                            Ok(o) => conflicts.extend(o.conflict),
                            Err(e @ (Error::Offline(_) | Error::Auth(_) | Error::RateLimited { .. } | Error::Upgrade)) => return Err(e),
                            Err(e) => failed.push(format!("{}：{}", p.title, super::ui::error_text(&e))),
                        }
                    }
                }
            }
            Ok(())
        })();
        // Feishu sends a document's edits to the feed once it's subscribed: the latest edited 200, 20 more a round.
        if r.is_ok() && let Some(x) = &ctx.client.extras && let Ok(all) = pages.list() {
            subscribed.ask(x.api(), all.into_iter().filter(|p| !p.external && p.table.is_none()).filter_map(|p| Some((p.link?.obj, p.modified))).filter(|d| !d.0.is_empty()).collect(), 200, 20);
        }
        quiet_until = Instant::now() + Duration::from_secs(2);
        if std::env::var_os("QUIET_FEISHU_FAKE").is_some() { log(&format!("feishu: round {}: {} conflicts, {:?}", if only.is_some() { "one" } else { "all" }, conflicts.len(), r.as_ref().err())) }
        for c in &conflicts { if let Err(e) = conflict::save(&cloud, &key, c) { log(&format!("feishu: saving a conflict: {e}")) } }
        let _ = ctx.events.send(Ev::Conflicts(key.clone(), conflict::all(&cloud, &key).into_iter().filter(|(_, c)| c.theirs_device == "飞书").count()));
        let state = match &r {
            Ok(()) if !failed.is_empty() => SyncState::Attention(Reason::Unsyncable { items: failed }),
            Ok(()) => { failures = 0; SyncState::Synced { at: fdl_core::remote::cloud::now() } }
            Err(Error::Offline(m)) if m == "paused" => SyncState::Syncing { done: 0, total: 0, wait: None },
            Err(e) => {
                failures += 1;
                if matches!(e, Error::Auth(_)) { let _ = ctx.events.send(Ev::Expired); }
                log(&format!("feishu: {} didn't sync: {e}", ctx.dir.display()));
                let wait = match e { Error::RateLimited { reset: Some(s) } => Duration::from_secs((*s).clamp(1, 600)), _ => Duration::from_secs((15u64 << failures.min(5)).min(600)) };
                retry = Some(Instant::now() + wait);
                SyncState::of_error(e)
            }
        };
        report(state);
    }
}

// ------------------------------------------------------------ the fake's someone else

/// A fake run's `<dir>/cmd`: lines that play someone on Feishu, read and emptied each tick.
/// `edit <title>\t<from>\t<to>`: the first paragraph of that page whose whole text is `from` gets `to` in its place.
/// `add <title>\t<paragraph>`: a new page at the top.
fn fake_cmds(cx: &mut App) {
    let Some(rt) = the(cx) else { return };
    let Some((f, d)) = &rt.fake else { return };
    let p = d.join("cmd");
    let Ok(text) = std::fs::read_to_string(&p) else { return };
    if text.trim().is_empty() { return }
    let _ = std::fs::write(&p, "");
    let root = fake_root();
    for line in text.lines() {
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        let parts: Vec<&str> = rest.split('\t').collect();
        match (cmd, parts.as_slice()) {
            ("edit", [title, from, to]) => {
                let Some(n) = f.all_nodes(&root).into_iter().find(|n| n.title == *title) else { log(&format!("feishu: fake: no page {title:?}")); continue };
                let Some(id) = f.find(&n.obj, from) else { log(&format!("feishu: fake: {from:?} not in {title:?}")); continue };
                let _ = f.other(&n.obj, &[fdl_core::remote::feishu::Op::EditText { block: id, xml: to.to_string() }]);
            }
            ("add", [title, para]) => {
                if let Ok(n) = FeishuTree::create(&**f, &root, "", title) && let Some(t) = f.tagged(&n.obj) {
                    let _ = f.other(&n.obj, &[fdl_core::remote::feishu::Op::Insert { at: fdl_core::remote::feishu::Anchor::Start(t.doc_id), xml: format!("<p>{para}</p>") }]);
                }
            }
            _ => log(&format!("feishu: fake: unknown line {line:?}")),
        }
    }
    let tx = rt.events.clone();
    let _ = tx.send(Ev::Remote);
}
