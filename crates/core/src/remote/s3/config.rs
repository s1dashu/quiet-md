//! A third-party S3-compatible endpoint (docs/design/s3-sync.md): where it is,
//! which bucket, and how this computer may reach it. The secret is not here:
//! it lives in the system keychain and reaches the client alone.

use super::super::{Error, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How a request names the bucket: in the path (`…/<bucket>/<key>`) or in the
/// host (`<bucket>.<host>/<key>`). Path-style is the safe default (MinIO, a
/// NAS, and services whose wildcard certificate the person doesn't have).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Addressing {
    #[default]
    #[serde(rename = "path")]
    Path,
    #[serde(rename = "virtual")]
    VirtualHosted,
}

impl Addressing {
    /// The name `config.json` and the settings keep it under.
    pub fn id(self) -> &'static str { match self { Addressing::Path => "path", Addressing::VirtualHosted => "virtual" } }
    pub fn parse(s: &str) -> Option<Addressing> {
        match s.trim().to_ascii_lowercase().as_str() {
            "path" | "path-style" => Some(Addressing::Path),
            "virtual" | "virtual-hosted" | "vhost" => Some(Addressing::VirtualHosted),
            _ => None,
        }
    }
}

/// An endpoint split into its parts: `http://s3.cn-east-2.qiniucs.com/`,
/// `https://127.0.0.1:9000/minio` and `s3.example.com` are all fine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// `http` or `https`.
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    /// A path in front of the bucket, without the slashes around it.
    pub base: String,
}

impl Endpoint {
    /// Reads what people paste into the settings: a scheme is optional (https
    /// without one), a trailing slash and a path in front of the bucket stay.
    pub fn parse(s: &str) -> Result<Endpoint> {
        let s = s.trim();
        if s.is_empty() { return Err(Error::Other("the endpoint is empty".into())) }
        let (scheme, rest) = match s.split_once("://") {
            Some((sc, rest)) if !sc.is_empty() => (sc.to_ascii_lowercase(), rest),
            Some(_) => return Err(Error::Other(format!("{s}: no scheme before ://"))),
            None => ("https".to_string(), s),
        };
        if scheme != "http" && scheme != "https" { return Err(Error::Other(format!("{scheme}: only http and https are supported"))) }
        let rest = rest.trim_end_matches('/');
        let (host_port, base) = match rest.split_once('/') { Some((h, b)) => (h, b.trim_matches('/')), None => (rest, "") };
        if host_port.is_empty() { return Err(Error::Other(format!("{s}: no host"))) }
        if host_port.contains(|c: char| c.is_whitespace() || c == '@' || c == '?' || c == '#') {
            return Err(Error::Other(format!("{s}: that is not a host")))
        }
        // An IPv6 literal keeps its brackets and the port after them.
        let (host, port) = if host_port.starts_with('[') {
            match host_port.rsplit_once("]:") {
                Some((h, p)) => (format!("{h}]"), Some(port_of(p)?)),
                None => (host_port.to_string(), None),
            }
        } else {
            match host_port.rsplit_once(':') {
                Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h.to_string(), Some(port_of(p)?)),
                Some(_) => return Err(Error::Other(format!("{s}: after the colon comes a port, not {}", host_port.rsplit_once(':').map(|(_, p)| p).unwrap_or("")))),
                None => (host_port.to_string(), None),
            }
        };
        if host.is_empty() { return Err(Error::Other(format!("{s}: no host"))) }
        Ok(Endpoint { scheme, host, port, base: base.to_string() })
    }

    /// `http://host:9000`, the part every URL starts with.
    pub fn origin(&self) -> String {
        match self.port { Some(p) => format!("{}://{}:{}", self.scheme, self.host, p), None => format!("{}://{}", self.scheme, self.host) }
    }

    /// Whether the transport is unencrypted (a self-hosted server on the LAN).
    pub fn plain(&self) -> bool { self.scheme == "http" }

    /// The URL of one object, the key percent-encoded (`sig` signs the path as
    /// it is, so it is encoded once, here). The bucket itself, no key: no
    /// trailing slash — a signature over `/bucket/` is not one over `/bucket`.
    pub fn url(&self, bucket: &str, addressing: Addressing, key: &str) -> String {
        let key = key.trim_start_matches('/');
        let base = if self.base.is_empty() { String::new() } else { format!("/{}", self.base) };
        let bucket = super::sig::uri_encode(bucket, true);
        let path = super::sig::uri_encode(key, true);
        let tail = if path.is_empty() { String::new() } else { format!("/{path}") };
        match addressing {
            Addressing::Path => format!("{}{}/{}{}", self.origin(), base, bucket, tail),
            Addressing::VirtualHosted => {
                let host = match self.port { Some(p) => format!("{}.{}:{}", bucket, self.host, p), None => format!("{}.{}", bucket, self.host) };
                format!("{}://{}{}{}", self.scheme, host, base, tail)
            }
        }
    }
}

fn port_of(p: &str) -> Result<u16> {
    p.parse::<u16>().map_err(|_| Error::Other(format!("{p}: that is not a port")))
}

/// What the client's HTTP needs from a connection: how long one request may
/// take, whether plain http is allowed, whether the certificate is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub timeout: Duration,
    pub allow_http: bool,
    pub verify_tls: bool,
}

/// One bucket as the settings keep it and the client uses it. A person may
/// keep several (a NAS at home, a bucket at work); `id` names the keychain
/// entry, so it must not change when the endpoint is corrected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// As typed, so the settings show what the person wrote.
    pub endpoint: String,
    /// Not a secret; shown and copied.
    #[serde(default)]
    pub access_key: String,
    pub bucket: String,
    #[serde(default)]
    pub region: String,
    /// A path in the bucket in front of the library, `quiet` by default.
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub addressing: Addressing,
    #[serde(default = "yes")]
    pub verify_tls: bool,
    #[serde(default = "thirty")]
    pub timeout_secs: u64,
    #[serde(default = "four")]
    pub concurrency: usize,
}

fn yes() -> bool { true }
fn thirty() -> u64 { 30 }
fn four() -> usize { 4 }

impl Connection {
    pub const MAX_CONCURRENCY: usize = 32;
    pub const MIN_TIMEOUT: u64 = 5;
    pub const MAX_TIMEOUT: u64 = 600;

    pub fn endpoint(&self) -> Result<Endpoint> { Endpoint::parse(&self.endpoint) }

    /// The prefix as paths use it: no slashes around it.
    pub fn prefix(&self) -> String { self.prefix.trim_matches('/').to_string() }

    pub fn limits(&self) -> Result<Limits> {
        let ep = self.endpoint()?;
        Ok(Limits { timeout: Duration::from_secs(self.timeout_secs), allow_http: ep.plain(), verify_tls: self.verify_tls })
    }

    /// What the settings can fix before a request is made, in plain words.
    pub fn validate(&self) -> Result<()> {
        let ep = self.endpoint()?;
        if self.bucket.trim().is_empty() { return Err(Error::Other("the bucket is empty".into())) }
        if self.bucket.contains('/') || self.bucket.contains(|c: char| c.is_whitespace()) { return Err(Error::Other(format!("{}: that is not a bucket name", self.bucket))) }
        if self.access_key.trim().is_empty() { return Err(Error::Other("the access key is empty".into())) }
        if self.region.trim().is_empty() {
            // SigV4 refuses an empty scope; `us-east-1` is what the service docs
            // say for providers that ignore the region (MinIO, a LAN server).
            return Err(Error::Other("the region is empty (use us-east-1 where the service has none)".into()))
        }
        if self.region.contains('/') { return Err(Error::Other(format!("{}: that is not a region", self.region))) }
        if !(Connection::MIN_TIMEOUT..=Connection::MAX_TIMEOUT).contains(&self.timeout_secs) {
            return Err(Error::Other(format!("the timeout is {} s: from {} to {} s", self.timeout_secs, Connection::MIN_TIMEOUT, Connection::MAX_TIMEOUT)))
        }
        if !(1..=Connection::MAX_CONCURRENCY).contains(&self.concurrency) {
            return Err(Error::Other(format!("the concurrent requests are {}: from 1 to {}", self.concurrency, Connection::MAX_CONCURRENCY)))
        }
        if !ep.base.is_empty() && !crate::remote::safe_path(&ep.base) { return Err(Error::Other(format!("{}: that path cannot be used", ep.base))) }
        let prefix = self.prefix();
        if !prefix.is_empty() && !crate::remote::safe_path(&prefix) { return Err(Error::Other(format!("{prefix}: that prefix cannot be used", prefix = prefix))) }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_people_paste() {
        let e = Endpoint::parse("http://s3.cn-east-2.qiniucs.com/").unwrap();
        assert_eq!((e.scheme.as_str(), e.host.as_str(), e.port, e.base.as_str()), ("http", "s3.cn-east-2.qiniucs.com", None, ""));
        assert!(e.plain());
        let e = Endpoint::parse("127.0.0.1:9000").unwrap();
        assert_eq!((e.scheme.as_str(), e.host.as_str(), e.port), ("https", "127.0.0.1", Some(9000)));
        let e = Endpoint::parse("https://example.com/minio/").unwrap();
        assert_eq!(e.base, "minio");
        let e = Endpoint::parse("[::1]:9000").unwrap();
        assert_eq!((e.host.as_str(), e.port), ("[::1]", Some(9000)));
        assert!(Endpoint::parse("").is_err());
        assert!(Endpoint::parse("ftp://host").is_err());
        assert!(Endpoint::parse("host:port").is_err());
    }

    #[test]
    fn urls_both_ways() {
        let e = Endpoint::parse("http://s3.cn-east-2.qiniucs.com").unwrap();
        assert_eq!(e.url("siyuan-luna", Addressing::Path, "v1/objects/blob/aa/bb"), "http://s3.cn-east-2.qiniucs.com/siyuan-luna/v1/objects/blob/aa/bb");
        assert_eq!(e.url("siyuan-luna", Addressing::VirtualHosted, "a.png"), "http://siyuan-luna.s3.cn-east-2.qiniucs.com/a.png");
        let e = Endpoint::parse("https://host:9443/base").unwrap();
        assert_eq!(e.url("b", Addressing::Path, "/k"), "https://host:9443/base/b/k");
        // The bucket itself: no trailing slash (the list of it, which sync starts with).
        assert_eq!(e.url("b", Addressing::Path, ""), "https://host:9443/base/b");
        assert_eq!(e.url("b", Addressing::VirtualHosted, ""), "https://b.host:9443/base");
        // A key with a space or a Chinese name is encoded once.
        assert_eq!(e.url("b", Addressing::Path, "笔记/a b.png"), "https://host:9443/base/b/%E7%AC%94%E8%AE%B0/a%20b.png");
    }

    #[test]
    fn what_the_settings_can_fix() {
        let mut c = Connection {
            id: "c1".into(), name: "七牛".into(), endpoint: "http://s3.cn-east-2.qiniucs.com/".into(),
            access_key: "AK".into(), bucket: "siyuan-luna".into(), region: "cn-east-2".into(),
            prefix: String::new(), addressing: Addressing::Path, verify_tls: true, timeout_secs: 30, concurrency: 8,
        };
        assert_eq!(c.validate(), Ok(()));
        let l = c.limits().unwrap();
        assert_eq!((l.timeout.as_secs(), l.allow_http, l.verify_tls), (30, true, true));
        c.region.clear();
        assert!(c.validate().is_err());
        c.region = "cn-east-2".into();
        c.timeout_secs = 1;
        assert!(c.validate().is_err());
        c.timeout_secs = 30;
        c.concurrency = 0;
        assert!(c.validate().is_err());
        c.concurrency = 8;
        c.prefix = "a/../b".into();
        assert!(c.validate().is_err());
        c.prefix = "/quiet/".into();
        assert_eq!(c.prefix(), "quiet");
        assert_eq!(c.validate(), Ok(()));
    }
}
