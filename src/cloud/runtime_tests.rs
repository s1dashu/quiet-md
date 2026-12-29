//! A folder's threads against [`FakeCloud`]: the watcher, the settling, pulls, offline and back.

use super::*;
use fdl_core::remote::cloud::FakeCloud;

/// Removed when it drops: bind it (`&temp(..)` in a call would go at the end of that statement).
fn temp(what: &str) -> fdl_core::vfs::TestDir { fdl_core::vfs::TestDir::new(&format!("quiet-cloud-rt-{what}")).canonical() }

/// After the folder's threads were told to stop: waits (answering flushes) until they're gone, at most
/// ten seconds, so none writes into a test folder that is being removed.
fn wind_down(rx: Receiver<Event>) {
    let end = Instant::now() + Duration::from_secs(10);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) { if let Event::Flush(ack) = e { let _ = ack.send(()); } }
}

/// Events until `want` says yes (Flush answered on the way), at most `secs`.
fn until(rx: &Receiver<Event>, secs: u64, want: impl Fn(&str, &SyncState) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        match e {
            Event::Flush(ack) => { let _ = ack.send(()); }
            Event::Folder(k, s) if want(&k, &s) => return true,
            _ => {}
        }
    }
    false
}

fn synced(k: &str, s: &SyncState) -> bool { k == "k" && matches!(s, SyncState::Synced { .. }) }

#[test]
fn a_folder_syncs_at_start_after_edits_and_when_asked() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("home");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let root = temp("folder");
    std::fs::write(root.join("a.md"), "one").unwrap();
    let api = home.api(cloud.clone(), "macos");
    let link = local::turn_on(&home, &api, "k", &root, "Notes", None).unwrap();
    let (tx, rx) = channel();
    let ctx = Ctx { home: home.clone(), http: cloud.clone(), token: home.token().unwrap(), user: home.load().user.unwrap().id, device: Device { id: "d".into(), name: "Mac".into() }, events: tx };
    let w = Worker::start(ctx, link.clone());
    assert!(until(&rx, 20, synced), "synced at start");
    // Another computer on the same account.
    let other_dir = temp("other");
    let other = Home::at(&other_dir, "https://api.fake.test");
    local::sign_in(&other, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let elsewhere = temp("elsewhere");
    let run = Run { home: &other, http: cloud.clone(), token: other.token().unwrap(), user: other.load().user.unwrap().id, device: Device { id: "e".into(), name: "PC".into() }, stop: None, app: "t".into() };
    let theirs = Link { path: elsewhere.to_path_buf(), ..link.clone() };
    local::sync_folder(&run, &theirs, &|| false, &|_, _, _, _| {}).unwrap();
    assert_eq!(std::fs::read_to_string(elsewhere.join("a.md")).unwrap(), "one");
    // An edit here: the watcher wakes the thread, which waits for the files to settle.
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(root.join("b.md"), "two").unwrap();
    assert!(until(&rx, 30, synced), "synced after the edit");
    local::sync_folder(&run, &theirs, &|| false, &|_, _, _, _| {}).unwrap();
    assert_eq!(std::fs::read_to_string(elsewhere.join("b.md")).unwrap(), "two");
    // An edit elsewhere comes down when asked (the live feed, a window coming forward).
    std::fs::write(elsewhere.join("c.md"), "three").unwrap();
    local::sync_folder(&run, &theirs, &|| false, &|_, _, _, _| {}).unwrap();
    let _ = w.tx.send(Cmd::Pull);
    assert!(until(&rx, 20, synced));
    assert_eq!(std::fs::read_to_string(root.join("c.md")).unwrap(), "three");
    // Offline: says so, and catches up when back.
    cloud.set_offline(true);
    let _ = w.tx.send(Cmd::Now);
    assert!(until(&rx, 20, |_, s| *s == SyncState::Offline));
    cloud.set_offline(false);
    assert!(until(&rx, 30, synced), "back after the retry");
    // A lapsed sign-in stops the folder until the person signs in.
    cloud.fail_next("unauthorized");
    let _ = w.tx.send(Cmd::Now);
    assert!(until(&rx, 20, |_, s| *s == SyncState::Attention(fdl_core::remote::cloud::status::Reason::SignIn)));
    drop(w);
    wind_down(rx);
}

/// The service, with the account's folders failing the first `fail` times they are asked for.
struct NoFolders { cloud: Arc<FakeCloud>, fail: std::sync::Mutex<u32> }

impl Http for NoFolders {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        if req.method == "GET" && req.url.ends_with("/v1/libraries") {
            let mut n = self.fail.lock().unwrap();
            if *n > 0 { *n -= 1; return Err(Error::Offline("dropped".into())) }
        }
        self.cloud.send(req)
    }
}

/// Just signed in on a second computer: the account's other folders show even when the first look
/// at the account doesn't bring them (asked again within seconds, not at the next look ten
/// minutes on); and a look asked with an earlier session never shows its folders.
#[test]
fn the_accounts_folders_show_after_signing_in_even_when_the_first_look_misses_them() {
    let cloud = Arc::new(FakeCloud::new());
    // A folder of the account's, from the first computer.
    let first_dir = temp("first");
    let first = Home::at(&first_dir, "https://api.fake.test");
    local::sign_in(&first, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let root = temp("notes");
    std::fs::write(root.join("a.md"), "one").unwrap();
    let lib = local::turn_on(&first, &first.api(cloud.clone(), "macos"), "k", &root, "Notes", None).unwrap().library;
    // The second signs in; its first look at the account loses the folders on the way.
    let home_dir = temp("second");
    let home = Home::at(&home_dir, "https://api.fake.test");
    let http = Arc::new(NoFolders { cloud: cloud.clone(), fail: std::sync::Mutex::new(2) });
    local::sign_in(&home, http.clone(), "fake:a@example.com", "macos").unwrap();
    let (mut rt, rx) = Runtime::with(home.clone(), http);
    rt.token = home.token();
    let take = |rt: &mut Runtime| loop {
        if let Event::Account { token, usage, sign_ins, libraries, sessions, deleted, export } = rx.recv_timeout(Duration::from_secs(10)).expect("an answer") {
            rt.took_account(token.as_deref(), usage, sign_ins, libraries, sessions, deleted, export);
            return
        }
    };
    rt.refresh_account(true);
    take(&mut rt);
    assert!(rt.libraries.is_empty());
    // Asked again by itself, sooner each time than the ten minutes before.
    let start = Instant::now();
    while rt.libraries.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20), "the folders never came");
        std::thread::sleep(Duration::from_millis(200));
        if rt.account_retry.is_some_and(|(at, _)| Instant::now() >= at) { rt.retry_account(); take(&mut rt) }
    }
    assert_eq!(rt.libraries.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), [lib.as_str()]);
    assert!(rt.account_retry.is_none());
    // An answer asked with a session that is no longer this one's (signed out and in as someone else) is dropped.
    rt.token = Some("qs_someoneelse".into());
    rt.took_account(home.token().as_deref(), None, None, Some(vec![]), None, None, None);
    assert_eq!(rt.libraries.len(), 1);
}

/// The service, each request a little late: a run is still going when the folder's threads stop.
struct Slow(Arc<FakeCloud>);

impl Http for Slow {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        std::thread::sleep(Duration::from_millis(150));
        self.0.send(req)
    }
}

/// A folder's threads stopped in the middle of a run (the folder renamed or merged, the app
/// quitting) leave it on: only the person pauses a folder. It was left paused for good.
#[test]
fn a_folder_stopped_in_the_middle_of_a_run_is_not_paused() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("home");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    // The account's folder, from another computer; it comes down here, slowly.
    let first_dir = temp("first");
    let first = Home::at(&first_dir, "https://api.fake.test");
    local::sign_in(&first, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let theirs = temp("theirs");
    for i in 0..400 { std::fs::write(theirs.join(format!("{i}.md")), format!("page {i}")).unwrap(); }
    let lib = local::turn_on(&first, &first.api(cloud.clone(), "macos"), "f", &theirs, "Notes", None).unwrap();
    let run = Run { home: &first, http: cloud.clone(), token: first.token().unwrap(), user: first.load().user.unwrap().id, device: Device { id: "e".into(), name: "PC".into() }, stop: None, app: "t".into() };
    local::sync_folder(&run, &lib, &|| false, &|_, _, _, _| {}).unwrap();
    let root = temp("folder");
    let link = local::turn_on(&home, &home.api(cloud.clone(), "macos"), "k", &root, "Notes", Some(&lib.library)).unwrap();
    let (tx, rx) = channel();
    let http: Arc<dyn Http + Send + Sync> = Arc::new(Slow(cloud.clone()));
    let ctx = Ctx { home: home.clone(), http, token: home.token().unwrap(), user: home.load().user.unwrap().id, device: Device { id: "d".into(), name: "Mac".into() }, events: tx };
    let w = Worker::start(ctx, link);
    let start = Instant::now();
    while !w.busy.load(Ordering::SeqCst) { assert!(start.elapsed() < Duration::from_secs(10), "never started"); std::thread::sleep(Duration::from_millis(20)) }
    std::thread::sleep(Duration::from_millis(400));
    drop(w);
    // The run gives up at its next request.
    std::thread::sleep(Duration::from_secs(2));
    wind_down(rx);
    assert!(!home.load().link("k").unwrap().paused);
}

/// Quiet's own save goes up at once, not after the watcher's quiet spell, and the watcher's
/// report of that same write doesn't sync it again; `watched` says when another device is there.
#[test]
fn a_save_in_quiet_is_pushed_at_once() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("home");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let root = temp("folder");
    std::fs::write(root.join("a.md"), "one").unwrap();
    let api = home.api(cloud.clone(), "macos");
    local::turn_on(&home, &api, "k", &root, "Notes", None).unwrap();
    let (rt, rx) = Runtime::with(home.clone(), cloud.clone());
    let mut rt = rt;
    rt.token = home.token();
    rt.device = Some(Device { id: "d".into(), name: "Mac".into() });
    rt.reconcile();
    assert!(until(&rx, 20, synced), "synced at start");
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}
    let file = root.join("b.md");
    std::fs::write(&file, "two").unwrap();
    let t = Instant::now();
    rt.saved(&file);
    assert!(until(&rx, 5, synced));
    assert!(t.elapsed() < QUIET, "pushed in {:?}", t.elapsed());
    assert!(cloud.requests().iter().any(|(_, p)| p.ends_with("/commit")));
    // The watcher's report of it comes and goes: nothing more is synced.
    let n = cloud.requests().len();
    std::thread::sleep(QUIET + Duration::from_millis(1000));
    assert_eq!(cloud.requests().len(), n, "{:?}", &cloud.requests()[n..]);
    // Sooner saves only while another device is there, and only for what is synced.
    assert!(!rt.watched(&file));
    rt.workers["k"].others.store(true, Ordering::SeqCst);
    assert!(rt.watched(&file) && !rt.watched(&root.join(".quiet/x.json")) && !rt.watched(&temp("elsewhere").join("c.md")));
    rt.stop_all();
    drop(rt);
    wind_down(rx);
}

/// Offline, a look the app takes on its own isn't started again while the last one is still waiting
/// out its timeouts: one every few seconds piled up hundreds of threads (冯义文, 12-17).
#[test]
fn looks_taken_on_their_own_dont_pile_up_offline() {
    let busy: Arc<AtomicBool> = Default::default();
    let started = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let (release, wait) = channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    for _ in 0..50 {
        let (s, w) = (started.clone(), wait.clone());
        background_once(&busy, "test-look", move || { s.fetch_add(1, Ordering::SeqCst); let _ = w.lock().unwrap().recv(); });
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(started.load(Ordering::SeqCst), 1, "one look at a time");
    release.send(()).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while busy.load(Ordering::SeqCst) { assert!(Instant::now() < end); std::thread::sleep(Duration::from_millis(10)) }
    let s = started.clone();
    background_once(&busy, "test-look", move || { s.fetch_add(1, Ordering::SeqCst); });
    let end = Instant::now() + Duration::from_secs(5);
    while started.load(Ordering::SeqCst) < 2 { assert!(Instant::now() < end, "the next look goes once the last is done"); std::thread::sleep(Duration::from_millis(10)) }
    // The waits between looks while the network is down: 5 s, doubling, at most 5 min.
    assert_eq!([1, 2, 3, 6, 7, 30].map(|n| net_backoff(n).as_secs()), [5, 10, 20, 160, 300, 300]);
}

/// The service, every request waiting until the test lets it go and then not getting through (a
/// network that's down, a proxy that answers nothing); how many are under way at most. Held by the
/// test rather than for a time, so a slow machine can't finish a look before the next is asked for.
#[derive(Default)]
struct Down { now: std::sync::atomic::AtomicU32, most: std::sync::atomic::AtomicU32, open: Mutex<bool>, opened: std::sync::Condvar }

impl Down {
    fn open(&self) { *self.open.lock().unwrap() = true; self.opened.notify_all() }
}

impl Http for Down {
    fn send(&self, _: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(n, Ordering::SeqCst);
        let open = self.open.lock().unwrap();
        drop(self.opened.wait_timeout_while(open, Duration::from_secs(30), |open| !*open).unwrap());
        self.now.fetch_sub(1, Ordering::SeqCst);
        Err(Error::Offline("down".into()))
    }
}

/// Offline, the account is looked at once at a time however often it's asked, and asked again
/// later and later (to 5 min), not every minute.
#[test]
fn the_account_is_looked_at_once_at_a_time_offline() {
    let cloud = Arc::new(FakeCloud::new());
    let home_dir = temp("down");
    let home = Home::at(&home_dir, "https://api.fake.test");
    local::sign_in(&home, cloud.clone(), "fake:a@example.com", "macos").unwrap();
    let down = Arc::new(Down::default());
    let (mut rt, rx) = Runtime::with(home.clone(), down.clone());
    rt.token = home.token();
    rt.refresh_account(true);
    // The first look's request is under way (and stays so until let go): every later ask finds it.
    let end = Instant::now() + Duration::from_secs(10);
    while down.now.load(Ordering::SeqCst) == 0 { assert!(Instant::now() < end, "the look started"); std::thread::sleep(Duration::from_millis(5)) }
    for _ in 0..20 { rt.refresh_account(true) }
    down.open();
    let mut answers = 0;
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(2)) {
        if let Event::Account { token, usage, sign_ins, libraries, sessions, deleted, export } = e {
            answers += 1;
            rt.took_account(token.as_deref(), usage, sign_ins, libraries, sessions, deleted, export);
        }
    }
    assert_eq!(answers, 1, "one look while it was under way");
    assert_eq!(down.most.load(Ordering::SeqCst), 1, "one request at a time");
    // Offline: the account's look stops at its first request, and the next waits longer each time.
    let mut waits = vec![];
    assert!(rt.account_retry.is_some(), "asked again later");
    for _ in 0..8 {
        rt.took_account(rt.token.clone().as_deref(), None, None, None, None, None, None);
        let (at, _) = rt.account_retry.expect("asked again later");
        waits.push(at.saturating_duration_since(Instant::now()).as_secs_f32().round() as u64);
    }
    assert_eq!(waits, [10, 20, 40, 80, 160, 300, 300, 300]);
    // The look marked the network down for the whole process; the tests after this one find it up.
    net_ok();
}

/// No test reaches the system keychain or this computer's cloud sign-in (`TEST_CLOUD_HOME` in main.rs).
#[test]
fn tests_keep_off_the_keychain() {
    let home = Home::new();
    assert!(!home.keychain(), "a test's cloud home keeps its token in a file");
    assert_ne!(home.data, fdl_core::app_dirs::local_data_dir(), "nor is it this computer's");
}

#[test]
fn overdue_scan_waits_while_blocked_or_paused() {
    for (paused, blocked, due) in [(false, true, false), (true, false, true), (true, true, true)] {
        assert_eq!(sync_wait(paused, blocked, due, Duration::ZERO), FULL_SCAN);
    }
    assert_eq!(sync_wait(false, true, true, Duration::ZERO), Duration::ZERO);
    assert_eq!(sync_wait(false, false, false, QUIET), QUIET);
}

/// Cloudflare's Worker upload endpoints, in memory: holds uploads on a gate when asked, counts them,
/// and can fail on command.
struct FakeUpgradeCf {
    uploads: std::sync::atomic::AtomicU32,
    in_flight: std::sync::atomic::AtomicU32,
    fail: AtomicBool,
    hold: Mutex<bool>,
    gate: std::sync::Condvar,
}

impl FakeUpgradeCf {
    fn new(held: bool) -> Self { Self { uploads: Default::default(), in_flight: Default::default(), fail: AtomicBool::new(false), hold: Mutex::new(held), gate: std::sync::Condvar::new() } }
    fn release(&self) { *self.hold.lock().unwrap() = false; self.gate.notify_all() }
}

impl Http for FakeUpgradeCf {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        let path = req.url.strip_prefix(fdl_core::remote::cloud::deploy::API).unwrap_or(&req.url);
        let ok = |v: serde_json::Value| Ok(fdl_core::remote::Response { status: 200, headers: vec![], body: serde_json::json!({ "success": true, "errors": [], "result": v }).to_string().into_bytes() });
        match (req.method.as_str(), path) {
            ("GET", p) if p.starts_with("/accounts?") => ok(serde_json::json!([{ "id": "acc1", "name": "me" }])),
            ("GET", "/accounts/acc1/workers/scripts") => ok(serde_json::json!([{ "id": "quiet-sync", "migration_tag": "v1" }])),
            ("GET", "/accounts/acc1/workers/scripts/quiet-sync/settings") => ok(serde_json::json!({ "bindings": [{ "type": "plain_text", "name": "MODE", "text": "selfhost" }] })),
            ("PUT", "/accounts/acc1/workers/scripts/quiet-sync") => {
                self.uploads.fetch_add(1, Ordering::SeqCst);
                self.in_flight.fetch_add(1, Ordering::SeqCst);
                let hold = self.hold.lock().unwrap();
                drop(self.gate.wait_timeout_while(hold, Duration::from_secs(10), |h| *h).unwrap());
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                if self.fail.load(Ordering::SeqCst) { return Err(Error::Other("cloudflare upload failed".into())) }
                ok(serde_json::json!({}))
            }
            _ => Err(Error::Other(format!("unexpected {} {path}", req.method))),
        }
    }
}

/// Self-hosted `/v1/status` answering with whatever version the test sets, or stalling until cancelled.
struct FakeOwnStatus { version: Mutex<String>, stall: AtomicBool }

impl FakeOwnStatus {
    fn new(version: &str) -> Self { Self { version: Mutex::new(version.into()), stall: AtomicBool::new(false) } }
}

impl Http for FakeOwnStatus {
    fn send(&self, req: fdl_core::remote::Request) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        if req.method == "GET" && req.url.ends_with("/v1/status") {
            let v = self.version.lock().unwrap().clone();
            let body = serde_json::json!({ "ok": true, "protocol": 1, "min_protocol": 1, "mode": "selfhost", "server": { "version": v, "storage": "do", "region": "apac", "key": "set", "quota": 4u64 << 30 } });
            return Ok(fdl_core::remote::Response { status: 200, headers: vec![], body: body.to_string().into_bytes() });
        }
        Err(Error::Offline("unused".into()))
    }

    fn send_until(&self, req: fdl_core::remote::Request, sent: &dyn Fn(u64), stop: &Arc<AtomicBool>) -> fdl_core::remote::Result<fdl_core::remote::Response> {
        if self.stall.load(Ordering::SeqCst) {
            let until = Instant::now() + Duration::from_secs(5);
            while !stop.load(Ordering::SeqCst) && Instant::now() < until { std::thread::sleep(Duration::from_millis(10)) }
            return Err(Error::Offline(fdl_core::remote::PAUSED.into()));
        }
        self.send_counted(req, sent)
    }
}

fn recv_upgraded(rx: &Receiver<Event>) -> (u64, String, UpgradeResult) {
    let end = Instant::now() + Duration::from_secs(10);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if let Event::Upgraded { run, base, result } = e { return (run, base, result) }
    }
    panic!("upgrade never finished")
}

/// Upgrading a self-hosted server marks itself busy at once, drops repeated clicks (including after
/// switching away and back while the upload is still in flight), enforces the wall-clock status
/// polling deadline even when `/v1/status` stalls, updates the server info on success, clears busy
/// on slow propagation or failure, and drops stale `Server`/`Upgraded` events after switching servers.
#[test]
fn upgrade_server_tracks_progress_prevents_duplicates_and_reports_outcomes() {
    let home_dir = temp("upgrade");
    let base = "https://quiet-sync.example.workers.dev";
    let other = "https://other.example.workers.dev";
    let home = Home::at(&home_dir, base);
    let own = Arc::new(FakeOwnStatus::new("0.2.12"));
    let (mut rt, rx) = Runtime::with(home, own.clone());
    assert!(!rt.upgrading());

    // 1. Busy while uploading, repeated clicks ignored, Done updates ServerInfo and clears busy.
    let cf = Arc::new(FakeUpgradeCf::new(true));
    assert!(rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf.clone(), Duration::from_secs(2), Duration::from_millis(10)));
    assert!(rt.upgrading());
    let wait = Instant::now() + Duration::from_secs(5);
    while cf.in_flight.load(Ordering::SeqCst) == 0 { assert!(Instant::now() < wait, "upload started"); std::thread::sleep(Duration::from_millis(5)) }
    for _ in 0..5 { assert!(!rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf.clone(), Duration::from_secs(2), Duration::from_millis(10))); }
    *own.version.lock().unwrap() = "0.2.19".into();
    cf.release();
    let (run, got_base, result) = recv_upgraded(&rx);
    assert_eq!(cf.uploads.load(Ordering::SeqCst), 1, "uploaded only once");
    assert_eq!(got_base, base);
    assert!(matches!(result, UpgradeResult::Done(ref info) if info.version == "0.2.19"));
    assert!(matches!(rt.took_upgrade(run, &got_base, result), Some(UpgradeResult::Done(_))));
    assert!(!rt.upgrading());
    assert_eq!(rt.server.as_ref().map(|s| s.version.as_str()), Some("0.2.19"));

    // 2. Uploaded, but /v1/status stalls past the wall-clock deadline: bounded by timeout and clears busy.
    *own.version.lock().unwrap() = "0.2.12".into();
    own.stall.store(true, Ordering::SeqCst);
    let cf2 = Arc::new(FakeUpgradeCf::new(false));
    let started = Instant::now();
    assert!(rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf2, Duration::from_millis(120), Duration::from_millis(50)));
    let (run, got_base, result) = recv_upgraded(&rx);
    assert!(started.elapsed() < Duration::from_secs(2), "poll deadline bounded stalled status ({:?})", started.elapsed());
    assert_eq!(result, UpgradeResult::Uploaded("0.2.19".into()));
    assert_eq!(rt.took_upgrade(run, &got_base, result), Some(UpgradeResult::Uploaded("0.2.19".into())));
    assert!(!rt.upgrading());
    own.stall.store(false, Ordering::SeqCst);

    // 3. Failure clears busy with Failed and lets the user try again.
    let cf3 = Arc::new(FakeUpgradeCf::new(false));
    cf3.fail.store(true, Ordering::SeqCst);
    assert!(rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf3, Duration::from_secs(1), Duration::from_millis(10)));
    let (run, got_base, result) = recv_upgraded(&rx);
    assert!(matches!(result, UpgradeResult::Failed(_)));
    assert!(matches!(rt.took_upgrade(run, &got_base, result), Some(UpgradeResult::Failed(_))));
    assert!(!rt.upgrading());

    // 4. Switching away to another server and switching back while the upload is still in flight
    //    keeps A locked against concurrent uploads; when A finishes back on A, it completes once.
    let cf4 = Arc::new(FakeUpgradeCf::new(true));
    assert!(rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf4.clone(), Duration::from_secs(2), Duration::from_millis(10)));
    assert!(rt.upgrading());
    let wait = Instant::now() + Duration::from_secs(5);
    while cf4.in_flight.load(Ordering::SeqCst) == 0 { assert!(Instant::now() < wait, "upload started"); std::thread::sleep(Duration::from_millis(5)) }
    let epoch_before_switch = rt.switch_gen;
    rt.switch(other);
    rt.http = own.clone();
    assert!(!rt.upgrading(), "another server is not shown as upgrading");
    rt.switch(base);
    rt.http = own.clone();
    assert!(rt.upgrading(), "returning to A still shows A as upgrading");
    assert!(!rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf4.clone(), Duration::from_secs(2), Duration::from_millis(10)), "still blocked against concurrent upload");
    *own.version.lock().unwrap() = "0.2.19".into();
    cf4.release();
    let (run, got_base, result) = recv_upgraded(&rx);
    assert_eq!(cf4.uploads.load(Ordering::SeqCst), 1, "still uploaded only once across switch-back");
    assert!(matches!(rt.took_upgrade(run, &got_base, result), Some(UpgradeResult::Done(_))));
    assert!(!rt.upgrading());

    // 5. Completing while viewing another server cleans up A's lock without corrupting B, and a stale
    //    Event::Server from a previous switch epoch is ignored on both B and A.
    let cf5 = Arc::new(FakeUpgradeCf::new(true));
    assert!(rt.upgrade_server("tok".into(), "quiet-sync".into(), "0.2.19", cf5.clone(), Duration::from_secs(2), Duration::from_millis(10)));
    rt.switch(other);
    rt.http = own.clone();
    assert!(!rt.upgrading());
    cf5.release();
    let (run, got_base, result) = recv_upgraded(&rx);
    assert_eq!(rt.took_upgrade(run, &got_base, result), None);
    let stale_info = api::ServerInfo { version: "0.2.12".into(), storage: "do".into(), region: "apac".into(), key: "set".into(), quota: 4 << 30 };
    rt.took_server(base, epoch_before_switch, stale_info.clone());
    rt.took_server(other, epoch_before_switch, stale_info);
    assert!(rt.server.is_none());
    rt.switch(base);
    assert!(!rt.upgrading(), "A's lock was released when its background run finished while on B");
}
