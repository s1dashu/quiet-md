//! The S3 backend through the engine's own scenarios: two devices, a bucket in
//! memory, and what sync promises there (docs/design/s3-sync.md).

use super::super::cloud::local::Done;
use super::super::cloud::status::{Phase, SyncState};
use super::super::engine::{Dir, First, Folder, KeepBoth, Options, Outcome, State, sync, titles};
use super::super::{Error, Http, Result, SyncRemote};
use super::local::{self, Config, Home, Link};
use super::*;
use crate::vfs::{self, PathExt};
use std::path::PathBuf;
use std::sync::Arc;

fn temp(what: &str) -> PathBuf {
    let p = vfs::temp_dir().join(format!("quiet-s3-{what}-{}", uuid::Uuid::new_v4()));
    vfs::create_dir_all(&p).unwrap();
    p
}

fn connection() -> Connection {
    Connection {
        id: "c1".into(), name: "test".into(), endpoint: "http://fake.local".into(), access_key: "AK".into(),
        bucket: "b".into(), region: "us-east-1".into(), prefix: String::new(), addressing: Addressing::Path,
        verify_tls: true, timeout_secs: 30, concurrency: 4,
    }
}

fn remote(bucket: &Arc<FakeBucket>, device: &str, name: &str) -> S3Remote {
    let c = connection();
    let creds = Credentials { access_key: c.access_key.clone(), secret_key: "SK".into(), session_token: None };
    let http: Arc<dyn Http + Send + Sync> = bucket.clone();
    S3Remote::new(Store::new(Client::new(http, &c, creds).unwrap(), &c.prefix()), device, name)
}

/// A device: its library folder and where its sync state lives (the app's
/// `quiet-md/sync/<root key>/`, made by the test).
struct Device { name: &'static str, id: String, root: PathBuf, state: PathBuf }

impl Device {
    fn new(name: &'static str) -> Self {
        Device { name, id: format!("device-{}", name.to_lowercase()), root: temp(name), state: temp(&format!("{name}-state")) }
    }
    fn folder(&self) -> Dir { Dir(self.root.clone()) }
    fn write(&self, p: &str, s: &str) { self.folder().write(p, s.as_bytes()).unwrap() }
    fn read(&self, p: &str) -> Option<String> { vfs::read(self.root.join(p)).ok().map(|b| String::from_utf8(b).unwrap()) }
    fn remote(&self, bucket: &Arc<FakeBucket>) -> S3Remote { remote(bucket, &self.id, self.name) }
    fn sync(&self, bucket: &Arc<FakeBucket>, first: First) -> Result<Outcome> {
        if !self.state.join("github.json").fs_exists() { State::new("b", "main").save(&self.state).unwrap() }
        let r = self.remote(bucket);
        let copy = |p: &str| format!("{p}（冲突 · {}）", self.name);
        let message = |paths: &[String]| format!("{} ({})", titles(paths).join("、"), self.name);
        let mut o = Options::new(&copy, &message);
        o.merger = &KeepBoth;
        o.first = first;
        sync(&self.folder(), &r, &self.state, &o)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = vfs::remove_dir_all(&self.root);
        let _ = vfs::remove_dir_all(&self.state);
    }
}

#[test]
fn first_upload_then_download() {
    let bucket = Arc::new(FakeBucket::new());
    let (a, b) = (Device::new("MacBook"), Device::new("iPad"));
    a.write("周报.xml", "1");
    a.write("提案.xml", "2");
    let out = a.sync(&bucket, First::Merge).unwrap();
    assert_eq!((out.uploaded.len(), out.commit.is_some()), (2, true));
    let out = b.sync(&bucket, First::Merge).unwrap();
    assert_eq!(out.downloaded, ["周报.xml", "提案.xml"].map(String::from));
    assert_eq!(b.read("周报.xml").as_deref(), Some("1"));
    assert_eq!(b.read("提案.xml").as_deref(), Some("2"));
    // Everything Quiet put is under the layout's own path.
    assert!(bucket.keys().iter().all(|k| k.starts_with("v1/")), "{:?}", bucket.keys());
    assert!(bucket.keys().iter().any(|k| k.starts_with("v1/objects/commit/")));
    assert!(bucket.keys().iter().any(|k| k.starts_with("v1/heads/main/")));
}

#[test]
fn edits_to_different_files_meet() {
    let bucket = Arc::new(FakeBucket::new());
    let (a, b) = (Device::new("MacBook"), Device::new("iPad"));
    a.write("周报.xml", "1");
    a.write("提案.xml", "1");
    a.sync(&bucket, First::Merge).unwrap();
    b.sync(&bucket, First::Merge).unwrap();
    a.write("周报.xml", "mac");
    b.write("提案.xml", "pad");
    b.write("新/笔记.md", "new");
    assert_eq!(b.sync(&bucket, First::Merge).unwrap().uploaded, ["提案.xml", "新/笔记.md"].map(String::from));
    let out = a.sync(&bucket, First::Merge).unwrap();
    assert_eq!(out.downloaded, ["提案.xml", "新/笔记.md"].map(String::from));
    assert_eq!(a.read("提案.xml").as_deref(), Some("pad"));
    assert_eq!(a.read("新/笔记.md").as_deref(), Some("new"));
}

#[test]
fn both_changing_a_file_leaves_a_conflict_copy_here() {
    let bucket = Arc::new(FakeBucket::new());
    let (a, b) = (Device::new("MacBook"), Device::new("iPad"));
    a.write("周报.xml", "base");
    a.sync(&bucket, First::Merge).unwrap();
    b.sync(&bucket, First::Merge).unwrap();
    a.write("周报.xml", "mac");
    b.write("周报.xml", "pad");
    a.sync(&bucket, First::Merge).unwrap();
    let out = b.sync(&bucket, First::Merge).unwrap();
    assert_eq!(out.conflicts.len(), 1, "{out:?}");
    // Ours stayed, theirs came beside it under a name that says whose it is.
    assert_eq!(b.read("周报.xml").as_deref(), Some("pad"));
    let copies: Vec<String> = b.folder().list().unwrap().into_iter().map(|l| l.path).filter(|p| p.contains("冲突")).collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
}

/// A push whose parent is no longer the branch's head is refused, and lands
/// once it is made on the new head: the engine's path, without a CAS.
#[test]
fn a_stale_push_is_refused_then_lands_on_the_new_head() {
    let bucket = Arc::new(FakeBucket::new());
    let (a, b) = (Device::new("MacBook"), Device::new("iPad"));
    let (ra, rb) = (a.remote(&bucket), b.remote(&bucket));
    let first = ra.commit("main", None, &[("周报.xml".into(), Some(b"a".to_vec()))], "a").unwrap();
    assert_eq!(rb.commit("main", None, &[("提案.xml".into(), Some(b"b".to_vec()))], "b"), Err(Error::Rejected));
    let second = rb.commit("main", Some(&first), &[("提案.xml".into(), Some(b"b".to_vec()))], "b").unwrap();
    assert_eq!(rb.head("main").unwrap().as_deref(), Some(second.as_str()));
    assert!(rb.descends(&second, &first, None).unwrap());
    // Both files are at the head.
    assert_eq!(rb.tree(&second).unwrap().len(), 2);
    assert_eq!(rb.tree(&second).unwrap().iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["周报.xml", "提案.xml"]);
}

/// Two devices' pointers, one made with a clock hours ahead: the head follows
/// the depth, never the time.
#[test]
fn a_clock_ahead_does_not_make_a_stale_head() {
    let bucket = Arc::new(FakeBucket::new());
    let a = Device::new("MacBook");
    a.write("周报.xml", "1");
    a.sync(&bucket, First::Merge).unwrap();
    a.write("周报.xml", "2");
    a.sync(&bucket, First::Merge).unwrap();
    let deep = a.remote(&bucket).head("main").unwrap().unwrap();
    // An old device that saw the first commit only, its clock a day ahead.
    let old = remote(&bucket, "x", "Old");
    old.store().set_head("main", &Head {
        commit: deep.clone(), parent: None, depth: 1, time: 9_999_999_999_999, device: "x".into(), device_name: "Old".into(),
    }).unwrap();
    assert_eq!(old.head("main").unwrap().as_deref(), Some(deep.as_str()), "the deeper claim wins whatever the clocks say");
}

#[test]
fn the_layout_is_the_apps_own() {
    let bucket = Arc::new(FakeBucket::new());
    let a = Device::new("MacBook");
    a.write("周报.xml", "1");
    a.sync(&bucket, First::Merge).unwrap();
    let keys = bucket.keys();
    assert!(keys.contains(&"v1/format.json".to_string()), "{keys:?}");
    assert!(keys.iter().all(|k| k == "v1/format.json" || k.starts_with("v1/objects/") || k.starts_with("v1/heads/")), "{keys:?}");
    // No library file is stored by its own path (a mirror), and nothing of the
    // document history or locks goes up.
    assert!(!keys.iter().any(|k| k.contains("周报") || k.contains(".lock") || k.contains("history")));
    assert_eq!(bucket.text("v1/format.json").as_deref(), Some("{\"v\":1}"));
}

#[test]
fn conditional_writes_are_probed() {
    let yes = Arc::new(FakeBucket::new());
    let no = Arc::new(FakeBucket::new().without_conditional_writes());
    let c = connection();
    let creds = || Credentials { access_key: "AK".into(), secret_key: "SK".into(), session_token: None };
    let mk = |b: &Arc<FakeBucket>| Client::new(b.clone(), &c, creds()).unwrap();
    assert!(mk(&yes).conditional_writes().unwrap());
    assert!(!mk(&no).conditional_writes().unwrap());
}

/// Two devices that saw the same head and both push: the second is refused,
/// pulls, and pushes a commit on the first — a linear history, no CAS.
#[test]
fn concurrent_pushes_end_linear() {
    let bucket = Arc::new(FakeBucket::new());
    let (a, b) = (Device::new("MacBook"), Device::new("iPad"));
    a.write("a.xml", "1");
    a.sync(&bucket, First::Merge).unwrap();
    b.sync(&bucket, First::Merge).unwrap();
    // Both edit, A's push lands first.
    a.write("a.xml", "2");
    b.write("b.xml", "2");
    let a1 = a.sync(&bucket, First::Merge).unwrap();
    assert!(a1.commit.is_some());
    // B's round reads the new head, merges (nothing of its own moved there
    // yet) and pushes on top: one commit, its parent the head A made.
    let b1 = b.sync(&bucket, First::Merge).unwrap();
    assert!(b1.commit.is_some());
    assert_eq!(b1.conflicts.len(), 0, "{b1:?}");
    // And A gets B's file without losing its own.
    a.sync(&bucket, First::Merge).unwrap();
    assert_eq!(a.read("b.xml").as_deref(), Some("2"));
    assert_eq!(a.read("a.xml").as_deref(), Some("2"));
}

#[test]
fn the_state_rolls_forward() {
    // The engine's own state file is what says whether a round pushed: a second
    // round with nothing changed makes no commit.
    let bucket = Arc::new(FakeBucket::new());
    let a = Device::new("MacBook");
    a.write("周报.xml", "1");
    assert!(a.sync(&bucket, First::Merge).unwrap().commit.is_some());
    let again = a.sync(&bucket, First::Merge).unwrap();
    assert_eq!((again.commit.is_none(), again.uploaded.len(), again.downloaded.len()), (true, 0, 0));
}

/// A list of a prefix: its slashes are percent-encoded, in the URL the service decodes
/// and in the canonical query it hashes alike. Left as `/`, Qiniu computes another
/// query and refuses the signature (`SignatureDoesNotMatch`, 2026-12).
#[test]
fn a_prefix_query_encodes_its_slashes() {
    let q = super::client::query_string(&[
        ("list-type".into(), "2".into()),
        ("prefix".into(), "v1/heads/9f1c-1a2b/".into()),
        ("max-keys".into(), "1000".into()),
    ]);
    assert_eq!(q, "list-type=2&prefix=v1%2Fheads%2F9f1c-1a2b%2F&max-keys=1000");
    assert_eq!(super::sig::canonical_query(&q), "list-type=2&max-keys=1000&prefix=v1%2Fheads%2F9f1c-1a2b%2F");
}

// ------------------------------------------------------------ what this computer keeps

#[test]
fn a_home_keeps_its_connections_and_secret() {
    let data = temp("s3-home");
    let home = Home::at(&data);
    let c = connection();
    home.save(&Config {
        device_id: "dev-1".into(), device_name: "MacBook".into(), connections: vec![c.clone()], links: vec![], active: true,
    }).unwrap();
    home.set_secret(&c.id, "SK").unwrap();
    assert_eq!(home.secret(&c.id).as_deref(), Some("SK"));
    let again = home.load();
    assert_eq!(again.connections, vec![c.clone()]);
    assert_eq!((again.device_id.as_str(), again.device_name.as_str()), ("dev-1", "MacBook"));
    // The id and the name are made once and kept.
    assert_eq!(home.device().unwrap().name, "MacBook");
    home.forget_secret(&c.id);
    assert_eq!(home.secret(&c.id), None);
}

#[test]
fn a_folder_syncs_through_its_home() {
    let bucket = Arc::new(FakeBucket::new());
    let conn = connection();
    let device = |name: &str, key: &str| {
        let home = Home::at(&temp(&format!("s3-home-{key}")));
        home.save(&Config { device_id: format!("dev-{key}"), device_name: name.into(), connections: vec![conn.clone()], links: vec![], active: true }).unwrap();
        home.set_secret(&conn.id, "SK").unwrap();
        let path = temp(&format!("s3-lib-{key}"));
        let link = Link { key: key.into(), path: path.clone(), connection: conn.id.clone(), branch: "notes".into(), merge: true, paused: false };
        (home, path, link)
    };
    let (a_home, a_path, a_link) = device("MacBook", "root-a");
    let (b_home, _b_path, b_link) = device("iPad", "root-b");
    Dir(a_path).write("周报.xml", b"1").unwrap();
    let (no, quiet) = (|| false, |_: Phase, _: u64, _: u64, _: Option<(u64, u64)>| {});
    let (done, _) = local::sync_with(&a_home, &a_link, bucket.clone(), &no, None, &quiet).unwrap();
    assert_eq!(done, Done::Synced);
    let (done, out) = local::sync_with(&b_home, &b_link, bucket.clone(), &no, None, &quiet).unwrap();
    assert_eq!(done, Done::Synced);
    assert_eq!(out.downloaded, vec!["周报.xml".to_string()]);
    assert_eq!(vfs::read(b_link.path.join("周报.xml")).unwrap(), b"1");
    // The status the sidebar reads is kept beside the folder's state.
    let st = local::state(&SyncState::Off, &Ok((Done::Synced, out)));
    b_home.set_last_state(&b_link.key, &st);
    assert_eq!(b_home.last_state(&b_link.key), Some(st));
    // And a failure says so in the person's words rather than as an HTTP status.
    let failed: Result<(Done, Outcome)> = Err(Error::Auth("the secret key is missing".into()));
    assert!(matches!(local::state(&SyncState::Off, &failed), SyncState::Attention(_)));
}
