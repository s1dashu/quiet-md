//! What a folder's page holds of its 瀑布流: the pictures behind a
//! folder, read in the background, the view a folder shows in, the cards in the page's order.
use crate::masonry::{AUTO, Card, Cards, Kind, PageView, Pic, Scan, is_subfolder, scan};
use super::{FolderPage, PageSort, SortDir};
use crate::shared_store::SharedStore;
use crate::store::Entry;
use gpui::*;
use std::path::PathBuf;
use std::rc::Rc;
use web_time::Instant;

/// How many of the files in `dir` are pictures by their names: at least as many as `scan` finds there
/// (it leaves out those a document uses). `None` past 4,096 entries, or when it can't be read.
fn picture_names(dir: &std::path::Path) -> Option<usize> {
    let mut n = 0;
    for (i, e) in std::fs::read_dir(dir).ok()?.flatten().enumerate() {
        if i >= 4096 { return None }
        let name = e.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with('.') && crate::masonry::scan::is_picture(&name) { n += 1 }
    }
    Some(n)
}

impl FolderPage {
    /// The folder of pictures behind folder page `folder`: a folder's own, or a top-level folder's.
    pub(crate) fn picture_dir(store: &SharedStore, folder: &str) -> Option<PathBuf> {
        match crate::shared_store::top_of_row(folder) { Some(k) => store.top_path(k), None => store.folder_dir(Some(folder)) }
    }

    /// The pictures in `dir` (`deep`: and under it), sorted by name: read in the background the
    /// first time and again when the folder changes; `None` until the first read is in.
    pub(crate) fn pictures(&self, dir: &std::path::Path, deep: bool, store: &SharedStore, cx: &mut Context<Self>) -> Option<Rc<Vec<Pic>>> {
        let key = (dir.to_path_buf(), deep);
        let mut scans = self.masonry.scans.borrow_mut();
        let now = Instant::now();
        let s = scans.entry(key.clone()).or_insert_with(|| Scan { pics: None, stamp: None, reading: false, checked: now }); // the first read is due on `pics` (an Instant before the page opened panics on the web)
        // asked of the disk at most every 2 s (every 15 s for a whole tree, whose folders' times aren't watched)
        let due = s.checked.elapsed() >= std::time::Duration::from_secs(if deep { 15 } else { 2 });
        if !s.reading && (s.pics.is_none() || due) {
            s.checked = now;
            let stamp = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
            if s.pics.is_none() || stamp != s.stamp || deep {
                s.reading = true;
                let dir = key.0.clone();
                // a document's pictures are its own, not the folder's
                // Sibling cards in one render share the same set of referenced pictures.
                // Include every enclosing library, even when top-level folders overlap.
                let roots: Vec<_> = store.top_dirs().into_iter().filter(|root| dir.starts_with(root)).collect();
                let mut refs = self.picture_refs.borrow_mut();
                if refs.is_empty() {
                    let refs = self.picture_refs.clone();
                    cx.defer(move |_| refs.borrow_mut().clear());
                }
                let used = refs.entry(roots).or_insert_with(|| std::sync::Arc::new(store.pictures_used_under(&dir))).clone();
                drop(refs);
                let read = cx.background_executor().spawn(async move {
                    let _s = crate::devtools::span("masonry-scan");
                    let mut pics = scan::scan(&dir, deep);
                    pics.retain(|p| !used.contains(&*p.path));
                    pics.sort_by(|a, b| scan::natural(&a.name, &b.name));
                    pics
                });
                cx.spawn(async move |this, cx| {
                    let pics = read.await;
                    let _ = this.update(cx, |w, cx| {
                        let mut scans = w.masonry.scans.borrow_mut();
                        let changed = if let Some(s) = scans.get_mut(&key) {
                            s.reading = false;
                            let same = s.pics.as_ref().is_some_and(|old| old.len() == pics.len() && old.iter().zip(&pics).all(|(a, b)| a.path == b.path && (a.w, a.h, a.modified) == (b.w, b.h, b.modified)));
                            if !same { s.pics = Some(Rc::new(pics)); }
                            s.stamp = stamp;
                            !same
                        } else { false };
                        drop(scans);
                        if changed { cx.notify(); }
                    });
                }).detach();
            }
        }
        s.pics.clone()
    }

    /// How folder page `folder` shows what it lists: as last picked there, else 瀑布流 for a
    /// folder of pictures (`AUTO`), else the 宫格 or 列表 picked last anywhere. `None` while
    /// that depends on a listing still being read.
    pub(crate) fn page_view(&self, folder: &str, entries: &[Entry], store: &SharedStore, cx: &mut Context<Self>) -> Option<PageView> {
        let fallback = if self.grid { PageView::Grid } else { PageView::List };
        if let Some(v) = self.masonry.look(folder).view.as_deref().and_then(PageView::of) { return Some(v) }
        let Some((least, share)) = AUTO else { return Some(fallback) };
        let Some(dir) = Self::picture_dir(store, folder) else { return Some(fallback) };
        let docs = entries.iter().filter(|e| !is_subfolder(e)).count();
        let masonry = |pics: usize| pics >= least && pics as f32 >= share * (pics + docs) as f32;
        // Until the pictures are read (their sizes, in the background): the file names alone, when even
        // all of them couldn't make one, settle it now, and the page's first frame has its cards.
        let Some(pics) = self.pictures(&dir, false, store, cx) else { return picture_names(&dir).is_some_and(|n| !masonry(n)).then_some(fallback) };
        Some(if masonry(pics.len()) { PageView::Masonry } else { fallback })
    }

    /// A phone's page as a list: the open folder's one view (the wide layout's too) as near as a
    /// phone shows it, 表格 as 列表 and 瀑布流 as 宫格; unset, the 宫格 or 列表 picked last anywhere.
    /// Picking on a phone sets that folder's view to what it shows (`set_page_view`).
    pub(crate) fn phone_list(&self, folder: Option<&str>) -> bool {
        let folder = folder.unwrap_or_default();
        match self.masonry.look(folder).view.as_deref().and_then(PageView::of) {
            Some(v) => matches!(v, PageView::List | PageView::Table),
            None => !self.grid,
        }
    }

    /// The view picked in 显示 for folder page `folder`; 宫格 and 列表 are also what folders
    /// never set open in.
    /// True when that's 宫格 or 列表, which are also what folders never set open in (to remember);
    /// 瀑布流 and 表格 are a folder's own.
    pub(crate) fn set_page_view(&mut self, folder: &str, v: PageView) -> bool {
        self.masonry.set_look(folder, true, |l| l.view = Some(v.key().into()));
        if matches!(v, PageView::Grid | PageView::List) { self.grid = v == PageView::Grid; return true }
        false
    }

    /// The folder page's cards, as they are now: the pages of `entries` that aren't folders and
    /// the pictures, in the page's order.
    pub(crate) fn masonry_cards(&self, entries: &Rc<Vec<Entry>>, pics: &Rc<Vec<Pic>>) -> Rc<Cards> {
        use std::hash::{Hash, Hasher};
        let order = self.order();
        let mut h = rustc_hash::FxHasher::default();
        (Rc::as_ptr(entries) as usize, Rc::as_ptr(pics) as usize, order.field as u8, order.dir == SortDir::Asc).hash(&mut h);
        let stamp = h.finish();
        let mut m = self.masonry.motion.borrow_mut();
        if let Some((s, c)) = &m.cards && *s == stamp { return c.clone() }
        let mut list: Vec<(Card, &str, u64)> = vec![];
        for (i, p) in pics.iter().enumerate() {
            let time = if order.field == PageSort::Created { p.created } else { p.modified };
            list.push((Card { key: p.path.to_string_lossy().into_owned().into(), kind: Kind::Pic(i), ratio: p.ratio() }, p.name.as_str(), time));
        }
        // 手动排序: by name
        let asc = |o: std::cmp::Ordering| if order.dir == SortDir::Asc { o } else { o.reverse() };
        match order.field {
            PageSort::Manual => list.sort_by(|a, b| scan::natural(a.1, b.1)),
            PageSort::Title => list.sort_by(|a, b| asc(scan::natural(a.1, b.1))),
            _ => list.sort_by(|a, b| asc(a.2.cmp(&b.2))),
        }
        let list: Vec<Card> = list.into_iter().map(|(c, ..)| c).collect();
        let pics = Rc::new(list.iter().map(|c| match c.kind { Kind::Pic(i) => i }).collect());
        let cards = Rc::new(Cards { list, pics });
        m.cards = Some((stamp, cards.clone()));
        cards
    }

    /// The first `n` pictures of folder `id` by name and how many it holds, for its card.
    pub(crate) fn folder_cover(&self, id: &str, n: usize, store: &SharedStore, cx: &mut Context<Self>) -> (Vec<std::sync::Arc<std::path::Path>>, usize) {
        let Some(pics) = Self::picture_dir(store, id).and_then(|d| self.pictures(&d, false, store, cx)) else { return (vec![], 0) };
        (pics.iter().take(n).map(|p| p.path.clone()).collect(), pics.len())
    }
}
