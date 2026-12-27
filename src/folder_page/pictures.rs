//! What a folder's page holds of its 瀑布流: the pictures behind a
//! folder, read in the background, the view a folder shows in, the cards in the page's order.
use crate::masonry::{Card, Cards, Kind, PageView, Pic, Scan, scan};
use super::{FolderPage, PageSort, SortDir};
use crate::shared_store::SharedStore;
use crate::store::Entry;
use gpui::*;
use std::path::PathBuf;
use std::rc::Rc;
use web_time::Instant;

/// The pictures in `dir` by their names, in order, less `used`: what `scan` finds there, without their sizes.
/// `None` past 4,096 entries, or when it can't be read.
fn picture_names(dir: &std::path::Path, used: &std::collections::HashSet<PathBuf>) -> Option<Vec<std::sync::Arc<std::path::Path>>> {
    let mut out = vec![];
    for (i, e) in std::fs::read_dir(dir).ok()?.flatten().enumerate() {
        if i >= 4096 { return None }
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') && crate::masonry::scan::is_picture(&name) && !used.contains(&e.path()) { out.push((name, e.path())); }
    }
    out.sort_by(|a, b| scan::natural(&a.0, &b.0));
    Some(out.into_iter().map(|(_, p)| p.into()).collect())
}

impl FolderPage {
    /// The folder of pictures behind folder page `folder`: a folder's own, or a top-level folder's.
    pub(crate) fn picture_dir(store: &SharedStore, folder: &str) -> Option<PathBuf> {
        match crate::shared_store::top_of_row(folder) { Some(k) => store.top_path(k), None => store.folder_dir(Some(folder)) }
    }

    /// The pictures documents show, which are theirs and not `dir`'s.
    fn pictures_used(&self, dir: &std::path::Path, store: &SharedStore, cx: &mut Context<Self>) -> std::sync::Arc<std::collections::HashSet<PathBuf>> {
        // Sibling cards in one render share the same set of referenced pictures.
        // Include every enclosing library, even when top-level folders overlap.
        let roots: Vec<_> = store.top_dirs().into_iter().filter(|root| dir.starts_with(root)).collect();
        let mut refs = self.picture_refs.borrow_mut();
        if refs.is_empty() {
            let refs = self.picture_refs.clone();
            cx.defer(move |_| refs.borrow_mut().clear());
        }
        refs.entry(roots).or_insert_with(|| std::sync::Arc::new(store.pictures_used_under(dir))).clone()
    }

    /// The pictures lying in folder `folder` itself, no document's: the first `n` and how many. The
    /// names alone until they are read, so a page's first frame has its card.
    pub(crate) fn loose_pictures(&self, folder: &str, n: usize, store: &SharedStore, cx: &mut Context<Self>) -> (Vec<std::sync::Arc<std::path::Path>>, usize) {
        let Some(dir) = Self::picture_dir(store, folder) else { return (vec![], 0) };
        if let Some(pics) = self.pictures(&dir, false, store, cx) { return (pics.iter().take(n).map(|p| p.path.clone()).collect(), pics.len()) }
        let used = self.pictures_used(&dir, store, cx);
        let mut names = picture_names(&dir, &used).unwrap_or_default();
        let all = names.len();
        names.truncate(n);
        (names, all)
    }

    /// The pictures in `dir` (`deep`: and under it), sorted by name: read in the background the
    /// first time and again when the folder changes; `None` until the first read is in.
    pub(crate) fn pictures(&self, dir: &std::path::Path, deep: bool, store: &SharedStore, cx: &mut Context<Self>) -> Option<Rc<Vec<Pic>>> {
        let key = (dir.to_path_buf(), deep);
        let mut scans = self.masonry.scans.borrow_mut();
        let now = Instant::now();
        let s = scans.entry(key.clone()).or_insert_with(|| Scan { pics: None, stamp: None, reading: false, checked: now, stale: false }); // the first read is due on `pics` (an Instant before the page opened panics on the web)
        // asked of the disk at most every 2 s (every 15 s for a whole tree, whose folders' times aren't watched)
        let due = s.stale || s.checked.elapsed() >= std::time::Duration::from_secs(if deep { 15 } else { 2 });
        if !s.reading && (s.pics.is_none() || due) {
            s.checked = now;
            let stamp = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
            if s.pics.is_none() || stamp != s.stamp || deep || std::mem::take(&mut s.stale) {
                s.reading = true;
                let dir = key.0.clone();
                let used = self.pictures_used(&dir, store, cx);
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

    /// How folder page `folder`, not a 图库, shows what it lists: as last picked there, else the 宫格 or
    /// 列表 picked last anywhere. A top-level folder of pictures alone (no row of its own to mark a 图库)
    /// shows them; `None` while they are read.
    pub(crate) fn page_view(&self, folder: &str, entries: &[Entry], store: &SharedStore, cx: &mut Context<Self>) -> Option<PageView> {
        if let Some(v) = self.masonry.look(folder).view.as_deref().and_then(PageView::of).filter(|v| *v != PageView::Masonry) { return Some(v) }
        if entries.is_empty() && crate::shared_store::top_of_row(folder).is_some() && self.loose_pictures(folder, 0, store, cx).1 > 0 { return Some(PageView::Masonry) }
        Some(if self.grid { PageView::Grid } else { PageView::List })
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

    /// The page's cards, as they are now: the pictures in the page's order.
    pub(crate) fn masonry_cards(&self, pics: &Rc<Vec<Pic>>) -> Rc<Cards> {
        use std::hash::{Hash, Hasher};
        let order = self.order();
        let mut h = rustc_hash::FxHasher::default();
        (Rc::as_ptr(pics) as usize, order.field as u8, order.dir == SortDir::Asc).hash(&mut h);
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

    /// Whether the page shows the pictures of `folder`, an ordinary folder: its 「图片」 card opened.
    pub(crate) fn pictures_open(&self, folder: &str) -> bool { self.pics_open.as_deref() == Some(folder) }
}
