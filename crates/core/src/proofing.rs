//! 拼写和语法检查's half that needs no system service: what of a paragraph is
//! prose to check, which language it is in, which flagged words to leave
//! alone (the user's dictionary, acronyms, identifiers) and how the issues
//! found for a paragraph follow it while it is typed in.
//!
//! The checking itself is the system's (NSSpellChecker, ISpellChecker,
//! Enchant / Hunspell: `src/spelling/` in the app). A backend is handed
//! `masked` text: the paragraph with everything that is not prose blanked to
//! spaces of the same byte length, so every offset it reports is an offset
//! into the paragraph itself and code, links, formulas, tags, file names and
//! Chinese never reach it.

use crate::model::RichText;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind { Spelling, Grammar }

/// A flagged stretch of a paragraph (byte range into its text).
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub range: Range<usize>,
    pub kind: Kind,
    /// A grammar issue's explanation, as the system words it.
    pub detail: String,
    /// Corrections the check itself offered (grammar); spelling guesses are
    /// asked for when the menu opens.
    pub guesses: Vec<String>,
}

/// Scripts written without spaces between words, or that no spelling
/// dictionary a system ships covers well: never checked.
pub fn unspaced(c: char) -> bool {
    matches!(c as u32,
        0x0e00..=0x0eff // Thai, Lao
        | 0x0f00..=0x0fff // Tibetan
        | 0x1000..=0x109f // Myanmar
        | 0x1780..=0x17ff // Khmer
        | 0x2e80..=0x2fdf | 0x3000..=0x303f // CJK radicals, punctuation
        | 0x3040..=0x30ff | 0x31f0..=0x31ff // kana
        | 0x3100..=0x312f | 0x31a0..=0x31bf // bopomofo
        | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3134f // Han
        | 0xac00..=0xd7af | 0x1100..=0x11ff | 0x3130..=0x318f // Hangul
        | 0xff00..=0xffef) // full-width forms
}

/// What in a paragraph's plain text is no prose: addresses, paths and file
/// names, `#tags`, `@mentions`, `[[links]]`, typed `` `code` `` and `$math$`
/// not yet turned into their objects, LaTeX commands.
fn not_prose(s: &str) -> Vec<Range<usize>> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i)(?:(?-u:\b)[a-z][a-z0-9+.-]*://|(?-u:\b)www\.|(?-u:\b)mailto:)\S+",
            r"|[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}",
            // paths: a slash or backslash between word characters, or leading ~/ ./ /
            r"|(?:~|\.{1,2})?[/\\]?(?:[\w.-]+[/\\])+[\w.-]*",
            // file names by extension
            r"|(?-u:\b)[\w-]+(?:\.[\w-]+)*\.(?:md|markdown|txt|rtf|rs|js|mjs|cjs|ts|tsx|jsx|py|rb|go|java|kt|kts|swift|c|cc|cpp|h|hpp|m|mm|cs|php|sh|zsh|bash|fish|ps1|bat|cmd|lua|pl|r|scala|dart|vue|svelte|json|jsonc|toml|yaml|yml|xml|html|htm|css|scss|less|sql|sqlite|db|csv|tsv|ini|cfg|conf|env|lock|log|pdf|png|jpe?g|gif|webp|heic|svg|ico|bmp|tiff?|docx?|xlsx?|pptx?|key|pages|numbers|odt|epub|zip|tar|gz|tgz|bz2|xz|7z|rar|dmg|pkg|exe|msi|app|apk|ipa|deb|rpm|appimage|iso|mp3|mp4|m4a|mov|avi|mkv|wav|flac|ogg|webm|ttf|otf|woff2?|excalidraw|ipynb|wasm|so|dll|dylib|bin|patch|diff)(?-u:\b)",
            r"|(?:^|[\s(\[{（【])[#＃][^\s#＃,，.。;；:：!！?？)\]}）】]+",
            r"|@[\w.-]+",
            r"|\[\[[^\]]*\]\]",
            r"|`[^`]*`",
            r"|\$[^$\n]+\$",
            r"|\\[A-Za-z]+",
        ))
        .unwrap()
    });
    RE.find_iter(s).map(|m| m.range()).collect()
}

/// `s` with what is no prose blanked to ASCII spaces, byte for byte: a
/// backend's offsets in it are offsets in `s`.
pub fn masked_str(s: &str) -> String {
    let mut b = s.as_bytes().to_vec();
    blank(&mut b, s, &not_prose(s));
    blank_unspaced(&mut b, s);
    String::from_utf8(b).unwrap_or_default()
}

/// A paragraph's text, masked as `masked_str` does, and also its inline code,
/// links and inline objects (formulas, mentions, buttons, dates, files).
pub fn masked(t: &RichText) -> String {
    let s = t.text.as_str();
    let mut b = s.as_bytes().to_vec();
    let marked: Vec<Range<usize>> = t.spans().filter(|(_, m)| m.code || m.link.is_some() || m.inline.is_some()).map(|(r, _)| r).collect();
    blank(&mut b, s, &marked);
    blank(&mut b, s, &not_prose(s));
    blank_unspaced(&mut b, s);
    // the object character itself, wherever a run left it
    for (i, _) in s.match_indices('\u{fffc}') { b[i..i + 3].fill(b' ') }
    String::from_utf8(b).unwrap_or_default()
}

fn blank(b: &mut [u8], s: &str, ranges: &[Range<usize>]) {
    for r in ranges {
        let (a, z) = (r.start.min(s.len()), r.end.min(s.len()));
        // keep newlines: a backend's sentences end at them
        for i in a..z { if b[i] != b'\n' { b[i] = b' ' } }
    }
}

fn blank_unspaced(b: &mut [u8], s: &str) {
    for (i, c) in s.char_indices() {
        if unspaced(c) { b[i..i + c.len_utf8()].fill(b' ') }
    }
}

/// Whether `masked` holds anything a backend could flag.
pub fn has_words(masked: &str) -> bool { masked.chars().filter(|c| c.is_alphabetic()).nth(1).is_some() }

/// Flagged words left alone whatever the dictionary says (Word's and Pages'
/// defaults): single letters, words with digits, acronyms in capitals,
/// identifiers (`snake_case`, `camelCase`, `iOS`-style inner capitals).
pub fn worth_flagging(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric());
    let letters = w.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 2 || w.chars().any(|c| c.is_numeric() || c == '_') { return false }
    if w.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase()) { return false }
    // an upper-case letter after a lower-case one: camelCase, iPhone, GitHub
    let cs: Vec<char> = w.chars().collect();
    !cs.windows(2).any(|p| p[0].is_lowercase() && p[1].is_uppercase())
}

/// The words the user taught: 学习拼写 and Settings › 自定义词典. One word a
/// line in `spelling-words.txt` (the settings folder), sorted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words(HashSet<String>);

fn norm(w: &str) -> String { w.trim().replace('’', "'") }

impl Words {
    pub fn parse(text: &str) -> Self { Words(text.lines().map(norm).filter(|w| !w.is_empty() && !w.starts_with('#')).collect()) }
    pub fn to_text(&self) -> String { self.sorted().iter().map(|w| format!("{w}\n")).collect() }
    pub fn sorted(&self) -> Vec<String> {
        let mut v: Vec<String> = self.0.iter().cloned().collect();
        v.sort_by_key(|w| (w.to_lowercase(), w.clone()));
        v
    }
    pub fn len(&self) -> usize { self.0.len() }
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    /// Adds `w`; false when it was there (or is blank).
    pub fn add(&mut self, w: &str) -> bool { let w = norm(w); !w.is_empty() && !w.contains(char::is_whitespace) && self.0.insert(w) }
    pub fn remove(&mut self, w: &str) -> bool { self.0.remove(&norm(w)) }
    /// Whether `word` is one taught: a word taught in lower case matches in
    /// any case (`quiet`: Quiet, QUIET), one with capitals matches as taught
    /// or in all capitals (`GitHub`: GITHUB), as macOS's learned words do.
    pub fn knows(&self, word: &str) -> bool {
        let w = norm(word);
        if self.0.contains(&w) { return true }
        let lower = w.to_lowercase();
        if self.0.contains(&lower) { return true }
        w.chars().all(|c| !c.is_lowercase()) && self.0.iter().any(|t| t.to_uppercase() == w)
    }
}

/// The languages `detect` tells apart, with a few words each that are both
/// frequent there and rare elsewhere.
const STOPS: &[(&str, &[&str])] = &[
    ("en", &["the", "and", "is", "of", "to", "in", "that", "it", "with", "for", "this", "are", "was", "you", "have", "not", "be", "on", "what", "which"]),
    ("fr", &["le", "la", "les", "et", "est", "des", "une", "dans", "que", "pour", "pas", "qui", "sur", "avec", "ce", "du", "au", "nous", "vous", "sont"]),
    ("de", &["der", "die", "und", "das", "ist", "nicht", "ein", "eine", "ich", "zu", "mit", "sich", "auf", "für", "dem", "den", "auch", "es", "wir", "sind"]),
    ("es", &["el", "los", "las", "y", "es", "que", "una", "por", "con", "para", "del", "se", "no", "lo", "como", "más", "pero", "su", "está", "son"]),
    ("pt", &["o", "os", "as", "e", "é", "que", "uma", "um", "não", "com", "para", "do", "da", "dos", "em", "se", "mais", "como", "mas", "são"]),
    ("it", &["il", "gli", "e", "è", "che", "di", "una", "un", "non", "con", "per", "della", "sono", "nel", "anche", "come", "ma", "si", "questo", "alla"]),
    ("nl", &["de", "het", "een", "en", "is", "van", "dat", "niet", "ik", "op", "te", "zijn", "met", "voor", "er", "maar", "ook", "wat", "dit", "naar"]),
    ("sv", &["och", "att", "det", "är", "som", "en", "på", "inte", "för", "med", "jag", "har", "av", "till", "den", "om", "ett", "var", "men", "så"]),
    ("da", &["og", "at", "det", "er", "som", "en", "på", "ikke", "for", "med", "jeg", "har", "af", "til", "den", "om", "et", "var", "men", "så"]),
    ("nb", &["og", "at", "det", "er", "som", "en", "på", "ikke", "for", "med", "jeg", "har", "av", "til", "den", "om", "et", "var", "men", "så"]),
    ("pl", &["i", "w", "nie", "się", "na", "to", "że", "jest", "do", "z", "jak", "co", "ale", "o", "tak", "od", "po", "czy", "przez", "dla"]),
    ("tr", &["ve", "bir", "bu", "da", "de", "için", "ile", "çok", "ne", "daha", "gibi", "ama", "olarak", "kadar", "değil", "var", "ben", "sen", "mi", "en"]),
    ("vi", &["và", "của", "là", "có", "không", "được", "những", "trong", "cho", "này", "các", "một", "với", "người", "đã", "để", "khi", "thì", "như", "cũng"]),
    ("id", &["dan", "yang", "di", "ini", "itu", "dengan", "untuk", "tidak", "dari", "dalam", "akan", "pada", "juga", "saya", "ada", "bisa", "adalah", "ke", "atau", "kami"]),
    ("cs", &["a", "je", "se", "na", "v", "že", "to", "není", "jsem", "s", "do", "jak", "ale", "co", "pro", "tak", "by", "jsou", "od", "už"]),
    ("fi", &["ja", "on", "ei", "se", "että", "hän", "oli", "ole", "mutta", "kun", "niin", "joka", "kuin", "mitä", "myös", "tämä", "ovat", "jos", "vain", "sen"]),
];

/// The language `s` is written in, as a bare ISO 639-1 code: by script for
/// Cyrillic, Greek, Arabic and Hebrew, by its most frequent small words for
/// Latin script. None for too little text to tell, or a tie.
pub fn detect(s: &str) -> Option<&'static str> {
    let (mut latin, mut cyr, mut greek, mut arabic, mut hebrew, mut uk) = (0, 0, 0, 0, 0, 0);
    for c in s.chars().filter(|c| c.is_alphabetic()) {
        match c as u32 {
            0x0400..=0x04ff => { cyr += 1; if matches!(c, 'і' | 'ї' | 'є' | 'ґ' | 'І' | 'Ї' | 'Є' | 'Ґ') { uk += 1 } }
            0x0370..=0x03ff | 0x1f00..=0x1fff => greek += 1,
            0x0600..=0x06ff | 0x0750..=0x077f => arabic += 1,
            0x0590..=0x05ff => hebrew += 1,
            _ if c.is_ascii_alphabetic() || (0xc0..=0x24f).contains(&(c as u32)) || (0x1e00..=0x1eff).contains(&(c as u32)) => latin += 1,
            _ => {}
        }
    }
    let most = latin.max(cyr).max(greek).max(arabic).max(hebrew);
    if most < 3 { return None }
    if most == cyr { return Some(if uk > 0 { "uk" } else { "ru" }) }
    if most == greek { return Some("el") }
    if most == arabic { return Some("ar") }
    if most == hebrew { return Some("he") }
    let words: Vec<String> = s.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    // Vietnamese letters no other language here has
    if s.chars().any(|c| matches!(c, 'ư' | 'ơ' | 'đ' | 'Ư' | 'Ơ' | 'Đ' | 'ạ' | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ậ' | 'ắ' | 'ằ' | 'ẳ' | 'ặ' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể' | 'ệ' | 'ỉ' | 'ị' | 'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ' | 'ộ' | 'ớ' | 'ờ' | 'ở' | 'ợ' | 'ụ' | 'ủ' | 'ứ' | 'ừ' | 'ử' | 'ự' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ')) { return Some("vi") }
    if words.len() < 3 { return None }
    let mut best: Option<(&str, usize)> = None;
    let mut tie = false;
    for (lang, stops) in STOPS {
        let n = words.iter().filter(|w| stops.contains(&w.as_str())).count();
        match best {
            Some((_, b)) if n == b => tie = true,
            Some((_, b)) if n < b => {}
            _ => { best = Some((lang, n)); tie = false }
        }
    }
    let (lang, n) = best?;
    // at least one telling word in ten, and no other language as likely
    (n > 0 && n * 10 >= words.len() && !tie).then_some(lang)
}

/// The dictionary of `available` (a backend's own names: `en_US`, `en-GB`,
/// `pt_BR` …) to check language `lang` (`en`, or a full tag) with: one for
/// exactly that tag, else the region the user prefers (`prefer`: the system's
/// languages in order), else the first of that language.
pub fn pick<'a>(lang: &str, available: &'a [String], prefer: &[String]) -> Option<&'a str> {
    fn split(t: &str) -> (String, String) {
        let t = t.replace('-', "_");
        let mut it = t.split('_');
        (it.next().unwrap_or("").to_lowercase(), it.next().unwrap_or("").to_uppercase())
    }
    let (base, region) = split(lang);
    let of_lang: Vec<&String> = available.iter().filter(|a| split(a).0 == base).collect();
    if of_lang.is_empty() { return None }
    if !region.is_empty() && let Some(a) = of_lang.iter().find(|a| split(a).1 == region) { return Some(a) }
    for p in prefer {
        let (pb, pr) = split(p);
        if pb == base && let Some(a) = of_lang.iter().find(|a| split(a).1 == pr) { return Some(a) }
    }
    // a language's home region before others (en_US, fr_FR, de_DE, pt_PT…)
    let home = match base.as_str() { "en" => "US", "pt" => "BR", "nb" => "NO", "da" => "DK", "sv" => "SE", "cs" => "CZ", "el" => "GR", "uk" => "UA", "he" => "IL", "vi" => "VN", _ => "" };
    let home = if home.is_empty() { base.to_uppercase() } else { home.to_string() };
    of_lang.iter().find(|a| split(a).1 == home).or_else(|| of_lang.iter().find(|a| split(a).1.is_empty())).or(of_lang.first()).map(|a| a.as_str())
}

/// Whether `c` belongs to a word, for where an edit's effect on a flagged
/// word ends.
fn wordy(c: char) -> bool { c.is_alphanumeric() || matches!(c, '\'' | '’' | '-') }

/// The issues found in `old` moved to where they are in `new` (the paragraph
/// after an edit), so they stay put while the new text is checked: those
/// before and after the changed stretch shift with it, those it touches are
/// dropped (their word changed).
pub fn carry(old: &str, new: &str, issues: &[Issue]) -> Vec<Issue> {
    if old == new { return issues.to_vec() }
    let mut p = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(p) || !new.is_char_boundary(p) { p -= 1 }
    let max_s = old.len().min(new.len()) - p;
    let mut s = old.bytes().rev().zip(new.bytes().rev()).take(max_s).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - s) || !new.is_char_boundary(new.len() - s) { s -= 1 }
    let (old_end, new_end) = (old.len() - s, new.len() - s);
    let delta = new_end as isize - old_end as isize;
    // an edit right against a word changes the word
    let joins_left = new[p..].chars().next().is_some_and(wordy) || old[p..].chars().next().is_some_and(wordy);
    let joins_right = new[..new_end].chars().next_back().is_some_and(wordy) || old[..old_end].chars().next_back().is_some_and(wordy);
    issues.iter().filter_map(|i| {
        let r = &i.range;
        if r.end < p || (r.end == p && !joins_left) { return Some(i.clone()) }
        if r.start > old_end || (r.start == old_end && !joins_right) {
            let a = (r.start as isize + delta) as usize;
            let z = (r.end as isize + delta) as usize;
            return (z <= new.len() && new.is_char_boundary(a) && new.is_char_boundary(z)).then(|| Issue { range: a..z, ..i.clone() });
        }
        None
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Marks, Run};

    fn rich(parts: &[(&str, Marks)]) -> RichText {
        RichText { text: parts.iter().map(|(t, _)| *t).collect(), runs: parts.iter().map(|(t, m)| Run { len: t.len(), marks: m.clone() }).collect() }
    }

    #[test]
    fn masking_keeps_offsets_and_blanks_what_is_no_prose() {
        let s = "See https://example.com/x and ~/notes/a.md, #todo, main.rs, @sida, `cdoe` 和中文 Teh end";
        let m = masked_str(s);
        assert_eq!(m.len(), s.len());
        for gone in ["https", "example", "notes", "a.md", "todo", "main", "sida", "cdoe", "中文"] { assert!(!m.contains(gone), "{gone} in {m:?}") }
        for kept in ["See", "and", "Teh", "end"] { assert_eq!(&m[s.find(kept).unwrap()..][..kept.len()], kept) }
    }

    #[test]
    fn masking_blanks_code_links_and_objects_of_rich_text() {
        let code = Marks { code: true, ..Default::default() };
        let link = Marks { link: Some("https://x".into()), ..Default::default() };
        let t = rich(&[("Plain wrod ", Marks::default()), ("fn_mian", code), (" ", Marks::default()), ("lnik", link), (" tail", Marks::default())]);
        let m = masked(&t);
        assert_eq!(m.len(), t.text.len());
        assert!(m.contains("wrod") && m.contains("tail"));
        assert!(!m.contains("mian") && !m.contains("lnik"));
    }

    #[test]
    fn mixed_chinese_and_english_checks_only_the_english() {
        let s = "今天写了一个 prototpye，明天继续。";
        let m = masked_str(s);
        assert_eq!(m.trim(), "prototpye");
        assert!(!has_words(&masked_str("全是中文，没有英文。")));
    }

    #[test]
    fn acronyms_numbers_and_identifiers_are_never_flagged() {
        for w in ["NASA", "HTTP", "h264", "x", "snake_case", "camelCase", "iPhone", "GitHub"] { assert!(!worth_flagging(w), "{w}") }
        for w in ["teh", "Recieve", "wrod"] { assert!(worth_flagging(w), "{w}") }
    }

    #[test]
    fn taught_words_match_as_macos_learned_words_do() {
        let mut d = Words::parse("quiet\nGitHub\n\n# comment\n");
        assert!(d.knows("quiet") && d.knows("Quiet") && d.knows("QUIET"));
        assert!(d.knows("GitHub") && d.knows("GITHUB") && !d.knows("github"));
        assert!(d.add("don’t") && d.knows("don't") && !d.add("don't"));
        assert!(!d.add("two words") && !d.add("  "));
        assert!(d.remove("quiet") && !d.knows("Quiet"));
        assert_eq!(Words::parse(&d.to_text()), d);
    }

    #[test]
    fn detects_languages_by_script_and_small_words() {
        assert_eq!(detect("The quick brown fox jumps over the lazy dog and it is fine"), Some("en"));
        assert_eq!(detect("Le chat est sur la table et nous sommes dans le jardin"), Some("fr"));
        assert_eq!(detect("Der Hund ist nicht in dem Haus und die Katze auch nicht"), Some("de"));
        assert_eq!(detect("El perro está en la casa y los gatos son para el niño"), Some("es"));
        assert_eq!(detect("Привет, как дела у тебя сегодня"), Some("ru"));
        assert_eq!(detect("Tôi đang học tiếng Việt"), Some("vi"));
        assert_eq!(detect("Hello"), None);
        assert_eq!(detect("全是中文"), None);
    }

    #[test]
    fn picks_the_dictionary_for_a_language() {
        let av: Vec<String> = ["en_GB", "en_US", "fr", "pt_PT", "pt_BR", "de-DE"].iter().map(|s| s.to_string()).collect();
        assert_eq!(pick("en", &av, &[]), Some("en_US"));
        assert_eq!(pick("en", &av, &["en-GB".into()]), Some("en_GB"));
        assert_eq!(pick("en-GB", &av, &["en-US".into()]), Some("en_GB"));
        assert_eq!(pick("fr", &av, &[]), Some("fr"));
        assert_eq!(pick("pt", &av, &[]), Some("pt_BR"));
        assert_eq!(pick("de", &av, &[]), Some("de-DE"));
        assert_eq!(pick("it", &av, &[]), None);
    }

    fn sp(r: Range<usize>) -> Issue { Issue { range: r, kind: Kind::Spelling, detail: String::new(), guesses: vec![] } }

    #[test]
    fn issues_follow_their_words_through_an_edit() {
        let old = "teh cat sat on teh mat";
        let issues = [sp(0..3), sp(15..18)];
        // typing in the middle shifts the later word and keeps the earlier
        let new = "teh big cat sat on teh mat";
        assert_eq!(carry(old, new, &issues), vec![sp(0..3), sp(19..22)]);
        // typing onto a word's end drops that word (it changed)
        let new = "tehx cat sat on teh mat";
        assert_eq!(carry(old, new, &issues), vec![sp(16..19)]);
        // deleting before a word moves it back
        let new = "teh cat on teh mat";
        assert_eq!(carry(old, new, &issues), vec![sp(0..3), sp(11..14)]);
        assert_eq!(carry(old, old, &issues), issues.to_vec());
        // multi-byte text around the edit
        let old = "中文 teh 中文 wrod";
        let issues = [sp(7..10), sp(18..22)];
        let new = "中文 teh 中文中 wrod";
        assert_eq!(carry(old, new, &issues), vec![sp(7..10), sp(21..25)]);
    }
}
