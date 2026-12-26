//! This device's side of Feishu sync, shared by the app and the CLI (as [`super::super::cloud::local`]
//! is for Quiet's cloud; docs/design/feishu-sync.md §4.2, §4.6): the signed-in account
//! ([`Home`]), where a pasted Feishu address points ([`Target`]), a lock per connection.
//!
//! What is kept where:
//! - The account (`Link`, no secret) in `account.json` of [`Home::dir`] (field `link`; the app keeps
//!   what its interface needs beside it, left as it is here); the app's secret and the grant in the
//!   keychain (`md.quiet.feishu`, [`auth::Keychain`]). Test runs (`QUIET_FEISHU_HOME`,
//!   `QUIET_CLOUD_HOME`, `QUIET_MD_HOME`) keep them in `secrets.json` beside it and never touch the
//!   keychain. `QUIET_FEISHU_TOKEN` (and `QUIET_FEISHU_BRAND=lark`) gives a user access token
//!   outright, for scripted tests against a test tenant.
//! - A top-level folder's connection in its `_root` metadata (`store::feishu_connection`), a page's
//!   link in its `Meta::feishu`; the folder as the engine's pages: `crate::remote::feishu::pages::StorePages`.
//! - Bases and the node map per device in `.quiet/local/<device>/feishu/<key>/` ([`state::StateDir`]).

use super::api::{Api, Fixed, SystemClock, Tokens};
use super::auth::{self, Keychain, Secrets, Session};
use super::state::{Connection, SavedParent, StateDir};
use super::{Brand, Error, Link, Parent, Result};
use crate::store::Store;
use crate::vfs;
use crate::remote::Http;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn local(p: &Path, e: impl std::fmt::Display) -> Error { Error::Local(format!("{}: {e}", p.display())) }

// ------------------------------------------------------------ the account

/// Where this device keeps its Feishu account.
#[derive(Clone, Debug)]
pub struct Home { pub dir: PathBuf, keychain: bool }

impl Default for Home { fn default() -> Self { Home::new() } }

impl Home {
    /// `QUIET_FEISHU_HOME`, else `feishu/` of cloud sync's data (`QUIET_CLOUD_HOME`, else the app
    /// data): the keychain unless a scripted run's.
    pub fn new() -> Home {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        match (var("QUIET_FEISHU_HOME"), var("QUIET_CLOUD_HOME")) {
            (Some(d), _) => Home { dir: d.into(), keychain: false },
            (None, Some(c)) => Home { dir: PathBuf::from(c).join("feishu"), keychain: false },
            (None, None) => Home { dir: crate::app_dirs::local_data_dir().join("feishu"), keychain: !cfg!(test) && var("QUIET_MD_HOME").is_none() },
        }
    }

    /// A home in `dir`, its secrets in a file there.
    pub fn at(dir: &Path) -> Home { Home { dir: dir.into(), keychain: false } }

    pub fn uses_keychain(&self) -> bool { self.keychain }

    pub fn secrets(&self) -> Arc<dyn Secrets> { if self.keychain { Arc::new(Keychain) } else { Arc::new(FileSecrets(self.dir.join("secrets.json"))) } }

    fn file(&self) -> PathBuf { self.dir.join("account.json") }

    fn saved(&self) -> serde_json::Map<String, Value> { vfs::read(self.file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

    /// Who is signed in here.
    pub fn account(&self) -> Option<Link> { self.saved().get("link").and_then(|l| serde_json::from_value(l.clone()).ok()) }

    /// The personal app made in this Feishu before (route B), kept past a sign-out so connecting
    /// again signs in to it instead of registering another.
    pub fn registered(&self, brand: Brand) -> Option<String> {
        self.saved().get(registered_key(brand)).and_then(|v| v.as_str()).map(str::to_string)
    }

    /// The account set (None: forgotten); the rest of `account.json` stays as it was.
    pub fn set_account(&self, link: Option<&Link>) -> Result<()> {
        let p = self.file();
        let mut m = self.saved();
        match link { Some(l) => { m.insert("link".into(), serde_json::to_value(l).expect("encodes")); } None => { m.remove("link"); } }
        if let Some(r) = link.and_then(registered_of) { m.insert(r.0.into(), r.1); }
        vfs::create_dir_all(&self.dir).map_err(|e| local(&self.dir, e))?;
        crate::disk::write_atomic(&p, &serde_json::to_vec_pretty(&m).expect("encodes")).map_err(|e| local(&p, e))
    }

    /// The access token a scripted run gives (`QUIET_FEISHU_TOKEN`, or what `QUIET_FEISHU_TOKEN_CMD`
    /// prints) and its brand.
    pub fn given_token() -> Option<(String, Brand)> {
        let t = std::env::var("QUIET_FEISHU_TOKEN").ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).or_else(|| token_cmd().and_then(|c| run_token_cmd(&c).ok()))?;
        Some((t, if std::env::var("QUIET_FEISHU_BRAND").is_ok_and(|b| b.eq_ignore_ascii_case("lark")) { Brand::Lark } else { Brand::Feishu }))
    }

    /// The signed-in account's tokens, refreshed as needed; or a given token.
    pub fn tokens(&self, http: Arc<dyn Http + Send + Sync>) -> Result<(Arc<dyn Tokens>, Brand)> {
        if let Some((t, b)) = Home::given_token() {
            if std::env::var_os("QUIET_FEISHU_TOKEN").is_none() && let Some(cmd) = token_cmd() { return Ok((Arc::new(Commanded { cmd, token: Mutex::new(t) }), b)) }
            return Ok((Arc::new(Fixed(t)), b))
        }
        let link = self.account().ok_or_else(|| Error::Auth("not connected to Feishu".into()))?;
        let brand = link.brand;
        let s = Session::resume(http, Arc::new(SystemClock::default()), self.secrets(), link)?.ok_or_else(|| Error::Auth("connect Feishu again".into()))?;
        Ok((Arc::new(s), brand))
    }

    /// Which of Quiet's scopes the signed-in account wasn't given (`auth::lacking`); none for a given token.
    pub fn lacking(&self, http: Arc<dyn Http + Send + Sync>) -> Vec<&'static str> {
        if Home::given_token().is_some() { return vec![] }
        let Some(link) = self.account() else { return vec![] };
        match Session::resume(http, Arc::new(SystemClock::default()), self.secrets(), link) { Ok(Some(s)) => auth::lacking(&s.grant().scope), _ => vec![] }
    }

    /// The open API as the signed-in account.
    pub fn api(&self, http: Arc<dyn Http + Send + Sync>) -> Result<Arc<Api>> {
        let (tokens, brand) = self.tokens(http.clone())?;
        Ok(Arc::new(Api::simple(brand, http, tokens)))
    }

    /// The sign-in kept for `link` forgotten here, and the account with it (the app's secret
    /// stays, so connecting again doesn't register another app).
    pub fn forget(&self, link: &Link) -> Result<()> {
        self.secrets().delete(&auth::grant_key(link));
        self.set_account(None)
    }

    /// One process at a time syncs connection `key` (the app and the CLI): None when another holds it.
    pub fn lock(&self, key: &str, wait: bool) -> Result<Option<vfs::File>> {
        let p = self.dir.join("locks").join(format!("{}.lock", key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect::<String>()));
        if let Some(d) = p.parent() { vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        let f = vfs::OpenOptions::new().create(true).truncate(false).write(true).open(&p).map_err(|e| local(&p, e))?;
        if wait { f.lock().map_err(|e| local(&p, e))?; return Ok(Some(f)) }
        match f.try_lock() { Ok(()) => Ok(Some(f)), Err(std::fs::TryLockError::WouldBlock) => Ok(None), Err(std::fs::TryLockError::Error(e)) => Err(local(&p, e)) }
    }
}

fn registered_key(b: Brand) -> &'static str { if b == Brand::Lark { "registered_lark" } else { "registered" } }
/// `account.json`'s entry naming `l`'s app when Quiet registered it (see [`Home::registered`]).
pub fn registered_of(l: &Link) -> Option<(&'static str, Value)> {
    match &l.app { super::AppSource::Registered { app_id } => Some((registered_key(l.brand), Value::String(app_id.clone()))), _ => None }
}

/// HTTP for Feishu, as cloud sync's CLI makes it.
#[cfg(not(target_os = "ios"))]
pub fn http() -> Arc<dyn Http + Send + Sync> { super::super::cloud::local::http_for(Brand::Feishu.open(), None) }

/// Secrets in a JSON file: scripted runs and test homes.
pub struct FileSecrets(pub PathBuf);
impl FileSecrets {
    fn all(&self) -> HashMap<String, String> { vfs::read(&self.0).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
}
static FILE_SECRETS: Mutex<()> = Mutex::new(());
impl Secrets for FileSecrets {
    fn get(&self, key: &str) -> Option<String> { self.all().remove(key) }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        let _g = FILE_SECRETS.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = self.all();
        m.insert(key.into(), value.into());
        if let Some(d) = self.0.parent() { vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::disk::write_atomic(&self.0, &serde_json::to_vec_pretty(&m).expect("encodes")).map_err(|e| local(&self.0, e))
    }
    fn delete(&self, key: &str) {
        let _g = FILE_SECRETS.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = self.all();
        if m.remove(key).is_some() { let _ = crate::disk::write_atomic(&self.0, &serde_json::to_vec_pretty(&m).expect("encodes")); }
    }
}

// ------------------------------------------------------------ a Feishu address

/// Where a pasted Feishu address (or token) points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A wiki space by its id (`/wiki/space/<id>`, or the bare number).
    Space(String),
    /// A wiki node (`/wiki/<token>`).
    Node(String),
    /// A drive folder (`/drive/folder/<token>`); "" = the root of My Space.
    Folder(String),
    /// A document (`/docx/<id>`).
    Doc(String),
    /// A bare token: a wiki node or a drive folder, as Feishu says when asked.
    Token(String),
}

/// What `s` names, and the brand its host says (None: no host). `space:`, `node:`, `folder:`,
/// `doc:` prefixes name the kind of a bare token; `my-space` is the root of My Space.
pub fn target(s: &str) -> Option<(Target, Option<Brand>)> {
    let s = s.trim();
    if s.is_empty() { return None }
    let ok = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    for (p, f) in [("space:", Target::Space as fn(String) -> Target), ("node:", Target::Node), ("folder:", Target::Folder), ("doc:", Target::Doc)] {
        if let Some(t) = s.strip_prefix(p) { return ok(t).then(|| (f(t.into()), None)) }
    }
    if s.eq_ignore_ascii_case("my-space") || s.eq_ignore_ascii_case("my space") { return Some((Target::Folder(String::new()), None)) }
    let Some(rest) = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")) else {
        if s.chars().all(|c| c.is_ascii_digit()) && s.len() >= 10 { return Some((Target::Space(s.into()), None)) }
        return ok(s).then(|| (Target::Token(s.into()), None));
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let brand = if host.ends_with("larksuite.com") || host.ends_with("larkoffice.com") { Brand::Lark } else if host.ends_with("feishu.cn") || host.ends_with("feishu.net") { Brand::Feishu } else { return None };
    let path = path.split(['?', '#']).next().unwrap_or("");
    let seg: Vec<&str> = path.split('/').filter(|x| !x.is_empty()).collect();
    let t = match seg.as_slice() {
        ["wiki", "space", id, ..] if ok(id) => Target::Space((*id).into()),
        ["wiki", "settings", id, ..] if ok(id) => Target::Space((*id).into()),
        ["wiki", tok, ..] if ok(tok) => Target::Node((*tok).into()),
        ["drive", "folder", tok, ..] if ok(tok) => Target::Folder((*tok).into()),
        ["drive", "home", ..] | ["drive", "me", ..] => Target::Folder(String::new()),
        ["docx", id, ..] if ok(id) => Target::Doc((*id).into()),
        _ => return None,
    };
    Some((t, Some(brand)))
}

/// A document's address on Feishu, when nothing better was kept.
pub fn doc_url(brand: Brand, doc: &str) -> String { format!("{}/docx/{doc}", match brand { Brand::Feishu => "https://feishu.cn", Brand::Lark => "https://larksuite.com" }) }

/// What [`state::Connection::root`] is as the engine's [`Parent`].
pub fn parent_of(c: &Connection) -> Option<Parent> { c.root.as_ref().map(Parent::from) }

pub fn saved(p: &Parent) -> SavedParent { SavedParent::from(p) }

// ------------------------------------------------------------ for both

/// The losses a document would have on Feishu, in a few words each (the CLI's and the dialog's list).
pub fn loss_text(l: super::lens::Loss) -> &'static str {
    use super::lens::Loss::*;
    match l {
        Properties => "properties bar", IconCover => "icon and cover", BlockColors => "block background colours", Colors => "colours outside Feishu's palette",
        Align => "justified alignment", Links => "links to headings, files or pages here", Footnotes => "footnotes", DocLinks => "@mentions of pages not on Feishu",
        Objects => "inline objects Feishu lacks", Moved => "blocks Feishu can't nest (moved after)", CalloutEmoji => "callout emoji", CalloutType => "callout types",
        NestedGrid => "columns inside columns", WideGrid => "more than 10 columns", CodeLanguage => "code languages Feishu lacks", TableCaption => "table captions",
        ExternalImage => "images from web addresses", Board => "boards (as a picture)", DataTable => "data tables (as a snapshot)", Sheet => "spreadsheets (as text)", Countdown => "countdowns", SubPages => "sub-page lists",
    }
}

/// Where a connection's per-device state goes (`key`: the top-level folder's key, or a lone document's id).
pub fn state_dir(store: &Store, key: &str) -> StateDir { StateDir::new(store.top_dir(), &crate::device::device().id, key) }

// ------------------------------------------------------------ boards and bases

/// Whiteboards and bases over one account's API, for a round's `DocOptions` / `TreeOptions`
/// (`boards`, `tables`): the app and the CLI both hand them to the engine, so 画板 and 数据表 go
/// both ways from either (docs/design/feishu-sync.md §5.3).
pub struct Extras { api: Arc<Api>, boards: super::board::Boards, bases: super::bitable::Bitable, user: String }

impl Extras {
    /// `user`: the signed-in person's open_id (Feishu puts it on sticky notes); empty asks Feishu.
    pub fn new(api: Arc<Api>, user: &str) -> Extras {
        let user = if user.is_empty() { api.call(&super::api::Call::get("/authen/v1/user_info", super::api::Class::Read)).ok().map(|v| super::api::s(&v, "open_id")).unwrap_or_default() } else { user.to_string() };
        Extras { boards: super::board::Boards { api: api.clone() }, bases: super::bitable::Bitable { api: api.clone() }, api, user }
    }

    /// `f` with the boards and the bases of a folder at `root` whose sync state is in `dir`.
    pub fn with<T>(&self, root: &Path, dir: &StateDir, f: impl FnOnce(super::engine::BoardSync<'_>, super::engine::TableSync<'_>) -> T) -> T {
        let embed = |doc: &str| super::bitable::embed(&self.api, doc, doc, -1);
        let create = |r: &Parent, p: &str, t: &str| super::engine::create_base_node(&self.api, r, p, t);
        let tables = super::engine::TableSync { feishu: &self.bases, root, dir: &dir.0, embed: &embed, create: &create, options: super::table_sync::Options::default() };
        f(super::engine::BoardSync { feishu: &self.boards, user: &self.user }, tables)
    }
}

impl Extras {
    /// The API these go through.
    pub fn api(&self) -> &Arc<Api> { &self.api }
}

// ------------------------------------------------------------ events

/// Which documents this device has asked Feishu for events of (`events::subscribe`). Feishu sends
/// a document's edits to the app's long connection only once someone subscribed it, and only an
/// owner or a manager can: the latest edited are asked, a bounded number, and the rest are found by
/// the tree's polling (§6.3).
#[derive(Default)]
pub struct Subscriptions { asked: Mutex<std::collections::HashSet<String>> }

impl Subscriptions {
    /// Asks for up to `most` of `docs` (document id, last modified), the latest first, at most
    /// `now` of them new this call; how many were asked. One Feishu refuses (not the owner) isn't
    /// asked again; the network or the rate limit stops it, to go on next time.
    pub fn ask(&self, api: &Api, mut docs: Vec<(String, u128)>, most: usize, now: usize) -> usize {
        docs.sort_by_key(|d| std::cmp::Reverse(d.1));
        let todo: Vec<String> = { let asked = self.asked.lock().unwrap_or_else(|e| e.into_inner()); docs.into_iter().take(most).map(|d| d.0).filter(|d| !asked.contains(d)).take(now).collect() };
        let mut n = 0;
        for d in todo {
            match super::events::subscribe(api, &d, "docx") {
                Err(Error::Offline(_) | Error::RateLimited { .. } | Error::Auth(_)) => break,
                r => { n += r.is_ok() as usize; self.asked.lock().unwrap_or_else(|e| e.into_inner()).insert(d); }
            }
        }
        n
    }
}

/// `app`'s long connection on a thread of its own until `stop`: each event to `on`; gone, it
/// connects again (backing off to 5 minutes); an app Feishu refuses ends it.
pub fn listen(http: Arc<dyn Http + Send + Sync>, app: auth::App, stop: Arc<std::sync::atomic::AtomicBool>, on: impl Fn(super::events::Event) + Send + 'static) {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    let _ = std::thread::Builder::new().name("feishu-feed".into()).spawn(move || {
        let mut backoff = Duration::from_secs(2);
        while !stop.load(Ordering::SeqCst) {
            match super::events::connect(&*http, &app) {
                Ok(mut feed) => {
                    backoff = Duration::from_secs(2);
                    loop {
                        if stop.load(Ordering::SeqCst) { feed.close(); return }
                        match feed.read() { Ok(Some(e)) => on(e), Ok(None) => {} Err(_) => break }
                    }
                }
                Err(Error::Auth(_)) => return,
                Err(_) => {}
            }
            let until = Instant::now() + backoff;
            while Instant::now() < until && !stop.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(250)) }
            backoff = (backoff * 2).min(Duration::from_secs(300));
        }
    });
}

fn token_cmd() -> Option<String> { std::env::var("QUIET_FEISHU_TOKEN_CMD").ok().filter(|c| !c.trim().is_empty()) }

fn run_token_cmd(cmd: &str) -> Result<String> {
    let o = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).stderr(std::process::Stdio::null()).output().map_err(|e| Error::Auth(format!("QUIET_FEISHU_TOKEN_CMD: {e}")))?;
    let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if !o.status.success() || t.is_empty() { return Err(Error::Auth("QUIET_FEISHU_TOKEN_CMD gave no token".into())) }
    Ok(t)
}

/// Tokens a scripted run's command hands out (`QUIET_FEISHU_TOKEN_CMD`, e.g. a helper that keeps
/// a test account's grant): asked again when Feishu turns the current one down, so a long run
/// renews as a signed-in one does.
struct Commanded { cmd: String, token: Mutex<String> }
impl Tokens for Commanded {
    fn access(&self) -> Result<String> { Ok(self.token.lock().unwrap_or_else(|e| e.into_inner()).clone()) }
    fn renew(&self, stale: &str) -> Result<String> {
        let mut t = self.token.lock().unwrap_or_else(|e| e.into_inner());
        if *t != stale { return Ok(t.clone()) }
        let fresh = run_token_cmd(&self.cmd)?;
        if fresh == stale { return Err(Error::Auth("the Feishu sign-in expired".into())) }
        *t = fresh;
        Ok(t.clone())
    }
}
