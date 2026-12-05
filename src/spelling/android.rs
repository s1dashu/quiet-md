//! Android: the system's spell checker service (Settings › System › Languages ›
//! Spell checker; Gboard's on most phones), in the language and with the
//! dictionary chosen there. `Spelling.kt` holds the session; a check waits on its
//! answer, which suits the background threads checks run on.

use super::{Backend, Issue, Kind, utf16_map, utf16_to_byte};
use jni::objects::{JObjectArray, JString, JValue};
use std::ops::Range;

pub struct Android;

impl Android {
    pub fn new() -> Option<Self> {
        crate::android::with_activity(|env, a| env.call_method(a, "spellAvailable", "()Z", &[])?.z()).unwrap_or(false).then_some(Android)
    }

    /// Each issue of `text`: its UTF-16 range and the service's corrections.
    fn ask(&self, text: &str) -> Vec<(Range<usize>, Vec<String>)> {
        crate::android::with_activity(|env, a| {
            let t = env.new_string(text)?;
            let arr: JObjectArray = env.call_method(a, "spellCheck", "(Ljava/lang/String;)[Ljava/lang/String;", &[JValue::Object(&t)])?.l()?.into();
            let n = env.get_array_length(&arr)?;
            let mut out = vec![];
            for i in 0..n {
                let s: JString = env.get_object_array_element(&arr, i)?.into();
                let line: String = env.get_string(&s)?.into();
                let mut f = line.split('\t');
                let (Some(Ok(at)), Some(Ok(len))) = (f.next().map(str::parse::<usize>), f.next().map(str::parse::<usize>)) else { continue };
                out.push((at..at + len, f.filter(|g| !g.is_empty()).map(str::to_string).collect()));
            }
            Ok(out)
        }).unwrap_or_default()
    }
}

impl Backend for Android {
    /// The service picks its language itself.
    fn languages(&self) -> Vec<String> { vec![] }

    fn detects(&self) -> bool { true }

    fn check(&self, masked: &str, _lang: Option<&str>, _grammar: bool) -> Vec<Issue> {
        let map = utf16_map(masked);
        let n = map.len() - 1;
        self.ask(masked).into_iter().filter(|(r, _)| r.end <= n && r.start < r.end)
            .map(|(r, guesses)| Issue { range: utf16_to_byte(&map, r.start)..utf16_to_byte(&map, r.end), kind: Kind::Spelling, detail: String::new(), guesses })
            .collect()
    }

    fn guesses(&self, text: &str, range: Range<usize>, _lang: Option<&str>) -> Vec<String> {
        self.ask(&text[range]).into_iter().next().map(|(_, g)| g).unwrap_or_default()
    }
}
