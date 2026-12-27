//! How pages are ordered in a folder's lists: the field and direction (排序), a folder's own sort,
//! and 最近访问时间's visits held still while their list is on screen. The folder pages and the
//! sidebar's tree sort by this one order, so both lists always agree.

use crate::store::Entry;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortDir { Asc, Desc }
impl SortDir {
    pub(crate) fn key(self) -> &'static str { match self { Self::Asc => "asc", Self::Desc => "desc" } }
    pub(crate) fn of(key: &str) -> Self { if key == "asc" { Self::Asc } else { Self::Desc } }
    pub(crate) fn flip(self) -> Self { match self { Self::Asc => Self::Desc, Self::Desc => Self::Asc } }
    pub(crate) fn label(self) -> &'static str { crate::l10n::tr(if self == Self::Asc { "升序" } else { "降序" }, if self == Self::Asc { "Ascending" } else { "Descending" }) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageSort { Manual, Visited, Modified, Created, Title, Kind }
/// The order a 卡片笔记夹 starts with: the card written last heads it.
pub(crate) const NEWEST: SortSpec = SortSpec { field: PageSort::Created, dir: SortDir::Desc };
/// The orders as every 排序 menu lists them (显示, the sidebar's, 仅此文件夹 without 手动排序).
pub(crate) const SORTS: [PageSort; 6] = [PageSort::Manual, PageSort::Title, PageSort::Created, PageSort::Modified, PageSort::Visited, PageSort::Kind];
impl PageSort {
    pub(crate) fn key(self) -> &'static str { match self { Self::Manual => "manual", Self::Visited => "visited", Self::Modified => "modified", Self::Created => "created", Self::Title => "title", Self::Kind => "kind" } }
    pub(crate) fn of(key: &str) -> Self { match key { "manual" => Self::Manual, "modified" => Self::Modified, "created" => Self::Created, "title" => Self::Title, "kind" => Self::Kind, "visited" => Self::Visited, _ => Self::Manual } }
}
impl PageSort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Manual => crate::l10n::tr("手动排序", "Manual order"),
            Self::Visited => "最近访问时间",
            Self::Modified => "最近修改时间",
            Self::Created => "创建时间",
            Self::Title => "标题",
            Self::Kind => "类型",
        }
    }
    /// The direction a column sorts by the first time it is picked.
    pub(crate) fn default_dir(self) -> SortDir { if matches!(self, Self::Title | Self::Kind) { SortDir::Asc } else { SortDir::Desc } }
    /// 手动排序 has no direction; the others do.
    pub(crate) fn directional(self) -> bool { self != Self::Manual }
    /// A folder's own sort as saved (`Settings::folder_sorts`): `None` for a key this
    /// build does not know. 手动排序 is never one of them: a folder's own sort is automatic.
    pub(crate) fn parse(key: &str) -> Option<Self> {
        match key { "visited" => Some(Self::Visited), "modified" => Some(Self::Modified), "created" => Some(Self::Created), "title" => Some(Self::Title), "kind" => Some(Self::Kind), _ => None }
    }
}

/// The field and direction one folder sorts by on its own (文件夹级排序), read from
/// `Settings::folder_sorts`. Its subtree shows by it until a folder inside sets another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SortSpec { pub field: PageSort, pub dir: SortDir }

/// Folder id → the sort it set for itself; the global one (`PageSort` / `SortDir` on
/// `FolderPage`) is what every folder without a nearer folder here follows.
pub(crate) type FolderSorts = HashMap<String, SortSpec>;

pub(crate) fn sort_owner<'a>(overrides: &FolderSorts, parent: Option<&'a str>, entries: &'a [Entry]) -> Option<&'a str> {
    if overrides.is_empty() { return None }
    let mut cur = parent;
    // A parent chain with a cycle ends at the cap; it is not a folder's sort anyway.
    for _ in 0..4096 {
        let id = cur?;
        if overrides.contains_key(id) { return Some(id) }
        cur = entries.iter().find(|e| e.id == id).and_then(|e| e.meta.parent.as_deref()).filter(|p| *p != id);
    }
    None
}

/// `Settings::folder_sorts` read as sorts: an entry whose field this build does not
/// know is ignored, and a missing or unknown direction is the field's first. Ids are
/// kept exactly as saved, so a folder that leaves and comes back keeps its sort; one
/// that no longer names a folder is never looked up and costs nothing.
pub(crate) fn parse_folder_sorts(saved: &HashMap<String, crate::store::FolderSort>) -> FolderSorts {
    saved.iter().filter_map(|(id, s)| {
        let field = PageSort::parse(s.sort.as_deref()?)?;
        let dir = s.dir.as_deref().and_then(|d| match d { "asc" => Some(SortDir::Asc), "desc" => Some(SortDir::Desc), _ => None }).unwrap_or_else(|| field.default_dir());
        Some((id.clone(), SortSpec { field, dir }))
    }).collect()
}

/// Whether folder pages list by hand (手动排序) under these settings, as `Workspace::load_page_view` reads them.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn sorts_by_hand(s: &crate::store::Settings) -> bool { s.page_sort.as_deref().map(PageSort::of).unwrap_or(PageSort::Manual) == PageSort::Manual }

/// How pages are ordered, as one value: the folder pages' setting, used there and by the
/// sidebar's tree so both lists always agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Order {
    pub field: PageSort,
    pub dir: SortDir,
    pub folders_first: bool,
}

impl Order {
    pub(crate) fn cmp(&self, a: &Entry, b: &Entry) -> std::cmp::Ordering {
        // 在文件夹内置顶 (#735): first in their folder whatever the order, in it among themselves.
        let pin = b.meta.folder_pinned.cmp(&a.meta.folder_pinned);
        if pin != std::cmp::Ordering::Equal { return pin }
        // 手动排序: every row keeps the hand order on disk, top-level folders' rows included
        // (`folders.json`'s order, which a drag rewrites).
        if self.field == PageSort::Manual {
            return (a.meta.place(), &a.id).cmp(&(b.meta.place(), &b.id));
        }
        // 降序 is 升序 turned over whole, ties included (the Finder, Explorer): equal values keep the
        // hand order going up and reverse it coming down, so a switch of direction always shows.
        let order = match self.field {
            // As the Finder lists names: `第2章` before `第10章`, `apple` beside `Apple`.
            PageSort::Title => fdl_core::natural::cmp(&a.title, &b.title),
            PageSort::Visited => visited(a).cmp(&visited(b)),
            PageSort::Modified => a.meta.modified.cmp(&b.meta.modified),
            PageSort::Created => a.meta.created.cmp(&b.meta.created),
            PageSort::Kind => kind_class(a).cmp(&kind_class(b)).then_with(|| fdl_core::natural::cmp(&a.title, &b.title)),
            PageSort::Manual => std::cmp::Ordering::Equal,
        }.then_with(|| a.meta.place().cmp(&b.meta.place())).then_with(|| a.id.cmp(&b.id));
        let order = if self.dir == SortDir::Asc { order } else { order.reverse() };
        // 文件夹优先 holds in either direction.
        let group = if self.folders_first { b.meta.folder.is_some().cmp(&a.meta.folder.is_some()) } else { std::cmp::Ordering::Equal };
        group.then(order)
    }
}

/// 按类型: folders, documents, Markdown, 画板, then 数据表. Names order equals kinds.
pub(crate) fn kind_class(e: &Entry) -> u8 {
    use crate::doc_kind::DocKind;
    match e.meta.kind {
        _ if e.meta.folder.is_some() => 0,
        DocKind::Doc => if e.meta.markdown { 2 } else { 1 },
        DocKind::Board => 3,
        DocKind::MindMap => 4,
        DocKind::Table => 5,
    }
}

pub(crate) fn visited(e: &Entry) -> u64 {
    if let Some(t) = HELD.with_borrow(|h| if h.1.is_empty() { None } else { h.1.get(&e.id).map(|v| v.1) }) { return t; }
    if e.meta.opened > 0 { e.meta.opened } else { e.meta.modified }
}

thread_local! {
    /// 最近访问时间: what was just opened keeps its place in the lists on screen (飞书 and Finder
    /// keep the sidebar still), sorted by the visit it had until its folder is shown or unfolded
    /// again (`release_visits`). The generation, then id → (parent, visit sorted by).
    pub(crate) static HELD: RefCell<(u64, HashMap<String, (Option<String>, u64)>)> = Default::default();
}

/// Bumps whenever `HELD` changes, so the cached orders (`Level`, the sidebar's rows) are redone.
pub(crate) fn held_generation() -> u64 { HELD.with_borrow(|h| h.0) }

/// Names sort another way (the interface language changed, `fdl_core::natural`): the cached orders are redone.
pub(crate) fn names_resorted() { HELD.with_borrow_mut(|h| h.0 += 1) }

/// `e` sorts by the visit it has now until released; one held already keeps the first.
pub(crate) fn hold(e: &Entry) {
    let t = visited(e);
    HELD.with_borrow_mut(|h| if !h.1.contains_key(&e.id) { h.1.insert(e.id.clone(), (e.meta.parent.clone(), t)); h.0 += 1; });
}

/// Sort what is in `parent` (`None`: everything) by its latest visits again.
pub(crate) fn release_visits(parent: Option<&str>) {
    HELD.with_borrow_mut(|h| {
        let n = h.1.len();
        h.1.retain(|_, v| parent.is_some_and(|p| v.0.as_deref() != Some(p)));
        if h.1.len() != n { h.0 += 1; }
    });
}
