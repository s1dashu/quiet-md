//! Navigation for one generation of Workspace.entries. Only the IDs and paths survive the build.
use crate::entries::{Entries, newest_first};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub(crate) struct BrowseRow {
    pub id: String,
    pub title: String,
    pub path: String,
    pub depth: usize,
    pub has_children: bool,
    pub count: usize,
}

#[derive(Default)]
pub(crate) struct BrowseIndex { by_id: HashMap<String, usize>, nodes: Vec<Node>, roots: Vec<usize> }

struct Node {
    id: String, title: String, path: String, folded: String,
    parent: Option<usize>, children: Vec<usize>, notes: Vec<String>,
}

impl BrowseIndex {
    pub(crate) fn new(entries: &Entries, properties_only: bool) -> Self {
        let mut index = Self::default();
        let mut seen = HashSet::new();
        let mut pages: Vec<_> = entries.iter().filter(|e| !e.meta.local() && e.meta.folder.is_none()
            && e.meta.kind.is_doc() && seen.insert(e.id.as_str())).collect();
        pages.sort_unstable_by(|a, b| newest_first(a, b));
        for e in pages {
            if properties_only {
                if let Some(src) = &e.props { for tag in fdl_core::props::tags(src) { index.tag(&tag, &e.id); } }
            } else {
                for tag in &e.tags { index.tag(tag, &e.id); }
            }
        }
        index.sort();
        index
    }

    pub(crate) fn path(&self, id: &str) -> Option<&str> {
        self.by_id.get(id).map(|&i| self.nodes[i].path.as_str())
    }

    pub(crate) fn notes(&self, id: &str) -> &[String] {
        self.by_id.get(id).map_or(&[], |&i| self.nodes[i].notes.as_slice())
    }

    pub(crate) fn rows(&self, query: &str, expanded: &HashSet<String>) -> Vec<BrowseRow> {
        let query = query.trim().trim_start_matches('#').to_lowercase();
        let searching = !query.is_empty();
        let mut rows = Vec::new();
        let mut stack: Vec<_> = self.roots.iter().rev().map(|&i| (i, 0)).collect();
        while let Some((i, depth)) = stack.pop() {
            let n = &self.nodes[i];
            if searching || expanded.contains(&n.id) {
                stack.extend(n.children.iter().rev().map(|&c| (c, depth + 1)));
            }
            if searching && !n.folded.contains(&query) { continue }
            rows.push(BrowseRow { id: n.id.clone(), title: n.title.clone(), path: n.path.clone(),
                depth: if searching { 0 } else { depth }, has_children: !n.children.is_empty(), count: n.notes.len() });
        }
        rows
    }
    fn insert(&mut self, id: &str, title: &str, parent: Option<usize>) -> usize {
        if let Some(&i) = self.by_id.get(id) { return i }
        let i = self.nodes.len();
        let path = if let Some(p) = parent {
            self.nodes[p].children.push(i);
            format!("{}/{title}", self.nodes[p].path)
        } else { self.roots.push(i); title.to_owned() };
        self.by_id.insert(id.to_owned(), i);
        self.nodes.push(Node { id: id.to_owned(), title: title.to_owned(), folded: path.to_lowercase(), path,
            parent, children: vec![], notes: vec![] });
        i
    }

    fn tag(&mut self, tag: &str, note: &str) {
        let mut id = String::new();
        let mut parent = None;
        for part in tag.trim_start_matches('#').split('/').filter(|p| !p.is_empty()) {
            if !id.is_empty() { id.push('/'); }
            id.push_str(&part.to_lowercase());
            parent = Some(self.insert(&id, part, parent));
        }
        if let Some(i) = parent { self.add_note(i, note); }
    }

    // All paths of one page arrive together, so the last ID deduplicates shared ancestors.
    fn add_note(&mut self, mut i: usize, id: &str) {
        loop {
            let n = &mut self.nodes[i];
            if n.notes.last().is_some_and(|last| last == id) { break }
            n.notes.push(id.to_owned());
            let Some(p) = n.parent else { break };
            i = p;
        }
    }

    fn sort(&mut self) {
        let sort = |ids: &mut [usize], nodes: &[Node]| ids.sort_unstable_by(|&a, &b| {
            nodes[a].folded.cmp(&nodes[b].folded).then_with(|| nodes[a].id.cmp(&nodes[b].id))
        });
        sort(&mut self.roots, &self.nodes);
        for i in 0..self.nodes.len() {
            if self.nodes[i].children.len() < 2 { continue }
            let mut children = std::mem::take(&mut self.nodes[i].children);
            sort(&mut children, &self.nodes);
            self.nodes[i].children = children;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Entry, Meta};

    fn entry(id: &str, parent: Option<&str>, folder: bool, modified: u64) -> Entry {
        let meta = Meta { folder: folder.then(|| id.to_owned()), parent: parent.map(str::to_owned), modified, ..Default::default() };
        Entry { id: id.into(), title: id.into(), meta, icon: None, body: "".into(), props: None, reminders: vec![], links: vec![],
            note: None, top: String::new(), tags: vec![], aliases: vec![] }
    }

    #[test]
    fn tags_merge_sibling_paths_once_per_page() {
        let mut page = entry("a", None, false, 1);
        page.props = Some("tags: [Work/Rust, work/UI]".into());
        page.tags = vec!["Work/Rust".into(), "work/UI".into(), "WORK".into(), "Body".into()];
        let mut other = entry("b", None, false, 2);
        other.tags.push("work/ui".into());
        let entries = Entries::from(vec![page, other]);
        let all = BrowseIndex::new(&entries, false);
        assert_eq!(all.notes("work"), ["b", "a"]);
        assert_eq!(all.notes("work/ui"), ["b", "a"]);
        assert_eq!(all.notes("body"), ["a"]);
        let props = BrowseIndex::new(&entries, true);
        assert_eq!(props.notes("work"), ["a"]);
        assert!(props.notes("body").is_empty());
        let rows = props.rows("#ORK/rU", &HashSet::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "Work/Rust");
        assert_eq!(props.path("work/rust"), Some("Work/Rust"));
        assert_eq!(props.path("body"), None);
    }

    #[test]
    fn large_library_keeps_one_posting_per_page_and_ancestor() {
        let mut entries = vec![entry("folder", None, true, 0)];
        for i in 0..10_000 {
            let mut page = entry(&i.to_string(), Some("folder"), false, i);
            page.tags = vec![format!("topic/{}", i % 100), "topic/shared".into()];
            entries.push(page);
        }
        let index = BrowseIndex::new(&Entries::from(entries), false);
        assert_eq!(index.notes("topic").len(), 10_000);
        assert_eq!(index.notes("topic/0")[0], "9900");
    }

    #[test]
    fn collapsed_tags_are_searchable_but_folders_are_not_tags() {
        let mut page = entry("page", Some("root"), false, 1);
        page.tags.push("Music/Live".into());
        let index = BrowseIndex::new(&Entries::from(vec![entry("root", None, true, 0), page]), false);
        assert_eq!(index.rows("", &HashSet::new()).len(), 1);
        assert_eq!(index.rows("", &HashSet::from(["music".to_owned()])).len(), 2);
        assert_eq!(index.rows("live", &HashSet::new())[0].path, "Music/Live");
        assert!(index.rows("root", &HashSet::new()).is_empty());
    }
}
