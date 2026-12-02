//! A remote directory over the system's `ssh`: host aliases from
//! `~/.ssh/config`, the `.md` files of a directory, one file's bytes in and
//! out. Subprocesses of the ssh already on the machine, as `remote/curl.rs`
//! uses curl; no new dependencies. `BatchMode=yes` keeps a host without a
//! usable key from hanging on a password prompt.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What a mirrored top-level folder syncs with: the ssh alias and the
/// directory there, as given (`~` stays; the remote shell expands it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteRef {
    pub alias: String,
    pub dir: String,
}

/// `ssh` for `cmd` on `alias`. `--` keeps an alias from reading as an option.
fn ssh(alias: &str, cmd: &str) -> Command {
    let mut c = Command::new("ssh");
    c.args(["-o", "BatchMode=yes", "--", alias, cmd]);
    c
}

/// One argument for the remote shell: single-quoted, embedded quotes doubled.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Host aliases in the user's ssh config, in order, wildcards left out.
pub fn host_aliases() -> Vec<String> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    let config = home.join(".ssh").join("config");
    let Ok(text) = std::fs::read_to_string(config) else { return vec![] };
    parse_hosts(&text)
}

/// The aliases of a config's `Host` lines; one line may name several.
pub fn parse_hosts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let mut parts = line.splitn(2, char::is_whitespace);
        if !parts.next().is_some_and(|k| k.eq_ignore_ascii_case("host")) { continue; }
        // `Host=name` separates with an `=` instead of a space.
        let rest = parts.next().unwrap_or("").trim_start_matches(['=', ' ']);
        for name in rest.split_whitespace() {
            if name.contains('*') || name.contains('?') || name.contains('!') { continue; }
            if !out.iter().any(|h: &String| h == name) { out.push(name.to_string()); }
        }
    }
    out
}

/// `cmd`, run from remote `dir`. A leading `~/` is expanded by an unquoted
/// `cd ~` (single quotes would keep the tilde literal); the rest stays quoted.
fn in_dir(r: &RemoteRef, cmd: &str) -> String {
    if let Some(rest) = r.dir.strip_prefix("~/") {
        format!("cd ~ && cd {} && {cmd}", quote(rest))
    } else if r.dir == "~" {
        format!("cd ~ && {cmd}")
    } else {
        format!("cd {} && {cmd}", quote(&r.dir))
    }
}

/// The `.md` files under remote `dir`, as slash paths relative to it.
/// Hidden folders are left out; the listing is one `find` away. Entering the
/// directory first keeps the paths relative even when `dir` starts with `~`.
pub fn list_markdown(r: &RemoteRef) -> Result<Vec<String>> {
    let cmd = in_dir(r, "find . -type f -name '*.md' -not -path '*/.*'");
    let out = ssh(&r.alias, &cmd).output().map_err(|e| anyhow!("ssh: {e}"))?;
    if !out.status.success() { return Err(anyhow!("ssh {}: {}", r.alias, String::from_utf8_lossy(&out.stderr).trim())); }
    let mut rels = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        rels.push(line.trim_start_matches("./").to_string());
    }
    Ok(rels)
}

/// A remote file's bytes.
pub fn read_file(r: &RemoteRef, rel: &str) -> Result<Vec<u8>> {
    let out = ssh(&r.alias, &in_dir(r, &format!("cat {}", quote(rel)))).output().map_err(|e| anyhow!("ssh: {e}"))?;
    if !out.status.success() { return Err(anyhow!("ssh {}: {}", r.alias, String::from_utf8_lossy(&out.stderr).trim())); }
    Ok(out.stdout)
}

/// Bytes into a remote file; the remote `cat` writes them through. Missing
/// folders above are made first.
pub fn write_file(r: &RemoteRef, rel: &str, bytes: &[u8]) -> Result<()> {
    let parent = Path::new(rel).parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()).unwrap_or(".");
    let cmd = in_dir(r, &format!("mkdir -p {} && cat > {}", quote(parent), quote(rel)));
    let mut child = ssh(&r.alias, &cmd).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(|e| anyhow!("ssh: {e}"))?;
    use std::io::Write as _;
    child.stdin.as_mut().unwrap().write_all(bytes).map_err(|e| anyhow!("写入远程文件：{e}"))?;
    let out = child.wait_with_output().map_err(|e| anyhow!("ssh: {e}"))?;
    if !out.status.success() { return Err(anyhow!("ssh {}: {}", r.alias, String::from_utf8_lossy(&out.stderr).trim())); }
    Ok(())
}

/// The remote directories connected before, most recent first: what the
/// sidebar's 远程 section offers to reconnect with one click. Only the
/// connection settings are remembered; the working copies stay session-only.
pub fn recent() -> Vec<RemoteRef> {
    let Ok(bytes) = std::fs::read(recent_file()) else { return vec![] };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Move `r` to the front of the recent list (adding it if new), capped.
pub fn remember(r: &RemoteRef) {
    let all = bump(recent(), r);
    if let Ok(json) = serde_json::to_vec(&all) {
        let path = recent_file();
        if let Some(dir) = path.parent() { let _ = std::fs::create_dir_all(dir); }
        let _ = std::fs::write(path, json);
    }
}

/// Drop `r` from the recent list.
pub fn forget(r: &RemoteRef) {
    let all: Vec<RemoteRef> = recent().into_iter().filter(|e| e != r).collect();
    if let Ok(json) = serde_json::to_vec(&all) {
        let path = recent_file();
        if let Some(dir) = path.parent() { let _ = std::fs::create_dir_all(dir); }
        let _ = std::fs::write(path, json);
    }
}

/// `all` with `r` first, duplicates dropped, at most MAX_RECENT entries.
fn bump(all: Vec<RemoteRef>, r: &RemoteRef) -> Vec<RemoteRef> {
    let mut all: Vec<RemoteRef> = all.into_iter().filter(|e| e != r).collect();
    all.insert(0, r.clone());
    all.truncate(MAX_RECENT);
    all
}

const MAX_RECENT: usize = 8;

fn recent_file() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("quiet-md").join("remotes.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_keeps_spaces_and_quotes_whole() {
        assert_eq!(quote("~/my notes"), "'~/my notes'");
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn host_lines_give_their_aliases() {
        let text = "\nHost dev\n  HostName 1.2.3.4\nHost gpu-2 old-name *\nhost = nas\nMatch final all\n";
        assert_eq!(parse_hosts(text), vec!["dev", "gpu-2", "old-name", "nas"]);
    }

    #[test]
    fn in_dir_expands_tilde_but_quotes_the_rest() {
        let r = RemoteRef { alias: "h".into(), dir: "~/my notes".into() };
        assert_eq!(in_dir(&r, "pwd"), "cd ~ && cd 'my notes' && pwd");
        let r = RemoteRef { alias: "h".into(), dir: "/srv/docs".into() };
        assert_eq!(in_dir(&r, "pwd"), "cd '/srv/docs' && pwd");
    }

    #[test]
    fn remembering_bumps_and_caps() {
        let (a, b, c) = (RemoteRef { alias: "a".into(), dir: "/a".into() }, RemoteRef { alias: "b".into(), dir: "/b".into() }, RemoteRef { alias: "c".into(), dir: "/c".into() });
        let all = bump(vec![b.clone(), c.clone()], &a);
        assert_eq!(all, vec![a.clone(), b.clone(), c]);
        // Reconnecting to `b` moves it to the front without dropping the rest.
        assert_eq!(bump(all, &b)[0], b);
        let many: Vec<RemoteRef> = (0..12).map(|i| RemoteRef { alias: format!("h{i}"), dir: format!("/d{i}") }).collect();
        assert_eq!(bump(many, &a).len(), MAX_RECENT);
    }
}
