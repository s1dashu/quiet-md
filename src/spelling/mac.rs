//! macOS: NSSpellChecker, the checker TextEdit, Notes and Pages use: the
//! system's dictionaries, its 自动 language detection (System Settings ›
//! Keyboard › Text Input › Spelling) and its grammar check.

use super::{Backend, Issue, Kind, utf16_map, utf16_to_byte};
use objc::runtime::Object;
use objc::{class, msg_send, sel, sel_impl};
use std::ops::Range;

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRange { location: usize, length: usize }
unsafe impl objc::Encode for NSRange {
    fn encode() -> objc::Encoding { unsafe { objc::Encoding::from_str("{_NSRange=QQ}") } }
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSGrammarRange: *mut Object;
    static NSGrammarUserDescription: *mut Object;
    static NSGrammarCorrections: *mut Object;
}
#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    static NSTextCheckingOrthographyKey: *mut Object;
}

/// NSTextCheckingTypeSpelling, NSTextCheckingTypeGrammar.
const SPELLING: u64 = 1 << 1;
const GRAMMAR: u64 = 1 << 2;

pub struct Mac {
    /// Our document tag: what the system's ignore list is kept under.
    tag: isize,
}

unsafe impl Send for Mac {}
unsafe impl Sync for Mac {}

fn checker() -> *mut Object { unsafe { msg_send![class!(NSSpellChecker), sharedSpellChecker] } }

fn ns(s: &str) -> *mut Object { unsafe { crate::printing::native::ns_string(s) } }

fn rust(s: *mut Object) -> String {
    if s.is_null() { return String::new() }
    unsafe {
        let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
        if p.is_null() { String::new() } else { std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}

fn strings(a: *mut Object) -> Vec<String> {
    if a.is_null() { return vec![] }
    unsafe {
        let n: usize = msg_send![a, count];
        (0..n).map(|i| { let s: *mut Object = msg_send![a, objectAtIndex: i]; rust(s) }).filter(|s| !s.is_empty()).collect()
    }
}

/// Runs `f` in an autorelease pool (the calls come from background threads).
fn pooled<T>(f: impl FnOnce() -> T) -> T {
    unsafe {
        let pool: *mut Object = msg_send![class!(NSAutoreleasePool), new];
        let out = f();
        let _: () = msg_send![pool, drain];
        out
    }
}

impl Mac {
    pub fn new() -> Option<Self> {
        pooled(|| {
            if checker().is_null() { return None }
            let tag: isize = unsafe { msg_send![class!(NSSpellChecker), uniqueSpellDocumentTag] };
            Some(Mac { tag })
        })
    }
}

impl Backend for Mac {
    fn languages(&self) -> Vec<String> { pooled(|| strings(unsafe { msg_send![checker(), availableLanguages] })) }

    fn grammar(&self) -> bool { true }

    fn detects(&self) -> bool { true }

    fn check(&self, masked: &str, lang: Option<&str>, grammar: bool) -> Vec<Issue> {
        pooled(|| unsafe {
            let map = utf16_map(masked);
            let whole = NSRange { location: 0, length: map.len() - 1 };
            let s = ns(masked);
            let opts: *mut Object = match lang {
                Some(l) => {
                    let orth: *mut Object = msg_send![class!(NSOrthography), defaultOrthographyForLanguage: ns(l)];
                    if orth.is_null() { std::ptr::null_mut() } else { msg_send![class!(NSDictionary), dictionaryWithObject: orth forKey: NSTextCheckingOrthographyKey] }
                }
                None => std::ptr::null_mut(),
            };
            let none: *mut *mut Object = std::ptr::null_mut();
            let count: *mut isize = std::ptr::null_mut();
            let mut orth: *mut Object = std::ptr::null_mut();
            let mut results: *mut Object = msg_send![checker(), checkString: s range: whole types: SPELLING | if grammar && !opts.is_null() { GRAMMAR } else { 0 } options: opts inSpellDocumentWithTag: self.tag orthography: &mut orth wordCount: count];
            // Grammar is only checked in a known language, and alongside spelling: when automatic,
            // again in the language this pass saw (as its default orthography; the detected one
            // itself checks no grammar).
            if grammar && opts.is_null() && !orth.is_null() {
                let lang: *mut Object = msg_send![orth, dominantLanguage];
                let o: *mut Object = if lang.is_null() { std::ptr::null_mut() } else { msg_send![class!(NSOrthography), defaultOrthographyForLanguage: lang] };
                if !o.is_null() {
                    let opts: *mut Object = msg_send![class!(NSDictionary), dictionaryWithObject: o forKey: NSTextCheckingOrthographyKey];
                    let both: *mut Object = msg_send![checker(), checkString: s range: whole types: SPELLING | GRAMMAR options: opts inSpellDocumentWithTag: self.tag orthography: none wordCount: count];
                    if !both.is_null() { results = both }
                }
            }
            if results.is_null() { return vec![] }
            let n: usize = msg_send![results, count];
            let mut out = vec![];
            for i in 0..n {
                let r: *mut Object = msg_send![results, objectAtIndex: i];
                let ty: u64 = msg_send![r, resultType];
                let range: NSRange = msg_send![r, range];
                let bytes = |a: usize, len: usize| utf16_to_byte(&map, a)..utf16_to_byte(&map, a + len);
                if ty == SPELLING {
                    out.push(Issue { range: bytes(range.location, range.length), kind: Kind::Spelling, detail: String::new(), guesses: vec![] });
                } else if ty == GRAMMAR {
                    // each detail: its range (from the result's start), what is wrong, corrections
                    let details: *mut Object = msg_send![r, grammarDetails];
                    let dn: usize = if details.is_null() { 0 } else { msg_send![details, count] };
                    for d in 0..dn {
                        let det: *mut Object = msg_send![details, objectAtIndex: d];
                        let v: *mut Object = msg_send![det, objectForKey: NSGrammarRange];
                        if v.is_null() { continue }
                        let dr: NSRange = msg_send![v, rangeValue];
                        let detail = rust(msg_send![det, objectForKey: NSGrammarUserDescription]);
                        let guesses = strings(msg_send![det, objectForKey: NSGrammarCorrections]);
                        let a = range.location + dr.location;
                        out.push(Issue { range: bytes(a, dr.length), kind: Kind::Grammar, detail, guesses });
                    }
                }
            }
            out
        })
    }

    fn guesses(&self, text: &str, range: Range<usize>, lang: Option<&str>) -> Vec<String> {
        pooled(|| unsafe {
            let a = text[..range.start].encode_utf16().count();
            let len = text[range.clone()].encode_utf16().count();
            let l: *mut Object = lang.map_or(std::ptr::null_mut(), ns);
            let g: *mut Object = msg_send![checker(), guessesForWordRange: NSRange { location: a, length: len } inString: ns(text) language: l inSpellDocumentWithTag: self.tag];
            strings(g)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fdl_core::proofing::masked_str;

    fn flagged(b: &Mac, s: &str, grammar: bool) -> Vec<(String, Kind, String, Vec<String>)> {
        let m = masked_str(s);
        b.check(&m, None, grammar).into_iter().map(|i| (s[i.range].to_string(), i.kind, i.detail, i.guesses)).collect()
    }

    #[test]
    fn the_system_checker_flags_misspellings_and_offers_guesses() {
        let Some(b) = Mac::new() else { return };
        // from a background thread, as the editor calls it
        std::thread::spawn(move || {
            assert!(b.languages().iter().any(|l| l.starts_with("en")));
            let f = flagged(&b, "Teh quick brwn fox 今天很好 jumps", false);
            let words: Vec<&str> = f.iter().map(|x| x.0.as_str()).collect();
            assert!(words.contains(&"Teh") && words.contains(&"brwn"), "{f:?}");
            assert!(!words.iter().any(|w| w.contains('今')));
            let s = "中文 recieve";
            let r = s.find("recieve").unwrap();
            let g = b.guesses(s, r..r + 7, None);
            assert!(g.iter().any(|g| g == "receive"), "{g:?}");
            // grammar, with the language left to the system
            let gr = flagged(&b, "I has a apple. 我有一个苹果。", true);
            assert!(gr.iter().any(|(w, k, d, g)| w == "has" && *k == Kind::Grammar && !d.is_empty() && g.contains(&"have".to_string())), "{gr:?}");
        }).join().unwrap();
    }
}
