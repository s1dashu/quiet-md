//! 我的文档 as a page tree: parent links kept in the
//! index, the sidebar's expand state, 新建子页面, 移动到 (its dialog: `move_dialog`), and
//! the ancestor chain used by the header breadcrumbs.

use crate::store::Entry;
use std::collections::{HashMap, HashSet};

/// Children of every page, keyed by parent (`None`: the top level, in list
/// order); siblings oldest first. A page whose parent is gone, or that sits
/// in a parent cycle, is shown at the top level.
pub(crate) struct Tree<'a> {
    roots: Vec<&'a Entry>,
    kids: HashMap<&'a str, Vec<&'a Entry>>,
    /// Folder → its 正文 (#357), shown as the folder's own row, not among its children.
    notes: HashMap<&'a str, &'a str>,
}

impl<'a> Tree<'a> {
    pub fn new(entries: &'a [Entry]) -> Self {
        Self::with_order(entries, None)
    }

    /// 我的文档 ordered by the page list's setting (`order`), or — when it is
    /// not given — by the arrangement the user dragged into place.
    pub fn with_order(entries: &'a [Entry], order: Option<crate::page_order::Order>) -> Self {
        Self::with_overrides(entries, order, None)
    }

    /// `with_order`, with 文件夹级排序: what is under a folder that set its own sort —
    /// or under a folder inside one that did — sorts by that nearest folder's field and
    /// direction, 手动排序 global or not. The top level and folders following the global
    /// setting sort by `order` (`None`: the hand order, under which overrides are not used).
    pub fn with_overrides(entries: &'a [Entry], order: Option<crate::page_order::Order>, overrides: Option<&crate::page_order::FolderSorts>) -> Self {
        // Only folders take children. Every step over all entries is one lookup in
        // this small table, not a set of every id: the tree is rebuilt each frame
        // the sidebar draws, and a vault of 15,000 notes made that 5 ms a frame.
        let mut fids: Vec<&str> = vec![];
        let mut folder: rustc_hash::FxHashMap<&str, usize> = Default::default();
        for e in entries.iter().filter(|e| e.meta.folder.is_some()) {
            folder.entry(e.id.as_str()).or_insert_with(|| { fids.push(e.id.as_str()); fids.len() - 1 });
        }
        let parent = |e: &'a Entry| e.meta.parent.as_deref().filter(|p| *p != e.id).and_then(|p| folder.get(p).copied());
        let notes: HashMap<&str, &str> = entries.iter().filter_map(|e| Some((e.id.as_str(), e.note.as_deref()?))).collect();
        let is_note: HashSet<&str> = notes.values().copied().collect();
        // 本机文件 are not in 我的文档: the sidebar lists them on their own.
        let shown = |e: &&'a Entry| !e.meta.local() && (is_note.is_empty() || !is_note.contains(e.id.as_str()));
        let mut roots: Vec<&Entry> = vec![];
        let mut kids: Vec<Vec<&Entry>> = vec![vec![]; fids.len()];
        let mut lifted: Vec<(&Entry, usize)> = vec![];
        for e in entries.iter().filter(shown) {
            match parent(e) {
                Some(p) => { kids[p].push(e); lifted.push((e, p)); }
                None => roots.push(e),
            }
        }
        // Lift pages unreachable from the top level (cycles), in list order.
        let mut seen = vec![false; fids.len()];
        let mut stack: Vec<usize> = roots.iter().filter_map(|e| folder.get(e.id.as_str()).copied()).collect();
        while let Some(f) = stack.pop() {
            if !std::mem::replace(&mut seen[f], true) {
                stack.extend(kids[f].iter().filter_map(|e| folder.get(e.id.as_str()).copied()));
            }
        }
        roots.extend(lifted.into_iter().filter(|(_, p)| !seen[*p]).map(|(e, _)| e));
        // `Meta::place`, then the id: the list is re-read often (each time the
        // window comes back) and must come out the same every time.
        let place = |a: &Entry, b: &Entry| (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id));
        // `sort_by` hands out `&&Entry`; the comparisons take `&Entry`.
        let cmp = |a: &&Entry, b: &&Entry| match order {
            Some(o) => o.cmp(a, b),
            None => place(a, b),
        };
        // Each folder's order: its nearest folder that set one (the parent chain goes
        // through documents too, so a folder deep inside a set folder still follows it).
        let resolved: Option<Vec<Option<crate::page_order::Order>>> = order
            .filter(|_| overrides.is_some_and(|ov| !ov.is_empty()))
            .map(|base| {
                let up: HashMap<&str, &str> = entries.iter().filter_map(|e| Some((e.id.as_str(), e.meta.parent.as_deref()?))).collect();
                fids.iter().map(|id| {
                    let mut cur = Some(*id);
                    // A parent chain with a cycle ends at the cap; it is no folder's sort anyway.
                    for _ in 0..4096 {
                        let f = cur?;
                        if let Some(s) = overrides.and_then(|ov| ov.get(f)) {
                            return Some(crate::page_order::Order { field: s.field, dir: s.dir, folders_first: base.folders_first });
                        }
                        cur = up.get(f).copied().filter(|p| *p != f);
                    }
                    None
                }).collect()
            });
        roots.sort_by(cmp);
        let kids = kids.into_iter().enumerate().filter(|(f, v)| seen[*f] && !v.is_empty())
            .map(|(f, mut v)| {
                let own = resolved.as_ref().and_then(|r| r[f]);
                v.sort_by(|a, b| match own { Some(o) => o.cmp(a, b), None => cmp(a, b) });
                (fids[f], v)
            }).collect();
        Tree { roots, kids, notes }
    }

    pub fn children(&self, id: Option<&str>) -> &[&'a Entry] {
        match id {
            None => &self.roots,
            Some(id) => self.kids.get(id).map_or(&[], |v| v.as_slice()),
        }
    }

    /// The pages under document `id`: those of the folder it is the 正文 of (#357), as the sidebar lists them.
    pub fn doc_children(&self, id: &str) -> &[&'a Entry] {
        self.notes.iter().find(|(_, n)| **n == id).map_or(&[], |(f, _)| self.children(Some(f)))
    }

    /// Pre-order rows with their depth, descending into pages `open` says yes to.
    pub fn rows(&self, open: impl Fn(&str) -> bool) -> Vec<(&'a Entry, usize)> {
        let mut out = vec![];
        let mut stack: Vec<(&Entry, usize)> = self.children(None).iter().rev().map(|e| (*e, 0)).collect();
        while let Some((e, d)) = stack.pop() {
            out.push((e, d));
            if open(&e.id) {
                stack.extend(self.children(Some(&e.id)).iter().rev().map(|c| (*c, d + 1)));
            }
        }
        out
    }

    /// Of `ids`, those none of the others holds, in their order (上层优先): a folder
    /// picked with something in it is moved, copied or deleted once, as a whole.
    pub fn outermost(&self, ids: &[String]) -> Vec<String> {
        // A selection may include every expanded row. Walk each subtree only once.
        let mut inner = HashSet::new();
        let mut stack: Vec<&str> = ids.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) { continue }
            if let Some(&note) = self.notes.get(id) { inner.insert(note); stack.push(note); }
            for child in self.children(Some(id)) {
                inner.insert(child.id.as_str());
                stack.push(child.id.as_str());
            }
        }
        seen.clear();
        ids.iter().filter(|id| !inner.contains(id.as_str()) && seen.insert(id.as_str())).cloned().collect()
    }

    /// How many documents the rows `ids` hold under them (删除's 「包括其中的 M 篇文档」):
    /// each page inside, a folder with a 正文 counting as its document; not the rows themselves.
    pub fn docs_inside(&self, ids: &[String]) -> usize {
        let mut stack: Vec<&Entry> = self.outermost(ids).iter().flat_map(|id| self.children(Some(id)).iter().copied()).collect();
        let mut n = 0;
        while let Some(e) = stack.pop() {
            if e.meta.folder.is_none() || self.notes.contains_key(e.id.as_str()) { n += 1; }
            stack.extend(self.children(Some(&e.id)).iter().copied());
        }
        n
    }

    /// `id` and every page under it, folders' 正文 included.
    pub fn subtree(&self, id: &str) -> Vec<String> {
        let mut out = vec![id.to_string()];
        let mut i = 0;
        while i < out.len() {
            let mut kids: Vec<String> = self.notes.get(out[i].as_str()).map(|n| n.to_string()).into_iter().collect();
            kids.extend(self.children(Some(&out[i])).iter().map(|e| e.id.clone()));
            out.extend(kids);
            i += 1;
        }
        out
    }
}

/// What a sidebar row or a folder page's card shows of `e`: its links, reminders and body stay behind.
pub(crate) fn face(e: &Entry) -> Entry {
    Entry { id: e.id.clone(), meta: e.meta.clone(), title: e.title.clone(), icon: e.icon.clone(), body: Default::default(),
        props: None, reminders: vec![], links: vec![], note: e.note.clone(), top: e.top.clone(), tags: vec![], aliases: vec![] }
}

/// Of row `id` under the folders `above` (top level first), the row that shows it: the
/// outermost of them `open` says is folded, else `id` itself.
/// A page as its sidebar row shows it, for the reference list's 子文档 (`sidebar_drag::row_face`).
pub(crate) fn child_ref(e: &Entry) -> crate::editor::links::Child {
    use crate::editor::links::Glyph;
    let glyph = match &e.icon {
        _ if e.meta.folder.is_some() && e.note.is_none() => Glyph::Folder,
        _ if e.meta.named_by_file() => Glyph::File(crate::search::file_glyph(&e.meta)),
        Some(em) => Glyph::Emoji(em.clone()),
        None => Glyph::Doc,
    };
    crate::editor::links::Child { id: e.id.clone(), title: e.title.clone(), glyph }
}

pub(crate) fn shown_row<'s>(above: &[&'s str], id: &'s str, open: impl Fn(&str) -> bool) -> &'s str {
    above.iter().copied().find(|f| !open(f)).unwrap_or(id)
}

/// The one top-level folder of all `keys` (`None` for one not known, or none at all).
pub(crate) fn one_top(mut keys: impl Iterator<Item = Option<String>>) -> Option<String> {
    let first = keys.next()??;
    keys.all(|k| k.as_deref() == Some(first.as_str())).then_some(first)
}


#[cfg(test)]
mod tests {
    use super::Tree;

    #[test]
    fn hidden_page_marks_its_outermost_folded_folder() {
        let open = |set: &'static [&'static str]| move |f: &str| set.contains(&f);
        let above = ["top", "a", "b"];
        // every folder above open: the page's own row
        assert_eq!(super::shown_row(&above, "doc", open(&["top", "a", "b"])), "doc");
        // b folded: b's row; a folded too: a's, the outermost (b's row isn't shown)
        assert_eq!(super::shown_row(&above, "doc", open(&["top", "a"])), "b");
        assert_eq!(super::shown_row(&above, "doc", open(&["top", "b"])), "a");
        assert_eq!(super::shown_row(&above, "doc", open(&[])), "top");
        assert_eq!(super::shown_row(&[], "doc", open(&[])), "doc");
    }

    #[test]
    fn move_source_is_one_top_folder() {
        let k = |v: &[Option<&str>]| super::one_top(v.iter().map(|k| k.map(str::to_string)));
        assert_eq!(k(&[Some("a"), Some("a")]).as_deref(), Some("a"));
        // from several top-level folders, or one not known: the title names none
        assert_eq!(k(&[Some("a"), Some("b")]), None);
        assert_eq!(k(&[Some("a"), None]), None);
        assert_eq!(k(&[None]), None);
        assert_eq!(k(&[]), None);
    }

    #[test]
    fn move_title_names_the_folder_in_every_language() {
        use crate::l10n::{localized, Lang};
        for l in Lang::ALL {
            let t = localized(l, "从「{}」移动到", || format!("从「{}」移动到", "Obsidian Vault"), || format!("Move from {} to", "Obsidian Vault"));
            assert!(t.contains("Obsidian Vault") && !t.contains("{}"), "{l:?}: {t}");
            if l != Lang::En { assert_ne!(t, "Move from Obsidian Vault to", "{l:?} falls back to English"); }
            assert!(!crate::l10n::translate("移动到…", l).is_empty());
        }
        assert_eq!(crate::l10n::translate("移动到…", Lang::En), "Move to…");
    }
    use std::collections::{HashMap, HashSet};
    use crate::store::Entry;
    use crate::page_order::{PageSort, Order, SortDir};
    use crate::store::Meta;

    // The tree as it was built before #big-library-perf, to hold the faster one to.
    impl<'a> Tree<'a> {
    fn old(entries: &'a [Entry], order: Option<crate::page_order::Order>) -> Self {
        let ids: HashSet<&str> = entries.iter().filter(|e| e.meta.folder.is_some()).map(|e| e.id.as_str()).collect();
        let parent = |e: &'a Entry| e.meta.parent.as_deref().filter(|p| ids.contains(p) && *p != e.id);
        let notes: HashMap<&str, &str> = entries.iter().filter_map(|e| Some((e.id.as_str(), e.note.as_deref()?))).collect();
        let is_note: HashSet<&str> = notes.values().copied().collect();
        let mut roots: Vec<&Entry> = vec![];
        let mut kids: HashMap<&str, Vec<&Entry>> = HashMap::new();
        // 本机文件 are not in 我的文档: the sidebar lists them on their own.
        for e in entries.iter().filter(|e| !e.meta.local() && !is_note.contains(e.id.as_str())) {
            match parent(e) {
                Some(p) => kids.entry(p).or_default().push(e),
                None => roots.push(e),
            }
        }
        // Lift pages unreachable from the top level (cycles).
        let mut seen: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = roots.iter().map(|e| e.id.as_str()).collect();
        while let Some(id) = stack.pop() {
            if seen.insert(id) {
                stack.extend(kids.get(id).map_or(vec![], |v| v.iter().map(|e| e.id.as_str()).collect()));
            }
        }
        for e in entries.iter().filter(|e| !e.meta.local() && !is_note.contains(e.id.as_str())) {
            if !seen.contains(e.id.as_str()) {
                seen.insert(&e.id);
                if let Some(v) = parent(e).and_then(|p| kids.get_mut(p)) {
                    v.retain(|x| x.id != e.id);
                }
                roots.push(e);
            }
        }
        // `Meta::place`, then the id: the list is re-read often (each time the
        // window comes back) and must come out the same every time.
        let place = |a: &Entry, b: &Entry| (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id));
        // `sort_by` hands out `&&Entry`; the comparisons take `&Entry`.
        let cmp = |a: &&Entry, b: &&Entry| match order {
            Some(o) => o.cmp(a, b),
            None => place(a, b),
        };
        roots.sort_by(cmp);
        for v in kids.values_mut() {
            v.sort_by(cmp);
        }
        Tree { roots, kids, notes }
    }
    }

    fn entry(id: String, folder: bool, parent: Option<String>, place: u64) -> Entry {
        let meta = Meta { folder: folder.then(|| id.clone()), parent, top_order: Some(place % 7), modified: place, created: place / 3, ..Meta::default() };
        Entry { id, meta, title: format!("t{}", place % 5), icon: None, body: "".into(), props: None, reminders: vec![], links: vec![], note: None, top: String::new(), tags: vec![], aliases: vec![] }
    }

    fn shape<'a>(t: &Tree<'a>, entries: &[Entry]) -> (Vec<(String, usize)>, Vec<(String, Vec<String>)>) {
        let rows = t.rows(|_| true).into_iter().map(|(e, d)| (e.id.clone(), d)).collect();
        let kids = entries.iter().map(|e| (e.id.clone(), t.children(Some(&e.id)).iter().map(|c| c.id.clone()).collect())).collect();
        (rows, kids)
    }

    /// 批量管理 with folders: a page inside a picked folder is not acted on
    /// twice (上层优先); 删除 counts the documents the picked folders hold; a
    /// folder's subtree is where 移动到 must not put it.
    #[test]
    fn picked_folders_take_what_they_hold() {
        let e = |id: &str, folder: bool, parent: Option<&str>| entry(id.into(), folder, parent.map(str::to_string), 0);
        // a/{x, b/{y, n(正文 of b), c/{}}}, z
        let mut entries = vec![e("a", true, None), e("x", false, Some("a")), e("b", true, Some("a")), e("y", false, Some("b")),
            e("n", false, Some("b")), e("c", true, Some("b")), e("z", false, None)];
        entries[2].note = Some("n".into());
        let t = Tree::new(&entries);
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(t.outermost(&ids(&["y", "a", "z", "b", "a"])), ids(&["a", "z"]));
        assert_eq!(t.outermost(&ids(&["n", "b"])), ids(&["b"]), "a 正文 is its folder's");
        // x, b (a document with children), y; not the empty folder c, nor the rows themselves.
        assert_eq!(t.docs_inside(&ids(&["a", "y"])), 3);
        assert_eq!(t.docs_inside(&ids(&["b"])), 1);
        assert_eq!(t.docs_inside(&ids(&["c", "z"])), 0);
        assert!(t.subtree("a").contains(&"c".to_string()) && !t.subtree("b").contains(&"a".to_string()));
    }

    /// 子文档: a document with child pages lists its folder's pages in the sidebar's order, not
    /// grandchildren; a document without any lists none.
    #[test]
    fn doc_children_are_its_folders_pages() {
        let e = |id: &str, folder: bool, parent: Option<&str>, place: u64| entry(id.into(), folder, parent.map(str::to_string), place);
        // b (正文 n)/{y, c/{g}, x}
        let mut entries = vec![e("b", true, None, 0), e("n", false, Some("b"), 0), e("y", false, Some("b"), 2), e("c", true, Some("b"), 1),
            e("g", false, Some("c"), 0), e("x", false, Some("b"), 3)];
        entries[0].note = Some("n".into());
        entries[2].icon = Some("🍎".into());
        let t = Tree::new(&entries);
        let ids: Vec<&str> = t.doc_children("n").iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, t.children(Some("b")).iter().map(|e| e.id.as_str()).collect::<Vec<_>>());
        assert_eq!({ let mut v = ids.clone(); v.sort(); v }, ["c", "x", "y"]);
        assert!(t.doc_children("y").is_empty() && t.doc_children("g").is_empty());
        use crate::editor::links::Glyph;
        let glyphs: Vec<Glyph> = t.doc_children("n").iter().map(|e| super::child_ref(e).glyph).collect();
        for (id, g) in ids.iter().zip(&glyphs) {
            assert_eq!(*g, match *id { "c" => Glyph::Folder, "y" => Glyph::Emoji("🍎".into()), _ => Glyph::Doc });
        }
    }

    /// #479: in every sort (each field, both directions, folders first or not, a visit held),
    /// a folder's page lists its level in the order the sidebar shows it.
    #[test]
    fn folder_page_and_sidebar_agree() {
        let mut seed = 11u64;
        let mut next = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
        let fields = [PageSort::Manual, PageSort::Visited, PageSort::Modified, PageSort::Created, PageSort::Title];
        for round in 0..200 {
            let n = 1 + next(40) as usize;
            let mut entries: Vec<Entry> = (0..n).map(|i| {
                let parent = if i > 0 && next(2) == 0 { Some(format!("e{}", next(i as u64))) } else { None };
                let mut e = entry(format!("e{i}"), next(3) == 0, parent, next(9));
                e.meta.opened = next(4) * next(30);
                e
            }).collect();
            // Only folders take children: a page under a page sits at the top level in both.
            let folders: HashSet<String> = entries.iter().filter(|e| e.meta.folder.is_some()).map(|e| e.id.clone()).collect();
            for e in &mut entries { if e.meta.parent.as_ref().is_some_and(|p| !folders.contains(p)) { e.meta.parent = None; } }
            if n > 2 { crate::page_order::hold(&entries[next(n as u64) as usize]); }
            for field in fields { for dir in [SortDir::Asc, SortDir::Desc] { for folders_first in [false, true] {
                let order = Order { field, dir, folders_first };
                let tree = Tree::with_order(&entries, Some(order));
                for level in std::iter::once(None).chain(folders.iter().map(|f| Some(f.as_str()))) {
                    let side: Vec<&str> = tree.children(level).iter().map(|e| e.id.as_str()).collect();
                    let page: Vec<String> = crate::folder_page::level_of(&entries, level, order).into_iter().map(|e| e.id).collect();
                    assert_eq!(side, page, "round {round}, {order:?}, level {level:?}");
                }
            } } }
            crate::page_order::release_visits(None);
        }
    }

    /// 手动排序 global, one folder sorted on its own (审核 by 最近修改时间, newest first): its pages
    /// (and its folders' pages) sort so in the sidebar as on its page; the others keep the hand order.
    #[test]
    fn a_folder_sorts_on_its_own_under_manual_order() {
        use crate::page_order::SortSpec;
        let e = |id: &str, folder: bool, parent: Option<&str>, place: u64, modified: u64| {
            let mut e = entry(id.into(), folder, parent.map(str::to_string), place);
            (e.meta.top_order, e.meta.order, e.meta.modified) = (Some(place + 1), place + 1, modified);
            e
        };
        // r/{r1, r2, s/{s1, s2}}, h/{h1, h2}: placed by hand oldest first
        let entries = vec![e("r", true, None, 0, 0), e("r1", false, Some("r"), 0, 10), e("r2", false, Some("r"), 1, 30), e("s", true, Some("r"), 2, 20),
            e("s1", false, Some("s"), 0, 5), e("s2", false, Some("s"), 1, 9), e("h", true, None, 1, 0), e("h1", false, Some("h"), 0, 50), e("h2", false, Some("h"), 1, 1)];
        let mut fp = crate::folder_page::FolderPage::default();
        (fp.sort, fp.folders_first) = (PageSort::Manual, false);
        fp.set_override("r", Some(SortSpec { field: PageSort::Modified, dir: SortDir::Desc }));
        let tree = Tree::with_overrides(&entries, Some(fp.order()), Some(fp.overrides()));
        let ids = |l: Option<&str>| tree.children(l).iter().map(|e| e.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids(Some("r")), ["r2", "s", "r1"], "审核 by its own sort");
        assert_eq!(ids(Some("s")), ["s2", "s1"], "a folder inside follows it");
        assert_eq!(ids(Some("h")), ["h1", "h2"], "the others by hand");
        assert_eq!(ids(None), ["r", "h"]);
        for level in [None, Some("r"), Some("s"), Some("h")] {
            let page: Vec<String> = crate::folder_page::level_of(&entries, level, fp.effective_order(level, &entries)).into_iter().map(|e| e.id).collect();
            assert_eq!(ids(level), page, "the page lists {level:?} as the sidebar does");
        }
    }

    /// Same rows, depths and children as the old build, on random libraries
    /// with cycles, pages that are their own parent, 本机文件 and folders' 正文.
    #[test]
    fn same_tree_as_before() {
        let mut seed = 7u64;
        let mut next = |n: u64| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) % n };
        let orders = [None, Some(Order { field: PageSort::Title, dir: SortDir::Asc, folders_first: true }),
            Some(Order { field: PageSort::Kind, dir: SortDir::Desc, folders_first: false }),
            Some(Order { field: PageSort::Modified, dir: SortDir::Desc, folders_first: false })];
        for round in 0..300 {
            let n = 1 + next(60) as usize;
            let mut entries: Vec<Entry> = (0..n).map(|i| {
                let parent = match next(5) { 0 | 1 => None, 2 => Some(format!("e{}", next(n as u64 + 3))), _ => Some(format!("e{}", next(n as u64))) };
                entry(format!("e{i}"), next(3) == 0, parent, next(40))
            }).collect();
            for _ in 0..next(3) { let i = next(n as u64) as usize; entries[i].meta.path = Some("/x".into()); }
            for _ in 0..next(3) {
                let (f, d) = (next(n as u64) as usize, next(n as u64) as usize);
                if entries[f].meta.folder.is_some() && f != d { entries[f].note = Some(entries[d].id.clone()); }
            }
            for order in orders {
                let (a, b) = (Tree::with_order(&entries, order), Tree::old(&entries, order));
                assert_eq!(shape(&a, &entries), shape(&b, &entries), "round {round}");
            }
        }
    }
}
