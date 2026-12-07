//! `quiet feishu …`: two-way sync with Feishu (Lark) docs and wiki from the command line
//! (docs/design/feishu-sync.md §7, §9 L8). The CLI and the app on one computer are one device:
//! the same account (`remote::feishu::local::Home`, its secrets in the keychain), the same
//! connections (in the library's metadata) and per-device state, and a lock per connection so
//! the two never sync it at the same time.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fdl_core::remote::Error;
use fdl_core::remote::cloud::conflict;
use fdl_core::remote::feishu::api::{Api, SystemClock};
use fdl_core::remote::feishu::auth::{self, App, DeviceFlow, Registration, Session};
use fdl_core::remote::feishu::engine::{self, Assets, DocOptions, FolderAssets, LocalDoc, Pages, TreeOptions};
use fdl_core::remote::feishu::local::{self, Home, Target};
use fdl_core::feishu_pages::StorePages;
use fdl_core::remote::feishu::state::{Connection, PageLink, Reason, SyncState};
use fdl_core::remote::feishu::tree::{Space, Tree};
use fdl_core::remote::feishu::{self as fs, AppSource, Brand, FeishuDoc, FeishuMedia, FeishuTree, Link, Node, NodeKind, Parent};
use fdl_core::store::Store;
use fdl_core::top_folders::{TopFolderEntry, TopFolders};
use serde_json::{Value, json};

use crate::Args;
use crate::fail::{Fail, R, fail};

// ------------------------------------------------------------ Feishu, real or not

/// Feishu as the commands use it: the real client, or `FakeFeishu` in tests.
pub trait Remote: FeishuDoc + FeishuTree + FeishuMedia {
    fn spaces(&self) -> fs::Result<Vec<Space>>;
    /// A wiki node by its token: its space and the node.
    fn wiki_node(&self, token: &str) -> fs::Result<(String, Node)>;
    fn brand(&self) -> Brand;
    /// Whiteboards and bases (`None` in tests: 画板 and 数据表 stay as they are).
    fn extras(&self) -> Option<&local::Extras> { None }
    /// The sign-in lacks the 多维表格 scope: 数据表 stay as they are until `login` again.
    fn no_bases(&self) -> bool { false }
}

struct Real { api: Arc<Api>, doc: fs::doc::DocsAi, tree: Tree, media: fs::media::Media, extras: std::sync::OnceLock<local::Extras>, user: String, no_bases: bool }

impl Real {
    fn new(api: Arc<Api>, user: String, no_bases: bool) -> Real { Real { doc: fs::doc::DocsAi::new(api.clone()), tree: Tree::new(api.clone()), media: fs::media::Media::new(api.clone()), api, extras: Default::default(), user, no_bases } }
}

impl FeishuDoc for Real {
    fn fetch(&self, doc: &str) -> fs::Result<fs::Fetched> { self.doc.fetch(doc) }
    fn revision(&self, doc: &str) -> fs::Result<fs::Revision> { self.doc.revision(doc) }
    fn apply(&self, doc: &str, base: fs::Revision, ops: &[fs::Op], token: &str) -> fs::Result<fs::Applied> { self.doc.apply(doc, base, ops, token) }
    fn create(&self, parent: &Parent, xml: &str) -> fs::Result<String> { FeishuDoc::create(&self.doc, parent, xml) }
}
impl FeishuTree for Real {
    fn children(&self, root: &Parent, parent: &str) -> fs::Result<Vec<Node>> { self.tree.children(root, parent) }
    fn create(&self, root: &Parent, parent: &str, title: &str) -> fs::Result<Node> { FeishuTree::create(&self.tree, root, parent, title) }
    fn rename(&self, root: &Parent, node: &Node, title: &str) -> fs::Result<()> { self.tree.rename(root, node, title) }
    fn move_to(&self, root: &Parent, node: &Node, parent: &str) -> fs::Result<()> { self.tree.move_to(root, node, parent) }
    fn delete(&self, node: &Node) -> fs::Result<()> { self.tree.delete(node) }
    fn make_folder(&self, root: &Parent, parent: &str, title: &str) -> fs::Result<Node> { self.tree.make_folder(root, parent, title) }
}
impl FeishuMedia for Real {
    fn download(&self, token: &str) -> fs::Result<Vec<u8>> { self.media.download(token) }
    fn put_image(&self, doc: &str, block: &str, name: &str, bytes: &[u8]) -> fs::Result<String> { self.media.put_image(doc, block, name, bytes) }
    fn put_file(&self, doc: &str, block: &str, name: &str, bytes: &[u8]) -> fs::Result<String> { self.media.put_file(doc, block, name, bytes) }
}
impl Remote for Real {
    fn spaces(&self) -> fs::Result<Vec<Space>> { self.tree.spaces() }
    fn wiki_node(&self, token: &str) -> fs::Result<(String, Node)> { self.tree.wiki_node(token) }
    fn brand(&self) -> Brand { self.api.brand }
    fn extras(&self) -> Option<&local::Extras> { Some(self.extras.get_or_init(|| local::Extras::new(self.api.clone(), &self.user))) }
    fn no_bases(&self) -> bool { self.no_bases }
}

fn err(e: Error) -> Fail {
    match e {
        Error::Auth(m) => fail("signed_out", format!("Feishu: {m}")).hint("`quiet feishu login` connects Feishu"),
        Error::Offline(m) => fail("offline", format!("can't reach Feishu: {m}")).hint("check the network; edits stay here and go up on the next sync"),
        Error::NotFound(m) => fail("not_found", format!("Feishu: {m}")).hint("check the address, and that this account can open it"),
        Error::RateLimited { .. } => fail("rate_limited", "Feishu is limiting requests just now").hint("try again in a minute"),
        Error::Upgrade => fail("upgrade", "Feishu needs a newer Quiet").hint("update Quiet"),
        Error::Local(m) => fail("io", m),
        e => fail("feishu", e.to_string()),
    }
}

fn real(home: &Home) -> R<Real> {
    let no_bases = home.lacking(local::http()).contains(&"bitable:app");
    if no_bases { eprintln!("quiet: this Feishu sign-in can't reach 多维表格 yet, so data tables wait; `quiet feishu login` again to allow it") }
    Ok(Real::new(home.api(local::http()).map_err(err)?, home.account().filter(|_| Home::given_token().is_none()).map(|l| l.user_open_id).unwrap_or_default(), no_bases))
}

// ------------------------------------------------------------ the library side

/// A top-level folder open for writing, as Feishu sync sees it (`feishu_pages::StorePages`).
struct Lib { top: TopFolderEntry, pages: StorePages }

impl Lib {
    fn store(&self) -> std::cell::RefMut<'_, Store> { self.pages.store() }
    fn entries(&self) -> Vec<fdl_core::store::Entry> { self.store().list() }
    fn rel_of(&self, id: &str) -> String { self.entries().into_iter().find(|e| e.id == id).map(|e| e.meta.rel).unwrap_or_default() }
    /// The folder's connection (in its `_root`, the same on every device).
    fn connection(&self) -> Option<Connection> { fdl_core::store::feishu_connection(&self.top.path) }
}

fn open(top: &TopFolderEntry) -> R<Lib> {
    let s = crate::session::open_top(top).map_err(|e| fail("unavailable", format!("{}: {e:#}", top.path.display())))?;
    Ok(Lib { top: top.clone(), pages: StorePages::new(s) })
}

/// The top-level folders: `--library DIR` alone, else every one Quiet has open.
fn tops(a: &Args) -> R<Vec<TopFolderEntry>> {
    #[cfg(test)]
    if let Some(t) = tests::TOPS.with(|t| t.borrow().clone()) { return Ok(t) }
    let t = match a.get("library") {
        Some(d) => vec![TopFolderEntry { key: "library".into(), path: PathBuf::from(d), bookmark: None, added: 0 }],
        None => TopFolders::entries().0,
    };
    if t.is_empty() { return Err(fail("no_library", "Quiet has no folders open on this computer").hint("`quiet folders add PATH`, or pass --library DIR")) }
    Ok(t)
}

fn name_of(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string()) }

/// What a path given on the command line is in the library.
enum Spot { Folder(Option<String>), Doc(String) }

/// `spec`: a path on disk, or `TOP/rest` (TOP a top-level folder's name or key; alone with
/// `--library`, the rest only). Folders and documents both; a document by its file name with or
/// without the extension, or its title.
fn locate(a: &Args, spec: &str) -> R<(Lib, Spot)> {
    let tops = tops(a)?;
    let disk = std::path::absolute(spec).ok().filter(|p| p.exists()).map(|p| p.canonicalize().unwrap_or(p));
    let (top, rel) = 'f: {
        if let Some(p) = &disk {
            for t in &tops { if let Ok(r) = p.strip_prefix(t.path.canonicalize().unwrap_or(t.path.clone())) { break 'f (t.clone(), r.to_string_lossy().replace('\\', "/")) } }
        }
        let spec = spec.trim_matches('/');
        let (first, rest) = spec.split_once('/').unwrap_or((spec, ""));
        if let Some(t) = tops.iter().find(|t| t.key == first || name_of(&t.path).eq_ignore_ascii_case(first)) { break 'f (t.clone(), rest.to_string()) }
        if tops.len() == 1 { break 'f (tops[0].clone(), spec.to_string()) }
        return Err(fail("not_found", format!("no top-level folder for {spec:?}")).hint("`quiet folders` lists them; or pass a path on disk"));
    };
    let lib = open(&top)?;
    if rel.is_empty() { return Ok((lib, Spot::Folder(None))) }
    let entries = lib.entries();
    let stem = |r: &str| r.rsplit_once('.').map_or(r.to_string(), |(s, _)| s.to_string());
    let found = entries.iter().find(|e| !e.meta.local() && e.meta.folder.is_some() && e.meta.rel == rel).map(|e| Spot::Folder(Some(e.id.clone())))
        .or_else(|| entries.iter().find(|e| !e.meta.local() && e.meta.folder.is_none() && (e.meta.rel == rel || stem(&e.meta.rel) == rel)).map(|e| Spot::Doc(e.id.clone())))
        .or_else(|| {
            let (dir, last) = rel.rsplit_once('/').unwrap_or(("", &rel));
            let hits: Vec<_> = entries.iter().filter(|e| !e.meta.local() && e.meta.folder.is_none() && e.title == last && e.meta.rel.rsplit_once('/').map_or("", |x| x.0) == dir).collect();
            (hits.len() == 1).then(|| Spot::Doc(hits[0].id.clone()))
        });
    match found { Some(s) => Ok((lib, s)), None => Err(fail("not_found", format!("nothing at {rel:?} in {}", name_of(&top.path))).hint("`quiet ls FOLDER` lists what is there")) }
}

/// The folder's path as shown: the top-level folder's name and the rest.
fn shown(lib: &Lib, rel: &str) -> String { if rel.is_empty() { name_of(&lib.top.path) } else { format!("{}/{rel}", name_of(&lib.top.path)) } }

/// What syncs with Feishu in a top-level folder: the whole folder (its connection), or, in one
/// that isn't connected, single documents pulled from a Feishu link (their page link alone).
#[derive(Clone)]
struct Linked { key: String, rel: String, url: String, conn: Option<Connection>, lone: Option<(String, PageLink)> }

fn linked(lib: &Lib) -> Vec<Linked> {
    if let Some(c) = lib.connection() { return vec![Linked { key: lib.top.key.clone(), rel: String::new(), url: c.url.clone(), conn: Some(c), lone: None }] }
    lib.entries().into_iter().filter(|e| !e.meta.local()).filter_map(|e| {
        let l = e.meta.feishu.clone().filter(|l| !l.obj.is_empty())?;
        Some(Linked { key: e.id.clone(), rel: e.meta.rel.clone(), url: page_url(lib, &l), conn: None, lone: Some((e.id, l)) })
    }).collect()
}

/// A page's address on Feishu: the one kept, else its node's or its document's.
fn page_url(lib: &Lib, l: &PageLink) -> String {
    let brand = lib.connection().map_or(Brand::Feishu, |c| c.brand);
    if !l.url.is_empty() { l.url.clone() } else if !l.node.is_empty() { format!("{}/wiki/{}", web(brand), l.node) } else if !l.obj.is_empty() { local::doc_url(brand, &l.obj) } else { String::new() }
}

// ------------------------------------------------------------ where on Feishu

/// A connection's root on Feishu for `spec`, with its title and address.
struct Place { root: Parent, url: String, title: String }

fn place(f: &dyn Remote, spec: &str) -> R<Place> {
    let (t, _) = local::target(spec).ok_or_else(|| fail("bad_args", format!("{spec:?} isn't a Feishu address")).hint("a wiki space or node, or a drive folder: its link, or space:ID, node:TOKEN, folder:TOKEN, my-space"))?;
    match t {
        Target::Space(id) => {
            let name = f.spaces().ok().and_then(|ss| ss.into_iter().find(|s| s.id == id)).map(|s| s.name).unwrap_or_else(|| id.clone());
            Ok(Place { url: space_url(f.brand(), &id), root: Parent::Wiki { space: id, node: String::new() }, title: name })
        }
        Target::Node(tok) => node_place(f, &tok),
        Target::Folder(tok) => Ok(Place { url: if tok.is_empty() { String::new() } else { format!("{}/drive/folder/{tok}", web(f.brand())) }, title: if tok.is_empty() { "My Space".into() } else { tok.clone() }, root: Parent::Folder(tok) }),
        Target::Token(tok) => node_place(f, &tok).or_else(|_| Ok(Place { url: format!("{}/drive/folder/{tok}", web(f.brand())), title: tok.clone(), root: Parent::Folder(tok) })),
        Target::Doc(_) => Err(fail("bad_args", "that is a single document").hint("`quiet feishu pull URL [FOLDER]` makes a document from it and keeps it synced")),
    }
}

fn node_place(f: &dyn Remote, tok: &str) -> R<Place> {
    let (space, n) = f.wiki_node(tok).map_err(err)?;
    let url = if n.url.is_empty() { format!("{}/wiki/{}", web(f.brand()), n.token) } else { n.url.clone() };
    Ok(Place { root: Parent::Wiki { space, node: n.token.clone() }, url, title: n.title })
}

fn web(b: Brand) -> &'static str { match b { Brand::Feishu => "https://feishu.cn", Brand::Lark => "https://larksuite.com" } }
fn space_url(b: Brand, id: &str) -> String { format!("{}/wiki/space/{id}", web(b)) }

fn root_text(p: &Parent) -> String { match p { Parent::Wiki { space, node } if node.is_empty() => format!("space:{space}"), Parent::Wiki { node, .. } => format!("node:{node}"), Parent::Folder(t) if t.is_empty() => "my-space".into(), Parent::Folder(t) => format!("folder:{t}") } }

/// Every node under `root`, parents first, as far as `depth` levels (0: all).
fn nodes(f: &dyn Remote, root: &Parent, depth: usize) -> fs::Result<Vec<(usize, Node)>> {
    let mut out = vec![];
    fn walk(f: &dyn Remote, root: &Parent, parent: &str, level: usize, depth: usize, out: &mut Vec<(usize, Node)>) -> fs::Result<()> {
        for n in f.children(root, parent)? {
            let more = n.has_child && (depth == 0 || level + 1 < depth) && n.title != engine::TRASH_TITLE;
            let t = n.token.clone();
            out.push((level, n));
            if more { walk(f, root, &t, level + 1, depth, out)? }
        }
        Ok(())
    }
    walk(f, root, "", 0, depth, &mut out)?;
    Ok(out)
}

fn kind_name(k: &NodeKind) -> String { match k { NodeKind::Other(o) => o.clone(), k => serde_json::to_value(k).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default() } }

// ------------------------------------------------------------ the last state of each connection

/// `<home>/status.json`: what each connection's last sync left (by top-level folder key and connection key).
fn status_file(home: &Home) -> PathBuf { home.dir.join("status.json") }
fn last_states(home: &Home) -> serde_json::Map<String, Value> { std::fs::read(status_file(home)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
fn set_last_state(home: &Home, top: &str, key: &str, state: &SyncState, losses: &[String]) {
    let mut m = last_states(home);
    m.insert(format!("{top}/{key}"), json!({ "state": state, "losses": losses }));
    let _ = std::fs::create_dir_all(&home.dir);
    let _ = std::fs::write(status_file(home), serde_json::to_vec_pretty(&m).unwrap_or_default());
}
fn last_state(home: &Home, top: &str, key: &str) -> SyncState { last_states(home).get(&format!("{top}/{key}")).and_then(|v| serde_json::from_value(v["state"].clone()).ok()).unwrap_or_default() }

fn state_line(s: &SyncState) -> String {
    match s {
        SyncState::Off => "not synced yet".into(),
        SyncState::Synced { at } => format!("synced {}", ago(*at)),
        SyncState::Syncing { done, total, wait: Some(_) } => format!("waiting for Feishu's rate limit ({done}/{total})"),
        SyncState::Syncing { done, total, .. } => format!("syncing {done}/{total}"),
        SyncState::Offline => "offline (edits stay here)".into(),
        SyncState::Attention(r) => format!("needs you: {}", reason(r)),
    }
}

fn reason(r: &Reason) -> String {
    match r {
        Reason::SignIn => "connect Feishu again (`quiet feishu login`)".into(),
        Reason::ReadOnly => "this account may only read it: changes come down, none go up".into(),
        Reason::Gone => "it is gone from Feishu, or hidden from this account".into(),
        Reason::Unsyncable { items } => format!("Feishu refused: {}", items.join("; ")),
        Reason::Upgrade => "update Quiet".into(),
        Reason::Local { message } | Reason::Other { message } => message.clone(),
    }
}

fn ago(ms: u64) -> String {
    let s = fdl_core::remote::cloud::now().saturating_sub(ms) / 1000;
    match s { 0..60 => "just now".into(), 60..3600 => format!("{} min ago", s / 60), 3600..86400 => format!("{} h ago", s / 3600), _ => format!("{} days ago", s / 86400) }
}

// ------------------------------------------------------------ one sync

/// A page of a library as one document (a lone document's sync).
struct One<'a> { pages: &'a StorePages, id: String }
impl LocalDoc for One<'_> {
    fn read(&self) -> fs::Result<Option<Vec<u8>>> { self.pages.read(&self.id) }
    fn write(&self, bytes: &[u8]) -> fs::Result<()> { self.pages.write(&self.id, bytes) }
}

fn token() -> String { uuid::Uuid::new_v4().to_string() }

/// `go` with Feishu's whiteboards and bases when `f` has them.
fn rich<T>(f: &dyn Remote, lib: &Lib, dir: &fdl_core::remote::feishu::state::StateDir, go: impl FnOnce(Option<engine::BoardSync<'_>>, Option<engine::TableSync<'_>>) -> T) -> T {
    match f.extras() { Some(x) => x.with(&lib.top.path, dir, |b, t| go(Some(b), (!f.no_bases()).then_some(t))), None => go(None, None) }
}

/// One round of `l` in `lib`; its result as JSON (written to the status file too).
/// How a sync tells its progress on stderr: `folder: 120/10135` lines, JSON Lines with --json
/// (`{"event":"progress",…}`; stdout keeps only the result), nothing with --quiet.
#[derive(Clone, Copy)]
enum Tell { Lines, Json, Quiet }
impl Tell { fn of(a: &crate::Args) -> Tell { if a.has("quiet") { Tell::Quiet } else if a.has("json") { Tell::Json } else { Tell::Lines } } }

fn sync_one(home: &Home, f: &dyn Remote, lib: &Lib, l: &Linked, tell: Tell) -> R<Value> {
    let name = shown(lib, &l.rel);
    // The app takes the same lock: the two never sync it at once.
    let Some(_lock) = home.lock(&format!("{}-{}", lib.top.key, l.key), false).map_err(err)? else {
        return Ok(json!({ "folder": name, "skipped": "Quiet is syncing it right now" }));
    };
    let dir = local::state_dir(&lib.store(), &l.key);
    let assets_dir = FolderAssets { root: lib.top.path.clone() };
    let assets = || Some(Assets { feishu: f, local: &assets_dir });
    let now = fdl_core::remote::cloud::now();
    let mut v = json!({ "folder": name, "feishu": l.url });
    let r: fs::Result<Vec<conflict::Conflict>> = match (&l.lone, &l.conn) {
        (Some((id, link)), _) => {
            v["document"] = json!(name);
            rich(f, lib, &dir, |boards, tables| engine::sync_doc(f, &One { pages: &lib.pages, id: id.clone() }, &dir, &link.obj, &DocOptions { path: &l.rel, now, token: &token, assets: assets(), boards, tables, pages: None })).map(|o| {
                v["wrote"] = json!(o.wrote); v["pushed"] = json!(o.pushed); v["busy"] = json!(o.busy);
                if !o.warnings.is_empty() { v["warnings"] = json!(o.warnings) }
                o.conflict.into_iter().collect()
            })
        }
        (None, Some(conn)) => {
            let root = local::parent_of(conn).ok_or_else(|| fail("feishu", "this connection names no place on Feishu"))?;
            let web = engine::web_of(&conn.url).or_else(|| engine::web_of(&l.url));
            let last = std::cell::Cell::new(u64::MAX);
            let progress = |done: u64, total: u64| if total > 20 && done != last.get() && (done.is_multiple_of(10) || done == total) {
                last.set(done);
                match tell { Tell::Lines => eprintln!("{name}: {done}/{total}"), Tell::Json => eprintln!("{}", json!({ "event": "progress", "folder": name, "done": done, "total": total })), Tell::Quiet => {} }
            };
            rich(f, lib, &dir, |boards, tables| engine::sync_tree(f, f, &lib.pages, &dir, &root, &TreeOptions { now, token: &token, progress: &progress, delete_on_feishu: conn.delete_on_feishu, assets: assets(), boards, tables, web: web.as_deref() })).map(|o| {
                for (k, n) in [("pulled", o.pulled), ("pushed", o.pushed), ("renamed", o.renamed), ("moved", o.moved), ("trashed_here", o.trashed_here), ("trashed_there", o.trashed_there), ("docs", o.docs), ("waiting", o.waiting)] { v[k] = json!(n) }
                if !o.failed.is_empty() { v["failed"] = json!(o.failed.iter().map(|(p, e)| json!({ "path": p, "error": e })).collect::<Vec<_>>()) }
                o.conflicts
            })
        }
        (None, None) => return Err(fail("not_linked", format!("{name} doesn't sync with Feishu"))),
    };
    let state = match &r { Ok(_) => SyncState::Synced { at: now }, Err(e) => SyncState::of_error(e) };
    set_last_state(home, &lib.top.key, &l.key, &state, &[]);
    let conflicts = r.map_err(err)?;
    for c in &conflicts { conflict::save(&fdl_core::store::local_data_dir(), &lib.top.key, c).map_err(err)?; }
    v["conflicts"] = json!(conflicts.len());
    v["state"] = json!(state);
    Ok(v)
}

/// The app whose event feed `--watch` listens to: the signed-in one (routes B and C), or for
/// scripts with QUIET_FEISHU_TOKEN, QUIET_FEISHU_APP_ID with QUIET_FEISHU_APP_SECRET.
fn feed_app(home: &Home) -> Option<App> {
    if let (Ok(id), Ok(secret)) = (std::env::var("QUIET_FEISHU_APP_ID"), std::env::var("QUIET_FEISHU_APP_SECRET")) {
        let brand = Home::given_token().map(|t| t.1).unwrap_or_default();
        return Some(App { brand, id, secret });
    }
    if Home::given_token().is_some() { return None }
    let l = home.account()?;
    let (AppSource::Registered { app_id } | AppSource::Custom { app_id }) = &l.app else { return None };
    auth::kept_app(&*home.secrets(), l.brand, app_id)
}

/// Every synced document in the folders given (document id, last modified).
fn linked_docs(a: &Args) -> Vec<(String, u128)> {
    let Ok(tops) = tops(a) else { return vec![] };
    tops.iter().filter_map(|t| open(t).ok()).flat_map(|lib| lib.pages.list().unwrap_or_default()).filter(|p| !p.external && p.table.is_none()).filter_map(|p| Some((p.link?.obj, p.modified))).filter(|d| !d.0.is_empty()).collect()
}

fn sync_text(v: &Value) -> String {
    if let Some(s) = v["skipped"].as_str() { return format!("{}\tskipped: {s}\n", v["folder"].as_str().unwrap_or("")) }
    let mut parts = vec![];
    for (k, label) in [("pulled", "new here"), ("pushed", "new on Feishu"), ("docs", "changed"), ("renamed", "renamed"), ("moved", "moved"), ("trashed_here", "to Quiet's trash"), ("trashed_there", "to 从 Quiet 删除"), ("pushed_ops", "")] {
        if let Some(n) = v[k].as_u64().filter(|n| *n > 0) && !label.is_empty() { parts.push(format!("{n} {label}")) }
    }
    if v["wrote"] == true { parts.push("took Feishu's changes".into()) }
    if v["pushed"].is_u64() && v["document"].is_string() && v["pushed"].as_u64() > Some(0) { parts.retain(|p| !p.ends_with("new on Feishu")); parts.push("sent changes".into()) }
    if let Some(n) = v["conflicts"].as_u64().filter(|n| *n > 0) { parts.push(format!("{n} conflict(s) kept for you to pick in Quiet")) }
    if let Some(n) = v["failed"].as_array().map(Vec::len).filter(|n| *n > 0) { parts.push(format!("{n} failed")) }
    let mut s = format!("{}\tsynced{}\n", v["folder"].as_str().unwrap_or(""), if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) });
    for x in v["failed"].as_array().into_iter().flatten() { s += &format!("  {}: {}\n", x["path"].as_str().unwrap_or(""), x["error"].as_str().unwrap_or("")) }
    s
}

// ------------------------------------------------------------ signing in

fn ask(prompt: &str) -> Option<String> {
    use std::io::Write;
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut s = String::new();
    (std::io::stdin().read_line(&mut s).ok()? > 0).then(|| s.trim().to_string())
}

/// What to scan or open, on stderr (stdout stays the result): a QR code in a terminal, and the link.
fn show(what: &str, url: &str, code: &str, json_out: bool) {
    use std::io::IsTerminal;
    if json_out { eprintln!("{}", json!({ "event": "confirm", "what": what, "url": url, "user_code": code })); return }
    eprintln!("{what}: scan with the Feishu app, or open\n{url}");
    if std::io::stderr().is_terminal() { eprintln!("{}", fdl_core::remote::cloud::local::qr_text(url)); }
    if !code.is_empty() { eprintln!("Code: {code}"); }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let c = std::process::Command::new("/usr/bin/open").arg(url).status();
    #[cfg(target_os = "windows")]
    let c = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let c = std::process::Command::new("xdg-open").arg(url).status();
    let _ = c;
}

fn login(home: &Home, a: &Args, json_out: bool) -> R<Link> {
    let http = local::http();
    let clock = SystemClock::default();
    let brand = if a.has("lark") { Brand::Lark } else { Brand::Feishu };
    let secrets = home.secrets();
    let never = || false;
    let (app, source, open_id) = match a.get("app") {
        // Route C: the person's own app; its secret piped in, typed, or kept from before.
        Some(id) => {
            let secret = match auth::kept_app(&*secrets, brand, id) {
                Some(k) if !a.has("secret-stdin") => k.secret,
                _ => {
                    use std::io::{IsTerminal, Read};
                    let s = if a.has("secret-stdin") || !std::io::stdin().is_terminal() { let mut s = String::new(); std::io::stdin().read_to_string(&mut s)?; s } else { ask("App Secret: ").unwrap_or_default() };
                    s.trim().to_string()
                }
            };
            if secret.is_empty() { return Err(fail("usage", "this needs the app's App Secret").hint("pipe it in: quiet feishu login --app ID --secret-stdin < secret.txt")) }
            (App { brand, id: id.into(), secret }, AppSource::Custom { app_id: id.into() }, String::new())
        }
        // Route B: the personal app made for this person before (as the app does: its open_id, and so
        // the folders' links, stay the same), else Feishu registers one (a code to confirm); then they sign in to it.
        None if let Some(app) = home.account().and_then(|l| match l.app { AppSource::Registered { app_id } if l.brand == brand => Some(app_id), _ => None }).or_else(|| home.registered(brand)).and_then(|id| auth::kept_app(&*secrets, brand, &id)) => {
            let id = app.id.clone();
            (app, AppSource::Registered { app_id: id }, String::new())
        }
        None => {
            let mut reg = Registration::begin(&*http, brand).map_err(err)?;
            show("Make Quiet's app in your Feishu", &reg.shown.url, &reg.shown.user_code, json_out);
            let expires = reg.shown.expires_in;
            let done = auth::wait(&clock, expires, &never, || { let p = reg.poll(&*http)?; Ok((p, reg.interval)) }).map_err(err)?;
            auth::keep_app(&*secrets, &done.app).map_err(err)?;
            let id = done.app.id.clone();
            (done.app, AppSource::Registered { app_id: id }, done.open_id)
        }
    };
    let _ = open_id;
    let grant = if matches!(source, AppSource::Custom { .. }) && !a.has("device-code") {
        auth::keep_app(&*secrets, &app).map_err(err)?;
        let b = auth::Browser::begin(&app, auth::SCOPES, auth::PORT).map_err(err)?;
        if json_out { eprintln!("{}", json!({ "event": "browser", "url": b.url, "redirect": auth::redirect_uri(auth::PORT) })); } else { eprintln!("Opening the browser to connect Feishu. If it doesn't open, go to:\n{}\n(the app must list {} as a redirect URL)", b.url, auth::redirect_uri(auth::PORT)); }
        open_browser(&b.url);
        b.wait(&*http, &clock, &never).map_err(err)?
    } else {
        let mut d = DeviceFlow::begin(&*http, &app, auth::SCOPES).map_err(err)?;
        show("Allow Quiet to use your Feishu docs", &d.shown.url, &d.shown.user_code, json_out);
        let expires = d.shown.expires_in;
        auth::wait(&clock, expires, &never, || { let p = d.poll(&*http, fdl_core::remote::cloud::now() / 1000)?; Ok((p, d.interval)) }).map_err(err)?
    };
    let user = auth::user_info(&*http, app.brand, &grant.access).map_err(err)?;
    let link = Link { brand: app.brand, tenant: user.tenant, user_open_id: user.open_id, user_name: user.name, app: source };
    if let Some(old) = home.account().filter(|o| o.user_open_id != link.user_open_id || o.app != link.app) { secrets.delete(&auth::grant_key(&old)) }
    Session::start(http, Arc::new(clock), secrets, link.clone(), auth::Refresher::App(app), grant).map_err(err)?;
    home.set_account(Some(&link)).map_err(err)?;
    Ok(link)
}

fn account_json(l: &Link) -> Value {
    json!({ "brand": l.brand, "name": l.user_name, "open_id": l.user_open_id, "tenant": l.tenant, "app": l.app })
}

// ------------------------------------------------------------ the commands

/// `quiet feishu SUBCOMMAND …`.
pub fn feishu(a: &Args, out: &mut String) -> R<()> {
    let home = Home::new();
    let json_out = a.has("json");
    let sub = a.pos.first().map(String::as_str).unwrap_or("status");
    match sub {
        "login" => {
            if Home::given_token().is_some() { return Err(fail("token_given", "QUIET_FEISHU_TOKEN gives a token: there is nothing to sign in to").hint("unset it to sign in")) }
            let l = login(&home, a, json_out)?;
            *out += &if json_out { format!("{}\n", account_json(&l)) } else { format!("connected to {} as {}\nnext: `quiet feishu spaces`, then `quiet feishu link FOLDER FEISHU-ADDRESS`\n", if l.brand == Brand::Lark { "Lark" } else { "Feishu" }, l.user_name) };
            Ok(())
        }
        "logout" => {
            let Some(l) = home.account() else { *out += if json_out { "{\"signed_out\":false}\n" } else { "not connected to Feishu\n" }; return Ok(()) };
            home.forget(&l).map_err(err)?;
            *out += &if json_out { format!("{}\n", json!({ "signed_out": true, "name": l.user_name })) } else { format!("disconnected {} (connected folders keep their settings; `quiet feishu login` picks them up again)\n", l.user_name) };
            Ok(())
        }
        "whoami" => {
            let http = local::http();
            let (tokens, brand) = home.tokens(http.clone()).map_err(err)?;
            let access = tokens.access().map_err(err)?;
            let u = auth::user_info(&*http, brand, &access).map_err(err)?;
            let kept = home.account();
            let v = json!({ "brand": brand, "name": u.name, "open_id": u.open_id, "tenant": u.tenant, "app": kept.as_ref().map(|k| json!(k.app)), "token_given": Home::given_token().is_some() });
            *out += &if json_out { format!("{v}\n") } else { format!("{} ({}){}\n", u.name, if brand == Brand::Lark { "Lark" } else { "Feishu" }, if Home::given_token().is_some() { ", token from QUIET_FEISHU_TOKEN" } else { "" }) };
            Ok(())
        }
        _ => {
            let f = real(&home)?;
            run(&home, &f, a, out)
        }
    }
}

/// The commands that need Feishu itself, against `f` (the tests give a fake).
pub fn run(home: &Home, f: &dyn Remote, a: &Args, out: &mut String) -> R<()> {
    let json_out = a.has("json");
    let sub = a.pos.first().map(String::as_str).unwrap_or("status");
    let arg = |i: usize, what: &str| a.pos.get(i).map(String::as_str).ok_or_else(|| fail("usage", format!("missing {what}")).hint("`quiet help feishu` shows how to call it"));
    match sub {
        "spaces" => {
            let ss = f.spaces().map_err(err)?;
            *out += &if json_out { format!("{}\n", json!(ss.iter().map(|s| json!({ "id": s.id, "name": s.name, "description": s.description, "url": space_url(f.brand(), &s.id) })).collect::<Vec<_>>())) }
                else if ss.is_empty() { "no wiki spaces this account can see\n".into() } else { ss.iter().map(|s| format!("{}\t{}\n", s.id, s.name)).collect() };
            Ok(())
        }
        "tree" | "ls" => {
            let p = place(f, arg(1, "a wiki space or node, or a drive folder")?)?;
            let depth = if a.has("recursive") { 0 } else { a.get("depth").map(|d| d.parse::<usize>().map_err(|_| fail("bad_args", "--depth takes a number"))).transpose()?.unwrap_or(1) };
            let ns = nodes(f, &p.root, depth).map_err(err)?;
            *out += &if json_out { format!("{}\n", json!({ "root": root_text(&p.root), "title": p.title, "url": p.url, "nodes": ns.iter().map(|(l, n)| json!({ "depth": l, "token": n.token, "obj": n.obj, "kind": kind_name(&n.kind), "title": n.title, "has_child": n.has_child, "url": n.url })).collect::<Vec<_>>() })) }
                else { let mut s = format!("{}\n", p.title); for (l, n) in &ns { s += &format!("{}{}\t{}\t{}{}\n", "  ".repeat(l + 1), n.title, kind_name(&n.kind), n.token, if n.has_child && depth != 0 && l + 1 >= depth { " …" } else { "" }) } s };
            Ok(())
        }
        "link" => {
            let pairs = link_pairs(a)?;
            let mut results = vec![];
            let mut failed = 0;
            for (folder, to) in &pairs {
                match link(home, f, a, folder, to) {
                    Ok(v) => { if !json_out { *out += &link_text(&v) } results.push(v) }
                    Err(e) if pairs.len() > 1 => { failed += 1; if !json_out { *out += &format!("{folder}\t{}\n", e.message) } results.push(json!({ "folder": folder, "to": to, "error": e.json()["error"] })) }
                    Err(e) => return Err(e),
                }
            }
            if json_out { *out += &format!("{}\n", if pairs.len() == 1 { results.pop().unwrap() } else { json!({ "results": results }) }) }
            if failed > 0 { return Err(fail("partial", format!("{failed} of {} could not be linked", pairs.len()))) }
            Ok(())
        }
        "unlink" => {
            if a.pos.len() < 2 { return Err(fail("usage", "unlink needs a connected folder or document")) }
            let mut results = vec![];
            for spec in &a.pos[1..] {
                let v = unlink(a, spec, a.has("dry-run"))?;
                if !json_out { *out += &format!("{}\t{}\n", v["folder"].as_str().unwrap_or(""), if a.has("dry-run") { "would no longer sync with Feishu" } else { "no longer syncs with Feishu (both sides keep their copies)" }) }
                results.push(v);
            }
            if json_out { *out += &format!("{}\n", if results.len() == 1 { results.pop().unwrap() } else { json!({ "results": results }) }) }
            Ok(())
        }
        "sync" | "now" => {
            let watch = a.has("watch");
            let every = a.get("interval").map(|s| s.parse::<u64>().map_err(|_| fail("bad_args", "--interval takes seconds"))).transpose()?.unwrap_or(60).max(5);
            // Watching with an app of one's own: Feishu's event feed wakes it as soon as a synced document changes.
            let (tx, rx) = std::sync::mpsc::channel();
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let feed = watch.then(|| feed_app(home)).flatten();
            if let Some(app) = &feed { local::listen(local::http(), app.clone(), stop.clone(), move |e| { let _ = tx.send(e); }) }
            let subscribed = local::Subscriptions::default();
            loop {
                let (vs, errors) = sync_all(home, f, a)?;
                for v in &vs { if json_out { *out += &format!("{v}\n") } else { *out += &sync_text(v) } }
                if !watch {
                    if let Some(e) = errors { return Err(e) }
                    return Ok(())
                }
                print!("{out}");
                out.clear();
                use std::io::Write;
                let _ = std::io::stdout().flush();
                if feed.is_some() && let Some(x) = f.extras() { subscribed.ask(x.api(), linked_docs(a), 500, 100); }
                if let Ok(e) = rx.recv_timeout(std::time::Duration::from_secs(every)) {
                    if !json_out { eprintln!("feishu: {} changed on Feishu", e.token) }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    while rx.try_recv().is_ok() {}
                }
            }
        }
        "status" => {
            let v = status(home, a)?;
            if json_out { *out += &format!("{v}\n"); return Ok(()) }
            *out += &match v["account"].as_object() { Some(acc) => format!("connected to {} as {}\n", if acc["brand"] == "lark" { "Lark" } else { "Feishu" }, acc["name"].as_str().unwrap_or("")), None if v["token_given"] == true => "token from QUIET_FEISHU_TOKEN\n".into(), None => "not connected to Feishu (`quiet feishu login`)\n".into() };
            for c in v["connections"].as_array().into_iter().flatten() {
                let st: SyncState = serde_json::from_value(c["state"].clone()).unwrap_or_default();
                let n = c["conflicts"].as_u64().unwrap_or(0);
                *out += &format!("{}\t{}\t{}{}\n", c["folder"].as_str().unwrap_or(""), c["feishu"].as_str().unwrap_or(""), state_line(&st), if n > 0 { format!(", {n} conflict(s)") } else { String::new() });
            }
            Ok(())
        }
        "pull" | "clone" => {
            let url = arg(1, "a Feishu document's address")?;
            let v = pull(home, f, a, url, a.pos.get(2).map(String::as_str))?;
            *out += &if json_out { format!("{v}\n") } else { format!("{}\tfrom {} (kept in sync; `quiet feishu sync` brings changes)\n", v["document"].as_str().unwrap_or(""), v["feishu"].as_str().unwrap_or("")) };
            Ok(())
        }
        "open" | "url" => {
            let mut results = vec![];
            for spec in a.pos.get(1..).filter(|s| !s.is_empty()).ok_or_else(|| fail("usage", "open needs a document"))? {
                let (lib, spot) = locate(a, spec)?;
                let id = match spot { Spot::Doc(id) => id, Spot::Folder(Some(id)) => lib.store().note_of(&id).unwrap_or(id), Spot::Folder(None) => {
                    let url = lib.connection().map(|c| c.url).filter(|u| !u.is_empty());
                    let url = url.ok_or_else(|| fail("not_linked", format!("{spec} isn't synced with Feishu")).hint("`quiet feishu link FOLDER FEISHU-ADDRESS`"))?;
                    results.push(json!({ "path": spec, "url": url })); continue;
                } };
                let link = lib.entries().into_iter().find(|e| e.id == id).and_then(|e| e.meta.feishu);
                let url = link.map(|l| page_url(&lib, &l)).filter(|u| !u.is_empty())
                    .ok_or_else(|| fail("not_linked", format!("{spec} isn't on Feishu (yet)")).hint("`quiet feishu sync` makes its Feishu document when its folder is linked"))?;
                results.push(json!({ "path": spec, "url": url }));
            }
            if a.has("browser") { for r in &results { open_browser(r["url"].as_str().unwrap_or("")) } }
            *out += &if json_out { format!("{}\n", if results.len() == 1 { results.pop().unwrap() } else { json!(results) }) } else { results.iter().map(|r| format!("{}\n", r["url"].as_str().unwrap_or(""))).collect() };
            Ok(())
        }
        x => Err(fail("usage", format!("unknown feishu command {x:?}")).hint("`quiet help feishu` lists them")),
    }
}

/// `link FOLDER PLACE [FOLDER PLACE …]`, or `--batch -|JSON` ([{"folder", "to"}]).
fn link_pairs(a: &Args) -> R<Vec<(String, String)>> {
    if let Some(b) = a.get("batch") {
        let text = if b == "-" { use std::io::Read; let mut s = String::new(); std::io::stdin().read_to_string(&mut s)?; s } else { b.to_string() };
        let v: Value = serde_json::from_str(&text).map_err(|e| fail("bad_args", format!("--batch: not JSON: {e}")))?;
        let list = v.as_array().filter(|l| !l.is_empty()).ok_or_else(|| fail("bad_args", "--batch takes a JSON list of {\"folder\": …, \"to\": …}"))?;
        return list.iter().enumerate().map(|(i, x)| match (x["folder"].as_str(), x["to"].as_str()) { (Some(f), Some(t)) => Ok((f.to_string(), t.to_string())), _ => Err(fail("bad_args", format!("--batch item {i}: needs \"folder\" and \"to\""))) }).collect();
    }
    let rest = &a.pos[1..];
    if rest.is_empty() || !rest.len().is_multiple_of(2) { return Err(fail("usage", "link takes a local folder and a Feishu place, as pairs").hint("quiet feishu link Notes https://….feishu.cn/wiki/space/7… [MORE PLACE …]")) }
    Ok(rest.chunks(2).map(|c| (c[0].clone(), c[1].clone())).collect())
}

fn link(home: &Home, f: &dyn Remote, a: &Args, folder: &str, to: &str) -> R<Value> {
    let (lib, spot) = locate(a, folder)?;
    match spot {
        Spot::Folder(None) => {}
        Spot::Folder(Some(_)) => return Err(fail("bad_args", format!("{folder} is inside a top-level folder; a whole top-level folder syncs with one Feishu place")).hint("link its top-level folder, or `quiet folders add` this folder as one of its own")),
        Spot::Doc(_) => return Err(fail("bad_args", format!("{folder} is a document; link takes a top-level folder")).hint("`quiet feishu pull URL` links one document")),
    }
    let p = place(f, to)?;
    let name = shown(&lib, "");
    if let Some(c) = lib.connection() { return Err(fail("already_linked", format!("{name} already syncs with {}", if c.url.is_empty() { "Feishu" } else { &c.url })).hint(format!("`quiet feishu unlink {folder}` first"))) }
    let lone: Vec<String> = linked(&lib).into_iter().filter(|l| l.lone.is_some()).map(|l| shown(&lib, &l.rel)).collect();
    if !lone.is_empty() { return Err(fail("already_linked", format!("{} in {name} already sync(s) with Feishu on their own: {}", lone.len(), lone.join(", "))).hint("`quiet feishu unlink DOCUMENT` them first")) }
    // What would happen.
    let remote = nodes(f, &p.root, 0).map_err(err)?;
    let here = lib.pages.list().map_err(err)?;
    let down = remote.iter().filter(|(_, n)| n.kind == NodeKind::Docx).count();
    let others = remote.iter().filter(|(_, n)| n.kind != NodeKind::Docx && n.kind != NodeKind::Folder).count();
    let up = here.iter().filter(|p| !p.external && p.link.is_none()).count();
    let mut lossy = vec![];
    for pg in &here {
        let Ok(Some(bytes)) = lib.pages.read(&pg.id) else { continue };
        let Some(doc) = fdl_core::merge_file::parse_doc(&bytes, fdl_core::merge_file::Kind::of_name(&pg.path)) else { continue };
        let losses = engine::folder_losses(&doc, &pg.path, &here);
        if !losses.is_empty() { lossy.push(json!({ "path": pg.path, "losses": losses.iter().map(|l| local::loss_text(*l)).collect::<Vec<_>>() })) }
    }
    let mut v = json!({ "folder": name, "to": root_text(&p.root), "feishu": p.url, "title": p.title, "download": down, "upload": up, "links": others, "lossy": lossy, "dry_run": a.has("dry-run") });
    if a.has("dry-run") { return Ok(v) }
    let conn = Connection { brand: f.brand(), root: Some(local::saved(&p.root)), url: p.url.clone(), delete_on_feishu: a.has("delete-on-feishu"), user_open_id: home.account().map(|l| l.user_open_id).unwrap_or_default() };
    fdl_core::store::save_feishu_connection(&lib.top.path, Some(&conn))?;
    v["linked"] = json!(true);
    if !a.has("no-sync") {
        let l = Linked { key: lib.top.key.clone(), rel: String::new(), url: conn.url.clone(), conn: Some(conn), lone: None };
        match sync_one(home, f, &lib, &l, Tell::of(a)) { Ok(s) => v["sync"] = s, Err(e) => v["sync"] = json!({ "error": e.json()["error"] }) }
    }
    Ok(v)
}

fn link_text(v: &Value) -> String {
    let mut s = format!("{}\t{} {} ({}): {} to download, {} to upload{}\n", v["folder"].as_str().unwrap_or(""), if v["dry_run"] == true { "would sync with" } else { "syncs with" }, v["title"].as_str().unwrap_or(""), v["feishu"].as_str().filter(|u| !u.is_empty()).unwrap_or(v["to"].as_str().unwrap_or("")),
        v["download"], v["upload"], match v["links"].as_u64() { Some(n) if n > 0 => format!(", {n} Feishu-only item(s) as links"), _ => String::new() });
    let lossy = v["lossy"].as_array().cloned().unwrap_or_default();
    if !lossy.is_empty() {
        s += &format!("  {} document(s) have what Feishu can't hold (the files here keep it):\n", lossy.len());
        for x in &lossy { s += &format!("  {}: {}\n", x["path"].as_str().unwrap_or(""), x["losses"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default()) }
    }
    if let Some(sync) = v.get("sync") { s += &if sync.get("error").is_some() { format!("  first sync failed: {} (`quiet feishu sync` tries again)\n", sync["error"]["message"].as_str().unwrap_or("")) } else { format!("  {}", sync_text(sync)) } }
    s
}

fn unlink(a: &Args, spec: &str, dry: bool) -> R<Value> {
    let (lib, spot) = locate(a, spec)?;
    let ls = linked(&lib);
    let l = match &spot {
        Spot::Folder(None) => ls.into_iter().find(|l| l.conn.is_some()),
        Spot::Doc(id) => ls.into_iter().find(|l| l.lone.as_ref().is_some_and(|(i, _)| i == id)),
        Spot::Folder(Some(_)) => None,
    }.ok_or_else(|| fail("not_linked", format!("{spec} doesn't sync with Feishu on its own")).hint("`quiet feishu status` lists what does"))?;
    let v = json!({ "folder": shown(&lib, &l.rel), "feishu": l.url, "dry_run": dry });
    if dry { return Ok(v) }
    match &l.lone {
        Some((id, _)) => lib.store().update_meta(id, |m| m.feishu = None)?,
        None => {
            fdl_core::store::save_feishu_connection(&lib.top.path, None)?;
            // The pages' links go too: linked again later, the folder pairs up afresh.
            for p in lib.pages.list().map_err(err)?.into_iter().filter(|p| p.link.is_some()) { lib.pages.set_link(&p.id, None).map_err(err)?; }
        }
    }
    local::state_dir(&lib.store(), &l.key).forget().map_err(err)?;
    Ok(v)
}

fn sync_all(home: &Home, f: &dyn Remote, a: &Args) -> R<(Vec<Value>, Option<Fail>)> {
    let specs: Vec<&String> = a.pos.get(1..).unwrap_or_default().iter().collect();
    let mut todo: Vec<(std::rc::Rc<Lib>, Linked)> = vec![];
    if specs.is_empty() || a.has("all") {
        for t in tops(a)? {
            let Ok(lib) = open(&t) else { continue };
            let ls = linked(&lib);
            let lib = std::rc::Rc::new(lib);
            for l in ls { todo.push((lib.clone(), l)) }
        }
        if todo.is_empty() { return Err(fail("not_linked", "nothing here syncs with Feishu").hint("`quiet feishu link FOLDER FEISHU-ADDRESS`")) }
    } else {
        for spec in specs {
            let (lib, spot) = locate(a, spec)?;
            let ls = linked(&lib);
            // The folder's connection, or the document's own.
            let l = ls.iter().find(|l| l.conn.is_some()).or_else(|| match &spot { Spot::Doc(id) => ls.iter().find(|l| l.lone.as_ref().is_some_and(|(i, _)| i == id)), _ => None })
                .cloned().ok_or_else(|| fail("not_linked", format!("{spec} doesn't sync with Feishu")).hint("`quiet feishu link FOLDER FEISHU-ADDRESS`"))?;
            if todo.iter().any(|(x, y)| x.top.key == lib.top.key && y.key == l.key) { continue }
            todo.push((std::rc::Rc::new(lib), l));
        }
    }
    let mut out = vec![];
    let mut first_err = None;
    for (lib, l) in &todo {
        match sync_one(home, f, lib, l, Tell::of(a)) {
            Ok(v) => out.push(v),
            Err(e) => { out.push(json!({ "folder": shown(lib, &l.rel), "error": e.json()["error"] })); if first_err.is_none() { first_err = Some(e) } }
        }
    }
    Ok((out, first_err))
}

fn status(home: &Home, a: &Args) -> R<Value> {
    let mut conns = vec![];
    for t in tops(a)? {
        let Ok(lib) = open(&t) else { continue };
        let conflicts = conflict::count(&fdl_core::store::local_data_dir(), &t.key);
        for l in linked(&lib) {
            let st = last_state(home, &t.key, &l.key);
            conns.push(json!({ "folder": shown(&lib, &l.rel), "key": l.key, "feishu": l.url, "root": l.conn.as_ref().and_then(local::parent_of).map(|p| root_text(&p)), "document": l.lone.is_some(), "state": st, "conflicts": conflicts }));
        }
    }
    Ok(json!({ "account": home.account().map(|l| account_json(&l)), "token_given": Home::given_token().is_some(), "connections": conns }))
}

fn pull(home: &Home, f: &dyn Remote, a: &Args, url: &str, dest: Option<&str>) -> R<Value> {
    let (t, _) = local::target(url).ok_or_else(|| fail("bad_args", format!("{url:?} isn't a Feishu document's address")))?;
    let (obj, node, web_url) = match t {
        // The address as pasted (its tenant's host), else Feishu's own.
        Target::Doc(d) => (d.clone(), String::new(), if url.starts_with("http") { url.split(['?', '#']).next().unwrap_or(url).to_string() } else { local::doc_url(f.brand(), &d) }),
        Target::Node(n) | Target::Token(n) => {
            let (_, node) = f.wiki_node(&n).map_err(err)?;
            if node.kind != NodeKind::Docx { return Err(fail("bad_args", format!("{} is a {} on Feishu; Quiet syncs documents", node.title, kind_name(&node.kind)))) }
            let u = if node.url.is_empty() { format!("{}/wiki/{}", web(f.brand()), node.token) } else { node.url.clone() };
            (node.obj.clone(), node.token.clone(), u)
        }
        _ => return Err(fail("bad_args", "that is a space or folder").hint("`quiet feishu link FOLDER ADDRESS` syncs a whole space or folder")),
    };
    let (lib, spot) = match dest { Some(d) => locate(a, d)?, None => { let t = tops(a)?.into_iter().next().unwrap(); (open(&t)?, Spot::Folder(None)) } };
    let folder = match spot { Spot::Folder(id) => id, Spot::Doc(_) => return Err(fail("bad_args", "pull puts the document in a folder; that is a document")) };
    // A connected folder holds what its Feishu place holds, nothing pulled on the side.
    if let Some(c) = lib.connection() {
        return Err(fail("already_linked", format!("{} syncs with {} as a whole", shown(&lib, ""), if c.url.is_empty() { "Feishu" } else { &c.url })).hint("move the document under that place on Feishu, or pull it into a folder that isn't linked"));
    }
    // Already here: sync it instead of making another.
    if let Some(e) = lib.entries().into_iter().find(|e| e.meta.feishu.as_ref().is_some_and(|l| l.obj == obj)) {
        return Err(fail("already_linked", format!("{} is already here, synced with it", e.title)).hint("`quiet feishu sync` brings its changes"));
    }
    let fetched = f.fetch(&obj).map_err(err)?;
    let title = engine::read_tagged(&fetched.xml).map(|t| t.doc.title.plain_text()).unwrap_or_default();
    let title = if title.trim().is_empty() { "Untitled".to_string() } else { title.trim().to_string() };
    let doc = fdl_core::model::Document { title: fdl_core::model::RichText::plain(&title), ..Default::default() };
    let id = lib.store().create_from_in(&doc, folder.as_deref())?;
    let link = PageLink { node, obj: obj.clone(), url: web_url.clone() };
    lib.store().update_meta(&id, |m| m.feishu = Some(link.clone()))?;
    let rel = lib.rel_of(&id);
    let l = Linked { key: id.clone(), rel: rel.clone(), url: web_url.clone(), conn: None, lone: Some((id, link)) };
    let s = sync_one(home, f, &lib, &l, Tell::of(a))?;
    Ok(json!({ "document": shown(&lib, &rel), "feishu": web_url, "doc": obj, "sync": s }))
}

#[cfg(test)]
#[path = "feishu_tests.rs"]
mod tests;
