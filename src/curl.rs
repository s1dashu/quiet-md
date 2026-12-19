//! `curl`, which every download here runs (updates, fonts, crash reports, usage pings), with the
//! proxy the system or Settings names.

use std::process::Command;
use crate::platform::command;

/// `curl` as every download here runs it (fonts too: font_downloads):
/// HTTPS only, redirects too, unless `testing` (a test server may be plain
/// http); the proxy from the environment, as curl reads it, else the one
/// Settings › Network & Privacy or the system names (a PAC script's too, `remote::proxy`).
pub fn curl_command(testing: bool) -> Command { curl_via(testing, curl_proxy().as_ref()) }

pub(crate) fn curl_via(testing: bool, proxy: Option<&CurlProxy>) -> Command {
    let proto = if testing { "=https,http" } else { "=https" };
    let mut c = command("curl");
    c.args(["-fsSL", "--proto", proto, "--proto-redir", proto, "--connect-timeout", "15"]);
    if let Some(p) = proxy { c.arg("-x").arg(&p.url).arg("--noproxy").arg(&p.bypass); }
    c
}

/// A proxy for curl's `-x`, the hosts that skip it (`--noproxy`), and whether to go
/// directly when it can't be reached (the system's, which a proxy client may have left
/// behind when it quit).
#[cfg_attr(any(target_family = "wasm", target_os = "ios"), allow(dead_code))]
pub(crate) struct CurlProxy { pub url: String, pub bypass: String, pub direct: bool }

/// None when there is none. The environment's is passed too, as `remote::proxy` tidied it (#767:
/// curl read `HTTPS_PROXY=" http://127.0.0.1:7892"` itself and refused the space), skipping NO_PROXY's hosts.
pub(crate) fn curl_proxy() -> Option<CurlProxy> {
    #[cfg(any(target_family = "wasm", target_os = "ios"))]
    { None }
    #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
    { curl_proxy_of(&fdl_core::proxy::route(), ["no_proxy", "NO_PROXY"].iter().find_map(|k| std::env::var(k).ok())) }
}

#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
fn curl_proxy_of(r: &fdl_core::proxy::Route, no_proxy: Option<String>) -> Option<CurlProxy> {
    let env = r.from == fdl_core::proxy::Source::Env;
    let bypass = match no_proxy.map(|n| n.split(',').map(str::trim).filter(|h| !h.is_empty()).collect::<Vec<_>>().join(",")) {
        Some(n) if env && !n.is_empty() => n,
        _ => r.bypass.clone(),
    };
    r.proxies.first().map(|url| CurlProxy { url: url.clone(), bypass, direct: r.direct })
}

#[cfg(test)]
mod tests {
    /// #767: an environment proxy written with a space (`HTTPS_PROXY=" http://127.0.0.1:7892"`) reaches
    /// curl tidied, as `-x`, with NO_PROXY's hosts as `--noproxy`; curl no longer reads the variable itself.
    #[test]
    fn environment_proxy_goes_to_curl_tidied() {
        use super::{curl_proxy_of, curl_via};
        use fdl_core::proxy::{Route, Source, url_of};
        let env = Route { proxies: vec![url_of(" http://127.0.0.1:7892 ")], direct: false, bypass: "localhost,127.0.0.1,::1".into(), from: Source::Env };
        let p = curl_proxy_of(&env, Some(" example.com , .corp ,".into())).unwrap();
        assert_eq!((p.url.as_str(), p.bypass.as_str(), p.direct), ("http://127.0.0.1:7892", "example.com,.corp", false));
        assert_eq!(curl_proxy_of(&env, None).unwrap().bypass, "localhost,127.0.0.1,::1");
        let args: Vec<String> = curl_via(false, Some(&p)).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.windows(2).any(|w| w[0] == "-x" && w[1] == "http://127.0.0.1:7892"), "{args:?}");
        // a setting's or the system's keeps its own bypass list; none: no proxy
        let set = Route { from: Source::Setting, ..env.clone() };
        assert_eq!(curl_proxy_of(&set, Some("example.com".into())).unwrap().bypass, "localhost,127.0.0.1,::1");
        assert!(curl_proxy_of(&Route::direct(), None).is_none());
    }
}
