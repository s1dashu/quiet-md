//! A thread per synced folder (docs/design/s3-sync.md §6): when to sync — a
//! change to the folder, the person's 立即同步, or the poll that finds another
//! device's push — one `local::sync_folder` off the main thread, and the status
//! it reports as it goes. S3 has nothing to tell a device that another moved
//! the head, so a folder looks every minute.

use fdl_core::remote::cloud::status::{Phase, SyncState};
use fdl_core::remote::s3::local::{self, Home, Link};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// After the last change (the editor saves 0.5 s into a pause in typing).
const QUIET: Duration = Duration::from_millis(2000);
/// How often a folder looks for another device's push.
const POLL: Duration = Duration::from_secs(60);

pub enum Event {
    /// Where folder `key` stands now.
    Folder(String, SyncState),
}

enum Cmd {
    /// A file under the folder changed.
    Changed,
    Now,
    /// The person paused or resumed it (the flag is shared; the loop just notes it).
    Pause,
    Stop,
}

pub struct Worker {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// The workers, the status each folder last had, and where they send news.
pub struct Runtime {
    pub home: Home,
    pub events: Sender<Event>,
    pub states: HashMap<String, SyncState>,
    workers: HashMap<String, Worker>,
}

impl gpui::Global for Runtime {}

impl Runtime {
    pub fn start() -> (Runtime, Receiver<Event>) {
        let (tx, rx) = channel();
        (Runtime { home: Home::new(), events: tx, states: HashMap::new(), workers: HashMap::new() }, rx)
    }

    /// A thread for each link, none for a folder no longer linked.
    pub fn reconcile(&mut self) {
        // A bucket chosen away (an account chosen on the card): none of its folders runs.
        if !self.home.load().active { self.workers.clear(); return }
        let links = self.home.load().links;
        self.workers.retain(|k, _| links.iter().any(|l| &l.key == k));
        for link in links {
            if self.workers.contains_key(&link.key) { continue }
            let (tx, rx) = channel();
            let stop = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(link.paused));
            let watcher = watch(&link.path, tx.clone());
            let (home, events, key) = (self.home.clone(), self.events.clone(), link.key.clone());
            let (s, p) = (stop.clone(), paused.clone());
            let _ = std::thread::Builder::new().name(format!("s3-{key}")).spawn(move || sync_loop(home, link, rx, events, s, p));
            self.workers.insert(key, Worker { tx, stop, paused, _watcher: watcher });
        }
    }

    pub fn sync_now(&self, key: Option<&str>) {
        for (k, w) in &self.workers { if key.is_none_or(|x| x == k) { let _ = w.tx.send(Cmd::Now); } }
    }

    /// 停止同步: the thread gives up now — no request starts after this — and is
    /// dropped here (the caller unlinks the folder). Whatever it had in flight ends
    /// at its own timeout, and its news is ignored once the link is gone.
    pub fn stop(&mut self, key: &str) {
        if let Some(w) = self.workers.get(key) {
            w.stop.store(true, Ordering::SeqCst);
            let _ = w.tx.send(Cmd::Stop);
        }
        self.workers.remove(key);
    }

    pub fn pause(&self, key: &str, on: bool) {
        if let Some(w) = self.workers.get(key) { w.paused.store(on, Ordering::SeqCst); let _ = w.tx.send(Cmd::Pause); }
    }

    /// Every thread stops (the app is quitting): their locks go with them.
    pub fn quiet(&mut self) { self.workers.clear() }
}

/// Every change under the folder wakes its thread; the engine's own comparison
/// of sizes and contents makes a round with nothing changed cheap.
fn watch(root: &Path, tx: Sender<Cmd>) -> Option<notify::RecommendedWatcher> {
    use notify::Watcher as _;
    let mut w = notify::recommended_watcher(move |e: Result<notify::Event, _>| { if e.is_ok() { let _ = tx.send(Cmd::Changed); } }).ok()?;
    w.watch(root, notify::RecursiveMode::Recursive).ok()?;
    Some(w)
}

fn sync_loop(home: Home, link: Link, rx: Receiver<Cmd>, events: Sender<Event>, stop: Arc<AtomicBool>, paused: Arc<AtomicBool>) {
    let key = link.key.clone();
    let mut failures = 0u32;
    let mut next = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) { return }
        let go = match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Pause) => false,
            Ok(_) | Err(RecvTimeoutError::Timeout) => true,
        };
        // A change, or the person: let the folder settle before reading it.
        if go {
            loop {
                match rx.recv_timeout(QUIET) {
                    Ok(Cmd::Stop) => return,
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
        let _ = events.send(Event::Folder(key.clone(), SyncState::Syncing { phase: Phase::Checking, done: 0, total: 0, bytes: None }));
        let told = |phase: Phase, done: u64, total: u64, bytes: Option<(u64, u64)>| {
            let _ = events.send(Event::Folder(key.clone(), SyncState::Syncing { phase, done, total, bytes }));
        };
        let proxy = crate::settings::prefs().sync_proxy;
        let r = local::sync_folder(&home, &link, Some(proxy.as_str()).filter(|p| !p.is_empty()), &|| paused.load(Ordering::SeqCst), Some(stop.clone()), &told);
        let prev = home.last_state(&key).unwrap_or_default();
        let st = local::state(&prev, &r);
        if let Err(e) = &r { crate::logging::write(&format!("[s3] {key}: {e}")) }
        home.set_last_state(&key, &st);
        let _ = events.send(Event::Folder(key.clone(), st));
        let now = Instant::now();
        next = match &r {
            Ok(_) => { failures = 0; now + POLL }
            Err(e) => {
                failures += 1;
                // A wait in milliseconds since the epoch becomes one from now.
                local::when_retry(e, failures).map(|at| now + Duration::from_millis(at.saturating_sub(fdl_core::time::now_ms()))).unwrap_or(now + Duration::from_secs(3600))
            }
        };
        if stop.load(Ordering::SeqCst) { return }
    }
}
