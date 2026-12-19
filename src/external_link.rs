//! Links that leave Quiet for something other than a web page (#581, #603): a file or folder on this
//! computer (`file:///…`, `/…`, `~/…`, `C:\…`, `\\server\share`) and another app's scheme
//! (`whatsapp://send?phone=…`, `obsidian://open?vault=…`, `tel:…`).
//!
//! A link can come from anyone (a note someone sent, a synced folder, an imported vault), so nothing
//! it names runs without the user seeing it first: a file that would run a program (`runs_program`)
//! asks before it opens (运行 / 在访达中显示 / 取消), another app asks the first time its scheme
//! is used (with 始终允许, kept in this computer's preferences, never in the library, which a shared
//! folder could carry), and the schemes that run scripts or reach the system's own handlers
//! (`javascript:`, `ms-msdt:`, `shell:` …) never open at all.

use std::path::{Path, PathBuf};

/// What a link opens, by how it is written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    /// A web page, mail or VS Code (`link::open`, as before).
    Web,
    /// A file or folder on this computer.
    Path(PathBuf),
    /// Another app's link: its scheme, lowercased.
    App(String),
    /// A scheme that never opens from a note.
    Refused,
}

/// Schemes that open straight away (`link::open`).
const WEB: [&str; 4] = ["http", "https", "mailto", "vscode"];

use fdl_core::paste::{REFUSED_SCHEMES as REFUSED, scheme_of, windows_drive};

/// A path to a file or folder on this computer as a link can write it, or `None`.
pub(crate) fn local_path(url: &str) -> Option<PathBuf> {
    let url = url.trim();
    if url.chars().any(char::is_control) { return None }
    if let Some(rest) = url.get(..7).filter(|p| p.eq_ignore_ascii_case("file://")).map(|_| &url[7..]) {
        // `file:///Users/…`, `file://localhost/…`; `file:///C:/…` on Windows; `file://server/share` a share
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let path = fdl_core::paths::percent_decode(rest);
        if path.is_empty() { return None }
        if !path.starts_with('/') { return Some(PathBuf::from(format!("//{path}"))) }
        if windows_drive(&path[1..]) { return Some(PathBuf::from(&path[1..])) }
        return Some(PathBuf::from(path));
    }
    if url == "~" || url.starts_with("~/") {
        let home = dirs::home_dir()?;
        return Some(if url == "~" { home } else { home.join(&url[2..]) });
    }
    if (url.starts_with('/') && !url.starts_with("//")) || windows_drive(url) || url.starts_with("\\\\") { return Some(PathBuf::from(url)) }
    None
}

/// Another app's link (`fdl_core::paste::app_link`): its scheme, lowercased.
pub(crate) fn app_scheme(url: &str) -> Option<String> { fdl_core::paste::app_link(url) }

/// What `url` (as stored in a link, after `normalize`) opens.
pub(crate) fn kind(url: &str) -> Kind {
    if url.chars().any(char::is_control) { return Kind::Refused }
    if let Some(p) = local_path(url) { return Kind::Path(p) }
    let Some(scheme) = scheme_of(url).map(str::to_ascii_lowercase) else { return Kind::Web };
    if WEB.contains(&scheme.as_str()) { return Kind::Web }
    if REFUSED.contains(&scheme.as_str()) { return Kind::Refused }
    match app_scheme(url) { Some(s) => Kind::App(s), None => Kind::Refused }
}

/// A link typed into the link panel that this module opens: kept as typed (`file://` for a path).
pub(crate) fn link_input(s: &str) -> Option<String> {
    let s = s.trim();
    if let Some(p) = local_path(s) { return (!s.contains('\n')).then(|| if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("file://")) { s.to_string() } else { file_url(&p) }) }
    let scheme = app_scheme(s)?;
    (!REFUSED.contains(&scheme.as_str())).then(|| s.to_string())
}

/// `file:///…` for a path, encoded as a Markdown link needs it (a space, brackets, `%`, `#`, `?`).
pub(crate) fn file_url(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // `C:/…` → `file:///C:/…`; a share's `//server/…` → `file://server/…`
    let s = if windows_drive(&s) { format!("/{s}") } else if let Some(share) = s.strip_prefix("//") { share.to_string() } else { s };
    format!("file://{}", encode(&s))
}

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' => out.push_str("%20"), '%' => out.push_str("%25"), '#' => out.push_str("%23"), '?' => out.push_str("%3F"),
            '(' => out.push_str("%28"), ')' => out.push_str("%29"), '<' => out.push_str("%3C"), '>' => out.push_str("%3E"),
            c => out.push(c),
        }
    }
    out
}

/// What the hover card shows for a link: a path as the system writes it, the rest as it is.
pub(crate) fn shown(url: &str) -> String {
    match local_path(url) {
        Some(p) => {
            let s = p.to_string_lossy().into_owned();
            match dirs::home_dir().and_then(|h| p.strip_prefix(&h).ok().map(Path::to_path_buf)) {
                Some(rest) if !cfg!(windows) => format!("~/{}", rest.to_string_lossy()),
                _ => s,
            }
        }
        None => url.to_string(),
    }
}

/// Can this system open a file or folder a link names? Not the browser, which has no files of the
/// computer, nor a phone, whose apps keep their files to themselves.
pub(crate) fn opens_paths() -> bool { !cfg!(any(target_family = "wasm", target_os = "android", target_os = "ios")) }

/// The system's own opener for another app's link. On the Mac `open` says when no app takes it.
pub(crate) fn launch(url: &str) -> bool {
    if crate::devtools::scripted() { eprintln!("devtools: open {url}"); return true }
    #[cfg(target_os = "macos")]
    { std::process::Command::new("open").arg(url).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success()) }
    #[cfg(not(target_os = "macos"))]
    { let _ = url; false }
}

/// The window's side of following a file's or another app's link (`app::local_files::follow`,
/// which asks first where it should), given at the start.
static FOLLOW: std::sync::OnceLock<fn(&mut gpui::App, &str) -> bool> = std::sync::OnceLock::new();
pub fn on_follow(follow: fn(&mut gpui::App, &str) -> bool) { let _ = FOLLOW.set(follow); }
/// `url` (a file's or an app's) followed: false when it does not open.
pub fn follow(cx: &mut gpui::App, url: &str) -> bool { FOLLOW.get().is_some_and(|f| f(cx, url)) }

#[cfg(test)]
mod tests {
    use super::{Kind, app_scheme, file_url, kind, link_input, local_path, shown};
    use std::path::{Path, PathBuf};

    #[test]
    fn links_say_what_they_open() {
        assert_eq!(kind("https://quiet.md"), Kind::Web);
        assert_eq!(kind("mailto:a@b.co"), Kind::Web);
        assert_eq!(kind("file:///Users/a/%E6%8A%A5%E5%91%8A%20v2.pdf"), Kind::Path(PathBuf::from("/Users/a/报告 v2.pdf")));
        assert_eq!(kind("file://localhost/etc/hosts"), Kind::Path(PathBuf::from("/etc/hosts")));
        assert_eq!(kind("file:///C:/Users/a/x.docx"), Kind::Path(PathBuf::from("C:/Users/a/x.docx")));
        assert_eq!(kind("file://server/share/a.pdf"), Kind::Path(PathBuf::from("//server/share/a.pdf")));
        assert_eq!(kind("/Users/a/项目"), Kind::Path(PathBuf::from("/Users/a/项目")));
        assert_eq!(kind("C:\\Users\\a\\x.pdf"), Kind::Path(PathBuf::from("C:\\Users\\a\\x.pdf")));
        assert_eq!(kind("\\\\nas\\共享"), Kind::Path(PathBuf::from("\\\\nas\\共享")));
        assert_eq!(kind("whatsapp://send?phone=123"), Kind::App("whatsapp".into()));
        assert_eq!(kind("obsidian://open?vault=a&file=b"), Kind::App("obsidian".into()));
        assert_eq!(kind("tel:+8613800000000"), Kind::App("tel".into()));
        assert_eq!(kind("Zotero://select/items/1"), Kind::App("zotero".into()));
    }

    #[test]
    fn scripts_and_system_handlers_never_open() {
        for u in ["javascript:alert(1)", "JavaScript:alert(1)", "data:text/html,x", "vbscript:x", "ms-msdt:/id x", "search-ms:query=x", "shell:startup", "ms-officecmd:x", "file:///a\u{0}b", "whatsapp://a\u{7}"] {
            assert!(matches!(kind(u), Kind::Refused), "{u}");
            assert_eq!(link_input(u), None, "{u}");
        }
    }

    #[test]
    fn web_addresses_are_not_app_links() {
        for u in ["localhost:8080", "example.com:443/x", "a.b:c", "x:", "C:\\a", "c:/a", "TODO: fix", "a:b c"] { assert_eq!(app_scheme(u), None, "{u}"); }
        assert_eq!(app_scheme("TODO:fix").as_deref(), Some("todo"));
    }

    #[test]
    fn typed_paths_become_file_links() {
        assert_eq!(link_input("/Users/a/报告 (终稿).pdf").as_deref(), Some("file:///Users/a/报告%20%28终稿%29.pdf"));
        assert_eq!(link_input("C:\\Users\\a\\x y.pdf").as_deref(), Some("file:///C:/Users/a/x%20y.pdf"));
        assert_eq!(link_input("file:///kept%20as%20typed").as_deref(), Some("file:///kept%20as%20typed"));
        assert_eq!(link_input("whatsapp://send?phone=1").as_deref(), Some("whatsapp://send?phone=1"));
        assert_eq!(link_input("quiet.md"), None);
        // the file link reads back as the path it was made from
        for p in ["/Users/a/报告 (终稿) #2?.pdf", "/tmp/100%.txt"] { assert_eq!(local_path(&file_url(Path::new(p))), Some(PathBuf::from(p)), "{p}"); }
    }

    #[test]
    fn paths_show_from_home() {
        let Some(home) = dirs::home_dir() else { return };
        if cfg!(windows) { return }
        assert_eq!(shown(&file_url(&home.join("文稿/a b.pdf"))), "~/文稿/a b.pdf");
        assert_eq!(shown("whatsapp://send"), "whatsapp://send");
    }

    /// The asks, by their Chinese keys.
    #[test]
    fn every_language_asks_before_a_link_leaves() {
        const TEXTS: [&str; 9] = ["运行「{}」？", "这是一个程序、脚本或安装包，打开它会在这台电脑上运行。只打开来源可信的文件。", "运行",
            "用其他应用打开链接？", "这个链接会交给这台电脑上处理 {}: 链接的应用：{}", "始终允许 {}: 链接", "没有能打开 {}: 链接的应用", "本地文件…", "选择文件或文件夹"];
        for l in crate::l10n::Lang::ALL.into_iter().filter(|l| !matches!(l, crate::l10n::Lang::Zh | crate::l10n::Lang::En)) {
            for k in TEXTS { assert!(crate::l10n::get(l, k).is_some(), "{l:?}: {k}"); }
        }
    }
}
