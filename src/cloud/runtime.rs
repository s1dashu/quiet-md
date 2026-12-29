//! The sync runtime behind [`super::Cloud`] (cloud-sync.md §6.3): a thread
//! per synced folder that decides when to sync and runs
//! [`local::sync_folder`] (never on the main thread), a file watcher and a
//! live feed per folder that wake it, and a pump on the main thread that
//! turns what the threads report into the [`super::Cloud`] status.
//!
//! When a folder syncs: 3 s after its files stop changing (at most 30 s
//! after the first change); when the live feed says another device moved
//! the head (polling the head every 60 s while the feed is down); when a
//! window comes forward; at start and hourly (a full scan); and again after
//! a failure, as [`local::retry_at`] says. Before each sync the windows save
//! what they hold, so a download never meets an unsaved edit of the same
//! file (and if one comes in between, the save refuses to write over it).

use fdl_core::remote::cloud::api::{self, DeletedLibrary, Export, Library, Usage, User};
use fdl_core::remote::cloud::live;
use fdl_core::remote::cloud::local::{self, Device, Done, Home, Link, Run};
use fdl_core::remote::cloud::status::{Phase, SyncState};
use fdl_core::remote::engine;
use fdl_core::remote::{Error, Http};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// After the last change (the editor saves 0.5 s into a pause in typing).
const QUIET: Duration = Duration::from_millis(1500);
const MOST: Duration = Duration::from_secs(30);
const FULL_SCAN: Duration = Duration::from_secs(3600);
const POLL: Duration = Duration::from_secs(60);
const LIVE_MAX_BACKOFF: Duration = Duration::from_secs(300);
const PING: Duration = Duration::from_secs(45);
const FOCUS_PULL: Duration = Duration::from_secs(30);
/// A file sync just wrote, reported by the watcher within this and still as sync left it, is sync's own write.
const OWN_WRITE: Duration = Duration::from_secs(5);
/// An edit session: within this of the last save in Quiet, the connection to the service is kept warm.
const EDITING: Duration = Duration::from_secs(300);
/// A request this often while editing keeps the connection (the HTTP client drops one idle 55 s): no new TLS handshake on the next push.
const WARM: Duration = Duration::from_secs(30);
/// Encrypted folders' names as opened (library id → the sealed name, and the name): asked once.
static NAMES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, (String, String)>>> = std::sync::LazyLock::new(Default::default);
/// What quitting waits for an upload under way.
pub const QUIT_WAIT: Duration = Duration::from_secs(5);

/// How 升级服务器 ended: the new version answered, the script uploaded before the server
/// answered with it, or it failed.
#[derive(Debug, PartialEq, Eq)]
pub enum UpgradeResult { Done(api::ServerInfo), Uploaded(String), Failed(String) }

/// What the threads tell the main thread.
pub enum Event {
    /// Token (None: signed out) and this device, read off the main thread at start.
    /// The session read (None: signed out), this device, and whether a Cloudflare token for a server of one's own is kept here.
    Boot(Option<String>, Device, bool),
    Folder(String, SyncState),
    /// The service refused the session.
    Expired,
    /// The account as asked with `token` (`None`: not asked by session, an export's own news).
    Account { token: Option<String>, usage: Option<Usage>, sign_ins: Option<Vec<api::SignInMethod>>, libraries: Option<Vec<Library>>, sessions: Option<Vec<api::Session>>, deleted: Option<Vec<DeletedLibrary>>, export: Option<Option<Export>> },
    /// A way to sign in added or taken away: the account's ways now, or why not (`auth::link`).
    SignIns(Result<Vec<api::SignInMethod>, String>),
    /// A device was signed out from here (Settings › Sync); Err: why not.
    Revoked(Result<(), String>),
    /// Where the account's space goes (管理空间), asked or after letting some go.
    Space(api::Space),
    /// A fresh one-time link to the latest export, to open in the browser; or why not.
    ExportLink(Result<String, String>),
    /// The account is gone from the service: sign out here.
    AccountDeleted,
    /// Folder `key`'s library was removed from the cloud at this device's asking (iOS: its copy here goes too).
    RemovedFromCloud(String),
    /// A library removed from the cloud is back: its folders here sync again.
    Restored(String),
    /// An account action failed (restoring, exporting, deleting): logged and shown.
    Failed(String),
    SignedIn(Result<(User, String), String>),
    /// A folder linked (turning sync on), or why not.
    Linked(String, Result<Link, Error>),
    /// A library downloaded into a new folder under a stand-in key: (stand-in key, folder, library).
    /// Save what the windows hold, then answer.
    Flush(Sender<()>),
    /// What the person's own server says of itself (its version, storage, key), asked with the account.
    Server { base: String, epoch: u64, info: api::ServerInfo },
    /// Bringing the server at `base` to this version of Quiet finished (升级服务器).
    Upgraded { run: u64, base: String, result: UpgradeResult },
    /// Setting up a server of one's own: a deploy's step under way ([`Setup`]), a link to show, or what went wrong.
    Setup(Option<fdl_core::remote::cloud::status::Setup>),
    /// Connected to (or deployed and connected to) the server at this address: sync with it from now on.
    /// Connected to the server at this address; with its link when it was just made (deployed, or a
    /// key made again with Cloudflare), to keep.
    Connected(String, Option<String>),
    /// End-to-end encryption: a look at its keys and devices, new devices asking, a pairing's progress.
    E2ee(super::e2ee::News),
}

/// `Saved`: Quiet itself saved these files: pushed at once, not after the watcher's quiet spell.
enum Cmd { Dirty(Vec<String>), Saved(Vec<String>), Pull, Now, Pause(bool), Stop }

struct Worker {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    /// Another device has the library's live feed open (`Live::Peers`).
    others: Arc<AtomicBool>,
    path: PathBuf,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for Worker {
    fn drop(&mut self) { self.stop.store(true, Ordering::SeqCst); let _ = self.tx.send(Cmd::Stop); }
}

/// What a folder's threads share with the runtime.
#[derive(Clone)]
pub struct Ctx {
    pub home: Home,
    pub http: Arc<dyn Http + Send + Sync>,
    pub token: String,
    pub user: String,
    pub device: Device,
    pub events: Sender<Event>,
}

impl Ctx {
    pub fn run(&self) -> Run<'_> {
        Run { home: &self.home, http: self.http.clone(), token: self.token.clone(), user: self.user.clone(), device: self.device.clone(), stop: None, app: local::app_header(local::platform()) }
    }
}

pub struct Runtime {
    pub home: Home,
    pub http: Arc<dyn Http + Send + Sync>,
    pub events: Sender<Event>,
    pub token: Option<String>,
    pub device: Option<Device>,
    workers: HashMap<String, Worker>,
    pub states: HashMap<String, SyncState>,
    pub usage: Option<Usage>,
    pub libraries: Vec<Library>,
    /// Where the account is signed in, as last asked.
    pub sessions: Vec<api::Session>,
    pub deleted: Vec<DeletedLibrary>,
    pub export: Option<Export>,
    /// 管理空间, once asked for.
    pub space: Option<fdl_core::remote::cloud::status::SpaceView>,
    pub signing_in: Option<Arc<AtomicBool>>,
    /// The account's ways to sign in, and one being added (its provider; set to stop its wait).
    pub sign_ins: Vec<api::SignInMethod>,
    pub adding: Option<(String, Arc<AtomicBool>)>,
    pub sign_in_error: Option<String>,
    /// Cloud folders being brought to this computer, waiting for their folder to be listed: (folder, library).
    pub joining: Vec<(PathBuf, String)>,
    /// Folders being turned on (a library being made or joined).
    pub linking: std::collections::HashSet<String>,
    last_account: Option<Instant>,
    /// The account's folders didn't come with the last look (the network, the service): when to
    /// ask again, and how many times it has missed. A device just signed in otherwise showed
    /// 「云端的其他文件夹」 only at the next look, ten minutes on, or after a restart.
    account_retry: Option<(Instant, u32)>,
    /// A look at the account under way ([`background_once`]).
    account_busy: Arc<AtomicBool>,
    /// When coming forward last pulled every folder ([`Runtime::pull_on_focus`]).
    last_focus_pull: Option<Instant>,
    /// The person's own server's account of itself (None: Quiet's service, or not asked yet).
    pub server: Option<api::ServerInfo>,
    /// Setting up or connecting to a server of one's own, or adding a device to it (the Sync page shows it).
    pub setup: Option<fdl_core::remote::cloud::status::Setup>,
    /// Servers of one's own connected to before (`local::known_servers`), read at start and on a switch.
    pub known: Vec<String>,
    /// A Cloudflare token for this server of one's own is kept here (read at boot).
    pub cloudflare: bool,
    /// Bumped on every [`Runtime::switch`] so in-flight status answers from a previous server are dropped.
    switch_gen: u64,
    /// Self-hosted servers with an upgrade currently in flight (`base -> run id`), kept across
    /// [`Runtime::switch`] so switching away and back still prevents concurrent uploads to the same Worker.
    upgrading: HashMap<String, u64>,
    /// 输入恢复码 for a folder still end-to-end encrypted (cloud-e2ee-removal.md).
    pub e2ee: super::e2ee::State,
    /// 设置 › 同步's 云同步 switch off while signed in ([`local::switched_off`]): no folder syncs, nothing is asked.
    pub off: bool,
    /// The switch turned on while signed out: the ways to sign in show until one goes through or is cancelled.
    pub wanting: bool,
}

impl Runtime {
    /// The runtime and the receiving end of its events; the session is read off the main thread.
    pub fn start() -> (Runtime, Receiver<Event>) {
        let home = Home::new();
        let (mut rt, rx) = Runtime::with(home.clone(), http_for(&home.base, None));
        rt.known = local::known_servers(&home.data);
        rt.off = local::switched_off(&home.data);
        boot(home, rt.events.clone());
        (rt, rx)
    }

    /// One for `home` over `http`, its session not read yet.
    fn with(home: Home, http: Arc<dyn Http + Send + Sync>) -> (Runtime, Receiver<Event>) {
        let (tx, rx) = channel();
        let rt = Runtime {
            http, home, events: tx, token: None, device: None, workers: HashMap::new(), states: HashMap::new(),
            usage: None, libraries: vec![], sessions: vec![], deleted: vec![], export: None, space: None, signing_in: None, sign_ins: vec![], adding: None, sign_in_error: None, joining: vec![], linking: Default::default(), last_account: None, account_retry: None, account_busy: Default::default(), last_focus_pull: None, e2ee: Default::default(), off: false, wanting: false,
            server: None, setup: None, known: vec![], cloudflare: false, switch_gen: 0, upgrading: HashMap::new(),
        };
        (rt, rx)
    }

    /// Syncs with the service at `base` from now on (cloud-self-host.md §1): this one's folder threads
    /// stop, and that one's session and folders (`<app data>/cloud/<host>/`) take over, as at start.
    pub fn switch(&mut self, base: &str) {
        self.stop_all();
        if let Some(c) = self.signing_in.take() { c.store(true, Ordering::SeqCst) }
        if let Some((_, c)) = self.adding.take() { c.store(true, Ordering::SeqCst) }
        self.home = Home::for_base(base);
        self.http = http_for(base, None);
        (self.token, self.device, self.usage, self.export, self.sign_in_error, self.last_account, self.server) = (None, None, None, None, None, None, None);
        self.account_retry = None;
        self.e2ee = Default::default();
        self.known = local::known_servers(&self.home.data);
        self.cloudflare = false;
        self.switch_gen += 1;
        self.states.clear(); self.libraries.clear(); self.sessions.clear(); self.deleted.clear(); self.sign_ins.clear(); self.joining.clear(); self.linking.clear();
        boot(self.home.clone(), self.events.clone());
    }

    /// HTTP for another address (a server being connected to or deployed), through the same proxies (`remote::proxy`).
    pub fn http_to(&self, base: &str) -> Arc<dyn Http + Send + Sync> { http_for(base, None) }

    /// What an end-to-end pairing or action runs with (signed in).
    pub fn e2ee_with(&self) -> Option<super::e2ee::With> {
        Some(super::e2ee::With { home: self.home.clone(), http: self.http.clone(), token: self.token.clone()?, tx: self.events.clone() })
    }

    pub fn ctx(&self) -> Option<Ctx> {
        let c = self.home.load();
        if c.expired { return None }
        Some(Ctx { home: self.home.clone(), http: self.http.clone(), token: self.token.clone()?, user: c.user?.id, device: self.device.clone()?, events: self.events.clone() })
    }

    /// Starts the threads of every linked folder that has none, stops those no longer linked.
    pub fn reconcile(&mut self) {
        if self.off { self.workers.clear(); return }
        let links = self.home.load().folders;
        self.workers.retain(|k, _| links.iter().any(|l| &l.key == k));
        let Some(ctx) = self.ctx() else { self.workers.clear(); return };
        for l in links {
            if self.workers.contains_key(&l.key) { continue }
            self.states.entry(l.key.clone()).or_insert_with(|| SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None });
            self.workers.insert(l.key.clone(), Worker::start(ctx.clone(), l));
        }
    }

    pub fn stop_all(&mut self) { self.workers.clear() }
    pub fn stop(&mut self, key: &str) { self.workers.remove(key); self.states.remove(key); }

    fn send(&self, key: Option<&str>, cmd: impl Fn() -> Cmd) {
        for (k, w) in &self.workers { if key.is_none_or(|x| x == k) { let _ = w.tx.send(cmd()); } }
    }
    pub fn sync_now(&self, key: Option<&str>) { self.send(key, || Cmd::Now) }

    /// The synced folder `file` is in: its worker and the file's path in it.
    fn holding(&self, file: &Path) -> Option<(&Worker, String)> {
        self.workers.values().filter_map(|w| Some((w, file.strip_prefix(&w.path).ok()?.to_string_lossy().replace('\\', "/")))).find(|(_, rel)| !rel.is_empty() && engine::synced(rel))
    }
    /// Quiet saved `file`: pushed now if a synced folder holds it.
    pub fn saved(&self, file: &Path) {
        if let Some((w, rel)) = self.holding(file) && !w.paused.load(Ordering::SeqCst) { let _ = w.tx.send(Cmd::Saved(vec![rel])); }
    }
    /// Whether `file` is synced and another device is there to see an edit to it soon (the editor saves sooner then).
    pub fn watched(&self, file: &Path) -> bool { self.holding(file).is_some_and(|(w, _)| w.others.load(Ordering::SeqCst) && !w.paused.load(Ordering::SeqCst)) }
    pub fn pull_all(&self) { self.send(None, || Cmd::Pull) }
    /// A window come forward: every folder pulls, at most every half minute. Each pull walks
    /// the whole folder and asks the service; switching windows back and forth asked it
    /// again each time, and what changed elsewhere comes over the live feed meanwhile.
    pub fn pull_on_focus(&mut self) {
        if self.last_focus_pull.is_some_and(|t| t.elapsed() < FOCUS_PULL) { return }
        self.last_focus_pull = Some(Instant::now());
        self.pull_all();
    }
    /// Takes hold at once, also in the middle of a first upload or download: the flag the sync and
    /// its requests watch is set here, not when the folder's thread (busy with that sync) reads its messages.
    pub fn pause(&self, key: &str, paused: bool) {
        if let Some(w) = self.workers.get(key) { w.paused.store(paused, Ordering::SeqCst) }
        self.send(Some(key), || Cmd::Pause(paused))
    }

    /// The account's usage and libraries, at most once a minute unless `force`d.
    pub fn refresh_account(&mut self, force: bool) {
        if !force && self.last_account.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) { return }
        if self.off { return }
        let Some(token) = self.token.clone() else { return };
        self.last_account = Some(Instant::now());
        let (home, http, tx, epoch) = (self.home.clone(), self.http.clone(), self.events.clone(), self.switch_gen);
        background_once(&self.account_busy, "cloud-account", move || {
            let mut api = home.api(http, local::platform());
            api.token = Some(token.clone());
            let me = api.me();
            if matches!(me, Err(Error::Auth(_))) { let _ = tx.send(Event::Expired); return }
            // Offline: nothing else would get through either; asked again later (`took_account`).
            if matches!(me, Err(Error::Offline(_))) {
                net_failed();
                let _ = tx.send(Event::Account { token: Some(token), usage: None, sign_ins: None, libraries: None, sessions: None, deleted: None, export: None });
                return
            }
            net_ok();
            if let Some(url) = home.load().user.and_then(|u| u.picture) { fetch_avatar(&home, &*api.http, &url) }
            let (usage, sign_ins) = me.ok().map(|m| (m.usage, m.sign_ins)).unzip();
            if home.self_hosted() && let Some(info) = api.status().ok().and_then(|s| s.server) { let _ = tx.send(Event::Server { base: home.base.clone(), epoch, info }); }
            let mut libraries = api.libraries().map_err(|e| log(&format!("cloud: the account's folders: {e}"))).ok();
            // an encrypted folder's name is sealed: opened here, or left empty (locked: no keys here yet);
            // none encrypted for 35 days, the old keys go (cloud-e2ee-removal.md)
            if let Some(libs) = &mut libraries { home.open_names(&api, libs, &mut NAMES.lock().unwrap_or_else(|e| e.into_inner())); home.keys_no_longer_needed(libs) }
            let _ = tx.send(Event::Account { token: api.token.clone(), usage, sign_ins, libraries, sessions: api.sessions().ok(), deleted: api.deleted().ok(), export: api.exports().ok().map(|e| e.into_iter().next()) });
        });
    }

    /// What a look at the account brought ([`Event::Account`]). One asked with another session
    /// (signed out, or in as someone else, since) is dropped: it would show their folders. When the
    /// account's folders didn't come, it is asked again in a few seconds, then less often.
    pub fn took_account(&mut self, token: Option<&str>, usage: Option<Usage>, sign_ins: Option<Vec<api::SignInMethod>>, libraries: Option<Vec<Library>>, sessions: Option<Vec<api::Session>>, deleted: Option<Vec<DeletedLibrary>>, export: Option<Option<Export>>) {
        if token.is_some_and(|t| self.token.as_deref() != Some(t)) { return }
        if token.is_some() {
            self.account_retry = match (&libraries, self.account_retry) {
                (Some(_), _) => None,
                // The account itself didn't answer (offline): 5 s, doubling, at most 5 min.
                (None, n) => { let n = n.map_or(0, |(_, n)| n + 1); Some((Instant::now() + if usage.is_none() { net_backoff(n + 1) } else { ACCOUNT_RETRY[(n as usize).min(ACCOUNT_RETRY.len() - 1)] }, n)) }
            };
        }
        // The account answered with this session: a sign-in taken for run out (an answer that only looked
        // like a refusal, before the server's own was told apart) works after all, and its folders sync again.
        if usage.is_some() && self.home.load().expired {
            log("cloud: the session works after all: no longer marked run out");
            let _ = self.home.update(|c| c.expired = false);
            self.reconcile();
        }
        if usage.is_some() { self.usage = usage }
        if let Some(s) = sign_ins { self.sign_ins = s }
        if let Some(s) = sessions { self.sessions = s }
        if let Some(l) = libraries { self.libraries = l }
        if let Some(d) = deleted { self.deleted = d }
        if let Some(x) = export { self.export = x }
        if token.is_some() { self.remember_seen() }
    }

    /// 设置 › 同步 as last seen, for the next start to draw at once: the account's space, folders,
    /// devices, ways to sign in, the server's account of itself and end-to-end encryption's state came
    /// a request at a time and each moved the page down as it came (12-13, a server of one's own a
    /// second a request away). Kept for the one signed in, beside the session; what comes replaces it.
    pub fn remember_seen(&self) {
        let Some(user) = self.home.load().user.map(|u| u.id) else { return };
        let seen = Seen { user, usage: self.usage, libraries: self.libraries.clone(), sessions: self.sessions.clone(), deleted: self.deleted.clone(), export: self.export.clone(),
            sign_ins: self.sign_ins.clone(), server: self.server.clone() };
        if let Ok(b) = serde_json::to_vec(&seen) { let p = seen_file(&self.home); let tmp = p.with_extension("json.tmp"); if std::fs::write(&tmp, &b).is_ok() { let _ = std::fs::rename(&tmp, &p); } }
    }

    /// The page as last seen ([`Runtime::remember_seen`]), where nothing newer has come yet and the same person is signed in.
    pub fn recall_seen(&mut self) {
        let Some(user) = self.home.load().user.map(|u| u.id) else { return };
        let Some(seen) = std::fs::read(seen_file(&self.home)).ok().and_then(|b| serde_json::from_slice::<Seen>(&b).ok()).filter(|s| s.user == user) else { return };
        if self.usage.is_none() { self.usage = seen.usage }
        if self.libraries.is_empty() { self.libraries = seen.libraries }
        if self.sessions.is_empty() { self.sessions = seen.sessions }
        if self.deleted.is_empty() { self.deleted = seen.deleted }
        if self.export.is_none() { self.export = seen.export }
        if self.sign_ins.is_empty() { self.sign_ins = seen.sign_ins }
        if self.server.is_none() { self.server = seen.server }
    }

    /// Signed out: the page as last seen goes too.
    pub fn forget_seen(&self) { let _ = std::fs::remove_file(seen_file(&self.home)); }

    /// The account asked again now if the last look missed its folders and the wait is over.
    pub fn retry_account(&mut self) {
        if self.token.is_some() && self.account_retry.is_some_and(|(at, _)| Instant::now() >= at) { self.refresh_account(true) }
    }

    /// Waits up to [`QUIT_WAIT`] for syncs under way, after telling every thread to stop; not when
    /// restarting to update.
    pub fn quit(&mut self) {
        let busy: Vec<Arc<AtomicBool>> = self.workers.values().map(|w| w.busy.clone()).collect();
        for w in self.workers.values() { w.stop.store(true, Ordering::SeqCst); let _ = w.tx.send(Cmd::Stop); }
        // Restarting into a new version: it picks the sync up again straight away (an upload cut off is sent again).
        let until = Instant::now() + if crate::platform::restarting() { Duration::ZERO } else { QUIT_WAIT };
        while busy.iter().any(|b| b.load(Ordering::SeqCst)) && Instant::now() < until { std::thread::sleep(Duration::from_millis(50)) }
        self.workers.clear();
    }

    pub fn is_paused(&self, key: &str) -> bool { self.workers.get(key).is_some_and(|w| w.paused.load(Ordering::SeqCst)) }

    /// Whether bringing this server of one's own to this version of Quiet is under way.
    pub fn upgrading(&self) -> bool { self.upgrading.contains_key(&self.home.base) }

    /// What a server of one's own said of itself ([`Event::Server`]). Dropped if the user switched
    /// servers since it was asked.
    pub fn took_server(&mut self, base: &str, epoch: u64, info: api::ServerInfo) {
        if self.home.base != base || self.switch_gen != epoch { return }
        self.server = Some(info);
        self.remember_seen();
    }

    /// Brings this server of one's own to `version` with `token` (升级服务器): ignored while an
    /// upgrade for this server is already under way (even after switching away and back), so repeated
    /// clicks never upload the Worker twice. Sends [`Event::Upgraded`] when the new version answers,
    /// once `timeout` elapses without it, or on failure.
    pub fn upgrade_server(&mut self, token: String, name: String, version: &'static str, cf: Arc<dyn Http + Send + Sync>, timeout: Duration, wait: Duration) -> bool {
        if self.upgrading.contains_key(&self.home.base) { return false }
        static NEXT_UPGRADE: AtomicU64 = AtomicU64::new(1);
        let run = NEXT_UPGRADE.fetch_add(1, Ordering::Relaxed);
        let base = self.home.base.clone();
        self.upgrading.insert(base.clone(), run);
        let (home, own, tx) = (self.home.clone(), self.http.clone(), self.events.clone());
        background("cloud-upgrade", move || {
            let result = match fdl_core::remote::cloud::deploy::upgrade(&*cf, &token, None, &name, version) {
                Ok(()) => match wait_for_version(home, own, version, timeout, wait) {
                    Some(info) => UpgradeResult::Done(info),
                    None => UpgradeResult::Uploaded(version.into()),
                },
                Err(e) => { log(&format!("cloud: upgrade {name}: {e}")); UpgradeResult::Failed(e.to_string()) }
            };
            let _ = tx.send(Event::Upgraded { run, base, result });
        });
        true
    }

    /// What [`Runtime::upgrade_server`] came back with ([`Event::Upgraded`]). Always clears the
    /// server's in-flight lock; drops UI state updates and toasts if the user is on another server.
    pub fn took_upgrade(&mut self, run: u64, base: &str, result: UpgradeResult) -> Option<UpgradeResult> {
        if self.upgrading.get(base).copied() != Some(run) { return None }
        self.upgrading.remove(base);
        if self.home.base != base { return None }
        match &result {
            UpgradeResult::Done(info) => { self.server = Some(info.clone()); self.remember_seen(); }
            UpgradeResult::Uploaded(_) => self.refresh_account(true),
            UpgradeResult::Failed(_) => {}
        }
        Some(result)
    }
}

/// Polls `home`'s `/v1/status` until it reports `version` (or newer) or `timeout` elapses. Runs on
/// a helper thread with a stop flag so a stalled status request cannot stretch past `timeout`.
fn wait_for_version(home: Home, own: Arc<dyn Http + Send + Sync>, version: &'static str, timeout: Duration, wait: Duration) -> Option<api::ServerInfo> {
    if timeout.is_zero() { return None }
    let deadline = Instant::now() + timeout;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel();
    let flag = stop.clone();
    if std::thread::Builder::new().name("cloud-upgrade-poll".into()).spawn(move || {
        let api = home.api(own, local::platform());
        while !flag.load(Ordering::SeqCst) {
            if let Ok(s) = api.status_until(&flag)
                && let Some(info) = s.server
                && (info.version == version || !fdl_core::remote::cloud::deploy::older(&info.version, version))
            { let _ = tx.send(info); return }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() || flag.load(Ordering::SeqCst) { return }
            std::thread::sleep(wait.min(rem));
        }
    }).is_err() { return None }
    let got = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok();
    stop.store(true, Ordering::SeqCst);
    got
}

/// Reads `home`'s session and this device off the main thread, then says so ([`Event::Boot`]).
fn boot(home: Home, tx: Sender<Event>) {
    std::thread::Builder::new().name("cloud-boot".into()).spawn(move || {
        let t = Instant::now();
        // A keychain not readable yet (locked while the computer logs in, Quiet started with it; a prompt
        // left unanswered) is asked again for a few minutes: never taken for being signed out, which on a
        // server of one's own read as the connection lost and a link to paste again.
        let mut waits = [2u64, 5, 10, 20, 30, 60, 60, 120].into_iter();
        let token = loop {
            match home.read_token() {
                Ok(t) => break t,
                Err(e) => match waits.next() {
                    Some(s) => { log(&format!("cloud: the keychain isn't readable yet ({e}); again in {s} s")); std::thread::sleep(Duration::from_secs(s)) }
                    None => { log(&format!("cloud: the keychain still isn't readable ({e})")); break None }
                },
            }
        };
        if t.elapsed() > Duration::from_secs(1) { log(&format!("cloud: reading the session took {:.1} s", t.elapsed().as_secs_f32())) }
        let cloudflare = cfg!(not(any(target_os = "ios", target_os = "android"))) && home.self_hosted() && home.cloudflare_token().is_some();
        match home.device() { Ok(d) => { let _ = tx.send(Event::Boot(token, d, cloudflare)); } Err(e) => log(&format!("cloud: no device id: {e}")) }
    }).ok();
}

/// How long after a look at the account that missed its folders the next one goes: sooner first.
const ACCOUNT_RETRY: [Duration; 5] = [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(30), Duration::from_secs(60)];

pub fn background(name: &str, f: impl FnOnce() + Send + 'static) { let _ = std::thread::Builder::new().name(name.into()).spawn(f); }

/// [`background`] for a look the app takes on its own (the account, 另一台设备请求加入): not while the
/// last one is still under way. Offline, each request waits out its timeouts (a minute through a proxy
/// that answers nothing), and a new thread every few seconds piled up hundreds (冯义文, 12-17).
pub fn background_once(busy: &Arc<AtomicBool>, name: &str, f: impl FnOnce() + Send + 'static) {
    if busy.swap(true, Ordering::SeqCst) { return }
    struct Done(Arc<AtomicBool>);
    impl Drop for Done { fn drop(&mut self) { self.0.store(false, Ordering::SeqCst) } }
    let done = Done(busy.clone());
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || { let _done = done; f() });
    if spawned.is_err() { busy.store(false, Ordering::SeqCst) }
}

/// The network as the last look found it: failures in a row, and when the next look the app takes on
/// its own may go (5 s, doubling, at most 5 min). What the person asks for never waits for it.
static NET: Mutex<(u32, Option<Instant>)> = Mutex::new((0, None));
/// The wait after `n` failures in a row.
pub fn net_backoff(n: u32) -> Duration { Duration::from_secs((5u64 << n.saturating_sub(1).min(6)).min(300)) }
/// A request couldn't get through.
pub fn net_failed() { let mut n = NET.lock().unwrap_or_else(|e| e.into_inner()); n.0 = n.0.saturating_add(1); n.1 = Some(Instant::now() + net_backoff(n.0)) }
/// One got through.
pub fn net_ok() { *NET.lock().unwrap_or_else(|e| e.into_inner()) = (0, None) }
/// Whether looks the app takes on its own wait (the network was down at the last one).
pub fn net_waiting() -> bool { NET.lock().unwrap_or_else(|e| e.into_inner()).1.is_some_and(|t| Instant::now() < t) }

pub fn log(s: &str) { crate::logging::write(s) }

/// [`Runtime::remember_seen`]'s file: per service, in the app's data.
fn seen_file(home: &Home) -> PathBuf { home.data.join("cloud").join(format!("seen-{}.json", fdl_core::app_url::host(&home.base))) }

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Seen {
    user: String,
    #[serde(default)] usage: Option<Usage>,
    #[serde(default)] libraries: Vec<Library>,
    #[serde(default)] sessions: Vec<api::Session>,
    #[serde(default)] deleted: Vec<DeletedLibrary>,
    #[serde(default)] export: Option<Export>,
    #[serde(default)] sign_ins: Vec<api::SignInMethod>,
    #[serde(default)] server: Option<api::ServerInfo>,
}

// ------------------------------------------------------------ one folder's threads

impl Worker {
    fn start(ctx: Ctx, link: Link) -> Worker {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(link.paused));
        let others = Arc::new(AtomicBool::new(false));
        let path = link.path.clone();
        let watcher = watch(&link.path, tx.clone());
        if watcher.is_none() { log(&format!("cloud: can't watch {}; syncing on the clock", link.path.display())) }
        {
            let (ctx, lib, tx, stop, others) = (ctx.clone(), link.library.clone(), tx.clone(), stop.clone(), others.clone());
            background("cloud-live", move || live_loop(&ctx, &lib, &tx, &stop, &others));
        }
        {
            let (busy, paused, stop) = (busy.clone(), paused.clone(), stop.clone());
            background("cloud-sync", move || sync_loop(ctx, link, rx, busy, paused, stop));
        }
        Worker { tx, stop, busy, paused, others, path, _watcher: watcher }
    }
}

/// A watcher on `root` that reports changed synced files (an empty list: look at everything).
fn watch(root: &Path, tx: Sender<Cmd>) -> Option<notify::RecommendedWatcher> {
    use notify::Watcher;
    let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let plain = root.to_path_buf();
    let mut w = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        let paths = match r {
            Ok(e) if e.need_rescan() => vec![],
            // inotify (Linux, Android) also reports a file being opened or read: sync's own reads
            // looked like edits and synced again every 1.5 s, forever. Only a write's close counts.
            Ok(e) if matches!(e.kind, notify::EventKind::Access(k) if k != notify::event::AccessKind::Close(notify::event::AccessMode::Write)) => return,
            Ok(e) => {
                let rel: Vec<String> = e.paths.iter().filter_map(|p| p.strip_prefix(&base).or_else(|_| p.strip_prefix(&plain)).ok()).map(|p| p.to_string_lossy().replace('\\', "/")).filter(|p| !p.is_empty() && engine::synced(p)).collect();
                if rel.is_empty() { return }
                rel
            }
            Err(_) => vec![],
        };
        let _ = tx.send(Cmd::Dirty(paths));
    }).ok()?;
    w.watch(root, notify::RecursiveMode::Recursive).ok()?;
    Some(w)
}

/// The live feed of `library`: a head moved elsewhere → pull. Reconnects with
/// backoff (to 5 min) and pulls every minute while it can't.
fn live_loop(ctx: &Ctx, library: &str, tx: &Sender<Cmd>, stop: &AtomicBool, others: &AtomicBool) {
    let mut backoff = Duration::from_secs(1);
    let app = local::app_header(local::platform());
    // Across reconnects: a feed that can't connect at all (a network that lets no WebSocket through)
    // still pulls every minute, not only once the backoff has grown past one.
    let mut polled = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match live::connect(&ctx.home.base, &ctx.token, &app, library) {
            Ok(mut feed) => {
                backoff = Duration::from_secs(1);
                let mut pinged = Instant::now();
                loop {
                    if stop.load(Ordering::SeqCst) { feed.close(); return }
                    match feed.read() {
                        Ok(Some(fdl_core::remote::cloud::api::Live::Head { .. })) => { let _ = tx.send(Cmd::Pull); }
                        Ok(Some(fdl_core::remote::cloud::api::Live::Peers { devices })) => others.store(devices > 0, Ordering::SeqCst),
                        Ok(_) => {}
                        Err(_) => break,
                    }
                    if pinged.elapsed() > PING { if feed.ping().is_err() { break } pinged = Instant::now() }
                }
            }
            // The sync thread finds these out and says so; the feed has nothing more to try.
            Err(Error::Auth(_) | Error::NotFound(_) | Error::Upgrade) => return,
            Err(_) => {}
        }
        // Down: nobody is known to be there; poll the head meanwhile, and come back later.
        others.store(false, Ordering::SeqCst);
        let until = Instant::now() + backoff;
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(250));
            // Not while the network is down (the folder's own retries wait longer and longer): a pull
            // a minute, from each folder, kept asking a network that wasn't there.
            if polled.elapsed() >= POLL { if !net_waiting() { let _ = tx.send(Cmd::Pull); } polled = Instant::now() }
        }
        backoff = (backoff * 2).min(LIVE_MAX_BACKOFF);
    }
}

/// Asks the main thread to save the windows' edits; waits up to 2 s.
fn flush(events: &Sender<Event>) {
    let (tx, rx) = channel();
    if events.send(Event::Flush(tx)).is_ok() { let _ = rx.recv_timeout(Duration::from_secs(2)); }
}

// A paused or blocked link keeps its dirty state, but no expired timer
// can make progress until a command wakes it (#885).
fn sync_wait(paused: bool, blocked: bool, due: bool, next: Duration) -> Duration {
    if paused || (blocked && !due) { FULL_SCAN } else { next }
}

fn sync_loop(ctx: Ctx, link: Link, rx: Receiver<Cmd>, busy: Arc<AtomicBool>, paused: Arc<AtomicBool>, stop: Arc<AtomicBool>) {
    let key = link.key.clone();
    let report = |s: SyncState| { let _ = ctx.events.send(Event::Folder(key.clone(), s)); };
    // At start: a full scan.
    let mut due = !paused.load(Ordering::SeqCst);
    let (mut first_change, mut last_change): (Option<Instant>, Option<Instant>) = (None, None);
    let mut retry: Option<Instant> = None;
    let mut failures = 0u32;
    let mut blocked = false;
    // The last try couldn't reach the service: no request only to keep the connection warm.
    let mut down = false;
    let mut scanned = Instant::now();
    let mut state = ctx.home.last_state(&key).unwrap_or_default();
    // Files sync wrote, when, and as what (modified, length): their watcher events are its own while
    // they stay so; an edit in those seconds (another app saving after a pull) is not.
    let mut own: HashMap<String, (Instant, Option<(std::time::SystemTime, u64)>)> = HashMap::new();
    let stamp = |p: &str| std::fs::metadata(link.path.join(p)).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    // Quiet saved a file: push at once. One push at a time: saves meanwhile wait in the channel and go right after it.
    let mut saved_now = false;
    // The last save in Quiet, and the last request: the connection is kept warm while editing.
    let (mut last_saved, mut warmed): (Option<Instant>, Instant) = (None, Instant::now());
    if paused.load(Ordering::SeqCst) { report(match state { SyncState::Paused { .. } => state.clone(), _ => SyncState::Paused { done: 0, total: 0 } }) }
    loop {
        if stop.load(Ordering::SeqCst) { return }
        let now = Instant::now();
        let editing = last_saved.is_some_and(|t| t.elapsed() < EDITING) && !paused.load(Ordering::SeqCst) && !down && !blocked;
        let mut wake = [Some(scanned + FULL_SCAN), retry, last_change.map(|t| t + QUIET), first_change.map(|t| t + MOST), editing.then_some(warmed + WARM)].into_iter().flatten().min().unwrap_or(now + FULL_SCAN);
        if due || saved_now { wake = now }
        match rx.recv_timeout(sync_wait(paused.load(Ordering::SeqCst), blocked, due, wake.saturating_duration_since(now))) {
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Dirty(paths)) => {
                own.retain(|_, (t, _)| t.elapsed() < OWN_WRITE);
                if !paths.is_empty() && paths.iter().all(|p| own.get(p).is_some_and(|(_, s)| *s == stamp(p))) { continue }
                let t = Instant::now();
                first_change.get_or_insert(t);
                last_change = Some(t);
            }
            Ok(Cmd::Saved(paths)) => {
                // The watcher's report of the same write is then this one's (its file as saved).
                let t = Instant::now();
                own.retain(|_, (w, _)| w.elapsed() < OWN_WRITE);
                for p in paths { let st = stamp(&p); own.insert(p, (t, st)); }
                first_change.get_or_insert(t);
                last_change = Some(t);
                (saved_now, last_saved) = (true, Some(t));
            }
            Ok(Cmd::Pull) => due = true,
            Ok(Cmd::Now) => { due = true; blocked = false; failures = 0 }
            Ok(Cmd::Pause(p)) => {
                paused.store(p, Ordering::SeqCst);
                let _ = ctx.home.update(|c| if let Some(l) = c.link_mut(&key) { l.paused = p });
                if p { if let SyncState::Syncing { done, total, .. } = state { state = SyncState::Paused { done, total }; report(state.clone()) } } else { due = true }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::SeqCst) { return }
        let now = Instant::now();
        let settled = last_change.is_some_and(|t| now >= t + QUIET) || first_change.is_some_and(|t| now >= t + MOST);
        let go = due || saved_now || settled || retry.is_some_and(|t| now >= t) || now >= scanned + FULL_SCAN;
        if !go && editing && now >= warmed + WARM && !blocked && !down {
            // A request that touches nothing but the edge (no session, no storage) keeps the connection.
            let _ = ctx.http.send(fdl_core::remote::Request { method: "GET".into(), url: format!("{}/v1/status", ctx.home.base), headers: vec![], body: None });
            warmed = Instant::now();
            continue
        }
        if !go || paused.load(Ordering::SeqCst) || (blocked && !due) { continue }
        let changed = first_change.is_some();
        // Only an edit here (no pull asked for): the head is taken to be where it was.
        let edit = changed && !due;
        (due, saved_now, first_change, last_change, retry) = (false, false, None, None, None);
        scanned = now;
        flush(&ctx.events);
        busy.store(true, Ordering::SeqCst);
        if changed { report(SyncState::Syncing { phase: Phase::Uploading, done: 0, total: 0, bytes: None }) }
        // The link as it is now (merge chosen, paused …).
        let link = ctx.home.load().link(&key).cloned().unwrap_or_else(|| link.clone());
        let last = Mutex::new(Instant::now() - Duration::from_secs(1));
        let progress = |p: Phase, done: u64, total: u64, bytes: Option<(u64, u64)>| {
            // Paused: shown so at once (`desktop::pause`), not overwritten by a request finishing meanwhile.
            if total == 0 || !matches!(p, Phase::FirstUpload | Phase::FirstDownload) || paused.load(Ordering::SeqCst) { return }
            let mut l = last.lock().unwrap();
            if l.elapsed() < Duration::from_millis(100) && done < total { return }
            *l = Instant::now();
            report(SyncState::Syncing { phase: p, done, total, bytes });
        };
        let sync = if edit { local::sync_edit } else { local::sync_folder };
        let r = sync(&Run { stop: Some(paused.clone()), ..ctx.run() }, &link, &|| paused.load(Ordering::SeqCst) || stop.load(Ordering::SeqCst), &progress);
        busy.store(false, Ordering::SeqCst);
        warmed = Instant::now();
        if let Ok((_, o)) = &r {
            let t = Instant::now();
            for p in o.downloaded.iter().chain(&o.merged).chain(o.conflicts.iter().map(|c| &c.0)) { own.insert(p.clone(), (t, stamp(p))); }
        }
        // Stopped (the folder renamed or merged, the app quitting): not paused by the person, the link stays on.
        if let Ok((Done::Paused { .. }, _)) = &r { if stop.load(Ordering::SeqCst) { return } paused.store(true, Ordering::SeqCst); let _ = ctx.home.update(|c| if let Some(l) = c.link_mut(&key) { l.paused = true }); }
        // what moved, and what didn't come (for 复制同步日志)
        if let Ok((_, o)) = &r && (!o.downloaded.is_empty() || !o.uploaded.is_empty() || !o.missing.is_empty() || !o.conflicts.is_empty()) {
            log(&format!("cloud: {} synced: {} down, {} up, {} merged, {} conflicts, {} not downloaded", link.path.display(), o.downloaded.len(), o.uploaded.len(), o.merged.len(), o.conflicts.len(), o.missing.len()));
            for (p, w) in &o.missing { log(&format!("cloud: {} not downloaded: {p} ({w:?})", link.path.display())) }
        }
        down = matches!(r, Err(Error::Offline(_)));
        if down { net_failed() } else if r.is_ok() { net_ok() }
        match &r {
            Ok(_) => { failures = 0; blocked = false }
            Err(e) => {
                failures += 1;
                if matches!(e, Error::Auth(_)) { let _ = ctx.events.send(Event::Expired); }
                match local::retry_at(e, failures) {
                    Some(at) => retry = Some(Instant::now() + Duration::from_millis(at.saturating_sub(fdl_core::remote::cloud::now()))),
                    None => blocked = true,
                }
                log(&format!("cloud: {} didn't sync: {e}", link.path.display()));
            }
        }
        let next = local::folder_state(&state, &r);
        // The service's own trouble: say so only once it keeps on.
        let next = match (&r, &next) { (Err(Error::Other(_)), _) if failures < 3 => state.clone(), _ => next };
        state = next;
        ctx.home.set_last_state(&key, &state);
        report(state.clone());
    }
}

// ------------------------------------------------------------ actions off the main thread

/// The HTTP sync talks through: the shared one kept open between requests, NSURLSession on iOS.
fn http_for(base: &str, proxy: Option<&str>) -> Arc<dyn Http + Send + Sync> {
    #[cfg(target_os = "ios")]
    { let _ = (base, proxy); Arc::new(crate::url_session::NsHttp::new()) }
    #[cfg(not(target_os = "ios"))]
    local::http_for(base, proxy)
}

/// An account action off the main thread with a signed-in [`local::Api`]; its result as an event.
pub fn account_action(home: Home, http: Arc<dyn Http + Send + Sync>, token: String, tx: Sender<Event>, name: &'static str, f: impl FnOnce(&local::Api) -> Result<Option<Event>, Error> + Send + 'static) {
    background(name, move || {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        match f(&api) {
            Ok(Some(e)) => { let _ = tx.send(e); }
            Ok(None) => {}
            Err(e) => { log(&format!("cloud: {name}: {e}")); let _ = tx.send(Event::Failed(super::ui::error_text(&e))); }
        }
    });
}

/// [`account_action`] for 清除历史版本 or 永久删除: the space as it is then, and again as the
/// collection that frees it gets through (seconds to a minute).
pub fn space_action(home: Home, http: Arc<dyn Http + Send + Sync>, token: String, tx: Sender<Event>, name: &'static str, f: impl FnOnce(&local::Api) -> Result<api::Space, Error> + Send + 'static) {
    background(name, move || {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        match f(&api) {
            Ok(s) => { let _ = tx.send(Event::Space(s)); }
            Err(e) => { log(&format!("cloud: {name}: {e}")); let _ = tx.send(Event::Failed(super::ui::error_text(&e))); if let Ok(s) = api.space() { let _ = tx.send(Event::Space(s)); } return }
        }
        for wait in [4, 15, 45] {
            std::thread::sleep(Duration::from_secs(wait));
            if let Ok(s) = api.space() { let _ = tx.send(Event::Space(s)); }
        }
    });
}

/// Where the account's picture at `url` is kept on this computer (GPUI's `img` has no HTTP client
/// here, so the picture is fetched once and shown from the file).
pub fn avatar_path(home: &Home, url: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    home.data.join("cloud-avatar").join(format!("{:016x}", h.finish()))
}

fn fetch_avatar(home: &Home, http: &(dyn Http + Send + Sync), url: &str) {
    let path = avatar_path(home, url);
    if path.exists() || !url.starts_with("https://") { return }
    let req = fdl_core::remote::Request { method: "GET".into(), url: url.into(), headers: vec![], body: None };
    match http.send(req) {
        Ok(r) if r.status == 200 && !r.body.is_empty() => {
            if let Some(dir) = path.parent() { let _ = std::fs::remove_dir_all(dir); let _ = std::fs::create_dir_all(dir); }
            let tmp = path.with_extension("part");
            if std::fs::write(&tmp, &r.body).is_ok() { let _ = std::fs::rename(&tmp, &path); }
        }
        Ok(r) => log(&format!("cloud: avatar: HTTP {}", r.status)),
        Err(e) => log(&format!("cloud: avatar: {e}")),
    }
}

/// Turns sync on for folder `key` at `path` (a new library named after it, or `join`).
pub fn link(home: Home, http: Arc<dyn Http + Send + Sync>, token: String, key: String, path: PathBuf, join: Option<String>, tx: Sender<Event>) {
    background("cloud-link", move || {
        let mut api = home.api(http, local::platform());
        api.token = Some(token);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Quiet".into());
        let r = local::turn_on(&home, &api, &key, &path, &name, join.as_deref());
        let _ = tx.send(Event::Linked(key, r));
    });
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;
