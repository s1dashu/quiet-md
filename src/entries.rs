//! `Workspace.entries`: every page and folder the window shows. Read as a
//! slice; changed only through `set`, `edit` and `take`, each of which gives
//! it a new `generation`. The sidebar's rows and the folder page's cards are rebuilt when `generation`
//! moves, instead of hashing every entry each frame to find out.
//!
//! The list is shared: windows on the same library hold one copy (`SharedStore::rows`), and a
//! window's own change copies it first (`edit`). 15,000 entries are about 14 MB.
use crate::store::Entry;
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

/// One counter for every list, so a list replaced whole never comes back to a
/// number a cache has seen.
static GEN: AtomicU64 = AtomicU64::new(1);
fn next() -> u64 { GEN.fetch_add(1, Ordering::Relaxed) }

pub struct Entries { list: Arc<Vec<Entry>>, generation: u64 }

impl Default for Entries { fn default() -> Self { Entries { list: Arc::default(), generation: next() } } }

impl From<Vec<Entry>> for Entries { fn from(list: Vec<Entry>) -> Self { Entries { list: Arc::new(list), generation: next() } } }
impl From<Arc<Vec<Entry>>> for Entries { fn from(list: Arc<Vec<Entry>>) -> Self { Entries { list, generation: next() } } }

impl Entries {
    /// Moves with every change: equal means the same entries.
    pub fn generation(&self) -> u64 { self.generation }
    /// The list replaced is freed off the main thread: 15,000 entries take milliseconds.
    pub fn set(&mut self, list: impl Into<Arc<Vec<Entry>>>) { fdl_core::drop_later::drop_later(std::mem::replace(&mut self.list, list.into())); self.generation = next(); }
    /// To change them in place, copied first while another window shares them; counts as a
    /// change whether or not one is made.
    pub fn edit(&mut self) -> &mut Vec<Entry> {
        self.generation = next();
        if Arc::get_mut(&mut self.list).is_none() { let mine = Arc::new((*self.list).clone()); fdl_core::drop_later::drop_later(std::mem::replace(&mut self.list, mine)); }
        Arc::get_mut(&mut self.list).expect("just made our own")
    }
    pub fn take(&mut self) -> Vec<Entry> { self.generation = next(); Arc::try_unwrap(std::mem::take(&mut self.list)).unwrap_or_else(|l| (*l).clone()) }
    /// The list itself, for another window to hold too.
    pub fn shared(&self) -> Arc<Vec<Entry>> { self.list.clone() }
}

impl crate::app::Workspace {
    /// A change the library made to a row (a visit, `touch`): made once, and every other window
    /// holding the same list takes the new one, so they keep sharing it instead of each window
    /// copying the whole list for one row. Theirs after this update (one may be updating now).
    pub(crate) fn edit_rows_everywhere(&mut self, cx: &mut gpui::Context<Self>, f: impl FnOnce(&mut Vec<Entry>)) {
        let old = self.entries.shared();
        // (this window's and `old`: no other window holds it)
        if Arc::strong_count(&old) <= 2 { drop(old); return f(self.entries.edit()) }
        f(self.entries.edit());
        share_rows(cx, old, self.entries.shared());
    }
}

/// Every window takes `rows` (the library listed again), after this update, unless it holds them already.
pub(crate) fn share_with_all(cx: &mut gpui::App, rows: Arc<Vec<Entry>>) {
    cx.defer(move |cx| for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
        let _ = handle.update(cx, |ws, _, cx| if !Arc::ptr_eq(&ws.entries.shared(), &rows) { ws.entries.set(rows.clone()); ws.sort(); cx.notify(); });
    });
}

/// Every window holding `old` takes `rows` instead, after this update: windows on the same
/// library then hold one list (`edit_rows_everywhere`, a window opened, `loading::begin`).
pub(crate) fn share_rows(cx: &mut gpui::App, old: Arc<Vec<Entry>>, rows: Arc<Vec<Entry>>) {
    cx.defer(move |cx| {
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::app::Workspace>()) {
            let _ = handle.update(cx, |ws, _, cx| if Arc::ptr_eq(&ws.entries.shared(), &old) { ws.entries.set(rows.clone()); ws.sort(); cx.notify(); });
        }
    });
}

/// The order of the window's rows: most recently modified first (`Workspace::sort`, `SharedStore::rows`).
pub fn newest_first(a: &Entry, b: &Entry) -> std::cmp::Ordering { b.meta.modified.cmp(&a.meta.modified).then_with(|| a.id.cmp(&b.id)) }

impl std::ops::Deref for Entries {
    type Target = [Entry];
    fn deref(&self) -> &[Entry] { &self.list }
}

impl<'a> IntoIterator for &'a Entries {
    type Item = &'a Entry;
    type IntoIter = std::slice::Iter<'a, Entry>;
    fn into_iter(self) -> Self::IntoIter { self.list.iter() }
}

thread_local! {
    /// Each page's folder path (`folder_path`), worked out once per `generation`.
    static TRAILS: std::cell::RefCell<(u64, std::collections::HashMap<String, Vec<String>>)> = Default::default();
}

impl Entries {
    /// The folders `id` sits in, top level first ("工作 › 招商" for a page in 招商): what the @ panel and
    /// the search's rows show under a title. A folder's 正文 is the folder's row, so the folder is not on its path.
    /// With one top-level folder its name is left off every path: it tells nothing apart.
    pub fn folder_path(&self, id: &str) -> Vec<String> {
        TRAILS.with(|t| {
            let mut t = t.borrow_mut();
            if t.0 != self.generation {
                let by: std::collections::HashMap<&str, &Entry> = self.list.iter().map(|e| (e.id.as_str(), e)).collect();
                let mut all = std::collections::HashMap::with_capacity(self.list.len());
                for e in self.list.iter() {
                    let mut up: Vec<&Entry> = vec![];
                    let mut cur = e;
                    while let Some(p) = cur.meta.parent.as_deref().and_then(|p| by.get(p)) {
                        if p.id == e.id || up.iter().any(|u| u.id == p.id) { break }
                        up.push(p);
                        cur = p;
                    }
                    if up.first().is_some_and(|f| f.note.as_deref() == Some(e.id.as_str())) { up.remove(0); }
                    all.insert(e.id.clone(), up.iter().rev().map(|f| crate::settings::display_title(&f.title).to_string()).collect());
                }
                let tops = all.values().filter_map(|p: &Vec<String>| p.first()).collect::<std::collections::HashSet<_>>().len();
                if tops == 1 { for p in all.values_mut() { if !p.is_empty() { p.remove(0); } } }
                *t = (self.generation, all);
            }
            t.1.get(id).cloned().unwrap_or_default()
        })
    }
}

/// A folder path as one line, "工作 › 招商"; a long one keeps its first and last folders and gives
/// way in the middle ("Quiet.md › … › 二期 › 项目"), as much of its end as fits in about 30 Latin letters
/// (a CJK character counts two).
pub fn path_line(parts: &[String]) -> String {
    const ROOM: usize = 30;
    let w = |s: &str| s.chars().map(|c| if (c as u32) >= 0x2E80 { 2 } else { 1 }).sum::<usize>();
    let full = parts.join(" › ");
    if parts.len() <= 2 || w(&full) <= ROOM { return full }
    let (first, last) = (&parts[0], &parts[parts.len() - 1]);
    let mut tail = vec![last.as_str()];
    let mut used = w(first) + w(last) + 6;
    for p in parts[1..parts.len() - 1].iter().rev() {
        if used + w(p) + 3 > ROOM { break }
        used += w(p) + 3;
        tail.insert(0, p);
    }
    if tail.len() == parts.len() - 1 { return full }
    format!("{first} › … › {}", tail.join(" › "))
}


#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> Entry { Entry { id: id.into(), meta: Default::default(), title: String::new(), icon: None, body: "".into(), props: None, reminders: vec![], links: vec![], note: None, top: String::new(), tags: vec![], aliases: vec![] } }

    #[test]
    fn every_change_moves_the_generation() {
        let mut e = Entries::default();
        let mut seen = vec![e.generation()];
        let mut moved = |e: &Entries| { assert!(!seen.contains(&e.generation()), "a generation came back"); seen.push(e.generation()); };
        e.set(vec![entry("a"), entry("b")]); moved(&e);
        e.edit().push(entry("c")); moved(&e);
        e.edit()[0].title = "A".into(); moved(&e);
        e.edit().retain(|x| x.id != "b"); moved(&e);
        let all = e.take(); moved(&e);
        assert_eq!(all.len(), 2);
        // A list made anew does not repeat an old number either.
        let f = Entries::default(); moved(&f);
        // Shared with another window, a change copies: the other keeps its list.
        let mut e: Entries = vec![entry("a")].into();
        let other = e.shared();
        e.edit()[0].title = "A".into(); moved(&e);
        assert_eq!((other[0].title.as_str(), e[0].title.as_str()), ("", "A"));
        // Reading changes nothing.
        let g = e.generation();
        let _ = (e.len(), e.iter().count(), e.first());
        assert_eq!(e.generation(), g);
    }

    /// Two windows on the same rows (`SharedStore::rows`): one deleting, sorting or adding
    /// leaves the other's list as it was.
    #[test]
    fn windows_sharing_rows_change_their_own() {
        let rows = std::sync::Arc::new(vec![entry("a"), entry("b"), entry("c")]);
        let ids = |e: &Entries| e.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        let (mut one, two): (Entries, Entries) = (rows.clone().into(), rows.clone().into());
        one.edit().retain(|x| x.id != "b");
        one.edit().sort_by(|a, b| b.id.cmp(&a.id));
        one.edit().push(entry("d"));
        assert_eq!(ids(&one), ["c", "a", "d"]);
        assert_eq!(ids(&two), ["a", "b", "c"]);
        assert_eq!(rows.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        // Taken whole, the other window's list stays too.
        let mut three: Entries = rows.clone().into();
        assert_eq!(three.take().len(), 3);
        assert_eq!(ids(&two), ["a", "b", "c"]);
    }

    #[test]
    fn a_long_path_gives_way_in_the_middle() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::path_line(&p(&[])), "");
        assert_eq!(super::path_line(&p(&["工作"])), "工作");
        assert_eq!(super::path_line(&p(&["工作", "招商"])), "工作 › 招商");
        assert_eq!(super::path_line(&p(&["工作", "招商", "二期"])), "工作 › 招商 › 二期");
        assert_eq!(super::path_line(&p(&["工作", "二〇二六年项目资料", "合作方往来", "招商"])), "工作 › … › 合作方往来 › 招商");
        assert_eq!(super::path_line(&p(&["Work", "a much longer folder name here", "Q4", "Leads"])), "Work › … › Q4 › Leads");
    }
}
