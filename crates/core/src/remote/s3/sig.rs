//! AWS Signature Version 4 (docs/design/s3-sync.md §4): the headers that make
//! one request of ours acceptable to S3 and to the services that copy it.
//!
//! Only what this app's requests need: header signing over an already-encoded
//! path (the endpoint encodes a key once, [`Endpoint::url`](super::config::Endpoint::url)),
//! a query string, and SHA-256 payloads. No chunked signing, no presigned URLs.

use super::super::{Error, Result};
use sha2::{Digest, Sha256};

/// A request's payload hash, and any string's digest as SigV4 writes it.
pub fn sha256_hex(bytes: &[u8]) -> String { hex(&Sha256::digest(bytes)) }

fn hex(bytes: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes { s.push(D[(b >> 4) as usize] as char); s.push(D[(b & 0xf) as usize] as char) }
    s
}

/// HMAC-SHA256 (RFC 2104), the only MAC the signing needs.
pub fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK { k[..32].copy_from_slice(&Sha256::digest(key)) } else { k[..key.len()].copy_from_slice(key) }
    let mut pad = [0u8; BLOCK];
    for (i, b) in pad.iter_mut().enumerate() { *b = k[i] ^ 0x36 }
    let mut inner = Sha256::new();
    inner.update(pad);
    inner.update(data);
    let inner = inner.finalize();
    for (i, b) in pad.iter_mut().enumerate() { *b = k[i] ^ 0x5c }
    let mut outer = Sha256::new();
    outer.update(pad);
    outer.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// Percent-encoding as SigV4 wants it: everything but `A-Z a-z 0-9 - _ . ~`,
/// and `/` too when a whole path is encoded.
pub fn uri_encode(s: &str, slash: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b'/' if slash => out.push('/'),
            _ => { out.push('%'); out.push(HEX[(b >> 4) as usize] as char); out.push(HEX[(b & 0xf) as usize] as char) }
        }
    }
    out
}

/// `20130524T000000Z` and `20130524` for a moment in Unix milliseconds. S3
/// compares its own clock with this one, so it comes from the computer's.
pub fn amz_date(ms: u64) -> (String, String) {
    let secs = ms / 1000;
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (y, m, d) = civil_from_days(days);
    (format!("{y:04}{m:02}{d:02}T{h:02}{mi:02}{s:02}Z"), format!("{y:04}{m:02}{d:02}"))
}

/// Howard Hinnant's days since 1970 → (year, month, day), no dependency.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The keys a bucket is reached with. `secret` comes from the system keychain
/// and is passed here alone (it is never written to a config file or a log).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credentials {
    pub access_key: String,
    pub secret_key: String,
    /// A temporary key's session token.
    pub session_token: Option<String>,
}

/// Signs one request: adds `host`, `x-amz-date`, `x-amz-content-sha256` and
/// `Authorization` to `headers` (and `x-amz-security-token` with a token).
/// `url`'s path is already percent-encoded; its query is encoded by the caller.
pub fn sign(method: &str, url: &str, headers: &mut Vec<(String, String)>, body: &[u8], region: &str, creds: &Credentials, now_ms: u64) -> Result<()> {
    let (_, rest) = url.split_once("://").ok_or_else(|| Error::Other(format!("{url}: no scheme")))?;
    let (host, path_query) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
    let (path, query) = match path_query.split_once('?') { Some((p, q)) => (p, q), None => (path_query, "") };
    let payload = sha256_hex(body);
    let (amz, date) = amz_date(now_ms);
    headers.retain(|(k, _)| {
        !k.eq_ignore_ascii_case("authorization") && !k.eq_ignore_ascii_case("x-amz-date")
            && !k.eq_ignore_ascii_case("x-amz-content-sha256") && !k.eq_ignore_ascii_case("x-amz-security-token")
            && !k.eq_ignore_ascii_case("host")
    });
    headers.push(("host".into(), host.to_string()));
    headers.push(("x-amz-content-sha256".into(), payload.clone()));
    headers.push(("x-amz-date".into(), amz.clone()));
    if let Some(t) = &creds.session_token && !t.is_empty() { headers.push(("x-amz-security-token".into(), t.clone())) }
    // `if-match` / `if-none-match` go out unsigned: SigV4 allows a header left out of
    // `SignedHeaders`, and a service whose canonical request knows no such header (Qiniu
    // Kodo's S3 interface, 2026-12) computes a different one when it is signed.
    let unsigned = |k: &str| matches!(k, "if-match" | "if-none-match" | "content-length" | "content-type");
    let mut canon: Vec<(String, String)> = headers.iter()
        .filter(|(k, _)| !unsigned(&k.to_ascii_lowercase()))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    canon.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let signed_headers = canon.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    let canon_headers: String = canon.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let canonical = format!("{method}\n{path}\n{}\n{canon_headers}\n{signed_headers}\n{payload}", canonical_query(query));
    let scope = format!("{date}/{region}/s3/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz}\n{scope}\n{}", sha256_hex(canonical.as_bytes()));
    let mut k = hmac(format!("AWS4{}", creds.secret_key).as_bytes(), date.as_bytes());
    k = hmac(&k, region.as_bytes());
    k = hmac(&k, b"s3");
    k = hmac(&k, b"aws4_request");
    let signature = hex(&hmac(&k, to_sign.as_bytes()));
    headers.push(("authorization".into(), format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={signed_headers},Signature={signature}", creds.access_key
    )));
    Ok(())
}

/// A query's canonical form: pairs sorted, each `key=value` (an empty value
/// keeps its `=`), as the caller encoded them.
pub fn canonical_query(query: &str) -> String {
    if query.is_empty() { return String::new() }
    let mut parts: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') { Some((k, v)) => (k.to_string(), v.to_string()), None => (p.to_string(), String::new()) })
        .collect();
    parts.sort();
    parts.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231, case 1 and 2.
    #[test]
    fn hmac_sha256_rfc_4231() {
        assert_eq!(hex(&hmac(&[0x0b; 20], b"Hi There")), "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        assert_eq!(hex(&hmac(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        // A key longer than the block is hashed first.
        assert_eq!(hmac(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First").len(), 32);
    }

    #[test]
    fn dates() {
        assert_eq!(amz_date(1_369_353_600_000), ("20130524T000000Z".into(), "20130524".into()));
        assert_eq!(amz_date(0), ("19700101T000000Z".into(), "19700101".into()));
        assert_eq!(amz_date(1_700_000_000_000).0, "20231114T221320Z");
    }

    #[test]
    fn encoding() {
        assert_eq!(uri_encode("a b/笔记", true), "a%20b/%E7%AC%94%E8%AE%B0");
        assert_eq!(uri_encode("a b/c", false), "a%20b%2Fc");
        assert_eq!(uri_encode("-_.~", true), "-_.~");
        assert_eq!(canonical_query("list-type=2&prefix=a%2Fb&continuation-token="), "continuation-token=&list-type=2&prefix=a%2Fb");
        assert_eq!(canonical_query("acl"), "acl=");
    }

    /// The example of the S3 docs ("Example: GET Object"): the canonical
    /// request and the signature it must give.
    #[test]
    fn aws_get_object_example() {        let creds = Credentials { access_key: "AKIAIOSFODNN7EXAMPLE".into(), secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(), session_token: None };
        let mut headers = vec![("range".to_string(), "bytes=0-9".to_string())];
        sign("GET", "https://examplebucket.s3.amazonaws.com/test.txt", &mut headers, b"", "us-east-1", &creds, 1_369_353_600_000).unwrap();
        let auth = headers.iter().find(|(k, _)| k == "authorization").unwrap().1.clone();
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert!(headers.iter().any(|(k, v)| k == "x-amz-content-sha256" && v == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
    }

    /// A conditional header goes out unsigned: the same signature with it and without,
    /// so a service whose canonical request knows no `if-none-match` (Qiniu Kodo's S3
    /// interface) accepts what one that does also accepts.
    #[test]
    fn conditional_headers_are_not_signed() {
        let creds = Credentials { access_key: "AK".into(), secret_key: "SK".into(), session_token: None };
        let one = |extra: Option<(&str, &str)>| {
            let mut h: Vec<(String, String)> = vec![];
            if let Some((k, v)) = extra { h.push((k.to_string(), v.to_string())) }
            sign("PUT", "http://s3.cn-east-2.qiniucs.com/siyuan-luna/a.txt", &mut h, b"quiet", "cn-east-2", &creds, 1_790_000_000_000).unwrap();
            h.iter().find(|(k, _)| k == "authorization").unwrap().1.clone()
        };
        assert_eq!(one(None), one(Some(("if-none-match", "*"))));
        assert_eq!(one(None), one(Some(("if-match", "abc"))));
        assert_eq!(one(None), one(Some(("content-type", "application/octet-stream"))));
        // A header SigV4 knows about still signs.
        assert_ne!(one(None), one(Some(("range", "bytes=0-9"))));
    }
}
