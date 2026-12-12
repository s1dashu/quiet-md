//! A bucket in memory, for tests and for building the interface before a
//! server exists: path-style addresses, entity tags, conditional writes it can
//! pretend not to have, lists in pages, and failures placed on purpose.

use super::super::{Error, Http, Request, Response, Result};
use super::sig::sha256_hex;
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Default)]
pub struct FakeBucket(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    /// Key → (bytes, entity tag).
    objects: BTreeMap<String, (Vec<u8>, String)>,
    /// Whether `If-Match` / `If-None-Match: *` are honored (a service that
    /// copies S3 does). Off: both are accepted and ignored, as a NAS gateway
    /// without conditional writes does.
    conditional: bool,
    /// How many keys a list answers with at most.
    page: usize,
    /// The next this many requests fail with 500 before anything happens.
    fail: usize,
    /// Requests to fail, by method and key.
    #[allow(clippy::type_complexity)]
    fail_when: Option<Box<dyn Fn(&str, &str) -> bool + Send + Sync>>,
    calls: usize,
}

impl FakeBucket {
    pub fn new() -> Self { Self(Mutex::new(Inner { conditional: true, page: 1000, ..Default::default() })) }

    /// A service that ignores conditional writes (its `If-Match` always passes).
    pub fn without_conditional_writes(self) -> Self { self.0.lock().unwrap().conditional = false; self }

    pub fn set_conditional_writes(&self, yes: bool) { self.0.lock().unwrap().conditional = yes }
    pub fn page(&self, n: usize) { self.0.lock().unwrap().page = n }
    /// The next `n` requests answer 500 ("the service failed").
    pub fn fail_next(&self, n: usize) { self.0.lock().unwrap().fail = n }
    /// Fails the requests `when` picks, from now on (a lost answer, a service
    /// that refuses one call).
    pub fn fail_when(&self, when: impl Fn(&str, &str) -> bool + Send + Sync + 'static) {
        self.0.lock().unwrap().fail_when = Some(Box::new(when))
    }
    pub fn calls(&self) -> usize { self.0.lock().unwrap().calls }

    /// Every object under `prefix`, by path.
    pub fn files(&self, prefix: &str) -> BTreeMap<String, Vec<u8>> {
        self.0.lock().unwrap().objects.iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, (b, _))| (k.clone(), b.clone())).collect()
    }

    pub fn keys(&self) -> Vec<String> { self.0.lock().unwrap().objects.keys().cloned().collect() }

    /// What is in the bucket, for a test that says what it expects.
    pub fn text(&self, key: &str) -> Option<String> { self.0.lock().unwrap().objects.get(key).map(|(b, _)| String::from_utf8_lossy(b).to_string()) }
}

impl Http for FakeBucket {
    fn send(&self, req: Request) -> Result<Response> {
        let (status, headers, body) = self.serve(&req);
        Ok(Response { status, headers, body })
    }
}

impl FakeBucket {
    fn serve(&self, req: &Request) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let mut i = self.0.lock().unwrap();
        i.calls += 1;
        let (bucket, key, query) = split(&req.url);
        if req.headers.iter().all(|(k, _)| !k.eq_ignore_ascii_case("authorization")) {
            return error(403, "AccessDenied", "no signature");
        }
        let when = i.fail_when.as_ref().map(|f| f(&req.method, &key)).unwrap_or(false);
        if i.fail > 0 { i.fail -= 1; return error(500, "InternalError", "the service failed") }
        if when { return error(500, "InternalError", "the service failed") }
        if bucket.is_empty() { return error(404, "NoSuchBucket", "no bucket") }
        let q = parse_query(&query);
        let conditional = i.conditional;
        match req.method.as_str() {
            "PUT" => {
                let body = req.body.clone().unwrap_or_default();
                let etag = sha256_hex(&body);
                if conditional {
                    let fits = |name: &str| req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
                    if let Some(want) = fits("if-match") {
                        let want = want.trim_matches('"').to_string();
                        match i.objects.get(&key) {
                            Some((_, have)) if *have == want => {}
                            _ => return error(412, "PreconditionFailed", "If-Match"),
                        }
                    }
                    if let Some(want) = fits("if-none-match") && want.trim() == "*" && i.objects.contains_key(&key) {
                        return error(412, "PreconditionFailed", "If-None-Match");
                    }
                }
                i.objects.insert(key, (body, etag.clone()));
                (200, vec![("etag".into(), format!("\"{etag}\""))], vec![])
            }
            "GET" | "HEAD" if q.contains_key("list-type") || q.contains_key("prefix") && !i.objects.contains_key(&key) => {
                self.listing(&i, &q)
            }
            "GET" | "HEAD" => match i.objects.get(&key) {
                Some((body, etag)) => (
                    200,
                    vec![("etag".into(), format!("\"{etag}\"")), ("content-length".into(), body.len().to_string())],
                    if req.method == "HEAD" { vec![] } else { body.clone() },
                ),
                None => error(404, "NoSuchKey", "no such key"),
            },
            "DELETE" => {
                i.objects.remove(&key);
                (204, vec![], vec![])
            }
            m => error(405, "MethodNotAllowed", m),
        }
    }

    fn listing(&self, i: &Inner, q: &BTreeMap<String, String>) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let prefix = q.get("prefix").cloned().unwrap_or_default();
        let v2 = q.contains_key("list-type");
        let token = if v2 { q.get("continuation-token").cloned() } else { q.get("marker").cloned() };
        let page = if i.page == 0 { 1000 } else { i.page };
        let mut keys: Vec<&String> = i.objects.keys().filter(|k| k.starts_with(&prefix)).collect();
        keys.sort();
        if let Some(t) = &token { keys.retain(|k| k.as_str() > t.as_str()) }
        let more = keys.len() > page;
        let page: Vec<&String> = keys.into_iter().take(page).collect();
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult>");
        xml.push_str(&format!("<Name>b</Name><Prefix>{}</Prefix><MaxKeys>1000</MaxKeys>", escape(&prefix)));
        xml.push_str(&format!("<IsTruncated>{more}</IsTruncated>"));
        for k in &page {
            let (body, etag) = &i.objects[*k];
            xml.push_str(&format!(
                "<Contents><Key>{}</Key><LastModified>2026-01-01T00:00:00.000Z</LastModified><ETag>\"{}\"</ETag><Size>{}</Size><StorageClass>STANDARD</StorageClass></Contents>",
                escape(k), etag, body.len()
            ));
        }
        if more {
            let token = page.last().map(|k| escape(k)).unwrap_or_default();
            if v2 { xml.push_str(&format!("<NextContinuationToken>{token}</NextContinuationToken>")) }
            else { xml.push_str(&format!("<NextMarker>{token}</NextMarker>")) }
        }
        xml.push_str("</ListBucketResult>");
        (200, vec![("content-type".into(), "application/xml".into())], xml.into_bytes())
    }
}

/// `host/bucket/key?query` from a path-style URL (the tests use path-style;
/// a virtual-hosted request keeps the bucket in the host and is not modelled).
fn split(url: &str) -> (String, String, String) {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (host_path, query) = match rest.split_once('?') { Some((h, q)) => (h, q.to_string()), None => (rest, String::new()) };
    let (host, path) = match host_path.find('/') { Some(i) => (&host_path[..i], &host_path[i + 1..]), None => (host_path, "") };
    let (bucket, key) = match path.split_once('/') { Some((b, k)) => (b.to_string(), k.to_string()), None => (path.to_string(), String::new()) };
    let _ = host;
    (bucket, key, query)
}

fn parse_query(q: &str) -> BTreeMap<String, String> {
    q.split('&').filter(|p| !p.is_empty()).map(|p| match p.split_once('=') { Some((k, v)) => (decode(k), decode(v)), None => (decode(p), String::new()) }).collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(b[i + 1]), hex(b[i + 2])) {
                    (Some(a), Some(b2)) => { out.push((a * 16 + b2) as u8); i += 3 }
                    _ => { out.push(b'%'); i += 1 }
                }
            }
            b'+' => { out.push(b' '); i += 1 }
            c => { out.push(c); i += 1 }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn error(status: u16, code: &str, message: &str) -> (u16, Vec<(String, String)>, Vec<u8>) {
    let body = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code><Message>{}</Message></Error>", escape(message));
    (status, vec![("content-type".into(), "application/xml".into())], body.into_bytes())
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// A request failure the fake does not model is a test bug, not a service answer.
impl FakeBucket {
    #[allow(dead_code)]
    fn never(&self) -> Error { Error::Other("the fake bucket did not answer".into()) }
}
