//! A top-level folder as Feishu tree sync sees it (docs/design/feishu-sync.md §6.2): the L3
//! engine's [`Pages`] over a [`Store`], so pages are made, renamed, moved and trashed the way the
//! app does it (item ids kept, links followed, the history kept) and the app and the CLI share it.
//!
//! - A page is a document of the folder (DocxXML or Markdown) or a folder; a folder's own
//!   document is its 正文 (`方案/方案.xml`), which is not a page of its own.
//! - Pages are named by their titles (`layout::file_name_for`, as the store names them), so two
//!   devices pulling the same new node make the same file.
//! - A node Quiet doesn't sync (a sheet, a mind map) is a document holding only its link: a
//!   page whose link's address is all its text is such an entry ([`Page::external`]).
//! - A 数据表 file is a table page ([`Page::table`]), a 多维表格 node on Feishu (L7). Boards and
//!   other files are left out here (boards go inside documents, L6).

use crate::merge_file::{self, Kind};
use crate::model::Document;
use crate::remote::feishu::engine::{Page, Pages};
use crate::remote::feishu::state::PageLink;
use crate::remote::feishu::{Error, NodeKind, Result};
use crate::doc_kind::DocKind;
use crate::store::Store;
use std::cell::RefCell;
use std::collections::HashMap;

pub struct StorePages {
    store: RefCell<Store>,
    me: String,
    /// The folder synced, when it is one inside the top-level folder (its pages' parent is "").
    folder: Option<String>,
}

fn local(e: impl std::fmt::Display) -> Error { Error::Local(e.to_string()) }

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

/// The document of a link entry: its title and the address, linked.
pub fn external_doc(title: &str, url: &str) -> String { format!("<title>{}</title>\n<p><a href=\"{}\">{}</a></p>\n", esc(title), esc(url), esc(url)) }

impl StorePages {
    /// The whole top-level folder.
    pub fn new(store: Store) -> Self { Self::under(store, None) }
    /// Folder `folder` of it (None: all of it), connected on its own (`store::feishu_connection_at`).
    pub fn under(store: Store, folder: Option<String>) -> Self { StorePages { store: RefCell::new(store), me: crate::device::device().id, folder } }
    pub fn store(&self) -> std::cell::RefMut<'_, Store> { self.store.borrow_mut() }

    fn is_folder(s: &Store, id: &str) -> bool { s.folder_dir(Some(id)).is_some() }

    /// What a page is on disk to move or trash: a 正文 stands for its folder.
    fn whole(s: &Store, id: &str) -> String { s.folder_of_note(id).unwrap_or_else(|| id.to_string()) }

    /// The folder pages under `parent` go into ("" = the top): a folder, a 正文's folder, or a
    /// document's, which becomes its folder's 正文 first (`Store::create_child`'s way).
    fn folder_for(&self, s: &mut Store, parent: &str) -> Result<Option<String>> {
        if parent.is_empty() { return Ok(self.folder.clone()) }
        if Self::is_folder(s, parent) { return Ok(Some(parent.to_string())) }
        if let Some(f) = s.folder_of_note(parent) { return Ok(Some(f)) }
        let tmp = s.create_child(parent, &Document::default()).map_err(local)?;
        let _ = s.delete(&tmp, None);
        let _ = s.purge(&tmp);
        s.folder_of_note(parent).map(Some).ok_or_else(|| local("不能在这里放子页面"))
    }

    fn doc_of(bytes: &[u8], path: &str) -> Result<Document> {
        merge_file::parse_doc(bytes, Kind::of_name(path)).ok_or_else(|| local("不是能同步的文档"))
    }
}

impl Pages for StorePages {
    fn list(&self) -> Result<Vec<Page>> {
        let mut s = self.store.borrow_mut();
        let entries = s.list();
        let origins = crate::store::origins(s.top_dir());
        // A folder with a 正文 is one page, by the 正文's id (the id a document keeps when it gets children).
        let note_of: HashMap<String, String> = entries.iter().filter(|e| e.meta.folder.is_some()).filter_map(|e| Some((e.id.clone(), s.note_of(&e.id)?))).collect();
        let notes: HashMap<&str, &str> = note_of.iter().map(|(f, n)| (n.as_str(), f.as_str())).collect();
        let shown = |id: &str| note_of.get(id).cloned().unwrap_or_else(|| id.to_string());
        let mut out: Vec<Page> = vec![];
        for e in &entries {
            if e.meta.local() { continue }
            let folder = e.meta.folder.is_some();
            if folder && note_of.contains_key(&e.id) { continue }
            if !folder && (e.meta.pdf() || !matches!(e.meta.kind, DocKind::Doc | DocKind::Table)) { continue }
            // a 正文 sits under its folder's parent
            let parent_of = |id: &str| entries.iter().find(|x| x.id == id).and_then(|x| x.meta.parent.clone());
            let parent = match notes.get(e.id.as_str()) { Some(f) => parent_of(f), None => e.meta.parent.clone() }.map(|p| shown(&p)).unwrap_or_default();
            let modified = if folder { 0 } else { s.file_path(&e.id).and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(1, |d| d.as_nanos()) };
            let link = e.meta.feishu.clone().filter(|l| !l.node.is_empty() || !l.obj.is_empty());
            let external = !folder && link.as_ref().is_some_and(|l| !l.url.is_empty() && e.body.trim() == l.url);
            out.push(Page { id: e.id.clone(), parent, title: e.title.clone(), path: e.meta.rel.clone(), modified, link, mine: origins.get(&e.id).is_none_or(|d| *d == self.me), external,
                table: if e.meta.kind == DocKind::Table { s.file_path(&e.id) } else { None } });
        }
        // A folder inside: only what is under it, its children at the top.
        if let Some(f) = &self.folder {
            let root = shown(f);
            let up: HashMap<String, String> = out.iter().map(|p| (p.id.clone(), p.parent.clone())).collect();
            let under = |p: &Page| { let (mut at, mut n) = (p.parent.clone(), 0); while !at.is_empty() && n < 64 { if at == root { return true } at = up.get(&at).cloned().unwrap_or_default(); n += 1 } false };
            out.retain(|p| p.id != root && under(p));
            for p in &mut out { if p.parent == root { p.parent.clear() } }
        }
        // Parents before their children.
        let by_id: HashMap<String, String> = out.iter().map(|p| (p.id.clone(), p.parent.clone())).collect();
        let depth = |p: &Page| { let (mut n, mut at) = (0, p.parent.clone()); while !at.is_empty() && n < 64 { n += 1; at = by_id.get(&at).cloned().unwrap_or_default() } n };
        out.sort_by_cached_key(|p| (depth(p), p.path.clone()));
        Ok(out)
    }

    fn read(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let s = self.store.borrow();
        let Some(p) = s.file_path(id) else { return Ok(None) };
        match std::fs::read(&p) { Ok(b) => Ok(Some(b)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(e) => Err(local(format!("{}: {e}", p.display()))) }
    }

    fn write(&self, id: &str, bytes: &[u8]) -> Result<()> {
        let mut s = self.store.borrow_mut();
        if Self::is_folder(&s, id) {
            // A folder without a 正文: one made inside it, named like it, once there is something to say.
            let mut doc = Self::doc_of(bytes, "x.xml")?;
            if doc.blocks.iter().all(|b| b.text.text.trim().is_empty() && b.children.is_empty()) { return Ok(()) }
            let name = s.list().into_iter().find(|e| e.id == id).map(|e| e.title).unwrap_or_default();
            doc.title = crate::model::RichText::plain(name);
            s.create_from_in(&doc, Some(id)).map_err(local)?;
            return Ok(())
        }
        let path = s.file_path(id).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let doc = Self::doc_of(bytes, &path)?;
        s.save(id, &doc).map_err(local)?;
        Ok(())
    }

    fn create(&self, parent: &str, title: &str, bytes: &[u8]) -> Result<String> {
        let mut doc = Self::doc_of(bytes, "x.xml")?;
        if doc.title.text.trim().is_empty() { doc.title = crate::model::RichText::plain(title) }
        let mut s = self.store.borrow_mut();
        let at = self.folder_for(&mut s, parent)?;
        s.create_from_in(&doc, at.as_deref()).map_err(local)
    }

    fn create_folder(&self, parent: &str, title: &str) -> Result<String> {
        let mut s = self.store.borrow_mut();
        let at = self.folder_for(&mut s, parent)?;
        s.create_folder(title, at.as_deref()).map_err(local)
    }

    fn create_external(&self, parent: &str, title: &str, _kind: &NodeKind, url: &str) -> Result<String> {
        self.create(parent, title, external_doc(title, url).as_bytes())
    }

    #[cfg(not(target_family = "wasm"))]
    fn create_table(&self, parent: &str, title: &str, base: &crate::table::Base) -> Result<Option<(String, std::path::PathBuf)>> {
        let mut s = self.store.borrow_mut();
        let at = self.folder_for(&mut s, parent)?;
        let id = s.create_table_in(title, base, at.as_deref()).map_err(local)?;
        let path = s.file_path(&id).ok_or_else(|| local("数据表文件不见了"))?;
        Ok(Some((id, path)))
    }

    fn rename(&self, id: &str, title: &str) -> Result<()> { self.store.borrow_mut().rename(id, title).map(|_| ()).map_err(local) }

    fn move_to(&self, id: &str, parent: &str) -> Result<()> {
        let mut s = self.store.borrow_mut();
        let at = self.folder_for(&mut s, parent)?;
        let id = Self::whole(&s, id);
        s.move_in_tree(&id, at.as_deref(), None).map_err(local)
    }

    fn trash(&self, id: &str) -> Result<()> { let mut s = self.store.borrow_mut(); let id = Self::whole(&s, id); s.delete(&id, None).map_err(local) }

    fn set_link(&self, id: &str, link: Option<&PageLink>) -> Result<()> {
        let mut s = self.store.borrow_mut();
        s.update_meta(id, |m| m.feishu = link.cloned()).map_err(local)
    }
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
