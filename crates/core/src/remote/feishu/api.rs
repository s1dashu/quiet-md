//! Feishu's open API over [`Http`] (docs/design/feishu-sync.md §2.6, §6.3): the brand's host,
//! the user's Bearer token (renewed once when Feishu says it went stale), Feishu's `code`
//! turned into a [`Error`] the interface can word, a token bucket per kind of call and
//! tenant, and retries: a 429 waits for `x-ogw-ratelimit-reset` and goes again (Feishu did
//! nothing), other failures go again only where the call is safe to repeat. docx v1 writes
//! carry a `client_token` and so are; `docs_ai` writes ignore one (§8.2: a repeated
//! `block_insert_after` inserts twice), so they go once.

use super::{Brand, Error, Result};
use crate::remote::{Http, Request, Response};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Time for the buckets and the waits; a fake one in tests so nothing really sleeps.
pub trait Clock: Send + Sync {
    /// Since some fixed moment (monotonic).
    fn now(&self) -> Duration;
    /// Unix seconds.
    fn unix(&self) -> u64;
    fn sleep(&self, d: Duration);
}

pub struct SystemClock(std::time::Instant);
impl Default for SystemClock { fn default() -> Self { SystemClock(std::time::Instant::now()) } }
impl Clock for SystemClock {
    fn now(&self) -> Duration { self.0.elapsed() }
    fn unix(&self) -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
    fn sleep(&self, d: Duration) { std::thread::sleep(d) }
}

/// The user's access token, kept fresh by whoever holds the sign-in ([`super::auth::Session`]).
pub trait Tokens: Send + Sync {
    fn access(&self) -> Result<String>;
    /// Feishu refused `stale`: a newer one (refreshed now unless someone already did).
    fn renew(&self, stale: &str) -> Result<String>;
}

/// A token as it is (tests, the online test's `FEISHU_TEST_TOKEN`): never renewed.
pub struct Fixed(pub String);
impl Tokens for Fixed {
    fn access(&self) -> Result<String> { Ok(self.0.clone()) }
    fn renew(&self, _: &str) -> Result<String> { Err(Error::Auth("the Feishu sign-in expired".into())) }
}

/// What a call counts against (§2.6): Feishu limits each API per app and tenant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    /// Reading documents and blocks, listing drive folders, downloads: 5 a second.
    Read,
    /// Making, changing and deleting blocks, documents, files; uploads: 3 a second, and 3 a
    /// second per document on top ([`Call::doc`]).
    Write,
    /// Wiki nodes and spaces: 100 a minute.
    Wiki,
}

impl Class {
    /// (per second, burst).
    fn rate(self) -> (f64, f64) { match self { Class::Read => (5., 5.), Class::Write => (3., 3.), Class::Wiki => (100. / 60., 5.) } }
}

struct Bucket { tokens: f64, at: Duration, paused: Duration }

/// The token buckets of one tenant (one [`super::Link`]): share one between every [`Api`]
/// of the same account, so the doc, tree and media calls and the poller wait for each other.
pub struct Limiter { clock: Arc<dyn Clock>, buckets: Mutex<HashMap<String, Bucket>> }

impl Limiter {
    pub fn new(clock: Arc<dyn Clock>) -> Arc<Limiter> { Arc::new(Limiter { clock, buckets: Mutex::new(HashMap::new()) }) }

    fn keys(class: Class, doc: Option<&str>) -> Vec<(String, (f64, f64))> {
        let mut k = vec![(format!("{class:?}"), class.rate())];
        if let (Class::Write, Some(d)) = (class, doc) { k.push((format!("doc:{d}"), (3., 3.))) }
        k
    }

    /// Waits until each of `class`'s buckets (and the document's) has a token, then takes them.
    pub fn take(&self, class: Class, doc: Option<&str>) {
        let keys = Self::keys(class, doc);
        loop {
            let wait = {
                let now = self.clock.now();
                let mut b = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
                let mut wait = Duration::ZERO;
                for (k, (rate, burst)) in &keys {
                    let e = b.entry(k.clone()).or_insert(Bucket { tokens: *burst, at: now, paused: Duration::ZERO });
                    e.tokens = (e.tokens + (now.saturating_sub(e.at)).as_secs_f64() * rate).min(*burst);
                    e.at = now;
                    if e.paused > now { wait = wait.max(e.paused - now) }
                    if e.tokens < 1. { wait = wait.max(Duration::from_secs_f64((1. - e.tokens) / rate)) }
                }
                if wait.is_zero() { for (k, _) in &keys { if let Some(e) = b.get_mut(k) { e.tokens -= 1. } } }
                wait
            };
            if wait.is_zero() { return }
            self.clock.sleep(wait);
        }
    }

    /// Feishu said 429: nothing of `class` goes for `secs`.
    pub fn pause(&self, class: Class, doc: Option<&str>, secs: u64) {
        let until = self.clock.now() + Duration::from_secs(secs);
        let mut b = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        let k = match (class, doc) { (Class::Write, Some(d)) => format!("doc:{d}"), _ => format!("{class:?}") };
        let e = b.entry(k).or_insert(Bucket { tokens: 0., at: self.clock.now(), paused: Duration::ZERO });
        e.paused = e.paused.max(until);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body { None, Json(Value), Raw { content_type: String, bytes: Vec<u8> } }

/// One request to the open API, built up: `Call::post("/docs_ai/v1/documents", Class::Write).json(…)`.
#[derive(Clone, Debug)]
pub struct Call {
    pub method: &'static str,
    /// After `/open-apis`.
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: Body,
    pub class: Class,
    pub doc: Option<String>,
    /// Safe to send again after a failure that may have reached Feishu.
    pub idempotent: bool,
}

impl Call {
    pub fn new(method: &'static str, path: impl Into<String>, class: Class) -> Call {
        Call { method, path: path.into(), query: vec![], body: Body::None, class, doc: None, idempotent: method == "GET" }
    }
    pub fn get(path: impl Into<String>, class: Class) -> Call { Call::new("GET", path, class) }
    pub fn post(path: impl Into<String>, class: Class) -> Call { Call::new("POST", path, class) }
    pub fn json(mut self, v: Value) -> Call { self.body = Body::Json(v); self }
    pub fn raw(mut self, content_type: String, bytes: Vec<u8>) -> Call { self.body = Body::Raw { content_type, bytes }; self }
    pub fn q(mut self, k: &str, v: impl ToString) -> Call { self.query.push((k.into(), v.to_string())); self }
    /// Counts against this document's own write limit.
    pub fn doc(mut self, d: &str) -> Call { self.doc = Some(d.into()); self }
    /// Feishu drops a repeat with the same `client_token` (docx v1, drive): safe to retry.
    pub fn client_token(self) -> Call { self.client_token_is(&uuid::Uuid::new_v4().to_string()) }
    /// [`client_token`](Self::client_token) with a given one: the same edit sent again later (another try of `apply`) is dropped too.
    pub fn client_token_is(mut self, t: &str) -> Call { self = self.q("client_token", t); self.idempotent = true; self }
    /// Safe to retry for another reason (a read sent as POST; deleting).
    pub fn repeatable(mut self) -> Call { self.idempotent = true; self }
}

/// Percent-encoding for a query value or a form field.
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `application/x-www-form-urlencoded` of `pairs`.
pub fn form(pairs: &[(&str, &str)]) -> Vec<u8> { pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&").into_bytes() }

/// A `multipart/form-data` body: text `fields`, then `file` (its name and bytes) as `file`; (content type, body).
pub fn multipart(fields: &[(&str, &str)], file: (&str, &[u8])) -> (String, Vec<u8>) {
    let b = format!("quiet{}", uuid::Uuid::new_v4().simple());
    let mut out = Vec::with_capacity(file.1.len() + 512);
    for (k, v) in fields { out.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes()) }
    let name = file.0.replace(['"', '\r', '\n'], "_");
    out.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes());
    out.extend_from_slice(file.1);
    out.extend(format!("\r\n--{b}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={b}"), out)
}

/// Feishu's codes for a token that is missing, malformed, expired or revoked (and refresh tokens'), renewable or not.
const STALE: &[i64] = &[99991661, 99991663, 99991668, 99991671, 99991677];
/// The app or the person lacks the permission, or never authorised the app.
const DENIED: &[i64] = &[99991672, 99991676, 99991679, 230027, 99991673, 99991662, 1770032, 1061004, 131006, 3380003, 1063002];
/// Gone, or never there (docx, docs_ai, drive, wiki).
const MISSING: &[i64] = &[1770002, 1770003, 3380002, 1061007, 1061003, 1061041, 131005];
/// Busy for a moment: wiki locks, drive conflicts, the token endpoint (lark-cli's errclass).
const BUSY: &[i64] = &[1061045, 131009, 20050, 1770005];
const RATE: i64 = 99991400;
/// A wiki node already has as many children as Feishu allows (2,000).
pub const CROWDED: i64 = 131003;

/// `code` and `msg` of Feishu's JSON answer (0 and "" when not JSON).
fn code_of(body: &[u8]) -> (i64, String) {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    (v["code"].as_i64().unwrap_or(0), v["msg"].as_str().unwrap_or_default().to_string())
}

/// `QUIET_FEISHU_TRACE` set: each request on stderr (method, path, HTTP status and Feishu's code,
/// time), no token or query; for measuring a sync against the rate limits.
fn trace() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var_os("QUIET_FEISHU_TRACE").is_some()) }

/// What went wrong with an answer, if anything: Feishu answers most errors with HTTP 200 or 400 and a `code`.
pub fn error_of(r: &Response, unix: u64) -> Option<Error> {
    let (code, msg) = code_of(&r.body);
    if code == 0 && (200..300).contains(&r.status) { return None }
    let say = |m: &str| if msg.is_empty() { format!("Feishu {code}: {m}") } else { format!("Feishu {code}: {msg}") };
    Some(if r.status == 429 || code == RATE {
        Error::RateLimited { reset: reset_secs(r).map(|s| unix + s) }
    } else if STALE.contains(&code) || (r.status == 401 && code == 0) {
        Error::Auth(say("sign in to Feishu again"))
    } else if DENIED.contains(&code) || (r.status == 403 && code == 0) {
        Error::Auth(say("no permission"))
    } else if MISSING.contains(&code) || (r.status == 404 && code == 0) {
        Error::NotFound(say("not found"))
    } else if code == CROWDED {
        Error::Other(format!("Feishu {CROWDED}: too many pages in this place on Feishu (at most 2,000)"))
    } else if r.status >= 500 && code == 0 {
        Error::Offline(format!("Feishu answered HTTP {}", r.status))
    } else {
        Error::Other(say(&format!("HTTP {}", r.status)))
    })
}

/// How long until the limit lifts, in seconds (`x-ogw-ratelimit-reset`, else `Retry-After`).
fn reset_secs(r: &Response) -> Option<u64> {
    r.header("x-ogw-ratelimit-reset").or_else(|| r.header("retry-after")).and_then(|v| v.trim().parse::<u64>().ok())
}

/// Worth trying again: Feishu busy, a server error, no answer.
fn transient(e: &Error, r: Option<&Response>) -> bool {
    matches!(e, Error::Offline(m) if m != crate::remote::PAUSED) || r.is_some_and(|r| BUSY.contains(&code_of(&r.body).0) || r.status >= 500)
}

/// One account's way into the open API.
pub struct Api {
    pub brand: Brand,
    pub http: Arc<dyn Http + Send + Sync>,
    pub tokens: Arc<dyn Tokens>,
    pub limits: Arc<Limiter>,
    pub clock: Arc<dyn Clock>,
    /// Tries in all for a call (the first and its retries).
    pub tries: u32,
    /// The waits before the 2nd, 3rd… try of a transient failure (the last repeats).
    pub backoff: Vec<Duration>,
}

impl Api {
    pub fn new(brand: Brand, http: Arc<dyn Http + Send + Sync>, tokens: Arc<dyn Tokens>, limits: Arc<Limiter>, clock: Arc<dyn Clock>) -> Api {
        Api { brand, http, tokens, limits, clock, tries: 5, backoff: [500, 1000, 2000, 4000].map(Duration::from_millis).to_vec() }
    }

    /// An `Api` on the real clock with its own buckets: for one-off use (the CLI, the online test).
    pub fn simple(brand: Brand, http: Arc<dyn Http + Send + Sync>, tokens: Arc<dyn Tokens>) -> Api {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock::default());
        Api::new(brand, http, tokens, Limiter::new(clock.clone()), clock)
    }

    fn url(&self, c: &Call) -> String {
        let mut u = format!("{}/open-apis{}", self.brand.open(), c.path);
        for (i, (k, v)) in c.query.iter().enumerate() { u.push(if i == 0 { '?' } else { '&' }); u.push_str(&enc(k)); u.push('='); u.push_str(&enc(v)) }
        u
    }

    /// Sends `c` (waiting its turn, renewing the token, retrying) and gives the raw answer of the try that worked.
    pub fn send(&self, c: &Call) -> Result<Response> {
        let mut token = self.tokens.access()?;
        let mut renewed = false;
        let mut transients = 0usize;
        let mut tries = 0;
        loop {
            tries += 1;
            self.limits.take(c.class, c.doc.as_deref());
            let mut headers = vec![("Authorization".to_string(), format!("Bearer {token}"))];
            let body = match &c.body {
                Body::None => None,
                Body::Json(v) => { headers.push(("Content-Type".into(), "application/json; charset=utf-8".into())); Some(serde_json::to_vec(v).expect("json encodes")) }
                Body::Raw { content_type, bytes } => { headers.push(("Content-Type".into(), content_type.clone())); Some(bytes.clone()) }
            };
            let started = std::time::Instant::now();
            let got = self.http.send(Request { method: c.method.into(), url: self.url(c), headers, body });
            if trace() {
                eprintln!("feishu-trace {} {} {} {}ms", c.method, c.path, got.as_ref().map_or_else(|e| format!("error: {e}"), |r| format!("{} {}", r.status, code_of(&r.body).0)), started.elapsed().as_millis());
                // What was sent and what came back, for an answer that's an error (never the token).
                if let Ok(r) = &got && code_of(&r.body).0 != 0 {
                    let cut = |b: &[u8]| { let t = String::from_utf8_lossy(b); t.chars().take(4000).collect::<String>() };
                    if let Body::Json(v) = &c.body { eprintln!("feishu-trace   sent {}", cut(&serde_json::to_vec(v).unwrap_or_default())) }
                    eprintln!("feishu-trace   got {}", cut(&r.body));
                }
            }
            let (err, resp) = match got {
                Ok(r) => match error_of(&r, self.clock.unix()) { None => return Ok(r), Some(e) => (e, Some(r)) },
                Err(e) => (e, None),
            };
            if tries >= self.tries { return Err(err) }
            match &err {
                // Feishu did nothing: always safe to go again.
                Error::RateLimited { reset } => {
                    let secs = reset.map_or(1, |t| t.saturating_sub(self.clock.unix()).max(1));
                    self.limits.pause(c.class, c.doc.as_deref(), secs);
                }
                Error::Auth(_) if !renewed && resp.as_ref().is_some_and(|r| STALE.contains(&code_of(&r.body).0) || r.status == 401) => {
                    renewed = true;
                    token = self.tokens.renew(&token)?;
                }
                e if c.idempotent && transient(e, resp.as_ref()) => {
                    let w = self.backoff.get(transients).or(self.backoff.last()).copied().unwrap_or_default();
                    transients += 1;
                    self.clock.sleep(w);
                }
                _ => return Err(err),
            }
        }
    }

    /// [`send`](Self::send) and the answer's `data` (Null when there is none).
    pub fn call(&self, c: &Call) -> Result<Value> {
        let r = self.send(c)?;
        let mut v: Value = serde_json::from_slice(&r.body).map_err(|e| Error::Other(format!("Feishu sent something unreadable: {e}")))?;
        Ok(v.get_mut("data").map(Value::take).unwrap_or(Value::Null))
    }

    /// [`call`](Self::call) with `data` read as `T`.
    pub fn data<T: serde::de::DeserializeOwned>(&self, c: &Call) -> Result<T> {
        serde_json::from_value(self.call(c)?).map_err(|e| Error::Other(format!("Feishu's answer to {} wasn't as expected: {e}", c.path)))
    }

    /// [`send`](Self::send) and the body as it came (a download).
    pub fn bytes(&self, c: &Call) -> Result<Vec<u8>> { Ok(self.send(c)?.body) }
}

/// A string field of a JSON object ("" when missing); numbers given as strings or numbers alike.
pub fn s(v: &Value, k: &str) -> String {
    match &v[k] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), Value::Bool(b) => b.to_string(), _ => String::new() }
}
