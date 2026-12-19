//! Which proxies to reach the internet through, for everything this app fetches itself
//! (cloud sync and its sign-in, the live feed, fonts, updates). Many people reach Google
//! only through a proxy client (Clash, v2rayN, Shadowsocks…), which sets the system's
//! proxy one of two ways: a manual one (Windows's Internet Options, macOS's network
//! settings) or an automatic one, a PAC script. Neither ureq nor curl reads them, so:
//!
//! - [`route`]: the proxies to try, in order, then (for what the system said) a direct
//!   connection. In order of precedence: the environment (`HTTPS_PROXY`, `ALL_PROXY`…),
//!   the person's own (Settings › Sync, [`set_override`]), the system's PAC script, the
//!   system's manual proxy. Found once and kept for a minute; [`refresh`] looks again
//!   (a request that couldn't connect does, in case a proxy client started since).
//! - [`pac_proxies`]: a PAC script is not run. Every proxy it can return is taken, in
//!   the order written: the scripts proxy clients write send a blocked host like Google
//!   through their one local proxy and the rest direct, which the proxy client itself
//!   also decides by its own rules, so going through it for every host is right, and a
//!   direct connection follows when it doesn't answer.
//! - Windows's automatic discovery (WPAD, "Automatically detect settings") isn't done:
//!   proxy clients don't use it, and a network that does also names its script.

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A manual proxy as the system has it: its URL and the hosts that skip it, as curl's `--noproxy` list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy { pub url: String, pub bypass: String }

/// The system's settings: a PAC script's address (which comes first, as browsers take it) and a manual proxy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct System { pub pac: Option<String>, pub manual: Option<Proxy> }

/// Where a [`Route`] came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source { Env, Setting, Pac, Manual, None }

/// The proxies to try in order (`http://`, `https://`, `socks5h://`, `socks4a://`…), then
/// a direct connection when `direct`. `bypass`: the hosts that skip them (curl's list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route { pub proxies: Vec<String>, pub direct: bool, pub bypass: String, pub from: Source }

impl Route {
    pub fn direct() -> Self { Route { proxies: vec![], direct: true, bypass: String::new(), from: Source::None } }
    /// Each way to try: a proxy's URL, or None for a direct connection.
    pub fn ways(&self) -> Vec<Option<String>> {
        let mut w: Vec<Option<String>> = self.proxies.iter().cloned().map(Some).collect();
        if self.direct || w.is_empty() { w.push(None) }
        w
    }
}

const ENV: [&str; 5] = ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY", "http_proxy"];
const KEEP: Duration = Duration::from_secs(60);
const LOCAL: &str = "localhost,127.0.0.1,::1";

static OVERRIDE: Mutex<Option<String>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static CACHE: Mutex<Option<(Route, Instant, u64)>> = Mutex::new(None);

/// The person's own proxy (Settings › Sync), or None to follow the system. Cheap: the
/// next [`route`] looks again.
pub fn set_override(proxy: Option<String>) {
    *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = proxy.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// The route, found now if not within the last minute. Blocking (a process, maybe a PAC
/// download of up to a few seconds): never on the main thread. Callers at the same time
/// wait for the one finding it.
pub fn route() -> Route { cached(false).0 }

/// Looks again, and says whether the route changed since it was last found.
pub fn refresh() -> (Route, bool) { cached(true) }

fn cached(fresh: bool) -> (Route, bool) {
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let generation = GENERATION.load(Ordering::SeqCst);
    if !fresh && let Some((r, at, g)) = &*c && *g == generation && at.elapsed() < KEEP { return (r.clone(), false) }
    let r = resolve();
    let changed = c.as_ref().is_none_or(|(old, _, _)| *old != r);
    *c = Some((r.clone(), Instant::now(), generation));
    (r, changed)
}

/// Finds the route now (see the module's notes).
pub fn resolve() -> Route {
    if let Some(p) = ENV.iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty())) {
        return Route { proxies: vec![url_of(&p)], direct: false, bypass: LOCAL.into(), from: Source::Env };
    }
    if let Some(p) = OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Route { proxies: vec![url_of(&p)], direct: false, bypass: LOCAL.into(), from: Source::Setting };
    }
    let sys = system();
    if let Some(pac) = &sys.pac && let Some(script) = fetch_pac(pac) {
        let proxies = pac_proxies(&script);
        if !proxies.is_empty() { return Route { proxies, direct: true, bypass: LOCAL.into(), from: Source::Pac } }
    }
    match sys.manual {
        Some(p) => Route { proxies: vec![p.url], direct: true, bypass: p.bypass, from: Source::Manual },
        None => Route::direct(),
    }
}

/// `127.0.0.1:7890` → `http://127.0.0.1:7890`; a URL as it is (`socks5://…` becomes
/// `socks5h://…`: the proxy resolves the name, which may not resolve here).
pub fn url_of(p: &str) -> String {
    let p = p.trim();
    match p.split_once("://") {
        Some((s, rest)) if s.eq_ignore_ascii_case("socks5") || s.eq_ignore_ascii_case("socks") => format!("socks5h://{rest}"),
        Some((s, rest)) if s.eq_ignore_ascii_case("socks4") => format!("socks4a://{rest}"),
        Some(_) => p.to_string(),
        None => format!("http://{p}"),
    }
}

/// Whether `p` can be a proxy here (the setting's check): `[scheme://][user:pass@]host:port`.
pub fn valid(p: &str) -> bool {
    let u = url_of(p);
    let Some((scheme, rest)) = u.split_once("://") else { return false };
    if !["http", "https", "socks5h", "socks4a"].contains(&scheme.to_ascii_lowercase().as_str()) { return false }
    let host = rest.trim_end_matches('/').rsplit('@').next().unwrap_or("");
    let (h, port) = match host.rsplit_once(':') { Some((h, p)) => (h, p), None => return false };
    !h.is_empty() && !h.contains(['/', ' ']) && port.parse::<u16>().is_ok_and(|p| p > 0)
}

// ------------------------------------------------------------ the system's settings

#[allow(unused_mut)]
fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(target_os = "windows")]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    c.stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// The system's proxy settings (macOS, Windows; elsewhere the environment is the convention).
pub fn system() -> System {
    #[cfg(target_os = "macos")]
    { command("/usr/sbin/scutil").arg("--proxy").output().map(|o| scutil(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default() }
    #[cfg(target_os = "windows")]
    { command("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings"]).output().map(|o| reg(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default() }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    { let _ = command; System::default() }
}

/// `scutil --proxy`: the top-level keys of its dictionary (not the per-interface
/// `__SCOPED__` ones) and the items of its ExceptionsList. The PAC script when
/// ProxyAutoConfigEnable; the manual proxy HTTPS, else HTTP, else SOCKS (v5, the host
/// resolved by the proxy).
pub fn scutil(text: &str) -> System {
    let (mut keys, mut exceptions) = (std::collections::HashMap::new(), Vec::new());
    let (mut depth, mut list) = (0, false);
    for line in text.lines().map(str::trim) {
        if line == "}" { depth -= 1; if depth == 1 { list = false } continue }
        let (k, v) = line.split_once(" : ").unwrap_or((line, ""));
        if depth == 1 { if v.ends_with('{') { list = k == "ExceptionsList" } else { keys.insert(k, v); } }
        else if depth == 2 && list { exceptions.push(v) }
        if line.ends_with('{') { depth += 1 }
    }
    let key = |k: &str| keys.get(k).copied().unwrap_or("");
    let pac = (key("ProxyAutoConfigEnable") == "1" && !key("ProxyAutoConfigURLString").is_empty()).then(|| key("ProxyAutoConfigURLString").to_string());
    let manual = [("HTTPS", "http"), ("HTTP", "http"), ("SOCKS", "socks5h")].into_iter()
        .find(|(kind, _)| key(&format!("{kind}Enable")) == "1" && !key(&format!("{kind}Proxy")).is_empty())
        .map(|(kind, scheme)| {
            let host = key(&format!("{kind}Proxy"));
            let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
            let url = match key(&format!("{kind}Port")) { "" | "0" => format!("{scheme}://{host}"), port => format!("{scheme}://{host}:{port}") };
            Proxy { url, bypass: bypass(exceptions) }
        });
    System { pac, manual }
}

/// `reg query` of Internet Settings: AutoConfigURL (the PAC script), ProxyEnable,
/// ProxyServer (`host:port` for every protocol, or `https=…;http=…;socks=…`) and
/// ProxyOverride. A `socks=` server is SOCKS v4, as WinINet speaks it.
pub fn reg(text: &str) -> System {
    let value = |name: &str| text.lines().find_map(|l| {
        let mut f = l.split_whitespace();
        f.next()?.eq_ignore_ascii_case(name).then(|| f.skip(1).collect::<Vec<_>>().join(" "))
    });
    let pac = value("AutoConfigURL").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let manual = (|| {
        let enabled = value("ProxyEnable")?;
        if u32::from_str_radix(enabled.trim_start_matches("0x"), 16).ok()? == 0 { return None }
        let server = value("ProxyServer")?;
        let entries: Vec<(&str, &str)> = server.split(';').map(str::trim).filter(|e| !e.is_empty())
            .map(|e| if e.contains("://") { ("", e) } else { e.split_once('=').unwrap_or(("", e)) }).collect();
        let (addr, scheme) = [("https", "http"), ("", "http"), ("http", "http"), ("socks", "socks4a")].into_iter()
            .find_map(|(p, scheme)| entries.iter().find(|(q, a)| q.eq_ignore_ascii_case(p) && !a.is_empty()).map(|(_, a)| (*a, scheme)))?;
        let url = if addr.contains("://") { addr.to_string() } else { format!("{scheme}://{addr}") };
        Some(Proxy { url, bypass: bypass(value("ProxyOverride").as_deref().unwrap_or("").split(';')) })
    })();
    System { pac, manual }
}

/// The system's exceptions as curl's `--noproxy` list, after this machine's own
/// addresses. `*.lan` and `.lan` become `lan` (curl matches its subdomains too),
/// `169.254/16` and `10.*` become CIDR ranges; other wildcards and `<local>`
/// (hosts without a dot) curl cannot say, so those go through the proxy.
fn bypass<'a>(exceptions: impl IntoIterator<Item = &'a str>) -> String {
    let mut hosts: Vec<String> = LOCAL.split(',').map(str::to_string).collect();
    for h in exceptions.into_iter().filter_map(noproxy_host) { if !hosts.contains(&h) { hosts.push(h) } }
    hosts.join(",")
}

fn noproxy_host(e: &str) -> Option<String> {
    let e = e.trim().to_ascii_lowercase();
    if e.is_empty() || e.starts_with('<') { return None }
    if e == "*" { return Some(e) }
    if let Some(d) = e.strip_prefix("*.").or_else(|| e.strip_prefix('.')) { return (!d.is_empty() && !d.contains('*')).then(|| d.to_string()) }
    let (ip, bits) = match e.split_once('/') { Some((ip, b)) => (ip, Some(b.parse::<u32>().ok()?)), None => (&*e, None) };
    let parts: Vec<&str> = ip.split('.').collect();
    let num = |p: &str| p.parse::<u8>().is_ok();
    let cidr = |octets: &[&str], bits: usize| { let mut o = octets.to_vec(); o.resize(4, "0"); format!("{}/{bits}", o.join(".")) };
    if e.contains('*') {
        let n = parts.iter().take_while(|p| num(p)).count();
        return (bits.is_none() && (1..4).contains(&n) && parts[n..].iter().all(|p| *p == "*")).then(|| cidr(&parts[..n], 8 * n));
    }
    match bits { Some(b) if parts.len() < 4 && parts.iter().all(|p| num(p)) => Some(cidr(&parts, b as usize)), _ => Some(e) }
}

// ------------------------------------------------------------ PAC

/// The script at `url` (`http(s)://`, usually the proxy client's own server on this
/// machine, or `file://`), fetched directly; None when it can't be had in a few seconds.
fn fetch_pac(url: &str) -> Option<String> {
    if let Some(path) = url.strip_prefix("file://") {
        // file:///C:/x.pac and file:///Users/x.pac
        let path = path.strip_prefix('/').filter(|p| p.as_bytes().get(1) == Some(&b':')).unwrap_or(path);
        return std::fs::read_to_string(unpercent(path)).ok();
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(4))).http_status_as_error(true).build().into();
    let mut r = agent.get(url).call().ok()?;
    r.body_mut().with_config().limit(8 * 1024 * 1024).read_to_string().ok()
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) { out.push(v); i += 3; continue }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every proxy a PAC script can return, as URLs, in the order written (see the module's
/// notes): each string literal that reads as a PAC result (`"PROXY 127.0.0.1:7890;
/// SOCKS5 127.0.0.1:7891; DIRECT"`). Comments are skipped; the script isn't run.
pub fn pac_proxies(script: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for lit in literals(script) {
        let Some(entries) = pac_result(&lit) else { continue };
        for e in entries.into_iter().flatten() { if !out.contains(&e) { out.push(e) } }
    }
    out
}

/// A PAC result's entries (None for DIRECT), or None when `s` isn't one.
fn pac_result(s: &str) -> Option<Vec<Option<String>>> {
    let parts: Vec<&str> = s.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() { return None }
    parts.into_iter().map(|p| {
        let mut w = p.split_whitespace();
        let kind = w.next()?.to_ascii_uppercase();
        let addr = w.next();
        if w.next().is_some() { return None }
        let scheme = match (kind.as_str(), addr) {
            ("DIRECT", None) => return Some(None),
            ("PROXY" | "HTTP", Some(_)) => "http",
            ("HTTPS", Some(_)) => "https",
            ("SOCKS5", Some(_)) => "socks5h",
            ("SOCKS" | "SOCKS4", Some(_)) => "socks4a",
            _ => return None,
        };
        let addr = addr?;
        let (h, port) = addr.rsplit_once(':')?;
        (!h.is_empty() && port.parse::<u16>().is_ok() && !addr.contains('/')).then(|| Some(format!("{scheme}://{addr}")))
    }).collect()
}

/// The string literals of a script, comments skipped (a `'` in a comment would otherwise open one).
fn literals(script: &str) -> Vec<String> {
    let (mut out, mut cur, mut chars) = (vec![], String::new(), script.chars().peekable());
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => match c {
                '\\' => { if let Some(n) = chars.next() { cur.push(n) } }
                '\n' => { quote = None; cur.clear() }
                c if c == q => { quote = None; out.push(std::mem::take(&mut cur)) }
                c => cur.push(c),
            },
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '/' if chars.peek() == Some(&'/') => { for n in chars.by_ref() { if n == '\n' { break } } }
                '/' if chars.peek() == Some(&'*') => { chars.next(); let mut prev = ' '; for n in chars.by_ref() { if prev == '*' && n == '/' { break } prev = n } }
                _ => {}
            },
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(url: &str, bypass: &str) -> Option<Proxy> { Some(Proxy { url: url.into(), bypass: bypass.into() }) }

    #[test]
    fn macos_proxy_settings() {
        let clash = "<dictionary> {
  ExceptionsList : <array> {
    0 : *.local
    1 : 169.254/16
    2 : 192.168.0.0/16
    3 : 10.*
    4 : example.com
    5 : *foo*
  }
  ExcludeSimpleHostnames : 1
  FTPPassive : 1
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7891
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7892
  SOCKSProxy : 127.0.0.1
  __SCOPED__ : <dictionary> {
    en0 : <dictionary> {
      HTTPSEnable : 1
      HTTPSPort : 1
      HTTPSProxy : scoped.example
      ProxyAutoConfigEnable : 1
      ProxyAutoConfigURLString : http://scoped/pac
    }
  }
}
";
        let bypass = "localhost,127.0.0.1,::1,local,169.254.0.0/16,192.168.0.0/16,10.0.0.0/8,example.com";
        assert_eq!(scutil(clash), System { pac: None, manual: proxy("http://127.0.0.1:7891", bypass) });
        let http = clash.replace("HTTPSEnable : 1\n  HTTPSPort", "HTTPSEnable : 0\n  HTTPSPort");
        assert_eq!(scutil(&http).manual, proxy("http://127.0.0.1:7890", bypass));
        let socks = "<dictionary> {\n  SOCKSEnable : 1\n  SOCKSPort : 1080\n  SOCKSProxy : ::1\n}\n";
        assert_eq!(scutil(socks).manual, proxy("socks5h://[::1]:1080", "localhost,127.0.0.1,::1"));
        // No proxy: only the defaults (a Mac mini's own output).
        assert_eq!(scutil("<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n    1 : 169.254/16\n  }\n  FTPPassive : 1\n}\n"), System::default());
        assert_eq!(scutil(""), System::default());
        // ClashX / Surge's automatic setup: the PAC script, with or without a manual proxy beside it.
        let pac = "<dictionary> {\n  HTTPEnable : 0\n  ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://127.0.0.1:7890/proxy.pac\n}\n";
        assert_eq!(scutil(pac), System { pac: Some("http://127.0.0.1:7890/proxy.pac".into()), manual: None });
        assert_eq!(scutil(&pac.replace("Enable : 1", "Enable : 0")).pac, None);
    }

    #[test]
    fn windows_proxy_settings() {
        let reg_of = |enable: &str, server: &str| format!("\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\r\n    \
            ProxyEnable    REG_DWORD    {enable}\r\n    ProxyServer    REG_SZ    {server}\r\n    \
            ProxyOverride    REG_SZ    localhost;127.*;10.*;172.16.*;192.168.*;*.lan;<local>\r\n");
        let m = |enable: &str, server: &str| reg(&reg_of(enable, server)).manual;
        let bypass = "localhost,127.0.0.1,::1,127.0.0.0/8,10.0.0.0/8,172.16.0.0/16,192.168.0.0/16,lan";
        assert_eq!(m("0x1", "127.0.0.1:7890"), proxy("http://127.0.0.1:7890", bypass));
        assert_eq!(m("0x0", "127.0.0.1:7890"), None);
        assert_eq!(m("0x1", "http=127.0.0.1:8080;https=127.0.0.1:8443;socks=127.0.0.1:1080"), proxy("http://127.0.0.1:8443", bypass));
        assert_eq!(m("0x1", "http=127.0.0.1:8080;socks=127.0.0.1:1080"), proxy("http://127.0.0.1:8080", bypass));
        assert_eq!(m("0x1", "socks=127.0.0.1:1080"), proxy("socks4a://127.0.0.1:1080", bypass));
        assert_eq!(m("0x1", "socks5://127.0.0.1:1080"), proxy("socks5://127.0.0.1:1080", bypass));
        assert_eq!(m("0x1", "ftp=127.0.0.1:21"), None);
        // Enabled once, the server since cleared: no ProxyServer line at all.
        assert_eq!(reg("    ProxyEnable    REG_DWORD    0x1\r\n"), System::default());
        // v2rayN's PAC mode: AutoConfigURL, the manual proxy off.
        let v2rayn = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\r\n    \
            CertificateRevocation    REG_DWORD    0x1\r\n    ProxyEnable    REG_DWORD    0x0\r\n    \
            AutoConfigURL    REG_SZ    http://127.0.0.1:10810/pac?t=638700000000000000\r\n    ProxyServer    REG_SZ    127.0.0.1:10809\r\n";
        assert_eq!(reg(v2rayn), System { pac: Some("http://127.0.0.1:10810/pac?t=638700000000000000".into()), manual: None });
        assert_eq!(reg(&v2rayn.replace("0x0", "0x1")).manual, proxy("http://127.0.0.1:10809", LOCAL));
    }

    #[test]
    fn pac_scripts_name_their_proxies() {
        // Clash Verge / ClashX: one line.
        assert_eq!(pac_proxies("function FindProxyForURL(url, host) {\n  return \"PROXY 127.0.0.1:7897; SOCKS5 127.0.0.1:7897; DIRECT;\"\n}\n"),
            vec!["http://127.0.0.1:7897", "socks5h://127.0.0.1:7897"]);
        // v2rayN / Shadowsocks: gfwlist rules, the proxy in a variable; a quote in a comment and the rules' strings ignored.
        let gfw = r#"// Generated by gfwlist2pac; don't edit
var proxy = 'PROXY 127.0.0.1:10809;';
var direct = 'DIRECT;';
/* the user's "own" rules */
var rules = ["||google.com", "||googleapis.com", "@@||baidu.com", "|http://85.17.73.31/"];
function FindProxyForURL(url, host) {
  if (match(rules, url, host)) return proxy;
  return direct;
}"#;
        assert_eq!(pac_proxies(gfw), vec!["http://127.0.0.1:10809"]);
        // Shadowsocks-windows' SOCKS mode, and an HTTPS proxy.
        assert_eq!(pac_proxies("var proxy = \"SOCKS5 127.0.0.1:1080; SOCKS 127.0.0.1:1080; DIRECT;\";"), vec!["socks5h://127.0.0.1:1080", "socks4a://127.0.0.1:1080"]);
        assert_eq!(pac_proxies("return 'HTTPS proxy.example:443';"), vec!["https://proxy.example:443"]);
        // Only DIRECT, nothing like a result, a commented-out proxy: none.
        assert!(pac_proxies("function FindProxyForURL(u, h) { return 'DIRECT'; }").is_empty());
        assert!(pac_proxies("var s = 'PROXY'; var t = 'proxy me now'; var x = \"PROXY a:b\";").is_empty());
        assert!(pac_proxies("// return 'PROXY 127.0.0.1:1';\nreturn \"DIRECT\";").is_empty());
        // A corporate script: internal hosts direct, two proxies for the rest, in order, once each.
        let corp = "function FindProxyForURL(url, host) {\n if (isPlainHostName(host) || dnsDomainIs(host, \".corp\")) return \"DIRECT\";\n if (shExpMatch(host, \"*.cn\")) return \"PROXY cn.proxy:8080; DIRECT\";\n return \"PROXY a.proxy:3128; PROXY cn.proxy:8080\";\n}";
        assert_eq!(pac_proxies(corp), vec!["http://cn.proxy:8080", "http://a.proxy:3128"]);
    }

    #[test]
    fn proxies_are_written_as_urls() {
        assert_eq!(url_of(" 127.0.0.1:7890 "), "http://127.0.0.1:7890");
        assert_eq!(url_of("socks5://127.0.0.1:7891"), "socks5h://127.0.0.1:7891");
        assert_eq!(url_of("SOCKS://u:p@h:1"), "socks5h://u:p@h:1");
        assert_eq!(url_of("socks4://h:1"), "socks4a://h:1");
        assert_eq!(url_of("http://h:1"), "http://h:1");
        for ok in ["127.0.0.1:7890", "http://127.0.0.1:7890", "socks5://127.0.0.1:7891", "https://u:p@proxy.example:443/", "[::1]:1080"] { assert!(valid(ok), "{ok}") }
        for bad in ["", "127.0.0.1", "ftp://h:1", "h:0", "h:99999", "http://:80", "a b:1"] { assert!(!valid(bad), "{bad}") }
    }

    #[test]
    fn routes_try_each_proxy_then_direct() {
        let r = Route { proxies: vec!["http://a:1".into(), "socks5h://a:2".into()], direct: true, bypass: LOCAL.into(), from: Source::Pac };
        assert_eq!(r.ways(), vec![Some("http://a:1".into()), Some("socks5h://a:2".into()), None]);
        assert_eq!(Route { direct: false, ..r }.ways().len(), 2);
        assert_eq!(Route::direct().ways(), vec![None]);
        assert!(literals("a = 'x\\'y'; b = \"z\"").iter().eq(["x'y", "z"].iter()));
        assert_eq!(unpercent("C:/Users/A%20B/p.pac"), "C:/Users/A B/p.pac");
    }
}
