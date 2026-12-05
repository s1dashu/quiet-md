//! Windows: ISpellChecker (Windows 8 and later), the service Edge and the
//! system's own text boxes use, with the languages installed under Settings ›
//! Time & language. Its objects live on a thread of their own in the
//! multithreaded apartment; checks are handed to it and waited for.

use super::{Backend, Issue, Kind, utf16_map, utf16_to_byte};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Globalization::{CORRECTIVE_ACTION_DELETE, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IEnumString};
use windows::core::{HSTRING, PWSTR};

enum Req {
    Check(String, Option<String>, Sender<Vec<Issue>>),
    Guess(String, Option<String>, Sender<Vec<String>>),
}

pub struct Win {
    tx: Mutex<Sender<Req>>,
    langs: Vec<String>,
}

impl Win {
    pub fn new() -> Option<Self> {
        let (tx, rx) = channel::<Req>();
        let (ready, langs) = channel::<Option<Vec<String>>>();
        std::thread::Builder::new().name("spelling".into()).spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let Ok(factory) = (unsafe { CoCreateInstance::<_, ISpellCheckerFactory>(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }) else { let _ = ready.send(None); return };
            let langs = unsafe { factory.SupportedLanguages() }.map(|e| strings(&e)).unwrap_or_default();
            if langs.is_empty() { let _ = ready.send(None); return }
            let _ = ready.send(Some(langs.clone()));
            let mut checkers: HashMap<String, ISpellChecker> = HashMap::new();
            let mut checker = |lang: Option<String>| -> Option<ISpellChecker> {
                let lang = lang.or_else(|| langs.first().cloned())?;
                if let Some(c) = checkers.get(&lang) { return Some(c.clone()) }
                let c = unsafe { factory.CreateSpellChecker(&HSTRING::from(lang.as_str())) }.ok()?;
                checkers.insert(lang, c.clone());
                Some(c)
            };
            for req in rx {
                match req {
                    Req::Check(text, lang, reply) => { let _ = reply.send(checker(lang).map(|c| check(&c, &text)).unwrap_or_default()); }
                    Req::Guess(word, lang, reply) => {
                        let out = checker(lang).and_then(|c| unsafe { c.Suggest(&HSTRING::from(word.as_str())) }.ok()).map(|e| strings(&e)).unwrap_or_default();
                        let _ = reply.send(out);
                    }
                }
            }
        }).ok()?;
        let langs = langs.recv().ok()??;
        Some(Win { tx: Mutex::new(tx), langs })
    }

    fn ask<T: Default>(&self, req: impl FnOnce(Sender<T>) -> Req) -> T {
        let (tx, rx) = channel();
        if self.tx.lock().unwrap_or_else(|e| e.into_inner()).send(req(tx)).is_err() { return T::default() }
        rx.recv().unwrap_or_default()
    }
}

/// Every string of `e` (CoTaskMem strings, freed here).
fn strings(e: &IEnumString) -> Vec<String> {
    let mut out = vec![];
    loop {
        let mut one = [PWSTR::null()];
        let mut n = 0u32;
        let hr = unsafe { e.Next(&mut one, Some(&mut n)) };
        if hr != S_OK || n == 0 || one[0].is_null() { break }
        if let Ok(s) = unsafe { one[0].to_string() } { out.push(s) }
        unsafe { CoTaskMemFree(Some(one[0].0 as *const _)) };
    }
    out
}

fn check(c: &ISpellChecker, text: &str) -> Vec<Issue> {
    let map = utf16_map(text);
    let Ok(errors) = (unsafe { c.Check(&HSTRING::from(text)) }) else { return vec![] };
    let mut out = vec![];
    loop {
        let mut e = None;
        if unsafe { errors.Next(&mut e) } != S_OK { break }
        let Some(e) = e else { break };
        let (Ok(start), Ok(len)) = (unsafe { e.StartIndex() }, unsafe { e.Length() }) else { continue };
        // a repeated word ("the the") asks to be deleted: no misspelling
        if unsafe { e.CorrectiveAction() }.is_ok_and(|a| a == CORRECTIVE_ACTION_DELETE) { continue }
        let (a, z) = (utf16_to_byte(&map, start as usize), utf16_to_byte(&map, (start + len) as usize));
        if a < z { out.push(Issue { range: a..z, kind: Kind::Spelling, detail: String::new(), guesses: vec![] }) }
    }
    out
}

impl Backend for Win {
    fn languages(&self) -> Vec<String> { self.langs.clone() }

    fn check(&self, masked: &str, lang: Option<&str>, _grammar: bool) -> Vec<Issue> {
        let (t, l) = (masked.to_string(), lang.map(str::to_string));
        self.ask(|tx| Req::Check(t, l, tx))
    }

    fn guesses(&self, text: &str, range: Range<usize>, lang: Option<&str>) -> Vec<String> {
        let (w, l) = (text[range].to_string(), lang.map(str::to_string));
        self.ask(|tx| Req::Guess(w, l, tx))
    }
}
