//! Signing in to Feishu (docs/design/feishu-sync.md §2.4, §3, §8.2 #1): the three routes'
//! credentials and a [`Session`] that keeps the user's access token fresh.
//!
//! - Route B: [`Registration`] has Feishu make a personal app in the person's own tenant
//!   (`oauth/v1/app/registration`, `archetype=PersonalAgent`, a device code the person
//!   confirms in Feishu), then [`DeviceFlow`] signs them in to it (`oauth/v1/device_authorization`
//!   with Basic `app_id:secret`, then `oauth/v3/token`).
//! - Route C: the person's own app; [`Browser`] signs in with an authorisation code and PKCE,
//!   caught on a 127.0.0.1 port the app's console lists as its redirect ([`redirect_uri`]).
//! - Route A: Quiet's store app; the server holds the refresh token, the session asks it ([`Exchange`]).
//!
//! The access token lasts 7200 s, the refresh token 7 days and works once (Feishu hands a new
//! one with every refresh). The app secret and the grant live in [`Secrets`]: the system
//! keychain ([`Keychain`]) or, in tests, memory ([`MemorySecrets`]).

use super::api::{Clock, Tokens, enc, form};
use super::{AppSource, Brand, Error, Link, Result};
use crate::remote::{Http, Request, Response};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Digest;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What sync asks the person for (§8.2 #1: all auto-approved in a personal tenant).
pub const SCOPES: &str = "docx:document docx:document:readonly docx:document:create docx:document:write_only docs:document.media:upload docs:document.media:download wiki:wiki wiki:wiki:readonly wiki:node:create wiki:node:move wiki:space:read drive:drive drive:drive:readonly docs:doc docs:event:subscribe space:document:delete board:whiteboard:node:read board:whiteboard:node:create bitable:app offline_access";

/// Which of [`SCOPES`] a grant doesn't have (`granted`: the token's `scope`, space-separated). A
/// sign-in from before a scope was added lacks it until the person allows Quiet again; empty when
/// Feishu said nothing (an old grant): nothing is known to be missing.
pub fn lacking(granted: &str) -> Vec<&'static str> {
    if granted.trim().is_empty() { return vec![] }
    let have: std::collections::HashSet<&str> = granted.split_whitespace().collect();
    SCOPES.split_whitespace().filter(|s| !have.contains(s)).collect()
}

/// Whether an error is Feishu's 「no scope for this」 (99991679): the sign-in is fine, it was given less than Quiet asks now.
pub fn is_scope(e: &super::Error) -> bool { matches!(e, super::Error::Auth(m) if m.contains("99991679")) }

/// A route B or C app: its id and secret.
#[derive(Clone, PartialEq, Eq)]
pub struct App { pub brand: Brand, pub id: String, pub secret: String }
impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "App({:?}, {}, …)", self.brand, self.id) }
}

/// The user's tokens, with when each runs out (Unix seconds).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub access: String,
    pub expires: u64,
    #[serde(default)]
    pub refresh: String,
    #[serde(default)]
    pub refresh_expires: u64,
    #[serde(default)]
    pub scope: String,
}
impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "Grant(expires {}, refresh until {}, {})", self.expires, self.refresh_expires, self.scope) }
}

/// Who signed in ([`user_info`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User { pub open_id: String, pub name: String, pub tenant: String }

fn b64url(b: &[u8]) -> String { base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b) }
fn random() -> String { b64url(&[*uuid::Uuid::new_v4().as_bytes(), *uuid::Uuid::new_v4().as_bytes()].concat()) }

fn post_form(http: &dyn Http, url: &str, pairs: &[(&str, &str)], basic: Option<&App>) -> Result<Value> {
    let mut headers = vec![("Content-Type".to_string(), "application/x-www-form-urlencoded".to_string())];
    if let Some(a) = basic { headers.push(("Authorization".into(), format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", a.id, a.secret))))) }
    let r = http.send(Request { method: "POST".into(), url: url.into(), headers, body: Some(form(pairs)) })?;
    json(&r)
}

fn json(r: &Response) -> Result<Value> {
    if r.status >= 500 { return Err(Error::Offline(format!("Feishu answered HTTP {}", r.status))) }
    serde_json::from_slice(&r.body).map_err(|_| Error::Other(format!("Feishu's sign-in answered HTTP {} with something unreadable", r.status)))
}

fn num(v: &Value, k: &str) -> u64 { v[k].as_u64().or_else(|| v[k].as_str().and_then(|s| s.parse().ok())).unwrap_or(0) }
fn st(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or_default().to_string() }

/// An OAuth error answer in plain words: the person said no, it ran out, the app is wrong.
fn oauth_error(v: &Value) -> Error {
    let e = st(v, "error");
    let desc = Some(st(v, "error_description")).filter(|d| !d.is_empty()).unwrap_or_else(|| e.clone());
    match e.as_str() {
        "access_denied" => Error::Auth("you cancelled connecting Feishu".into()),
        "expired_token" | "invalid_grant" => Error::Auth(format!("the Feishu sign-in ran out: {desc}")),
        "invalid_client" | "unauthorized_client" => Error::Auth(format!("Feishu doesn't know this app: {desc}")),
        _ if e.is_empty() => { let code = v["code"].as_i64().unwrap_or(0); match code {
            20026 | 20037 | 20064 | 20073 => Error::Auth(format!("connect Feishu again (Feishu {code})")),
            20050 => Error::Offline("Feishu's sign-in is busy".into()),
            _ => Error::Other(format!("Feishu's sign-in said {code}: {}", st(v, "msg"))),
        } }
        _ => Error::Auth(format!("Feishu's sign-in said {e}: {desc}")),
    }
}

fn grant(v: &Value, unix: u64) -> Result<Grant> {
    let access = st(v, "access_token");
    if access.is_empty() { return Err(oauth_error(v)) }
    let refresh_in = num(v, "refresh_token_expires_in");
    Ok(Grant { access, expires: unix + num(v, "expires_in").max(60), refresh: st(v, "refresh_token"), refresh_expires: if refresh_in > 0 { unix + refresh_in } else { 0 }, scope: st(v, "scope") })
}

/// One step of a device-code flow.
#[derive(Debug, PartialEq)]
pub enum Poll<T> { Pending, Done(T) }

/// What the person is shown while a device code waits: a link (and the code in it) to confirm in Feishu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown { pub url: String, pub user_code: String, pub expires_in: u64 }

/// Route B, step one: a personal app made for the person in their tenant once they confirm.
#[derive(Debug)]
pub struct Registration { brand: Brand, device_code: String, pub interval: u64, pub shown: Shown }

/// What [`Registration`] gives: the app (its secret to keep in [`Secrets`]) and who made it.
#[derive(Debug, PartialEq)]
pub struct Registered { pub app: App, pub open_id: String }

impl Registration {
    /// Starts on Feishu's accounts host; a Lark person's answer moves the polling to Lark's (lark-cli does the same).
    pub fn begin(http: &dyn Http, brand: Brand) -> Result<Registration> {
        let v = post_form(http, &format!("{}/oauth/v1/app/registration", brand.accounts()), &[("action", "begin"), ("archetype", "PersonalAgent"), ("auth_method", "client_secret"), ("request_user_info", "open_id tenant_brand")], None)?;
        let device_code = st(&v, "device_code");
        if device_code.is_empty() { return Err(oauth_error(&v)) }
        let user_code = st(&v, "user_code");
        let expires_in = Some(num(&v, "expire_in")).filter(|n| *n > 0).unwrap_or(num(&v, "expires_in")).max(60);
        Ok(Registration { brand, device_code, interval: num(&v, "interval").clamp(1, 60), shown: Shown { url: format!("{}/page/cli?user_code={}", brand.open(), enc(&user_code)), user_code, expires_in } })
    }

    /// Asks once whether the person confirmed; wait [`interval`](Self::interval) seconds between asks.
    pub fn poll(&mut self, http: &dyn Http) -> Result<Poll<Registered>> {
        let v = post_form(http, &format!("{}/oauth/v1/app/registration", self.brand.accounts()), &[("action", "poll"), ("device_code", &self.device_code)], None)?;
        let tb = v["user_info"]["tenant_brand"].as_str().unwrap_or_default();
        let brand = if tb == "lark" { Brand::Lark } else if tb == "feishu" { Brand::Feishu } else { self.brand };
        if brand != self.brand { self.brand = brand; if st(&v, "client_id").is_empty() { return Ok(Poll::Pending) } }
        match st(&v, "error").as_str() {
            "" => {}
            "authorization_pending" => return Ok(Poll::Pending),
            "slow_down" => { self.interval = (self.interval + 5).min(60); return Ok(Poll::Pending) }
            _ => return Err(oauth_error(&v)),
        }
        let (id, secret) = (st(&v, "client_id"), st(&v, "client_secret"));
        if id.is_empty() || secret.is_empty() { return Ok(Poll::Pending) }
        Ok(Poll::Done(Registered { app: App { brand, id, secret }, open_id: v["user_info"]["open_id"].as_str().unwrap_or_default().into() }))
    }
}

/// Route B (and C without a redirect), step two: the user signs in to `app` by confirming a code.
#[derive(Debug)]
pub struct DeviceFlow { app: App, device_code: String, pub interval: u64, pub shown: Shown }

impl DeviceFlow {
    pub fn begin(http: &dyn Http, app: &App, scopes: &str) -> Result<DeviceFlow> {
        let v = post_form(http, &format!("{}/oauth/v1/device_authorization", app.brand.accounts()), &[("client_id", &app.id), ("scope", scopes)], Some(app))?;
        let device_code = st(&v, "device_code");
        if device_code.is_empty() { return Err(oauth_error(&v)) }
        let url = Some(st(&v, "verification_uri_complete")).filter(|u| !u.is_empty()).unwrap_or_else(|| st(&v, "verification_uri"));
        Ok(DeviceFlow { app: app.clone(), device_code, interval: num(&v, "interval").clamp(1, 60), shown: Shown { url, user_code: st(&v, "user_code"), expires_in: num(&v, "expires_in").max(60) } })
    }

    pub fn poll(&mut self, http: &dyn Http, unix: u64) -> Result<Poll<Grant>> {
        let a = &self.app;
        let v = post_form(http, &format!("{}/oauth/v3/token", a.brand.accounts()), &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("device_code", &self.device_code), ("client_id", &a.id), ("client_secret", &a.secret)], None)?;
        match st(&v, "error").as_str() {
            "authorization_pending" => Ok(Poll::Pending),
            "slow_down" => { self.interval = (self.interval + 5).min(60); Ok(Poll::Pending) }
            _ => grant(&v, unix).map(Poll::Done),
        }
    }
}

/// Polls a device-code step every `interval` seconds until done, cancelled or `expires_in` is up.
pub fn wait<T>(clock: &dyn Clock, expires_in: u64, cancelled: &dyn Fn() -> bool, mut step: impl FnMut() -> Result<(Poll<T>, u64)>) -> Result<T> {
    let end = clock.now() + Duration::from_secs(expires_in);
    loop {
        if cancelled() { return Err(Error::Other("cancelled".into())) }
        let (p, interval) = step()?;
        if let Poll::Done(t) = p { return Ok(t) }
        if clock.now() >= end { return Err(Error::Auth("the Feishu code ran out: try again".into())) }
        // Short naps, so cancelling is felt within a second.
        for _ in 0..interval { if cancelled() { break } clock.sleep(Duration::from_secs(1)) }
    }
}

/// A refresh: the new grant (Feishu rotates the refresh token: keep the new one at once).
pub fn refresh(http: &dyn Http, app: &App, refresh_token: &str, unix: u64) -> Result<Grant> {
    let v = post_form(http, &format!("{}/oauth/v3/token", app.brand.accounts()), &[("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", &app.id), ("client_secret", &app.secret)], None)?;
    grant(&v, unix)
}

/// Who `access` belongs to (`authen/v1/user_info`).
pub fn user_info(http: &dyn Http, brand: Brand, access: &str) -> Result<User> {
    let r = http.send(Request { method: "GET".into(), url: format!("{}/open-apis/authen/v1/user_info", brand.open()), headers: vec![("Authorization".into(), format!("Bearer {access}"))], body: None })?;
    if let Some(e) = super::api::error_of(&r, 0) { return Err(e) }
    let v = json(&r)?;
    let d = &v["data"];
    Ok(User { open_id: st(d, "open_id"), name: st(d, "name"), tenant: st(d, "tenant_key") })
}

/// The port route C's browser sign-in answers on: the app's console must list [`redirect_uri`] as is.
pub const PORT: u16 = 47823;
/// The redirect a route C app registers.
pub fn redirect_uri(port: u16) -> String { format!("http://127.0.0.1:{port}/callback") }

/// Route C: a browser sign-in under way, the port open, Feishu's page not yet.
pub struct Browser { listener: std::net::TcpListener, app: App, redirect: String, verifier: String, state: String, pub url: String }

impl Browser {
    /// Opens `port` and makes Feishu's address for the caller to open in the system browser.
    pub fn begin(app: &App, scopes: &str, port: u16) -> Result<Browser> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| Error::Local(format!("can't open port {port} for the Feishu sign-in: {e}")))?;
        let redirect = redirect_uri(listener.local_addr().map_err(|e| Error::Local(e.to_string()))?.port());
        let (verifier, state) = (random(), random());
        let challenge = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
        let url = format!("{}/open-apis/authen/v1/authorize?client_id={}&response_type=code&redirect_uri={}&scope={}&state={state}&code_challenge={challenge}&code_challenge_method=S256",
            app.brand.accounts(), enc(&app.id), enc(&redirect), enc(scopes));
        Ok(Browser { listener, app: app.clone(), redirect, verifier, state, url })
    }

    /// Waits (up to ten minutes) for Feishu to come back, then trades the code with the verifier.
    pub fn wait(self, http: &dyn Http, clock: &dyn Clock, cancelled: &dyn Fn() -> bool) -> Result<Grant> {
        use std::io::{Read, Write};
        self.listener.set_nonblocking(true).map_err(|e| Error::Local(e.to_string()))?;
        let end = clock.now() + Duration::from_secs(600);
        loop {
            if cancelled() { return Err(Error::Other("cancelled".into())) }
            if clock.now() >= end { return Err(Error::Auth("the Feishu sign-in took too long".into())) }
            let mut s = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => { clock.sleep(Duration::from_millis(200)); continue }
                Err(e) => return Err(Error::Local(e.to_string())),
            };
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
            let mut buf = [0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let target = head.split_whitespace().nth(1).unwrap_or("").to_string();
            let p = params(&target);
            let get = |k: &str| p.get(k).map(String::as_str);
            let reply = |s: &mut std::net::TcpStream, msg: &str| { let page = format!("<!doctype html><meta charset=utf-8><title>Quiet</title><p style=\"font:16px system-ui;text-align:center;margin-top:30vh\">{msg}</p>"); let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()); };
            if !target.starts_with("/callback") || get("state") != Some(self.state.as_str()) { reply(&mut s, "This isn't the sign-in Quiet is waiting for."); continue }
            if let Some(e) = get("error") { reply(&mut s, "Connecting Feishu didn't finish. Go back to Quiet to try again."); return Err(oauth_error(&serde_json::json!({ "error": e }))) }
            let Some(code) = get("code") else { reply(&mut s, "Feishu sent no code. Try again in Quiet."); continue };
            let a = &self.app;
            let v = post_form(http, &format!("{}/oauth/v3/token", a.brand.accounts()), &[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &self.redirect), ("client_id", &a.id), ("client_secret", &a.secret), ("code_verifier", &self.verifier)], None);
            let g = v.and_then(|v| grant(&v, clock.unix()));
            reply(&mut s, if g.is_ok() { "Feishu is connected. You can go back to Quiet now." } else { "Connecting Feishu didn't finish. Go back to Quiet to try again." });
            return g;
        }
    }
}

/// A callback's query.
fn params(target: &str) -> HashMap<String, String> {
    let q = target.split_once('?').map_or("", |(_, q)| q);
    q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => { out.push(b' '); i += 1 }
            b'%' if i + 2 < b.len() => match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) { Some(x) => { out.push(x); i += 3 } None => { out.push(b'%'); i += 1 } },
            c => { out.push(c); i += 1 }
        }
    }
    String::from_utf8_lossy(&out).into()
}

// ------------------------------------------------------------ secrets

/// Where app secrets and grants are kept.
pub trait Secrets: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str);
}

/// Memory only: tests, and a run that must not touch the keychain.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);
impl Secrets for MemorySecrets {
    fn get(&self, key: &str) -> Option<String> { self.0.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned() }
    fn set(&self, key: &str, value: &str) -> Result<()> { self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(key.into(), value.into()); Ok(()) }
    fn delete(&self, key: &str) { self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(key); }
}

/// The system keychain, service `md.quiet.feishu` (as cloud sync's `md.quiet.cloud`, remote/cloud/local.rs).
pub struct Keychain;
const SERVICE: &str = "md.quiet.feishu";

#[cfg(target_os = "ios")]
fn entry(account: &str) -> Option<keyring_core::Entry> {
    static STORE: std::sync::OnceLock<Option<Arc<keyring_core::CredentialStore>>> = std::sync::OnceLock::new();
    let store = STORE.get_or_init(|| apple_native_keyring_store::protected::Store::new().ok().map(|s| s as Arc<keyring_core::CredentialStore>));
    keyring_core::Entry::new_in_store(store.as_ref()?, SERVICE, account).ok()
}
/// Android: the Keystore-backed store the app set as keyring-core's default (src/android.rs).
#[cfg(target_os = "android")]
fn entry(account: &str) -> Option<keyring_core::Entry> { keyring_core::Entry::new(SERVICE, account).ok() }
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn entry(account: &str) -> Option<keyring::Entry> { keyring::Entry::new(SERVICE, account).ok() }

impl Secrets for Keychain {
    fn get(&self, key: &str) -> Option<String> { entry(key)?.get_password().ok().filter(|s| !s.is_empty()) }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        entry(key).ok_or_else(|| Error::Local("no keychain on this device".into()))?.set_password(value).map_err(|e| Error::Local(format!("the keychain: {e}")))
    }
    fn delete(&self, key: &str) { if let Some(e) = entry(key) { let _ = e.delete_credential(); } }
}

/// The key of an app's secret.
pub fn app_key(brand: Brand, app_id: &str) -> String { format!("app:{brand:?}:{app_id}").to_lowercase() }
/// The key of a user's grant through an app.
pub fn grant_key(link: &Link) -> String {
    let app = match &link.app { AppSource::Store => "store", AppSource::Registered { app_id } | AppSource::Custom { app_id } => app_id };
    format!("grant:{:?}:{app}:{}", link.brand, link.user_open_id).to_lowercase()
}

/// Keeps a route B/C app's secret.
pub fn keep_app(secrets: &dyn Secrets, app: &App) -> Result<()> { secrets.set(&app_key(app.brand, &app.id), &app.secret) }
/// A kept app, by its id.
pub fn kept_app(secrets: &dyn Secrets, brand: Brand, app_id: &str) -> Option<App> { secrets.get(&app_key(brand, app_id)).map(|secret| App { brand, id: app_id.into(), secret }) }

/// Route A: Quiet's server refreshes the user's token and hands the new access token on.
pub trait Exchange: Send + Sync { fn refresh(&self, link: &Link) -> Result<Grant>; }

/// Whoever refreshes the grant.
#[derive(Clone)]
pub enum Refresher { App(App), Server(Arc<dyn Exchange>) }

/// Renews this long before the access token runs out.
const EARLY: u64 = 600;

/// A signed-in account: its [`Tokens`] for [`super::api::Api`], refreshed ahead of time and
/// kept in [`Secrets`] at once (another process — the CLI beside the app — may refresh too:
/// the kept grant is read again before refreshing, so the one that lost the race takes the
/// winner's instead of spending a used refresh token).
pub struct Session { http: Arc<dyn Http + Send + Sync>, clock: Arc<dyn Clock>, secrets: Arc<dyn Secrets>, pub link: Link, refresher: Refresher, grant: Mutex<Grant> }

impl Session {
    /// A new sign-in: keeps `grant` and gives the session.
    pub fn start(http: Arc<dyn Http + Send + Sync>, clock: Arc<dyn Clock>, secrets: Arc<dyn Secrets>, link: Link, refresher: Refresher, grant: Grant) -> Result<Session> {
        secrets.set(&grant_key(&link), &serde_json::to_string(&grant).expect("encodes"))?;
        Ok(Session { http, clock, secrets, link, refresher, grant: Mutex::new(grant) })
    }

    /// The account kept from before; None when there is no grant for it (connect again).
    pub fn resume(http: Arc<dyn Http + Send + Sync>, clock: Arc<dyn Clock>, secrets: Arc<dyn Secrets>, link: Link) -> Result<Option<Session>> {
        let Some(grant) = secrets.get(&grant_key(&link)).and_then(|s| serde_json::from_str::<Grant>(&s).ok()) else { return Ok(None) };
        let refresher = match &link.app {
            AppSource::Store => return Err(Error::Other("the Quiet Feishu app's sign-in comes from the server: use Session::start with Refresher::Server".into())),
            AppSource::Registered { app_id } | AppSource::Custom { app_id } => Refresher::App(kept_app(&*secrets, link.brand, app_id).ok_or_else(|| Error::Auth("connect Feishu again: this app's secret is gone from the keychain".into()))?),
        };
        Ok(Some(Session { http, clock, secrets, link, refresher, grant: Mutex::new(grant) }))
    }

    /// Signed out here: the grant forgotten (the app's secret stays, to sign in again without registering).
    pub fn forget(&self) { self.secrets.delete(&grant_key(&self.link)) }

    pub fn grant(&self) -> Grant { self.grant.lock().unwrap_or_else(|e| e.into_inner()).clone() }

    /// Refreshes under the lock: `g` is the grant as held.
    fn refresh_locked(&self, g: &mut Grant) -> Result<()> {
        let now = self.clock.unix();
        if let Some(kept) = self.secrets.get(&grant_key(&self.link)).and_then(|s| serde_json::from_str::<Grant>(&s).ok())
            && kept.refresh != g.refresh && kept.expires > now + EARLY { *g = kept; return Ok(()) }
        let new = match &self.refresher {
            Refresher::App(app) => {
                if g.refresh.is_empty() || (g.refresh_expires > 0 && g.refresh_expires <= now) { return Err(Error::Auth("connect Feishu again: the sign-in is over a week old".into())) }
                refresh(&*self.http, app, &g.refresh, now)?
            }
            Refresher::Server(x) => x.refresh(&self.link)?,
        };
        let _ = self.secrets.set(&grant_key(&self.link), &serde_json::to_string(&new).expect("encodes"));
        *g = new;
        Ok(())
    }
}

impl Tokens for Session {
    fn access(&self) -> Result<String> {
        let mut g = self.grant.lock().unwrap_or_else(|e| e.into_inner());
        if g.expires <= self.clock.unix() + EARLY { self.refresh_locked(&mut g)? }
        Ok(g.access.clone())
    }
    fn renew(&self, stale: &str) -> Result<String> {
        let mut g = self.grant.lock().unwrap_or_else(|e| e.into_inner());
        if g.access == stale { self.refresh_locked(&mut g)? }
        Ok(g.access.clone())
    }
}
