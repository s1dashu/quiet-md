//! Third-party S3-compatible storage in the app (docs/design/s3-sync.md): the
//! connections and links this computer keeps (`fdl_core::remote::s3::local`),
//! a thread per synced folder ([`runtime`]), and the settings page
//! ([`settings`]). Desktop only: a browser has no business holding a secret key.

pub mod desktop;
pub mod runtime;
pub mod settings;

use crate::app::Workspace;
use crate::input::TextField;
use crate::settings::tr;
use fdl_core::remote::cloud::status::FolderSync;
use fdl_core::remote::s3::config::{Addressing, Connection};
use fdl_core::remote::s3::local::{Config, Home, Link};
use fdl_core::remote::s3::{Client, Credentials};
use fdl_core::remote::UreqHttp;
use gpui::*;

/// The settings page's form, its fields alive between frames as the Git
/// mirror's are (`mirror_settings`), and what the page says under them.
pub struct Form {
    pub name: Entity<TextField>,
    pub endpoint: Entity<TextField>,
    pub access: Entity<TextField>,
    pub secret: Entity<TextField>,
    pub bucket: Entity<TextField>,
    pub region: Entity<TextField>,
    pub prefix: Entity<TextField>,
    pub timeout: Entity<TextField>,
    pub concurrency: Entity<TextField>,
    /// Path-style addressing (the safe default), or the bucket in the host.
    pub path_style: bool,
    /// Check the certificate (on), or accept a self-signed one.
    pub verify: bool,
    _subs: Vec<Subscription>,
}

/// What the interface reads: each top-level folder's place, and the form's news.
#[derive(Default)]
pub struct S3 {
    /// The connections and links as last read (`config.json`): the page reads this,
    /// not the disk, each frame.
    pub config: Config,
    pub status: Vec<FolderSync>,
    pub form: Option<Form>,
    /// The row on 设置 › 同步 opened: its settings under it.
    pub open: bool,
    /// The last save or test: (went well, what to say).
    pub note: Option<(bool, String)>,
    pub testing: bool,
}

impl Global for S3 {}

pub fn init(cx: &mut App) { desktop::init(cx) }

/// 配置… / 收起 on 设置 › 同步's third-party row.
pub fn toggle_open(cx: &mut App) {
    let st = cx.default_global::<S3>();
    st.open = !st.open;
    st.note = None;
    cx.refresh_windows();
}

/// Runs `f` on the runtime, when the app has started it (a scripted run may not).
fn with_rt(cx: &mut App, f: impl FnOnce(&mut runtime::Runtime)) {
    if cx.has_global::<runtime::Runtime>() { f(cx.global_mut::<runtime::Runtime>()) }
}

pub fn home() -> Home { Home::new() }

/// Whether a bucket keeps folder `key`: one service at a time (`sync.md` D13).
pub fn linked(key: &str) -> bool { home().load().link(key).is_some() }

/// Whether a bucket is the way this computer syncs now (its button chosen on 设置 › 同步).
pub fn active(cx: &App) -> bool { cx.try_global::<S3>().is_some_and(|s| s.config.active) }

/// Whether a bucket is set up at all.
pub fn configured(cx: &App) -> bool { cx.try_global::<S3>().is_some_and(|s| !s.config.connections.is_empty()) }

/// The Amazon S3 button: chosen, the bucket is the way this computer syncs and its
/// settings show under the card; another way chosen, it stops (its folders stay linked).
pub fn choose(cx: &mut App) {
    set_active(true, cx);
    cx.default_global::<S3>().open = true;
    cx.refresh_windows();
}

/// Chosen or not: the folder threads run only while it is, so a bucket chosen away stops.
pub fn set_active(on: bool, cx: &mut App) {
    let home = home();
    if home.load().active != on { let _ = home.update(|cfg| cfg.active = on); }
    if cx.has_global::<S3>() { cx.global_mut::<S3>().config.active = on }
    with_rt(cx, |rt| rt.reconcile());
    desktop::rebuild(cx);
    if on { sync_now(None, cx) } else { with_rt(cx, |rt| rt.quiet()) }
    cx.refresh_windows();
}

/// Folder `key`'s sync, when S3 is what syncs it.
pub fn folder(key: &str, cx: &App) -> Option<FolderSync> {
    cx.try_global::<S3>().and_then(|s| s.status.iter().find(|f| f.key == key).cloned())
}



// ------------------------------------------------------------ the form

/// Makes the form's fields, filled with the saved connection (or empty), once.
pub fn ensure_form(cx: &mut Context<Workspace>) {
    if cx.default_global::<S3>().form.is_some() { return }
    let existing = cx.global::<S3>().config.connections.first().cloned();
    let has_secret = existing.as_ref().is_some_and(|c| home().secret(&c.id).is_some());
    let field = |placeholder: SharedString, text: &str, cx: &mut Context<Workspace>| cx.new(|cx| {
        let mut f = TextField::new(placeholder, cx);
        f.set_text(text, cx);
        f
    });
    let c = existing.clone().unwrap_or(Connection {
        id: String::new(), name: String::new(), endpoint: String::new(), access_key: String::new(),
        bucket: String::new(), region: String::new(), prefix: String::new(), addressing: Addressing::Path,
        verify_tls: true, timeout_secs: 30, concurrency: 4,
    });
    let name = field(tr("七牛", "Qiniu").into(), &c.name, cx);
    let endpoint = field("http://s3.cn-east-2.qiniucs.com/".into(), &c.endpoint, cx);
    let access = field("Access Key".into(), &c.access_key, cx);
    let secret = field(if has_secret { tr("已保存的密钥，留空不改", "Saved secret key; leave empty to keep it") } else { "Secret Key" }.into(), "", cx);
    secret.update(cx, |f, _| f.masked = true);
    let bucket = field("siyuan-luna".into(), &c.bucket, cx);
    let region = field("cn-east-2".into(), &c.region, cx);
    let prefix = field(tr("留空：桶的根目录", "Empty: the bucket's root").into(), &c.prefix, cx);
    let timeout = field("30".into(), &c.timeout_secs.to_string(), cx);
    let concurrency = field("4".into(), &c.concurrency.to_string(), cx);
    let subs = [&name, &endpoint, &access, &secret, &bucket, &region, &prefix, &timeout, &concurrency].map(|f| {
        cx.subscribe(f, |_w, _, ev: &crate::input::TextFieldEvent, cx| match ev {
            crate::input::TextFieldEvent::Submit => save_form(cx),
            crate::input::TextFieldEvent::Cancel => { cx.notify() }
            _ => {}
        })
    }).into();
    cx.default_global::<S3>().form = Some(Form {
        name, endpoint, access, secret, bucket, region, prefix, timeout, concurrency,
        path_style: c.addressing == Addressing::Path, verify: c.verify_tls, _subs: subs,
    });
}

/// 保存: the connection as typed (the secret into the keychain), then every
/// folder of it syncs.
pub fn save_form(cx: &mut App) {
    let Some(f) = cx.try_global::<S3>().and_then(|s| s.form.as_ref()) else { return };
    let read = |e: &Entity<TextField>| e.read(cx).text.trim().to_string();
    let existing = cx.global::<S3>().config.connections.first().cloned();
    let c = Connection {
        id: existing.as_ref().map(|c| c.id.clone()).filter(|id| !id.is_empty()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        name: read(&f.name),
        endpoint: read(&f.endpoint),
        access_key: read(&f.access),
        bucket: read(&f.bucket),
        region: read(&f.region),
        prefix: read(&f.prefix),
        addressing: if f.path_style { Addressing::Path } else { Addressing::VirtualHosted },
        verify_tls: f.verify,
        timeout_secs: read(&f.timeout).parse().unwrap_or(30),
        concurrency: read(&f.concurrency).parse().unwrap_or(4),
    };
    let typed_secret = read(&f.secret);
    let done = (|| -> std::result::Result<(), String> {
        c.validate().map_err(|e| e.to_string())?;
        if typed_secret.is_empty() && home().secret(&c.id).is_none() {
            return Err(tr("要填 Secret Key。", "Enter the secret key.").to_string())
        }
        if !typed_secret.is_empty() { home().set_secret(&c.id, &typed_secret).map_err(|e| e.to_string())? }
        home().update(|cfg| {
            match cfg.connection_mut(&c.id) {
                Some(old) => *old = c.clone(),
                None => cfg.connections.push(c.clone()),
            }
        }).map_err(|e| e.to_string())?;
        Ok(())
    })();
    let st = cx.default_global::<S3>();
    st.note = Some(match &done {
        Ok(()) => (true, tr("已保存。", "Saved.").to_string()),
        Err(e) => (false, e.clone()),
    });
    if done.is_ok() {
        // Saved: this is the way this computer syncs now, as the button says.
        if home().load().active { desktop::rebuild(cx); sync_now(None, cx) } else { set_active(true, cx) }
    }
    cx.refresh_windows();
}

/// 测试连接: HEAD the bucket, write, read and delete a probe object, and say
/// whether the service takes conditional writes (the head's one-at-a-time move).
pub fn test_form(cx: &mut App) {
    let Some(f) = cx.try_global::<S3>().and_then(|s| s.form.as_ref()) else { return };
    let read = |e: &Entity<TextField>| e.read(cx).text.trim().to_string();
    let existing = cx.global::<S3>().config.connections.first().cloned();
    let c = Connection {
        id: existing.as_ref().map(|c| c.id.clone()).filter(|id| !id.is_empty()).unwrap_or_default(),
        name: read(&f.name), endpoint: read(&f.endpoint), access_key: read(&f.access), bucket: read(&f.bucket),
        region: read(&f.region), prefix: read(&f.prefix),
        addressing: if f.path_style { Addressing::Path } else { Addressing::VirtualHosted },
        verify_tls: f.verify,
        timeout_secs: read(&f.timeout).parse().unwrap_or(30),
        concurrency: read(&f.concurrency).parse().unwrap_or(4),
    };
    let typed = read(&f.secret);
    let secret = if typed.is_empty() { home().secret(&c.id) } else { Some(typed) };
    let proxy = crate::settings::prefs().sync_proxy;
    {
        let st = cx.default_global::<S3>();
        st.testing = true;
        st.note = None;
    }
    let task = cx.background_spawn(async move {
        let limits = c.limits().map_err(|e| e.to_string())?;
        if c.validate().is_err() { return Err(c.validate().err().map(|e| e.to_string()).unwrap_or_default()) }
        let secret = secret.ok_or_else(|| "要填 Secret Key。".to_string())?;
        let http = UreqHttp::configured(Some(proxy.as_str()).filter(|p| !p.is_empty()), fdl_core::remote::Limits {
            timeout: Some(limits.timeout), allow_http: limits.allow_http, verify_tls: limits.verify_tls,
        });
        let creds = Credentials { access_key: c.access_key.clone(), secret_key: secret, session_token: None };
        let client = Client::new(std::sync::Arc::new(http), &c, creds).map_err(|e| e.to_string())?;
        client.probe().map_err(|e| e.to_string())?;
        client.conditional_writes().map_err(|e| e.to_string())
    });
    cx.spawn(async move |cx| {
        let r = task.await;
        cx.update(|cx| {
            let st = cx.default_global::<S3>();
            st.testing = false;
            st.note = Some(match r {
                Ok(true) => (true, tr("连接正常；这个服务支持条件写入。", "Connected; the service takes conditional writes.").to_string()),
                Ok(false) => (true, tr("连接正常；这个服务忽略条件写入，仍可用（并发推送时另一台设备多等一轮）。", "Connected; the service ignores conditional writes — it still works (another device waits one round when two push at once).").to_string()),
                Err(e) => (false, e),
            });
            cx.refresh_windows();
        });
    }).detach();
}

// ------------------------------------------------------------ the folders

/// The top-level folders as the app lists them: (key, name, path).
fn tops(cx: &App) -> Vec<(String, String, std::path::PathBuf)> {
    cx.try_global::<crate::shared_store::SharedStore>().map(|s| s.shown_tops()).unwrap_or_default()
        .into_iter().map(|(k, n, p, _)| (k, n, p)).collect()
}

/// 开始同步 / 停止同步 for folder `key`.
pub fn set_folder(key: &str, on: bool, cx: &mut App) {
    let home = home();
    if on {
        let Some(c) = home.load().connections.into_iter().next() else {
            cx.default_global::<S3>().note = Some((false, tr("先在 设置 › 同步 的「另一种同步方式」里保存一个 S3 连接。", "Save an S3 connection under Settings › Sync › Another way to sync first.").to_string()));
            return
        };
        let Some(path) = tops(cx).into_iter().find(|t| t.0 == key).map(|t| t.2) else { return };
        let key = key.to_string();
        if let Err(e) = home.update(|cfg| {
            if cfg.link(&key).is_none() {
                cfg.links.push(Link { key: key.clone(), path, connection: c.id.clone(), branch: key.clone(), merge: false, paused: false });
            }
        }) {
            cx.default_global::<S3>().note = Some((false, e.to_string()));
            return
        }
    } else {
        // The thread first: it must not keep going, nor keep reporting a failure of a
        // folder that no longer syncs.
        with_rt(cx, |rt| rt.stop(key));
        let key = key.to_string();
        if let Err(e) = home.update(|cfg| { cfg.unlink(&key); }) {
            cx.default_global::<S3>().note = Some((false, e.to_string()));
            return
        }
        cx.default_global::<S3>().note = Some((true, tr("已停止同步：这个文件夹只在这台电脑上。", "Stopped: this folder is only on this computer now.").to_string()));
    }
    with_rt(cx, |rt| rt.reconcile());
    desktop::rebuild(cx);
    if on { sync_now(Some(key), cx) }
    cx.refresh_windows();
}

pub fn sync_now(key: Option<&str>, cx: &mut App) {
    with_rt(cx, |rt| rt.sync_now(key));
}

pub fn pause(key: &str, on: bool, cx: &mut App) {
    let home = home();
    let key2 = key.to_string();
    let _ = home.update(|cfg| { if let Some(l) = cfg.link_mut(&key2) { l.paused = on } });
    with_rt(cx, |rt| rt.pause(key, on));
    desktop::rebuild(cx);
    cx.refresh_windows();
}

/// 合并 on the first sync with files on both sides (`Reason::FirstChoice`).
pub fn merge_first(key: &str, cx: &mut App) {
    let home = home();
    let key2 = key.to_string();
    let _ = home.update(|cfg| { if let Some(l) = cfg.link_mut(&key2) { l.merge = true; l.paused = false } });
    desktop::rebuild(cx);
    sync_now(Some(key), cx);
}
