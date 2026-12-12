//! The S3 calls Quiet makes (docs/design/s3-sync.md): objects, their lists,
//! and the conditional write the head may use, over the app's [`Http`]. No
//! library knowledge is here — [`Store`](super::store) puts the objects where
//! the library expects them.

use super::super::{Error, Http, Request, Response, Result, Sha};
use super::config::{Addressing, Connection, Endpoint};
use super::sig::{self, Credentials};
use std::sync::Arc;
use std::time::Duration;

/// An object's size and entity tag, from a `HEAD`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta { pub size: u64, pub etag: String }

/// One page of a list, with the token that asks for the next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page { pub keys: Vec<(String, u64, Sha)>, pub next: Option<String> }

/// How a write may depend on what is there: `Match` the entity tag read
/// before, or be the first (`Absent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition<'a> { Match(&'a str), Absent }

pub struct Client {
    http: Arc<dyn Http + Send + Sync>,
    /// Set when the person cancelled the folder: a request under way is not started
    /// again, and one still in flight is left to its timeout.
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    endpoint: Endpoint,
    addressing: Addressing,
    bucket: String,
    region: String,
    creds: Credentials,
    /// How many times a request is retried when the service is busy or the
    /// connection dropped (uploads are idempotent, so this is safe).
    retries: u32,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        // Never the secret, and not the keys: the settings show them.
        write!(f, "Client({} {}/{})", self.endpoint.origin(), self.bucket, self.addressing.id())
    }
}

impl Client {
    pub fn new(http: Arc<dyn Http + Send + Sync>, c: &Connection, creds: Credentials) -> Result<Client> {
        c.validate()?;
        Ok(Client { http, stop: None, endpoint: c.endpoint()?, addressing: c.addressing, bucket: c.bucket.clone(), region: c.region.clone(), creds, retries: 2 })
    }

    /// Cancelled by the person (the folder's 停止同步): no request is made again.
    pub fn with_stop(mut self, stop: Arc<std::sync::atomic::AtomicBool>) -> Self { self.stop = Some(stop); self }

    pub fn endpoint(&self) -> &Endpoint { &self.endpoint }
    pub fn bucket(&self) -> &str { &self.bucket }

    /// The URL of `key` (None: the bucket itself).
    pub fn url(&self, key: Option<&str>) -> String { self.endpoint.url(&self.bucket, self.addressing, key.unwrap_or("")) }

    /// One request, signed, retried while the service is busy or the
    /// connection dropped. Any status is an answer.
    fn send(&self, method: &str, key: Option<&str>, query: &[(String, String)], headers: Vec<(String, String)>, body: Option<Vec<u8>>, sent: Option<&dyn Fn(u64)>) -> Result<Response> {
        let mut url = self.url(key);
        if !query.is_empty() {
            url = format!("{url}?{}", query_string(query));
        }
        let empty = Vec::new();
        let payload = body.as_deref().unwrap_or(&empty);
        let mut attempt = 0u32;
        loop {
            if self.stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::SeqCst)) {
                return Err(Error::Offline(super::super::PAUSED.into()))
            }
            let mut h = headers.clone();
            sig::sign(method, &url, &mut h, payload, &self.region, &self.creds, crate::time::now_ms())?;
            let req = Request { method: method.to_string(), url: url.clone(), headers: h, body: body.clone() };
            let r = match sent { Some(f) => self.http.send_counted(req, f), None => self.http.send(req) };
            match r {
                Ok(resp) if resp.status >= 500 && attempt < self.retries => {}
                Ok(resp) => return Ok(resp),
                Err(Error::Offline(m)) if attempt < self.retries => { let _ = m; }
                Err(e) => return Err(e),
            }
            attempt += 1;
            std::thread::sleep(Duration::from_millis(150 * u64::from(attempt)));
        }
    }

    /// Reads an object; None when it is not there.
    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        let r = self.send("GET", Some(key), &[], vec![], None, None)?;
        match r.status {
            200 | 206 => Ok(Some(r.body)),
            404 => Ok(None),
            _ => Err(self.failure(&r, key)),
        }
    }

    /// Writes an object, whatever is there; its entity tag.
    pub fn put(&self, key: &str, body: &[u8]) -> Result<Sha> {
        self.put_conditional(key, body, None)?.ok_or_else(|| Error::Other(format!("{key}: the write was refused")))
    }

    /// Writes an object under a condition: None when it did not hold.
    pub fn put_conditional(&self, key: &str, body: &[u8], condition: Option<Condition>) -> Result<Option<Sha>> {
        let mut headers = vec![("content-type".to_string(), "application/octet-stream".to_string())];
        match condition {
            Some(Condition::Match(etag)) => headers.push(("if-match".to_string(), quote(etag))),
            Some(Condition::Absent) => headers.push(("if-none-match".to_string(), "*".to_string())),
            None => {}
        }
        let r = self.send("PUT", Some(key), &[], headers, Some(body.to_vec()), None)?;
        match r.status {
            200 | 201 | 204 => Ok(Some(unquote(r.header("etag").unwrap_or("")))),
            409 | 412 => Ok(None),
            _ => Err(self.failure(&r, key)),
        }
    }

    /// An object's size and entity tag; None when it is not there.
    pub fn head(&self, key: &str) -> Result<Option<Meta>> {
        let r = self.send("HEAD", Some(key), &[], vec![], None, None)?;
        match r.status {
            200 => Ok(Some(Meta {
                size: r.header("content-length").and_then(|v| v.trim().parse().ok()).unwrap_or(0),
                etag: unquote(r.header("etag").unwrap_or("")),
            })),
            404 => Ok(None),
            _ => Err(self.failure(&r, key)),
        }
    }

    /// Removes an object; whether it was there.
    pub fn delete(&self, key: &str) -> Result<bool> {
        let r = self.send("DELETE", Some(key), &[], vec![], None, None)?;
        match r.status {
            200 | 204 => Ok(true),
            404 => Ok(false),
            _ => Err(self.failure(&r, key)),
        }
    }

    /// One page of the objects under `prefix`, 1000 at most (V2, then V1 for
    /// services that only know the older list).
    pub fn list(&self, prefix: &str, token: Option<&str>) -> Result<Page> {
        let mut q = vec![
            ("list-type".to_string(), "2".to_string()),
            ("prefix".to_string(), prefix.to_string()),
            ("max-keys".to_string(), "1000".to_string()),
        ];
        if let Some(t) = token { q.push(("continuation-token".to_string(), t.to_string())) }
        let r = self.send("GET", None, &q, vec![], None, None)?;
        if r.status == 200 { return parse_list(&r.body) }
        // Older compatible services refuse `list-type`: the first list.
        if r.status == 400 || r.status == 501 {
            let mut q = vec![("prefix".to_string(), prefix.to_string()), ("max-keys".to_string(), "1000".to_string())];
            if let Some(t) = token { q.push(("marker".to_string(), t.to_string())) }
            let r = self.send("GET", None, &q, vec![], None, None)?;
            if r.status == 200 { return parse_list(&r.body) }
            return Err(self.failure(&r, &format!("listing {} under {prefix}", self.bucket)))
        }
        Err(self.failure(&r, &format!("listing {} under {prefix}", self.bucket)))
    }

    /// Whether this service refuses a write whose `If-Match` is wrong — what could keep
    /// two devices from moving the same head at once. A service answering 200, or one that
    /// cannot take the header at all, is used with one head per device instead
    /// (docs/design/s3-sync.md §3). A plain write goes first: a key that may not write says
    /// why in its own words, rather than the probe reading a 403 as "no conditional writes".
    pub fn conditional_writes(&self) -> Result<bool> {
        let key = format!(".quiet-probe/{}", crate::time::now_ms());
        self.put(&key, b"quiet")?;
        let second = self.put_conditional(&key, b"quiet", Some(Condition::Match("00000000000000000000000000000000")));
        let _ = self.delete(&key);
        match second {
            Ok(None) => Ok(true),
            // A write that went through, or a service that does not take the header.
            Ok(Some(_)) | Err(Error::Auth(_)) | Err(Error::Other(_)) | Err(Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Whether the bucket can be reached and listed — what sync starts with, and
    /// what a `HEAD` of its root says nothing about (a key may write objects and
    /// still not read the bucket).
    pub fn probe(&self) -> Result<()> {
        self.list("", None)?;
        Ok(())
    }

    /// What a failed request means to the person, in the words the interface uses.
    fn failure(&self, r: &Response, what: &str) -> Error {
        let code = body_code(&r.body);
        let region = r.header("x-amz-bucket-region").unwrap_or("").trim().to_string();
        match r.status {
            301 | 400 | 403 if !region.is_empty() && region != self.region => Error::Other(format!(
                "{what}: the bucket is in region {region}; set Region ID to {region}"
            )),
            301 => Error::Other(format!("{what}: the service moved (HTTP 301)")),
            401 => Error::Auth(format!("{what}: the access key is not accepted")),
            // A signature the service could not compute the same way: the endpoint, the region
            // or this computer's clock. Said as such, not as a permission.
            403 if code == "SignatureDoesNotMatch" => Error::Auth(format!(
                "{what}: the service refused the signature — check Endpoint, Region ID and this computer’s clock ({code})"
            )),
            403 if code == "InvalidAccessKeyId" => Error::Auth(format!("{what}: the access key is not known to the service ({code})")),
            403 => Error::Auth(format!("{what}: this key may not do that ({code})")),
            404 => Error::NotFound(what.to_string()),
            409 | 412 => Error::Other(format!("{what}: it changed meanwhile")),
            429 => Error::RateLimited { reset: None },
            500..=599 => Error::Other(format!("{what}: the service failed (HTTP {}{})", r.status, suffix(&code))),
            _ => Error::Other(format!("{what}: HTTP {}{}", r.status, suffix(&code))),
        }
    }
}

fn quote(etag: &str) -> String { format!("\"{}\"", etag.trim_matches('"')) }
fn unquote(etag: &str) -> String { etag.trim().trim_matches('"').to_string() }
fn suffix(code: &str) -> String { if code.is_empty() { String::new() } else { format!(": {code}") } }

/// A query string as SigV4 hashes and sends it: every name and value
/// percent-encoded with `/` **encoded too** (`prefix=v1%2Fheads%2F…`). A prefix
/// left with its slashes is a different canonical query at the service, and the
/// signature does not match (Qiniu Kodo, 2026-12).
pub(crate) fn query_string(query: &[(String, String)]) -> String {
    query.iter().map(|(k, v)| format!("{}={}", sig::uri_encode(k, false), sig::uri_encode(v, false))).collect::<Vec<_>>().join("&")
}

/// `<Code>NoSuchKey</Code>` from an S3 error body.
fn body_code(body: &[u8]) -> String {
    let s = String::from_utf8_lossy(body);
    match (s.find("<Code>"), s.find("</Code>")) {
        (Some(a), Some(b)) if b > a + 6 => s[a + 6..b].trim().to_string(),
        _ => String::new(),
    }
}

/// A list's XML: its keys, and the token for the rest.
fn parse_list(xml: &[u8]) -> Result<Page> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let text = String::from_utf8_lossy(xml);
    let mut reader = Reader::from_str(&text);
    reader.config_mut().trim_text(true);
    let mut page = Page::default();
    let (mut key, mut size, mut etag) = (String::new(), 0u64, String::new());
    let mut in_contents = 0usize;
    let mut tag = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "Contents" { in_contents += 1; key.clear(); size = 0; etag.clear() }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "Contents" {
                    in_contents = in_contents.saturating_sub(1);
                    if !key.is_empty() { page.keys.push((std::mem::take(&mut key), size, std::mem::take(&mut etag))) }
                }
                tag.clear();
            }
            Ok(Event::Text(t)) => {
                let v = t.unescape().map_err(|e| Error::Other(format!("list: {e}")))?.into_owned();
                match tag.as_str() {
                    "Key" if in_contents > 0 => key = v,
                    "Size" if in_contents > 0 => size = v.trim().parse().unwrap_or(0),
                    "ETag" if in_contents > 0 => etag = unquote(&v),
                    "NextContinuationToken" | "NextMarker" if !v.is_empty() => page.next = Some(v),
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(Error::Other(format!("list: {e}"))),
        }
    }
    Ok(page)
}
