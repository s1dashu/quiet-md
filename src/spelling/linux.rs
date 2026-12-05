//! Linux: Enchant (what GNOME and KDE apps check with; it picks Hunspell,
//! Nuspell, Aspell… per language), else Hunspell itself with the system's
//! dictionaries. Both are loaded when first needed, so a system with neither
//! still runs: Settings then says what to install.

use super::{Backend, Issue, Kind};
use libloading::{Library, Symbol};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ops::Range;
use std::sync::Mutex;
use unicode_segmentation::UnicodeSegmentation;

pub fn new() -> Option<Box<dyn Backend>> {
    if let Some(e) = Enchant::load() { return Some(Box::new(e)) }
    Hunspell::load().map(|h| Box::new(h) as Box<dyn Backend>)
}

fn open(names: &[&str]) -> Option<Library> { names.iter().find_map(|n| unsafe { Library::new(n) }.ok()) }

/// The words of `masked` to look up: runs of letters (apostrophes and inner
/// hyphens kept), by Unicode word boundaries.
fn words(masked: &str) -> impl Iterator<Item = (usize, &str)> {
    masked.split_word_bound_indices().filter(|(_, w)| w.chars().any(char::is_alphabetic)).map(|(i, w)| {
        let t = w.trim_start_matches(['\'', '’']);
        let i = i + (w.len() - t.len());
        (i, t.trim_end_matches(['\'', '’']))
    })
}

/// Checks each word of `masked` with `known` (answers cached by word).
fn check_words(masked: &str, cache: &mut HashMap<String, bool>, mut known: impl FnMut(&str) -> bool) -> Vec<Issue> {
    if cache.len() > 50_000 { cache.clear() }
    words(masked).filter(|(_, w)| !*cache.entry(w.to_string()).or_insert_with(|| known(w)))
        .map(|(i, w)| Issue { range: i..i + w.len(), kind: Kind::Spelling, detail: String::new(), guesses: vec![] })
        .collect()
}

fn strings(list: *mut *mut c_char, n: usize) -> Vec<String> {
    if list.is_null() { return vec![] }
    (0..n).filter_map(|i| { let p = unsafe { *list.add(i) }; (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()) }).collect()
}

// ---- Enchant

struct Enchant {
    lib: Library,
    broker: *mut c_void,
    langs: Vec<String>,
    /// Dictionaries asked for, by language (null: none).
    dicts: Mutex<HashMap<String, usize>>,
    cache: Mutex<HashMap<String, HashMap<String, bool>>>,
}

// One thread at a time (`spelling::LOCK`).
unsafe impl Send for Enchant {}
unsafe impl Sync for Enchant {}

type ListCb = unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, *const c_char, *mut c_void);

unsafe extern "C" fn collect(tag: *const c_char, _: *const c_char, _: *const c_char, _: *const c_char, out: *mut c_void) {
    if tag.is_null() || out.is_null() { return }
    let v = unsafe { &mut *(out as *mut Vec<String>) };
    v.push(unsafe { CStr::from_ptr(tag) }.to_string_lossy().into_owned());
}

impl Enchant {
    fn load() -> Option<Self> {
        let lib = open(&["libenchant-2.so.2", "libenchant-2.so", "libenchant.so.1", "libenchant.so"])?;
        unsafe {
            let init: Symbol<unsafe extern "C" fn() -> *mut c_void> = lib.get(b"enchant_broker_init\0").ok()?;
            let broker = init();
            if broker.is_null() { return None }
            let list: Symbol<unsafe extern "C" fn(*mut c_void, ListCb, *mut c_void)> = lib.get(b"enchant_broker_list_dicts\0").ok()?;
            let mut langs: Vec<String> = vec![];
            list(broker, collect, &mut langs as *mut Vec<String> as *mut c_void);
            langs.sort();
            langs.dedup();
            if langs.is_empty() { return None }
            Some(Enchant { lib, broker, langs, dicts: Mutex::new(HashMap::new()), cache: Mutex::new(HashMap::new()) })
        }
    }

    fn dict(&self, lang: Option<&str>) -> Option<(*mut c_void, String)> {
        let lang = lang.map(str::to_string).or_else(|| self.langs.first().cloned())?;
        let mut dicts = self.dicts.lock().unwrap_or_else(|e| e.into_inner());
        let d = *dicts.entry(lang.clone()).or_insert_with(|| unsafe {
            let Ok(req) = self.lib.get::<unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void>(b"enchant_broker_request_dict\0") else { return 0 };
            let Ok(tag) = CString::new(lang.as_str()) else { return 0 };
            req(self.broker, tag.as_ptr()) as usize
        });
        (d != 0).then_some((d as *mut c_void, lang))
    }
}

impl Backend for Enchant {
    fn languages(&self) -> Vec<String> { self.langs.clone() }

    fn check(&self, masked: &str, lang: Option<&str>, _grammar: bool) -> Vec<Issue> {
        let Some((d, lang)) = self.dict(lang) else { return vec![] };
        let Ok(check) = (unsafe { self.lib.get::<unsafe extern "C" fn(*mut c_void, *const c_char, isize) -> c_int>(b"enchant_dict_check\0") }) else { return vec![] };
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        check_words(masked, cache.entry(lang).or_default(), |w| unsafe { check(d, w.as_ptr() as *const c_char, w.len() as isize) == 0 })
    }

    fn guesses(&self, text: &str, range: Range<usize>, lang: Option<&str>) -> Vec<String> {
        let Some((d, _)) = self.dict(lang) else { return vec![] };
        let w = &text[range];
        unsafe {
            let (Ok(suggest), Ok(free)) = (
                self.lib.get::<unsafe extern "C" fn(*mut c_void, *const c_char, isize, *mut usize) -> *mut *mut c_char>(b"enchant_dict_suggest\0"),
                self.lib.get::<unsafe extern "C" fn(*mut c_void, *mut *mut c_char)>(b"enchant_dict_free_string_list\0"),
            ) else { return vec![] };
            let mut n = 0usize;
            let list = suggest(d, w.as_ptr() as *const c_char, w.len() as isize, &mut n);
            let out = strings(list, n);
            if !list.is_null() { free(d, list) }
            out
        }
    }
}

// ---- Hunspell

struct Hunspell {
    lib: Library,
    /// Dictionary files by language (`en_US` → its .aff and .dic).
    files: HashMap<String, (String, String)>,
    handles: Mutex<HashMap<String, usize>>,
    cache: Mutex<HashMap<String, HashMap<String, bool>>>,
}

unsafe impl Send for Hunspell {}
unsafe impl Sync for Hunspell {}

impl Hunspell {
    fn load() -> Option<Self> {
        let lib = open(&["libhunspell-1.7.so.0", "libhunspell-1.7.so", "libhunspell-1.6.so.0", "libhunspell.so"])?;
        let mut dirs = vec!["/usr/share/hunspell".to_string(), "/usr/share/myspell".into(), "/usr/share/myspell/dicts".into(), "/usr/local/share/hunspell".into()];
        if let Some(h) = dirs::data_dir() { dirs.insert(0, h.join("hunspell").to_string_lossy().into_owned()) }
        let mut files = HashMap::new();
        for d in dirs {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "dic") && let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().into_owned()) {
                    let aff = p.with_extension("aff");
                    // hyphenation patterns (hyph_*) share the extension
                    if aff.exists() && !stem.starts_with("hyph_") { files.entry(stem).or_insert((aff.to_string_lossy().into_owned(), p.to_string_lossy().into_owned())); }
                }
            }
        }
        if files.is_empty() { return None }
        Some(Hunspell { lib, files, handles: Mutex::new(HashMap::new()), cache: Mutex::new(HashMap::new()) })
    }

    /// The checker for `lang` (UTF-8 dictionaries only: words go to it as they are).
    fn handle(&self, lang: Option<&str>) -> Option<(*mut c_void, String)> {
        let lang = lang.map(str::to_string).or_else(|| { let mut v: Vec<&String> = self.files.keys().collect(); v.sort(); v.first().map(|s| s.to_string()) })?;
        let (aff, dic) = self.files.get(&lang)?.clone();
        let mut hs = self.handles.lock().unwrap_or_else(|e| e.into_inner());
        let h = *hs.entry(lang.clone()).or_insert_with(|| unsafe {
            let (Ok(create), Ok(enc)) = (
                self.lib.get::<unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_void>(b"Hunspell_create\0"),
                self.lib.get::<unsafe extern "C" fn(*mut c_void) -> *const c_char>(b"Hunspell_get_dic_encoding\0"),
            ) else { return 0 };
            let (Ok(a), Ok(d)) = (CString::new(aff), CString::new(dic)) else { return 0 };
            let h = create(a.as_ptr(), d.as_ptr());
            if h.is_null() { return 0 }
            let e = enc(h);
            let utf8 = !e.is_null() && CStr::from_ptr(e).to_string_lossy().to_ascii_uppercase().replace('-', "") == "UTF8";
            if utf8 { h as usize } else { 0 }
        });
        (h != 0).then_some((h as *mut c_void, lang))
    }
}

impl Backend for Hunspell {
    fn languages(&self) -> Vec<String> { let mut v: Vec<String> = self.files.keys().cloned().collect(); v.sort(); v }

    fn check(&self, masked: &str, lang: Option<&str>, _grammar: bool) -> Vec<Issue> {
        let Some((h, lang)) = self.handle(lang) else { return vec![] };
        let Ok(spell) = (unsafe { self.lib.get::<unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int>(b"Hunspell_spell\0") }) else { return vec![] };
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        check_words(masked, cache.entry(lang).or_default(), |w| CString::new(w).is_ok_and(|c| unsafe { spell(h, c.as_ptr()) } != 0))
    }

    fn guesses(&self, text: &str, range: Range<usize>, lang: Option<&str>) -> Vec<String> {
        let Some((h, _)) = self.handle(lang) else { return vec![] };
        let Ok(w) = CString::new(&text[range]) else { return vec![] };
        unsafe {
            let (Ok(suggest), Ok(free)) = (
                self.lib.get::<unsafe extern "C" fn(*mut c_void, *mut *mut *mut c_char, *const c_char) -> c_int>(b"Hunspell_suggest\0"),
                self.lib.get::<unsafe extern "C" fn(*mut c_void, *mut *mut *mut c_char, c_int)>(b"Hunspell_free_list\0"),
            ) else { return vec![] };
            let mut list: *mut *mut c_char = std::ptr::null_mut();
            let n = suggest(h, &mut list, w.as_ptr());
            let out = strings(list, n.max(0) as usize);
            if !list.is_null() { free(h, &mut list, n) }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn words_are_split_at_unicode_boundaries() {
        let w: Vec<(usize, &str)> = words("  don't 'quoted' half-way x2 ").collect();
        assert_eq!(w.iter().map(|x| x.1).collect::<Vec<_>>(), vec!["don't", "quoted", "half", "way", "x2"]);
        assert_eq!(w[1].0, 9);
    }
}
