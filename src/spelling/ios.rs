//! iOS: UITextChecker, the checker the system's text views use, with the
//! keyboards' languages (Settings › General › Keyboard). It checks words one
//! language at a time and has no grammar, so the paragraph's language is ours
//! to tell (`spelling::language_for`).

use super::{Backend, Issue, Kind, utf16_map, utf16_to_byte};
use objc2::encode::{Encode, Encoding};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::msg_send;
use objc2_foundation::{NSArray, NSString};
use std::ops::Range;

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRange { location: usize, length: usize }
unsafe impl Encode for NSRange {
    const ENCODING: Encoding = Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
}
/// NSNotFound.
const NOT_FOUND: usize = isize::MAX as usize;

pub struct Ios { checker: Retained<AnyObject> }

// One thread at a time (`spelling::LOCK`).
unsafe impl Send for Ios {}
unsafe impl Sync for Ios {}

fn strings(a: Option<Retained<NSArray<NSString>>>) -> Vec<String> {
    a.map(|a| a.iter().map(|s| s.to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}

impl Ios {
    pub fn new() -> Option<Self> {
        autoreleasepool(|_| {
            let cls = AnyClass::get(c"UITextChecker")?;
            let checker: Option<Retained<AnyObject>> = unsafe { msg_send![cls, new] };
            let me = Ios { checker: checker? };
            (!me.languages().is_empty()).then_some(me)
        })
    }
}

impl Backend for Ios {
    fn languages(&self) -> Vec<String> {
        let Some(cls) = AnyClass::get(c"UITextChecker") else { return vec![] };
        autoreleasepool(|_| strings(unsafe { msg_send![cls, availableLanguages] }))
    }

    fn check(&self, masked: &str, lang: Option<&str>, _grammar: bool) -> Vec<Issue> {
        let Some(lang) = lang.map(str::to_string).or_else(|| self.languages().into_iter().next()) else { return vec![] };
        autoreleasepool(|_| {
            let map = utf16_map(masked);
            let n = map.len() - 1;
            let (s, l) = (NSString::from_str(masked), NSString::from_str(&lang));
            let mut out = vec![];
            let mut at = 0usize;
            while at < n {
                let r: NSRange = unsafe { msg_send![&*self.checker, rangeOfMisspelledWordInString: &*s, range: NSRange { location: 0, length: n }, startingAt: at as isize, wrap: Bool::NO, language: &*l] };
                if r.location == NOT_FOUND || r.length == 0 || r.location < at { break }
                out.push(Issue { range: utf16_to_byte(&map, r.location)..utf16_to_byte(&map, r.location + r.length), kind: Kind::Spelling, detail: String::new(), guesses: vec![] });
                at = r.location + r.length;
            }
            out
        })
    }

    fn guesses(&self, text: &str, range: Range<usize>, lang: Option<&str>) -> Vec<String> {
        let Some(lang) = lang.map(str::to_string).or_else(|| self.languages().into_iter().next()) else { return vec![] };
        autoreleasepool(|_| {
            let r = NSRange { location: text[..range.start].encode_utf16().count(), length: text[range].encode_utf16().count() };
            let (s, l) = (NSString::from_str(text), NSString::from_str(&lang));
            strings(unsafe { msg_send![&*self.checker, guessesForWordRange: r, inString: &*s, language: &*l] })
        })
    }
}
