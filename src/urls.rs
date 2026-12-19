//! Links in a note's text: which text is one (the URL rules, after Feishu's), how one typed is kept,
//! and opening one that leaves Quiet — the editor's, a 画板's and a 数据表's alike.

use gpui::App;
use regex::Regex;
use std::sync::LazyLock;

// ---- which text is a link
//
// Ported from the docx bundle; `{1,256}`-style repeats are `+` here (same
// language for any sane input, without blowing up the automaton) and the
// email rule's `(?!data:)` is checked by hand.

const PROTO: &str = "(?:https?|s?ftp|ftps|nfs|vscode|svn|git)";
const PCT: &str = "%[0-9a-f]{2}";
const PORT: &str = "(?::[0-9]{2,5})?";
const TLD: &str = "[a-z\\-]{2,15}";
const IPV4: &str = r"(?:(?:[0-9]|[1-9][0-9]|1[0-9]{2}|2[0-4][0-9]|25[0-5])\.){3}(?:2[0-4][0-9]|25[0-5]|1[0-9]{2}|[1-9][0-9]|[0-9])";
const LABELS: &str = r"(?:[\-A-Z0-9_+~#@]+\.)+";
const HOST: &str = r"[\-A-Z0-9_+#@]+";
const EMAIL: &str = r"[0-9A-Za-z_.!#$%&'*+,\-./=?^`{|}~]+@[A-Za-z0-9_.\-]+\.";
const EMAIL_TLDS: &str = "com|org|net|int|edu|gov|mil|ac|ad|ae|af|ag|ai|al|am|an|ao|aq|ar|as|at|au|aw|ax|az|ba|bb|bd|be|bf|bg|bh|bi|bj|bm|bn|bo|br|bs|bt|bv|bw|by|bz|ca|cc|cf|cg|ch|ci|ck|cl|cm|cn|co|cr|cu|cv|cw|cx|cy|cz|de|dj|dk|dm|do|dz|ec|ee|eg|eh|er|es|et|eu|fi|fj|fk|fm|fo|fr|ga|gb|gd|ge|gf|gh|gi|gl|gm|gn|gp|gr|gs|gt|gu|gw|gy|hk|hm|hn|hr|ht|hu|id|ie|il|im|in|io|iq|ir|is|it|jm|jo|jp|ke|kg|kh|ki|km|kn|kp|kr|kw|ky|kz|la|lb|lc|li|lk|lr|ls|lt|lu|lv|ly|ma|mc|md|me|mf|mg|mh|mk|ml|mm|mn|mo|mp|mq|mr|ms|mt|mu|mv|mw|mx|my|mz|na|nc|ne|nf|ng|ni|nl|no|np|nr|nu|nz|om|pa|pe|pf|pg|ph|pk|pl|pm|pn|pr|ps|pt|pw|py|qa|re|ro|rs|ru|rw|sa|sb|sc|sd|se|sg|sh|si|sj|sk|sl|sm|sn|so|sr|ss|st|su|sv|sx|sy|sz|tc|td|tf|tg|th|tj|tk|tl|tm|tn|to|tp|tr|tt|tv|tw|tz|ua|ug|uk|um|us|uy|uz|va|vc|ve|vg|vi|vn|vu|wf|ws|ye|yt|za|zm|zw|site|top|wtf|xxx|xyz|cloud|engineering|help|one";

/// Path / query / fragment (`c`).
fn tail() -> String {
    format!(r"(?:[/#?](?:[\-A-Z0-9@:_+.~#?&'/=;$,!*\[\](){{}}^|<>]|{PCT})*(?:[\-A-Z0-9&@#/=~()_|]|{PCT})?)?")
}

/// The URL alternatives of the input rule (`p|u|v|_`) and the
/// contains-a-URL rule (`g|u|v|_`).
fn url_rules(lenient_host: bool) -> String {
    let c = tail();
    let l = format!(r"(?-u:\b){c}");
    let u = format!(r"(?:(?:{PROTO}://)?localhost{PORT}|{PROTO}://{IPV4}{PORT}){l}");
    let host = if lenient_host {
        // p: any dotted name, protocol optional.
        format!(r"(?:{PROTO}://)?{LABELS}{TLD}{PORT}{l}")
    } else {
        // g: a protocol, or one of the common TLDs.
        format!(r"(?:{PROTO}://{LABELS}{TLD}|{LABELS}(?:com|cn|tk|de|net|org|uk|info|nl|ru|hk)){PORT}{l}")
    };
    let v = format!(r"{PROTO}://{HOST}{PORT}{c}");
    let w = format!(r"{PROTO}://{HOST}{PORT}{l}");
    format!("{host}|{u}|{v}|{w}")
}

/// `b`: an email address (or `mailto:`), anchored at the start.
static EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:mailto:{EMAIL}{TLD}|{EMAIL}(?:{EMAIL_TLDS}))(?-u:\b)")).unwrap());
static EMAIL_FULL: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:mailto:{EMAIL}{TLD}|{EMAIL}(?:{EMAIL_TLDS}))(?-u:\b)$")).unwrap());
static INPUT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i)^(?:{})$", url_rules(true))).unwrap());
static CONTAINS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){}", url_rules(false))).unwrap());
static SCHEME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i)^(?:{PROTO}|mailto):")).unwrap());

pub(crate) fn is_data(s: &str) -> bool {
    s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"))
}

pub(crate) fn is_email(s: &str) -> bool {
    !is_data(s) && EMAIL_RE.is_match(s)
}

/// `lU(e, true, true)`: the whole input is a link (enables 确认).
pub fn is_link_input(s: &str) -> bool {
    (!is_data(s) && EMAIL_FULL.is_match(s)) || INPUT_RE.is_match(s)
}

/// `#heading`: a link to a heading of this page.
pub fn is_anchor_input(s: &str) -> bool {
    s.len() > 1 && s.starts_with('#')
}

/// `gU`: the text contains something URL-like.
pub fn contains_url(s: &str) -> bool {
    is_email(s) || CONTAINS_RE.is_match(s)
}

/// `zE(e, false)`: add the scheme a bare address lacks.
pub fn normalize(s: &str) -> String {
    if SCHEME_RE.is_match(s) {
        s.to_string()
    } else if is_email(s) {
        format!("mailto:{s}")
    } else {
        format!("http://{s}")
    }
}

/// Only web pages, mail and VS Code are opened (`normalize` gives bare addresses
/// `http://`); other schemes a link is recognized by (`PROTO`: ftp, git …) stay
/// links but are not opened, nor is anything a control character splits.
pub(crate) fn openable(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| ["http", "https", "mailto", "vscode"].iter().any(|s| s.eq_ignore_ascii_case(scheme)))
        && !url.chars().any(char::is_control)
}

/// Opens any link a note can hold that leaves Quiet: a web page, a file or folder on this computer,
/// another app's link (`external_link::follow`, which asks first where it should). False when it
/// does not open.
pub(crate) fn follow(cx: &mut App, url: &str) -> bool {
    if crate::external_link::local_path(url).is_some() || crate::external_link::app_scheme(url).is_some() { crate::external_link::follow(cx, url) }
    else { open(cx, &normalize(url)) }
}

/// A link as typed, as it is kept: a path as `file://`, another app's link as written
/// (`external_link::link_input`), a bare address with the scheme it lacks (`normalize`).
pub(crate) fn stored(s: &str) -> String {
    let outside = (!is_link_input(s) || crate::external_link::local_path(s).is_some()).then(|| crate::external_link::link_input(s)).flatten();
    outside.unwrap_or_else(|| normalize(s))
}

/// The toast for a link `open` would not open.
pub(crate) fn not_opened() -> &'static str { crate::l10n::tr("这种链接不能直接打开", "This kind of link can't be opened directly") }

/// Opens a link in the browser picked in 设置 › 通用 (the system default when
/// none is picked). `open -a` takes the app's name; if it fails, the system
/// default still gets the link, so a browser that was uninstalled can't make
/// clicking a link do nothing. False when it is not one that opens (`openable`):
/// the caller says so (`not_opened`).
pub(crate) fn open(cx: &mut App, url: &str) -> bool {
    if !openable(url) { return false; }
    #[cfg(target_os = "macos")]
    {
        let app = crate::prefs::prefs().browser;
        if !app.is_empty()
            && std::process::Command::new("open")
                .arg("-a")
                .arg(&app)
                .arg(url)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        {
            return true;
        }
    }
    cx.open_url(url);
    true
}
