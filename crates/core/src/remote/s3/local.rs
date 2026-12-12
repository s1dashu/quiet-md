//! What this device keeps for third-party buckets (docs/design/s3-sync.md §6):
//! the connections and the top-level folders linked to them, the secret in the
//! system keychain, the engine's state per folder, and one sync of a folder —
//! shared by the app's runtime and (later) `quiet sync`.
//!
//! `<app data>/s3/`: `config.json` (the connections, without their secrets, and
//! the links), `secrets/<connection id>` where there is no keychain, and
//! `folders/<root key>/` (the engine's [`State`], the last status, the lock).

use super::super::cloud::local::{Done, retry_at};
use super::super::cloud::status::{Phase, Reason, SyncState};
use super::super::engine::{self, Dir, First, Options, Outcome, State};
use super::super::{Error, Http, Result};
use super::client::Client;
use super::config::Connection;
use super::remote::S3Remote;
use super::sig::Credentials;
use super::store::Store;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The keychain's service name: one entry per connection id.
pub const KEYCHAIN: &str = "quiet-md.s3";

/// A top-level folder syncing with one library in one bucket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// The top-level folder's key (`folders.json`) and where it is.
    pub key: String,
    pub path: PathBuf,
    /// The connection's id.
    pub connection: String,
    /// The library's name in the bucket; empty: the folder's key.
    #[serde(default)]
    pub branch: String,
    /// The person chose to put the folder and the library together on the first sync.
    #[serde(default)]
    pub merge: bool,
    /// A first upload or download the person paused.
    #[serde(default)]
    pub paused: bool,
}

impl Link {
    pub fn branch(&self) -> String { if self.branch.trim().is_empty() { self.key.clone() } else { self.branch.trim().to_string() } }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// This device's id (FORMAT 6's), made once.
    #[serde(default)]
    pub device_id: String,
    /// Its name, as conflict copies and commits say it.
    #[serde(default)]
    pub device_name: String,
    /// The buckets this computer may sync with, without their secrets.
    #[serde(default)]
    pub connections: Vec<Connection>,
    /// Whether a bucket is the way this computer syncs now: chosen with its button on
    /// 设置 › 同步, and off again when another way (an account) is chosen.
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub links: Vec<Link>,
}

impl Config {
    pub fn connection(&self, id: &str) -> Option<&Connection> { self.connections.iter().find(|c| c.id == id) }
    pub fn connection_mut(&mut self, id: &str) -> Option<&mut Connection> { self.connections.iter_mut().find(|c| c.id == id) }
    pub fn link(&self, key: &str) -> Option<&Link> { self.links.iter().find(|l| l.key == key) }
    pub fn link_mut(&mut self, key: &str) -> Option<&mut Link> { self.links.iter_mut().find(|l| l.key == key) }
    /// Folder `key` stops syncing; the connection is left as it is.
    pub fn unlink(&mut self, key: &str) -> Option<Link> {
        let l = self.link(key).cloned();
        self.links.retain(|x| x.key != key);
        l
    }
}

/// This computer's place for its S3 state.
#[derive(Clone, Debug)]
pub struct Home {
    /// The app data folder (`quiet-md/`).
    pub data: PathBuf,
    /// The secret goes in the system keychain (the real app data), else in a
    /// file only this user can read (tests, a scripted run, iOS/Android).
    keychain: bool,
}

impl Home {
    /// This computer's: `QUIET_S3_HOME` when set (each test device its own),
    /// else the app data (temporary for scripted runs).
    pub fn new() -> Home {
        match std::env::var_os("QUIET_S3_HOME").filter(|v| !v.is_empty()) {
            Some(d) => Home { data: PathBuf::from(d), keychain: false },
            None => Home { data: crate::store::local_data_dir(), keychain: !cfg!(test) && std::env::var_os("QUIET_MD_HOME").is_none() },
        }
    }

    /// A home in `data`, the secret kept in a file (tests).
    pub fn at(data: &Path) -> Home { Home { data: data.into(), keychain: false } }

    pub fn dir(&self) -> PathBuf { self.data.join("s3") }
    pub fn keychain(&self) -> bool { self.keychain }
    fn config_file(&self) -> PathBuf { self.dir().join("config.json") }

    /// The engine's state and the last status of folder `key`.
    pub fn state_dir(&self, key: &str) -> PathBuf { self.dir().join("folders").join(key) }

    pub fn load(&self) -> Config { crate::vfs::read(self.config_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

    pub fn save(&self, c: &Config) -> Result<()> {
        let p = self.config_file();
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::store::write_atomic(&p, &serde_json::to_vec_pretty(c).expect("config encodes")).map_err(|e| local(&p, e))
    }

    /// `f` on the config, read and written under a lock (the app and the CLI may both change it).
    pub fn update<T>(&self, f: impl FnOnce(&mut Config) -> T) -> Result<T> {
        let _l = self.lock_file("config.lock", true)?;
        let mut c = self.load();
        let r = f(&mut c);
        self.save(&c)?;
        Ok(r)
    }

    fn lock_file(&self, name: &str, wait: bool) -> Result<Option<crate::vfs::File>> {
        let p = self.dir().join(name);
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        let f = crate::vfs::OpenOptions::new().create(true).truncate(false).write(true).open(&p).map_err(|e| local(&p, e))?;
        if wait { f.lock().map_err(|e| local(&p, e))?; return Ok(Some(f)) }
        match f.try_lock() { Ok(()) => Ok(Some(f)), Err(std::fs::TryLockError::WouldBlock) => Ok(None), Err(std::fs::TryLockError::Error(e)) => Err(local(&p, e)) }
    }

    /// Folder `key`'s sync lock, waiting, or None when another process holds it.
    pub fn folder_lock(&self, key: &str, wait: bool) -> Result<Option<crate::vfs::File>> { self.lock_file(&format!("folders/{key}.lock"), wait) }

    /// This device: its id (FORMAT 6's, or a fresh one for a home of its own) and its name.
    pub fn device(&self) -> Result<super::super::cloud::local::Device> {
        let own = self.keychain || (!cfg!(test) && self.data == crate::store::local_data_dir());
        let (id, name) = self.update(|c| {
            if c.device_id.is_empty() {
                if own {
                    let d = crate::store::device();
                    c.device_id = d.id.clone();
                    if c.device_name.is_empty() { c.device_name = d.label() }
                } else {
                    c.device_id = uuid::Uuid::new_v4().to_string();
                    if c.device_name.is_empty() { c.device_name = "This device".into() }
                }
            }
            (c.device_id.clone(), c.device_name.clone())
        })?;
        Ok(super::super::cloud::local::Device { id, name })
    }

    // ------------------------------------------------------------ the secret key

    fn secret_file(&self, id: &str) -> PathBuf { self.dir().join("secrets").join(id) }

    /// The connection's secret: the keychain, else the file (this user only).
    pub fn secret(&self, id: &str) -> Option<String> {
        #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
        if self.keychain && let Ok(e) = keyring::Entry::new(KEYCHAIN, id) && let Ok(s) = e.get_password() && !s.is_empty() {
            return Some(s)
        }
        crate::vfs::read_to_string(self.secret_file(id)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// Keeps the secret in the keychain; where there is none, in a file only this user can read.
    pub fn set_secret(&self, id: &str, secret: &str) -> Result<()> {
        #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
        if self.keychain && let Ok(e) = keyring::Entry::new(KEYCHAIN, id) && e.set_password(secret).is_ok() {
            let _ = crate::vfs::remove_file(self.secret_file(id));
            return Ok(())
        }
        let p = self.secret_file(id);
        if let Some(d) = p.parent() { crate::vfs::create_dir_all(d).map_err(|e| local(d, e))? }
        crate::store::write_atomic(&p, secret.as_bytes()).map_err(|e| local(&p, e))?;
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)); }
        Ok(())
    }

    pub fn forget_secret(&self, id: &str) {
        #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
        if let Ok(e) = keyring::Entry::new(KEYCHAIN, id) { let _ = e.delete_credential(); }
        let _ = crate::vfs::remove_file(self.secret_file(id));
    }

    // ------------------------------------------------------------ status kept per folder

    /// The last status a sync left for folder `key` (the settings page and the sidebar show it).
    pub fn last_state(&self, key: &str) -> Option<SyncState> {
        crate::vfs::read(self.state_dir(key).join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    pub fn set_last_state(&self, key: &str, s: &SyncState) {
        let d = self.state_dir(key);
        // Only what the sidebar says, written after every round: never torn, but not worth a full flush.
        if crate::vfs::create_dir_all(&d).is_ok() {
            let _ = crate::store::write_atomic_with(&d.join("status.json"), &serde_json::to_vec(s).expect("status encodes"), false, crate::store::Flush::Ordered);
        }
    }
}

impl Default for Home { fn default() -> Self { Home::new() } }

// ------------------------------------------------------------ one sync of a folder

/// The conflict copy a document both sides changed leaves: next to it, named
/// after the device whose version lost.
pub fn conflict_copy(device: &str, path: &str) -> String {
    match path.rsplit_once('.') { Some((s, e)) => format!("{s}（冲突 · {device}）.{e}"), None => format!("{path}（冲突 · {device}）") }
}

/// One sync of `link`'s folder, over `http` (this computer's client, or a bucket
/// in a test): under the folder's lock, remembering the head in the folder's
/// state. `progress(phase, done, total, bytes)`: files, and bytes where known.
pub fn sync_with(home: &Home, link: &Link, http: Arc<dyn Http + Send + Sync>, paused: &dyn Fn() -> bool, stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    let cfg = home.load();
    let connection = cfg.connection(&link.connection).ok_or_else(|| Error::Local(format!("{}: that connection is no longer in the settings", link.connection)))?;
    let secret = home.secret(&connection.id).ok_or_else(|| Error::Auth(format!("{}: the secret key is missing; enter it again", connection.name)))?;
    let creds = Credentials { access_key: connection.access_key.clone(), secret_key: secret, session_token: None };
    let client = Client::new(http, connection, creds)?;
    // 停止同步: no request starts after this, so a cancelled folder ends at once.
    let client = match &stop { Some(s) => client.with_stop(s.clone()), None => client };
    let device = home.device()?;
    let remote = S3Remote::new(Store::new(client, &connection.prefix()), &device.id, &device.name);
    let branch = link.branch();
    let dir = home.state_dir(&link.key);
    let _lock = home.folder_lock(&link.key, true)?;
    let mut state = State::load(&dir)?;
    if state.branch != branch {
        // A new library, or another connection's: nothing to merge with what was here.
        state = State::new(&format!("{}/{}", connection.bucket, connection.prefix()), &branch);
        state.save(&dir)?;
    }
    let copy = |p: &str| conflict_copy(&device.name, p);
    let message = |paths: &[String]| engine::titles(paths).join("、");
    let mut o = Options::new(&copy, &message);
    o.first = if link.merge { First::Merge } else { First::Ask };
    // This device's own metadata always goes up as it is here, never as a conflict with itself.
    o.own = Some(&device.id);
    let heard_file = |done: u64, total: u64| progress(Phase::Downloading, done, total, None);
    let heard_sent = |s: super::super::Sent| progress(Phase::Uploading, s.files.0, s.files.1, Some(s.bytes));
    o.on_file = Some(&heard_file);
    o.on_sent = Some(&heard_sent);
    let stopped = || paused();
    o.stop = Some(&stopped);
    progress(Phase::Checking, 0, 0, None);
    let r = engine::sync(&Dir(link.path.clone()), &remote, &dir, &o);
    let (done, out) = match r {
        Err(e) => return Err(e),
        Ok(out) if out.needs_choice => (Done::NeedsChoice, out),
        Ok(out) if out.stopped => (Done::Paused { done: 0, total: 0 }, out),
        Ok(out) => (Done::Synced, out),
    };
    Ok((done, out))
}

/// [`sync_with`] over this computer's HTTP: the proxy from the settings
/// (`sync_proxy`), the connection's timeout, plain http and certificate as it says.
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub fn sync_folder(home: &Home, link: &Link, proxy: Option<&str>, paused: &dyn Fn() -> bool, stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>, progress: &dyn Fn(Phase, u64, u64, Option<(u64, u64)>)) -> Result<(Done, Outcome)> {
    let cfg = home.load();
    let connection = cfg.connection(&link.connection).ok_or_else(|| Error::Local(format!("{}: that connection is no longer in the settings", link.connection)))?;
    let limits = connection.limits()?;
    let http = crate::remote::UreqHttp::configured(proxy, crate::remote::Limits {
        timeout: Some(limits.timeout), allow_http: limits.allow_http, verify_tls: limits.verify_tls,
    });
    sync_with(home, link, Arc::new(http), paused, stop, progress)
}

/// What a folder shows after a sync (`prev` while it only waits to try again).
pub fn state(prev: &SyncState, r: &Result<(Done, Outcome)>) -> SyncState {
    match r {
        Ok((Done::Paused { done, total }, _)) => SyncState::Paused { done: *done, total: *total },
        Ok((Done::NeedsChoice, _)) => SyncState::Attention(Reason::FirstChoice),
        Ok((Done::Synced, o)) if !o.too_large.is_empty() => SyncState::Attention(Reason::TooLarge { files: o.too_large.clone() }),
        Ok((Done::Synced, o)) if !o.skipped.is_empty() => SyncState::Attention(Reason::BadNames { files: o.skipped.clone() }),
        Ok((Done::Synced, _)) => SyncState::Synced { at: crate::time::now_ms() },
        Err(e) => match e {
            Error::Offline(_) => SyncState::Offline,
            Error::Rejected | Error::RateLimited { .. } => match prev { SyncState::Syncing { .. } | SyncState::Off => SyncState::Offline, p => p.clone() },
            // The bucket, the keys, a path: whatever it is, the person is told in its own words.
            e => SyncState::Attention(Reason::Other { message: e.to_string() }),
        },
    }
}

/// When to try again after `e`; None: not until something changes.
pub fn when_retry(e: &Error, failures: u32) -> Option<u64> { retry_at(e, failures) }

/// A failure in the app data, as the engine reports it.
fn local(path: &Path, e: impl std::fmt::Display) -> Error { Error::Local(format!("{}: {e}", path.display())) }
