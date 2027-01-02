//! Tabs and split panes inside one window (docs/design/tabs-and-splits.md).
//!
//! A tab is a whole page's state: the document or page it shows, its editor, its save state, its
//! history drawer, its folder page and its 后退 / 前进. The tab in front keeps that state in the
//! `Workspace`'s own fields, so everything that works on `self.current` / `self.editor` /
//! `self.view` works on it; every other tab keeps its state in a `TabState`, and bringing a tab
//! forward swaps the two (`swap`). A field added to `Workspace` that belongs to the page shown
//! goes into `TabState` and `swap` too.
//!
//! A tab left behind has no edits of its own still to save: leaving it saves first
//! (`save_before`). The same document in two tabs or panes is one document, kept in step as two
//! windows on it are (`document_peers`), and the one in front saves it.

 use crate::shell::{SaveStatus, View};
use crate::editor::view::Editor;
use crate::theme::{self, Theme};
use crate::ui::{icon, ui_text};
use gpui::*;
use serde::{Deserialize, Serialize};

/// The most closed tabs ⇧⌘T can bring back.
pub(crate) const CLOSED_MAX: usize = 20;
/// The strip's height, its tabs' widths and the narrowest a pane gets.
pub const STRIP_H: f32 = crate::design::HEADER_H;
/// Chrome's widths (chrome/browser/ui/tabs/tab_style.cc, 2026-12): a slot 256 wide, `SIDE` either side
/// of the tab's face, neighbours overlapping so 6 is left between two faces for the divider.
pub(crate) const TAB_MAX_W: f32 = 256.;
/// As narrow as a tab gets, Chrome's way: its icon and its close button (the title gone below
/// `TITLE_W`); past that the strip scrolls.
pub(crate) const TAB_MIN_W: f32 = 80.;
pub(crate) const TITLE_W: f32 = 112.;
/// A tab's face, in front or under the pointer, is one rounded field in the strip's middle (maintainer
/// 2026-12-26, over Chrome's shape flaring into the page): this far in from either side of its slot.
pub(crate) const SIDE: f32 = 12.;
pub(crate) const FACE_R: f32 = 8.;
/// How far each tab's slot runs under the one before: two faces stand 6 apart.
pub(crate) const OVERLAP: f32 = 2. * SIDE - 6.;
/// The tabs keep this clear of the strip's foot, as `STRIP_TOP` of its top: their middle is the
/// strip's and the header's (`HEADER_H` / 2), where the traffic lights stand.
pub(crate) const FOOT: f32 = STRIP_TOP + STRIP_H - crate::design::HEADER_H;
/// The strip's own top padding, above the tabs: with `STRIP_H` it puts their middle (and its "+"'s, the
/// sidebar button's) on the header's, `HEADER_H` / 2, where the traffic lights and the sidebar's and a
/// one-tab page's header stand (user report, 2026-12-15: under a strip they sat 6pt above the lights).
pub(crate) const STRIP_TOP: f32 = if crate::design::touch() { 6. } else { 4. };
/// How near either end of the tabs a dragged tab scrolls them, and how far each frame.
pub(crate) const EDGE: f32 = 32.;
pub(crate) const EDGE_STEP: f32 = 8.;
pub const PANE_MIN_W: f32 = 320.;
pub(crate) const PANE_MIN_H: f32 = 200.;
/// Each side of a divider that takes the pointer.
pub(crate) const DIVIDER_GRAB: f32 = 3.;

actions!(tabs, [NewTab, CloseTab, ReopenClosedTab, NextTab, PreviousTab, SelectTab1, SelectTab2, SelectTab3, SelectTab4, SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectLastTab, CloseOtherTabs, SplitRight, SplitDown]);

pub fn bind_keys(cx: &mut App) {
    // The browser keeps these on the web; the tabs there are worked from the strip and the menus.
    if cfg!(target_family = "wasm") { return }
    let mut keys = vec![
        KeyBinding::new("cmd-t", NewTab, None),
        KeyBinding::new("cmd-shift-t", ReopenClosedTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("cmd-1", SelectTab1, None),
        KeyBinding::new("cmd-2", SelectTab2, None),
        KeyBinding::new("cmd-3", SelectTab3, None),
        KeyBinding::new("cmd-4", SelectTab4, None),
        KeyBinding::new("cmd-5", SelectTab5, None),
        KeyBinding::new("cmd-6", SelectTab6, None),
        KeyBinding::new("cmd-7", SelectTab7, None),
        KeyBinding::new("cmd-8", SelectTab8, None),
        KeyBinding::new("cmd-9", SelectLastTab, None),
    ];
    // Safari's; elsewhere the board orders its layers with them.
    if cfg!(target_os = "macos") { keys.extend([KeyBinding::new("cmd-shift-]", NextTab, None), KeyBinding::new("cmd-shift-[", PreviousTab, None)]); }
    cx.bind_keys(keys);
}

/// What a tab shows while another is in front.
pub struct TabState {
    pub current: Option<String>,
    pub editor: Option<Entity<Editor>>,
    pub editor_sub: Option<Subscription>,
    pub view: View,
    pub folder_current: Option<String>,
    pub status: SaveStatus,
    pub save_task: Option<Task<()>>,
    pub dirty_since: Option<web_time::Instant>,
    pub unsaved: bool,
    pub versions: Entity<crate::history::Versions>,
    pub conflicts_for: Option<(String, usize)>,
    pub nav: crate::nav_history::NavHistory,
    pub folder_page: crate::folder_page::FolderPage,
    pub page_nav: crate::page_keys::PageNav,
    pub settings_from: View,
    /// What it opens when it next comes forward: restored, opened in the background, or left
    /// while its page was still being read.
    pub pending: Option<String>,
}

impl TabState {
    pub fn new(pending: Option<String>, cx: &mut App) -> Self {
        TabState {
            current: None, editor: None, editor_sub: None, view: View::Default, folder_current: None, status: SaveStatus::Idle,
            save_task: None, dirty_since: None, unsaved: false, versions: cx.new(|_| crate::history::Versions::default()), conflicts_for: None,
            nav: Default::default(), folder_page: Default::default(), page_nav: crate::page_keys::PageNav::new(cx), settings_from: View::Default, pending,
        }
    }
    /// What it shows, as `open_target` takes it back.
    pub(crate) fn target(&self) -> Option<String> { self.pending.clone().or_else(|| target_of(self.view, &self.current, &self.folder_current)) }
    /// What `save_tabs` writes for it: 设置 is never a startup page, so what stood behind it is kept.
    fn saved_target(&self) -> Option<String> { non_settings(self.pending.clone()).or_else(|| saved_target_of(self.view, self.settings_from, &self.current, &self.folder_current)) }
}

pub(crate) fn target_of(view: View, current: &Option<String>, folder: &Option<String>) -> Option<String> {
    match view {
        View::Doc => current.clone(),
        View::Folder => folder.clone(),
        View::Trash => Some(TRASH.into()),
        View::Settings => Some(SETTINGS.into()),
        View::Default => None,
    }
}
pub(crate) fn saved_target_of(view: View, settings_from: View, current: &Option<String>, folder: &Option<String>) -> Option<String> {
    let v = match view { View::Settings if settings_from != View::Settings => settings_from, View::Settings => View::Default, v => v };
    target_of(v, current, folder)
}
pub(crate) fn non_settings(target: Option<String>) -> Option<String> { target.filter(|t| t != SETTINGS) }
pub(crate) const TRASH: &str = "view:trash";
pub(crate) const SETTINGS: &str = "view:settings";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis { Row, Column }

pub struct Tab { pub id: u64, pub pinned: bool, /// None: the tab in front, its state in the `Workspace`.
    pub state: Option<Box<TabState>> }

/// Last-frame bounds of the header buttons menus hang from ("…", 编辑 / 阅读): the pane in front's
/// are the `Workspace`'s own, each other pane measures into its own.
#[derive(Default)]
pub struct Anchors { pub(crate) more: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>, pub(crate) mode: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> }

pub struct Pane { pub id: u64, pub tabs: Vec<Tab>, pub active: usize, pub(crate) anchors: Anchors }
impl Pane {
    // The live editor lives in the workspace, not in a parked tab. Follow its id even
    // when the slot removed for this move was the active one (#927).
    pub(crate) fn insert_at(&mut self, mut t: Tab, at: Option<u64>, dst_active: Option<u64>) {
        let pinned = self.pinned();
        let mut at = at.and_then(|a| self.tabs.iter().position(|t| t.id == a)).unwrap_or(self.tabs.len());
        // a tab lands among its own kind: dropped among the pinned ones it pins
        t.pinned = if at < pinned { true } else if at > pinned { false } else { t.pinned };
        if !t.pinned { at = at.max(pinned) }
        self.tabs.insert(at, t);
        self.active = dst_active.and_then(|a| self.tabs.iter().position(|t| t.id == a)).unwrap_or(at);
    }

    pub(crate) fn pinned(&self) -> usize { self.tabs.iter().take_while(|t| t.pinned).count() }
}

/// The panes, split two at a time side by side (`Row`) or one above the other (`Column`).
pub enum Node { Leaf(u64), Split { axis: Axis, ratio: f32, a: Box<Node>, b: Box<Node> } }

impl Node {
    pub(crate) fn leaves(&self, out: &mut Vec<u64>) { match self { Node::Leaf(p) => out.push(*p), Node::Split { a, b, .. } => { a.leaves(out); b.leaves(out) } } }
    /// `pane` replaced by a split of it and `new`, `new` first when `before`.
    pub(crate) fn split(&mut self, pane: u64, new: u64, axis: Axis, before: bool) -> bool {
        match self {
            Node::Leaf(p) if *p == pane => {
                let (a, b) = if before { (Node::Leaf(new), Node::Leaf(pane)) } else { (Node::Leaf(pane), Node::Leaf(new)) };
                *self = Node::Split { axis, ratio: 0.5, a: Box::new(a), b: Box::new(b) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => a.split(pane, new, axis, before) || b.split(pane, new, axis, before),
        }
    }
    /// `pane` taken out, its sibling taking its parent's place.
    pub(crate) fn remove(&mut self, pane: u64) -> bool {
        let Node::Split { a, b, .. } = self else { return false };
        let keep = if matches!(**a, Node::Leaf(p) if p == pane) { Some(std::mem::replace(&mut **b, Node::Leaf(0))) }
            else if matches!(**b, Node::Leaf(p) if p == pane) { Some(std::mem::replace(&mut **a, Node::Leaf(0))) } else { None };
        match keep { Some(k) => { *self = k; true } None => a.remove(pane) || b.remove(pane) }
    }
    /// The split at `path` (false: first child, true: second), from the root.
    pub(crate) fn at(&mut self, path: &[bool]) -> Option<&mut Node> {
        let Some((first, rest)) = path.split_first() else { return Some(self) };
        match self { Node::Split { a, b, .. } => if *first { b.at(rest) } else { a.at(rest) }, Node::Leaf(_) => None }
    }
}

/// A closed tab, for ⇧⌘T.
pub struct Closed { pub(crate) target: Option<String>, pub(crate) pane: u64, pub(crate) index: usize, pub(crate) pinned: bool }

/// A divider being dragged: the split's path from the root, its axis, and the split's bounds.
#[derive(Clone)]
pub struct DividerDrag { pub(crate) path: Vec<bool>, pub(crate) axis: Axis, pub(crate) bounds: Bounds<Pixels> }

pub struct Layout {
    /// When every document opens in a tab, a visit can cross tab boundaries.
    pub(crate) visits: crate::nav_history::NavHistory,
    pub panes: Vec<Pane>,
    pub root: Node,
    /// The pane in front: its tab in front is the one in the `Workspace`.
    pub focus: u64,
    pub(crate) closed: Vec<Closed>,
    pub(crate) next: u64,
    /// Drawn at a phone's width last frame: no strip, no splits.
    pub compact: std::cell::Cell<bool>,
    /// The tab under the pointer's right button: its menu, where it hangs.
    pub menu: Option<(u64, Point<Pixels>)>,
    pub divider: Option<DividerDrag>,
    /// Where a dragged tab would land: the pane and the zone.
    pub drop: Option<(u64, Zone)>,
    pub(crate) save_task: Option<Task<()>>,
    /// What the tab in front showed as last drawn (`moved`); None before the first frame.
    pub(crate) shown: Option<Option<String>>,
    /// Each split's bounds as last drawn, by its path from the root (dragging its divider).
    pub(crate) split_bounds: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<Vec<bool>, Bounds<Pixels>>>>,
    /// The width of the pane being drawn, and after the frame the pane in front's (0: not drawn yet).
    pub pane_w: std::cell::Cell<f32>,
    /// A pane behind is being drawn: it has no 卡片墙, which is the front one's.
    pub(crate) parked: std::cell::Cell<bool>,
    /// The page's header owns the window's top-left corner this frame (the traffic lights and the
    /// sidebar's button, with the sidebar closed): false under a strip, or in a pane to the right.
    pub corner: std::cell::Cell<bool>,
    /// The tab under the pointer, whose dividers hide (Chrome's).
    pub(crate) hovered: Option<u64>,
    /// Each pane's strip: its tabs' scroll, its overlay scrollbar, and the tab in front and the
    /// count it last showed (a change scrolls the one in front into view).
    pub(crate) strips: std::cell::RefCell<std::collections::HashMap<u64, std::rc::Rc<StripScroll>>>,
    /// A tab dragged near an end of pane `.0`'s tabs: they scroll toward `.1` (-1 left, 1 right).
    pub(crate) edge: Option<(u64, f32)>,
    pub(crate) edge_task: Option<Task<()>>,
    /// A page row dragged out of the sidebar or a folder page, and where it would open (`doc_drop_at`).
    pub doc_drop: Option<DocDrop>,
    /// The window's tabs were already saved and cleared on close (`forget_on_close`).
    pub(crate) window_closed: bool,
    /// As last drawn: each pane's page, each pane's strip and each tab's slot (by tab), in the window;
    /// and the page's room when no pane is drawn as such (one pane, no strip).
    pub(crate) places: std::rc::Rc<std::cell::RefCell<Places>>,
}

#[derive(Default)]
pub(crate) struct Places { pub(crate) bodies: std::collections::HashMap<u64, Bounds<Pixels>>, pub(crate) strips: std::collections::HashMap<u64, Bounds<Pixels>>, pub(crate) tabs: std::collections::HashMap<u64, Bounds<Pixels>>, pub(crate) whole: Option<Bounds<Pixels>> }

/// The left half inserts before the hovered tab, the right half after it.
/// Both a dragged document and a dragged tab use this gap, including at either end.
pub(crate) fn strip_gap(slots: &[(u64, Bounds<Pixels>)], x: Pixels, left: Pixels) -> (Option<u64>, Pixels) {
    match slots.iter().find(|(_, b)| b.center().x > x) {
        Some((id, b)) => (Some(*id), b.left() + px(OVERLAP / 2.)),
        None => (None, slots.last().map_or(left + px(8.), |(_, b)| b.right() - px(SIDE - 3.))),
    }
}

/// Where a page dragged from a list (the sidebar's rows, a folder page's cards and rows) opens: by a
/// pane's edge, a pane split there with it; in a pane's middle, a tab of its own there; on a strip, a
/// tab in front of `before` (None: the end). `shade` is what lights up as it is held there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DocDrop { pub pane: u64, pub at: DocAt, pub(crate) shade: Bounds<Pixels> }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DocAt { Zone(Zone), Strip(Option<u64>) }

/// How near a pane's edge a folder page's card splits it: the page's middle is the page's own (its
/// cards go into folders and among each other there).
pub(crate) const CARD_BAND: f32 = 56.;

/// A strip's sideways scroll and its overlay scrollbar (`design::scroll`'s look, laid along the
/// strip's foot: it takes no height, so the strip is as tall with 30 tabs as with 2).
#[derive(Default)]
pub(crate) struct StripScroll {
    pub(crate) handle: ScrollHandle,
    fade: crate::design::scroll::Fade,
    tone: crate::design::scroll::Tone,
    /// The pointer's offset into the thumb while it is dragged.
    grab: std::cell::Cell<Option<Pixels>>,
    /// The thumb showed last paint: only then does it take the pointer.
    shown: std::cell::Cell<bool>,
    over: std::cell::Cell<bool>,
    on_thumb: std::cell::Cell<bool>,
    /// The tab in front and the number of tabs last drawn.
    pub(crate) seen: std::cell::Cell<(u64, usize, i32)>,
    /// The strip's width last paint (kept across frames, unlike `Places`).
    pub(crate) width: std::cell::Cell<f32>,
    /// Frames still to draw after a scroll into view was asked for (it settles on the next layout).
    pub(crate) settle: std::cell::Cell<u8>,
}

impl Default for Layout {
    fn default() -> Self {
        Layout { visits: Default::default(), panes: vec![Pane { id: 1, tabs: vec![Tab { id: 2, pinned: false, state: None }], active: 0, anchors: Anchors::default() }], root: Node::Leaf(1), focus: 1,
            closed: vec![], next: 3, compact: Default::default(), menu: None, divider: None, drop: None, save_task: None, shown: None, split_bounds: Default::default(), pane_w: Default::default(), parked: Default::default(), corner: std::cell::Cell::new(true),
            hovered: None, strips: Default::default(), edge: None, edge_task: None, doc_drop: None, window_closed: false, places: Default::default() }
    }
}

impl Layout {
    /// Change how the same file is addressed, including tabs that will open it later.
    pub(crate) fn replace_id(&mut self, old: &str, new: &str) {
        let replace = |slot: &mut Option<String>| { if slot.as_deref() == Some(old) { *slot = Some(new.to_string()); } };
        self.visits.replace_id(old, new);
        for c in &mut self.closed { replace(&mut c.target); }
        for s in self.panes.iter_mut().flat_map(|p| &mut p.tabs).filter_map(|t| t.state.as_mut()) {
            replace(&mut s.current);
            replace(&mut s.pending);
            s.nav.replace_id(old, new);
        }
    }

    // Clicking the current page cancels a pending read without another visit.
    // Don't let a later, ordinary click finish that abandoned Back or Forward.
    pub(crate) fn cancel_other_read(&mut self, tab: &mut crate::nav_history::NavHistory, read: &mut Option<String>, id: &str) -> bool {
        let Some(old) = read.take_if(|target| target.as_str() != id) else { return false };
        tab.failed_step(&old, false);
        self.visits.failed_step(&old, false);
        true
    }

    // A parked pane can settle on its default folder while being drawn.
    // It joins the window trail only when the pane actually comes forward.
    pub(crate) fn visit_folder(&mut self, tab: &mut crate::nav_history::NavHistory, id: &str) {
        tab.visit(id);
        if !self.parked.get() { self.visits.visit(id); }
    }

    pub(crate) fn id(&mut self) -> u64 { self.next += 1; self.next }
    /// The tab in front went on to another page since the last frame; the first frame only takes note.
    pub(crate) fn moved(&mut self, now: Option<String>) -> bool { let was = self.shown.replace(now); was.is_some() && was != self.shown }
    pub fn count(&self) -> usize { self.panes.iter().map(|p| p.tabs.len()).sum() }
    /// The strip shows once there is more than one tab in the window (one alone looks as it always did).
    pub fn strip(&self) -> bool { !self.compact.get() && self.count() > 1 }
    pub fn split(&self) -> bool { !self.compact.get() && self.panes.len() > 1 }
    pub(crate) fn pane_ix(&self, pane: u64) -> Option<usize> { self.panes.iter().position(|p| p.id == pane) }
    /// Pane `pane`'s strip's scroll and scrollbar.
    pub(crate) fn strip_of(&self, pane: u64) -> std::rc::Rc<StripScroll> { self.strips.borrow_mut().entry(pane).or_default().clone() }
    pub(crate) fn focused(&self) -> usize { self.pane_ix(self.focus).unwrap_or(0) }
    /// The pane and place of tab `tab`.
    pub fn find(&self, tab: u64) -> Option<(usize, usize)> {
        self.panes.iter().enumerate().find_map(|(pi, p)| p.tabs.iter().position(|t| t.id == tab).map(|i| (pi, i)))
    }
    pub fn front(&self) -> u64 { let p = &self.panes[self.focused()]; p.tabs[p.active].id }
    pub(crate) fn double_click_closes(&self, tab: u64, clicks: usize) -> bool {
        clicks == 2 && self.strip() && self.front() == tab && !self.front_pinned()
    }
    pub(crate) fn front_pinned(&self) -> bool { let p = &self.panes[self.focused()]; p.tabs[p.active].pinned }
    /// The pages of the tabs behind.
    pub fn parked_pages(&self) -> Vec<String> { self.panes.iter().flat_map(|p| p.tabs.iter()).filter_map(|t| t.state.as_ref()?.current.clone()).collect() }
    /// Clear the layout on window close (`forget_on_close`), returning the pages open in the tabs
    /// behind; `window_closed` stops a later `on_app_quit` from overwriting what was just saved.
    pub fn close(&mut self) -> Vec<String> {
        let parked = self.parked_pages();
        *self = Layout { window_closed: true, ..Default::default() };
        parked
    }
    pub(crate) fn saved(&self, front: &Option<String>) -> Option<SavedNode> { (!self.window_closed).then(|| self.saved_node(&self.root, front)) }
    fn saved_node(&self, n: &Node, front: &Option<String>) -> SavedNode {
        match n {
            Node::Leaf(p) => {
                let Some(pane) = self.pane_ix(*p).map(|i| &self.panes[i]) else { return SavedNode::Pane { tabs: vec![], active: 0, focus: false } };
                let tabs = pane.tabs.iter().map(|t| SavedTab {
                    target: match &t.state { Some(s) => s.saved_target(), None => front.clone() },
                    pinned: t.pinned,
                }).collect();
                SavedNode::Pane { tabs, active: pane.active, focus: pane.id == self.focus }
            }
            Node::Split { axis, ratio, a, b } => SavedNode::Split { axis: *axis, ratio: *ratio, a: Box::new(self.saved_node(a, front)), b: Box::new(self.saved_node(b, front)) },
        }
    }
    pub fn leaves(&self) -> Vec<u64> { let mut v = vec![]; self.root.leaves(&mut v); v }
    /// The pane in the top-left corner.
    pub(crate) fn top_left(&self) -> u64 { let mut n = &self.root; loop { match n { Node::Leaf(p) => return *p, Node::Split { a, .. } => n = a } } }
    /// The pane in the top-right corner, under the window's caption buttons.
    pub(crate) fn top_right(&self) -> u64 { let mut n = &self.root; loop { match n { Node::Leaf(p) => return *p, Node::Split { axis, a, b, .. } => n = if *axis == Axis::Row { b } else { a } } } }
    /// Each pane's width when the panes share `total`.
    pub(crate) fn widths(&self, total: f32) -> std::collections::HashMap<u64, f32> {
        fn walk(n: &Node, w: f32, out: &mut std::collections::HashMap<u64, f32>) {
            match n {
                Node::Leaf(p) => { out.insert(*p, w); }
                Node::Split { axis: Axis::Row, ratio, a, b } => { walk(a, w * ratio, out); walk(b, w * (1. - ratio) - 1., out) }
                Node::Split { a, b, .. } => { walk(a, w, out); walk(b, w, out) }
            }
        }
        let mut out = Default::default();
        walk(&self.root, total, &mut out);
        out
    }
}

/// Where in `b` the point falls for a dropped tab: within a quarter of an edge, that edge.
pub(crate) fn zone_at(b: Bounds<Pixels>, p: Point<Pixels>) -> Zone {
    let fx = f32::from(p.x - b.origin.x) / f32::from(b.size.width).max(1.);
    let fy = f32::from(p.y - b.origin.y) / f32::from(b.size.height).max(1.);
    let edges = [(fx, Zone::Left), (1. - fx, Zone::Right), (fy, Zone::Top), (1. - fy, Zone::Bottom)];
    let (d, z) = edges.into_iter().fold((f32::MAX, Zone::Center), |m, e| if e.0 < m.0 { e } else { m });
    if d < 0.25 { z } else { Zone::Center }
}

/// The window's layout as written down (`Settings::tabs`).
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug, PartialEq))]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum SavedNode {
    Pane { tabs: Vec<SavedTab>, #[serde(default)] active: usize, #[serde(default)] focus: bool },
    Split { axis: Axis, ratio: f32, a: Box<SavedNode>, b: Box<SavedNode> },
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(crate) struct SavedTab { #[serde(default, skip_serializing_if = "Option::is_none")] pub(crate) target: Option<String>, #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub(crate) pinned: bool }

// Keep the actual selected tab, even if another tab shows the same document (#932).
pub(crate) fn restore_selection(tabs: &mut Vec<SavedTab>, active: usize, known: impl Fn(&Option<String>) -> bool) -> usize {
    let (mut original, mut kept, mut selected, mut gap) = (0, 0, None, 0);
    tabs.retain(|t| {
        let keep = known(&t.target);
        if original == active {
            gap = kept;
            selected = keep.then_some(kept);
        }
        if keep { kept += 1; }
        original += 1;
        keep
    });
    // If the selected file is unavailable, don't strand the user on an
    // empty tab or Trash while a saved page is still available.
    // As when closing the active tab, try the one after it, then the
    // preceding one. Do not jump back to a guide pinned at the far left.
    selected.unwrap_or_else(|| (gap..tabs.len()).chain((0..gap).rev())
        .find(|&i| tabs[i].target.as_deref().is_some_and(|id| id != TRASH && id != SETTINGS)).unwrap_or(0))
}


thread_local! {
    /// The tab being dragged by its strip, until the button comes up: GPUI's drag stays inside its
    /// window, so a tab let go outside it is moved from here (`tab_drag_watch`).
    pub(crate) static DRAGGING: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// A tab being dragged (by its strip).
#[derive(Clone)]
pub struct DraggedTab { pub tab: u64, pub(crate) title: SharedString, pub(crate) glyph: Glyph }
impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().h(px(30.)).max_w(px(TAB_MAX_W)).px(px(10.)).flex().items_center().gap(px(6.)).rounded(px(crate::design::geo().menu_row_r))
            .bg(theme::raised(Theme::bg_body())).shadow(crate::design::shadow::toast()).opacity(0.96)
            .font_family(theme::ui_family()).text_size(px(13.)).text_color(Theme::text())
            .child(self.glyph.el()).child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(self.title.clone())))
    }
}

/// Where a dragged tab lands on a pane: one of its edges splits it, the middle moves the tab in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone { Left, Right, Top, Bottom, Center }

#[derive(Clone)]
pub(crate) enum Glyph { Emoji(String), Icon(&'static str) }
impl Glyph {
    pub(crate) fn el(&self) -> AnyElement {
        match self {
            Glyph::Emoji(e) => div().flex_none().text_size(px(14.)).child(e.clone()).into_any_element(),
            Glyph::Icon(n) => icon(n, 16., Theme::icon()).flex_none().into_any_element(),
        }
    }
}

pub use crate::shell::OpenIn;

/// What `open_in` does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Landing { Front, Showing(u64), NewTab { front: bool }, Side, Window }

pub(crate) fn sidebar_open(view: View, current: Option<&str>, reading: Option<&str>, local: impl Fn(&str) -> bool) -> OpenIn {
    if view == View::Doc && current.into_iter().chain(reading).any(local) { OpenIn::Tab } else { OpenIn::Here }
}

/// Where `how` puts page `id`: the tabs drawn or not (a phone's width has one page), the tab in
/// front keeping its page or not (pinned, or 总是在新标签页打开文档) and what it shows, the tab
/// already showing `id` if any. `jump`: a plain click goes to that one too, so a page is not open twice.
pub(crate) fn landing(how: OpenIn, tabs_on: bool, pinned: bool, jump: bool, front: Option<&str>, showing: Option<u64>, id: &str) -> Landing {
    match how {
        OpenIn::Window => Landing::Window,
        _ if !tabs_on => Landing::Front,
        OpenIn::Here if pinned && front.is_some_and(|t| t != id) => showing.map_or(Landing::NewTab { front: true }, Landing::Showing),
        OpenIn::Here => showing.filter(|_| jump && front != Some(id)).map_or(Landing::Front, Landing::Showing),
        // a page a tab already shows brings that tab forward (Chrome's 切换到这个标签页)
        OpenIn::Tab | OpenIn::Behind => showing.map_or(Landing::NewTab { front: how == OpenIn::Tab }, Landing::Showing),
        OpenIn::Side => Landing::Side,
    }
}

impl Pane { pub(crate) fn clone_front(&self) -> u64 { self.tabs[self.active].id } }

/// `h`'s tabs moved `dx` sideways (negative: toward the last tab), within their ends; says whether they moved.
pub(crate) fn scroll_by(h: &ScrollHandle, dx: Pixels) -> bool {
    let (o, max) = (h.offset(), h.max_offset().x);
    let x = (o.x + dx).clamp(-max.max(px(0.)), px(0.));
    if x == o.x { return false }
    h.set_offset(point(x, o.y));
    true
}

/// The overlay scrollbar along a strip's foot (`design::scroll`'s thumb, laid across): it shows
/// while the pointer is over the tabs, while they scroll and while it is dragged, then fades; it
/// takes the pointer only where it shows, and takes no room.
pub(crate) fn strip_bar(sc: std::rc::Rc<StripScroll>) -> impl IntoElement {
    use crate::design::scroll::{BAR, HELD, HOVER, MIN, PAD, THUMB, paint_thumb, thumb_tone};
    let sc2 = sc.clone();
    canvas(
        move |_, window, _| {
            if sc.settle.get() > 0 { sc.settle.set(sc.settle.get() - 1); window.request_animation_frame(); }
            let h = &sc.handle;
            let area = h.bounds();
            let (view, max) = (area.size.width, h.max_offset().x);
            if max <= px(1.) { sc.grab.set(None); sc.shown.set(false); return None }
            let track = (view - px(2. * PAD)).max(px(1.));
            let w = (track * (view / (view + max))).max(px(MIN)).min(track);
            let offset = -h.offset().x;
            let left = area.left() + px(PAD) + (track - w) * (offset / max).clamp(0., 1.);
            let hitbox = (sc.shown.get() || sc.grab.get().is_some())
                .then(|| window.insert_hitbox(Bounds::new(point(left, area.bottom() - px(BAR)), size(w, px(BAR))), HitboxBehavior::BlockMouseExceptScroll));
            Some((area, left, w, track, max, offset, hitbox))
        },
        move |_, state, window, cx| {
            let sc = sc2;
            let Some((area, left, w, track, max, offset, hitbox)) = state else { return };
            let view = window.current_view();
            let held = sc.grab.get().is_some();
            let mouse = window.mouse_position();
            let over = area.contains(&mouse);
            sc.over.set(over);
            let on = hitbox.as_ref().is_some_and(|hb| hb.is_hovered(window));
            sc.on_thumb.set(on);
            if let Some(hb) = &hitbox { window.set_cursor_style(CursorStyle::Arrow, hb); }
            let a = sc.fade.step(over || held, f32::from(offset), window, cx);
            sc.shown.set(a > 0.);
            let tone = sc.tone.step(if held { HELD } else if on { HOVER } else { 0. }, window, cx);
            if a > 0. { paint_thumb(window, Bounds::new(point(left, area.bottom() - px(PAD + THUMB)), size(w, px(THUMB))), thumb_tone(tone, a)); }
            let redraw = move |window: &mut Window, cx: &mut App| { cx.notify(view); window.refresh(); };
            if let Some(hb) = hitbox {
                let sc = sc.clone();
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left || !hb.is_hovered(window) { return }
                    sc.grab.set(Some(ev.position.x - left));
                    cx.stop_propagation();
                    redraw(window, cx);
                });
            }
            window.on_mouse_event({
                let (sc, h) = (sc.clone(), sc.handle.clone());
                move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble { return }
                    match sc.grab.get() {
                        Some(dx) if ev.pressed_button == Some(MouseButton::Left) => {
                            let travel = (track - w).max(px(1.));
                            let f = ((ev.position.x - dx - area.left() - px(PAD)) / travel).clamp(0., 1.);
                            h.set_offset(point(-max * f, h.offset().y));
                            redraw(window, cx);
                        }
                        Some(_) => { sc.grab.set(None); redraw(window, cx); }
                        None if area.contains(&ev.position) != sc.over.get() => redraw(window, cx),
                        None => {}
                    }
                }
            });
            window.on_mouse_event({
                let sc = sc.clone();
                move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left && sc.grab.take().is_some() { redraw(window, cx); }
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Where a dragged page or tab would open: the sidebar's drop grey (the slot a row lands in), its
/// wash with an edge of the same grey, not the accent (group report, 2026-12-10).
/// A corner it shares with the window takes the window's own radius (`design::window_corners`): the
/// wash fills to the window's edge, cut by it as the page is, and its edge line runs `EDGE_IN` inside
/// at that radius less `EDGE_IN`, parallel to the window's edge and never cut by it (macOS's corner is
/// a continuous curve whose tail runs up to 0.4pt inside a circle of its radius: measured from a
/// `winshot` on macOS 27, 2026-12-10), so the line is as wide in the corners as along the sides.
pub(crate) fn drop_shade(d: Div, c: Corners<Pixels>) -> Div {
    const EDGE_IN: f32 = 1.;
    let less = |r: Pixels| (r - px(EDGE_IN)).max(px(0.));
    d.bg(Theme::sidebar_drop_slot()).rounded_tl(c.top_left).rounded_tr(c.top_right).rounded_br(c.bottom_right).rounded_bl(c.bottom_left)
        .child(div().absolute().inset(px(EDGE_IN)).border_1().border_color(Theme::sidebar_drop_slot())
            .rounded_tl(less(c.top_left)).rounded_tr(less(c.top_right)).rounded_br(less(c.bottom_right)).rounded_bl(less(c.bottom_left)))
}
/// The bar where a dragged page or tab joins a strip, in the sidebar's grey.
pub(crate) fn drop_bar() -> Hsla { crate::design::color::muted_foreground() }

#[cfg(test)]
mod tests {
    use super::{Anchors, Axis, Landing, Layout, OpenIn, Pane, SETTINGS, SavedNode, SavedTab, TRASH, Tab, View, landing, non_settings, saved_target_of, target_of};

    #[test]
    fn sidebar_keeps_a_standalone_file_even_while_reading_it() {
        for (front, reading) in [(Some("local"), None), (None, Some("local")), (Some("other"), Some("local"))] {
            let how = super::sidebar_open(View::Doc, front, reading, |id| id == "local");
            let click = |tabs, showing| landing(how, tabs, false, true, front, showing, "page");
            assert_eq!(click(true, None), Landing::NewTab { front: true });
            assert_eq!(click(true, Some(8)), Landing::Showing(8));
            assert_eq!(click(false, None), Landing::Front);
        }
        assert_eq!(super::sidebar_open(View::Doc, Some("ordinary"), None, |_| false), OpenIn::Here);
        assert_eq!(super::sidebar_open(View::Settings, Some("local"), None, |_| true), OpenIn::Here);
    }

    #[gpui::test]
    fn adopting_a_file_keeps_parked_edits_pending_reads_and_history(cx: &mut gpui::TestAppContext) {
        use crate::nav_history::Dir;
        cx.update(|cx| {
            let mut layout = Layout::default();
            let mut s = super::TabState::new(Some("next".into()), cx);
            s.current = Some("local".into());
            s.view = View::Doc;
            s.unsaved = true;
            s.status = crate::shell::SaveStatus::Saving;
            for id in ["prev", "local", "next"] { s.nav.visit(id); layout.visits.visit(id); }
            s.nav.target(Dir::Back, |_| true);
            s.nav.visit("local");
            layout.visits.target(Dir::Back, |_| true);
            layout.panes[0].tabs.push(Tab { id: 3, pinned: true, state: Some(Box::new(s)) });
            layout.panes[0].tabs.push(Tab { id: 4, pinned: false, state: Some(Box::new(super::TabState::new(Some("local".into()), cx))) });
            layout.closed.push(super::Closed { target: Some("local".into()), pane: 1, index: 0, pinned: false });
            layout.replace_id("local", "listed");
            let s = layout.panes[0].tabs[1].state.as_mut().unwrap();
            assert!(s.view == View::Doc && s.unsaved && matches!(s.status, crate::shell::SaveStatus::Saving));
            assert_eq!(s.current.as_deref(), Some("listed"));
            assert_eq!(s.target().as_deref(), Some("next"));
            assert_eq!(s.nav.at.as_deref(), Some("listed"));
            assert_eq!(s.nav.target(Dir::Forward, |_| true).as_deref(), Some("next"));
            assert_eq!(layout.visits.going, Some((Dir::Back, "listed".into())));
            layout.visits.visit("listed");
            assert_eq!(layout.visits.target(Dir::Back, |_| true).as_deref(), Some("prev"));
            assert_eq!(layout.panes[0].tabs[2].state.as_ref().unwrap().target().as_deref(), Some("listed"));
            assert_eq!(layout.closed[0].target.as_deref(), Some("listed"));
        });
    }

    #[gpui::test]
    fn parked_tab_restores_the_page_being_read_instead_of_its_predecessor(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut st = super::TabState::new(Some("large.md".into()), cx);
            st.view = View::Doc;
            st.current = Some("previous.md".into());
            assert_eq!(st.target().as_deref(), Some("large.md"));
            assert_eq!(st.saved_target().as_deref(), Some("large.md"));
            st.pending = Some(SETTINGS.into());
            assert_eq!(st.saved_target().as_deref(), Some("previous.md"));
            st.pending = None;
            assert_eq!(st.target().as_deref(), Some("previous.md"));
        });
    }

    #[test]
    fn restore_missing_active_tab_prefers_a_page_but_keeps_an_explicit_blank() {
        let mut tabs = [None, Some(TRASH), Some("offline"), Some("available")].map(|id|
            SavedTab { target: id.map(str::to_owned), pinned: false }).into_iter().collect::<Vec<_>>();
        let active = super::restore_selection(&mut tabs, 2, |id| id.as_deref() != Some("offline"));
        assert_eq!(tabs[active].target.as_deref(), Some("available"));
        assert_eq!(super::restore_selection(&mut tabs, 0, |_| true), 0);
        assert_eq!(super::restore_selection(&mut tabs, 1, |_| true), 1);
        assert_eq!(super::restore_selection(&mut tabs, 2, |_| false), 0);
        assert!(tabs.is_empty());
    }

    #[test]
    fn restore_missing_active_tab_prefers_its_neighbour_over_the_first_guide() {
        for (last, expected) in [("next", "next"), ("gone", "previous")] {
            let mut tabs = ["guide", "previous", "gone", last].map(|id|
                SavedTab { target: Some(id.into()), pinned: id == "guide" }).into_iter().collect::<Vec<_>>();
            let i = super::restore_selection(&mut tabs, 2, |id| id.as_deref() != Some("gone"));
            assert_eq!(tabs[i].target.as_deref(), Some(expected));
            assert!(tabs[0].pinned);
        }
    }

    #[test]
    fn tab_drop_uses_the_nearest_gap_including_after_the_last_tab() {
        use gpui::{Bounds, point, px, size};
        let tabs = [1, 2, 3].map(|id| (id, Bounds::new(point(px((id - 1) as f32 * 100.), px(0.)), size(px(118.), px(48.)))));
        for (x, target) in [(1., Some(1)), (58., Some(1)), (59., Some(2)), (158., Some(2)), (202., Some(3)), (291., None)] {
            let (before, line) = super::strip_gap(&tabs, px(x), px(0.));
            assert_eq!(before, target);
            assert_eq!(line, px((target.unwrap_or(4) - 1) as f32 * 100. + 9.));
        }
    }

    #[test]
    fn restore_duplicate_tab_after_removing_missing_files() {
        let mut tabs = ["missing", "same", "other", "same"].map(|id| SavedTab { target: Some(id.into()), pinned: false }).into_iter().collect::<Vec<_>>();
        tabs[3].pinned = true;
        let active = super::restore_selection(&mut tabs, 3, |id| id.as_deref() != Some("missing"));
        assert_eq!(active, 2);
        assert!(tabs[active].pinned);
        assert_eq!(super::restore_selection(&mut tabs, 20, |_| true), 0);
    }

    #[test]
    fn double_click_closes_only_a_visible_unpinned_front_tab() {
        let mut l = Layout::default();
        let first = l.front();
        assert!(!l.double_click_closes(first, 2));
        l.panes[0].tabs.push(Tab { id: 999, pinned: false, state: None });
        assert!(!l.double_click_closes(first, 1));
        assert!(l.double_click_closes(first, 2));
        assert!(!l.double_click_closes(first, 3));
        assert!(!l.double_click_closes(999, 2));
        l.panes[0].tabs[0].pinned = true;
        assert!(!l.double_click_closes(first, 2));
    }

    #[test]
    fn dragging_the_live_tab_keeps_its_editor_in_front() {
        let mut p = Pane { id: 10, tabs: (1..=3).map(|id| Tab { id, pinned: false, state: None }).collect(), active: 0, anchors: Anchors::default() };
        for (before, expected) in [(None, [2, 3, 1]), (Some(2), [1, 2, 3]), (Some(3), [2, 1, 3])] {
            let tab = p.tabs.remove(p.active);
            p.insert_at(tab, before, Some(1));
            assert_eq!(p.tabs[p.active].id, 1);
            assert_eq!(p.tabs.iter().map(|t| t.id).collect::<Vec<_>>(), expected);
        }
    }

    /// A pinned tab keeps its page (社群 2026-12-16: a link or a search result replaced it): what
    /// it would show opens in a new tab beside it, or in the tab already showing it; anything
    /// else it may still show itself (its own page again, the empty page it started on).
    #[test]
    fn a_pinned_tab_keeps_its_page() {
        let open = |how, pinned, front: Option<&str>, showing| landing(how, true, pinned, true, front, showing, "b");
        assert_eq!(open(OpenIn::Here, false, Some("a"), None), Landing::Front);
        assert_eq!(open(OpenIn::Here, true, Some("a"), None), Landing::NewTab { front: true });
        assert_eq!(open(OpenIn::Here, true, Some("a"), Some(7)), Landing::Showing(7), "the tab already on it comes forward");
        assert_eq!(open(OpenIn::Here, true, Some("b"), Some(1)), Landing::Front, "its own page");
        assert_eq!(open(OpenIn::Here, true, None, None), Landing::Front, "an empty pinned tab");
        assert_eq!(open(OpenIn::Here, true, Some(SETTINGS), None), Landing::NewTab { front: true }, "设置 over a pinned page");
    }

    #[test]
    fn finishing_a_read_keeps_its_slot_unless_another_page_was_pinned() {
        let finish = |pinned, front, showing| landing(OpenIn::Here, true, pinned, false, front, showing, "loaded");
        assert_eq!(finish(false, Some("previous"), Some(7)), Landing::Front);
        assert_eq!(finish(true, None, None), Landing::Front);
        assert_eq!(finish(true, Some("previous"), Some(7)), Landing::Showing(7));
        assert_eq!(finish(true, Some("previous"), None), Landing::NewTab { front: true });
    }

    /// A plain click on a page open in another tab goes there; back and forward stay in their own tab.
    #[test]
    fn a_page_already_open_is_not_opened_twice() {
        let open = |jump, front, showing| landing(OpenIn::Here, true, false, jump, front, showing, "b");
        assert_eq!(open(true, Some("a"), Some(7)), Landing::Showing(7));
        assert_eq!(open(true, Some("a"), None), Landing::Front);
        assert_eq!(open(true, Some("b"), Some(1)), Landing::Front, "its own page");
        assert_eq!(open(false, Some("a"), Some(7)), Landing::Front, "back and forward");
    }

    /// ⌘-click and a middle click leave a new tab behind, 在新标签页中打开 brings it forward, a tab
    /// already on the page comes forward instead (Chrome's 切换到这个标签页); 在右侧打开 and
    /// 在新窗口中打开 do what they say; with no tabs drawn (a phone) everything opens in place but a window.
    #[test]
    fn held_keys_and_menu_items_pick_the_tab() {
        let open = |how, showing| landing(how, true, false, true, Some("a"), showing, "b");
        assert_eq!(open(OpenIn::Behind, None), Landing::NewTab { front: false });
        assert_eq!(open(OpenIn::Tab, None), Landing::NewTab { front: true });
        assert_eq!(open(OpenIn::Tab, Some(3)), Landing::Showing(3));
        assert_eq!(open(OpenIn::Behind, Some(3)), Landing::Showing(3));
        assert_eq!(open(OpenIn::Side, None), Landing::Side);
        assert_eq!(open(OpenIn::Window, None), Landing::Window);
        for how in [OpenIn::Here, OpenIn::Tab, OpenIn::Behind, OpenIn::Side] {
            assert_eq!(landing(how, false, true, true, Some("a"), Some(3), "b"), Landing::Front, "{how:?} without tabs");
        }
        assert_eq!(landing(OpenIn::Window, false, false, true, None, None, "b"), Landing::Window);
        assert_eq!(OpenIn::held(true), OpenIn::Behind);
        assert_eq!(OpenIn::held(false), OpenIn::Here);
    }

    /// Every way a page opens (a link, a 双链, an @ 提及, a result, a 反向引用, a 子文档, a card, a row,
    /// a `quietmd://` link) goes through `open_in`, which keeps a pinned tab's page. `try_open` and
    /// `open_folder` replace the page in front whatever the tab: only these call them, each for a
    /// reason of its own. A new one belongs in `open_in`'s callers, not here.
    #[test]
    fn pages_open_through_open_in() {
        const ALLOWED: &[(&str, usize)] = &[
            // `open_in` itself, and a tab coming forward with the page it waited to show
            ("app/tabs.rs", 2),
            // `try_open`'s folder and 正文 turns; a deleted page's folder shown in its place; 退出 a board
            ("app.rs", 4),
            // `open_folder`'s 正文 turn and its wait for a save
            ("app/session/folder_nav.rs", 2),
            // the web's page as it was left, at load
            ("app/web_state.rs", 2),
            // a phone's: one page, no tabs (a card held over a folder, 返回, the folder list)
            ("app/session/card_drag.rs", 1), ("app/cloud/mod.rs", 1),
            // 三栏's column read through as Notes' list: the next note in the same tab, unless the tab
            // is pinned or another shows it (then `open_in`)
            ("app/session/three_pane.rs", 1),
            // a phone's page stack going back (‹, the edge swipe, the system's back)
            ("app/nav_history.rs", 1),
            // the release self-test: a folder hovered, a folder deleted while open
            ("selftest.rs", 2),
        ];
        fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, usize)>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, root, out); continue }
                if p.extension().is_none_or(|x| x != "rs") { continue }
                let text = std::fs::read_to_string(&p).unwrap();
                let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                let n = code.matches(".try_open(").count() + code.matches(".open_folder(").count();
                if n > 0 { out.push((p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"), n)); }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        // A later click can supersede either async request. Only resume the pending target.
        let app = std::fs::read_to_string(root.join("app.rs")).unwrap();
        for (name, pending) in [("download_then_open", "downloading"), ("load_then_open", "opening")] {
            let body = app.split_once(&format!("fn {name}(")).unwrap().1.split("\n    }").next().unwrap();
            let guard = format!("if w.{pending}.as_deref() != Some(target.as_str()) {{ return }}");
            let after = body.split_once(&guard).expect("check the pending target before resuming").1;
            assert_eq!(after.matches("w.resume_open(&target, window, cx)").count(), 1, "{name}");
        }
        let mut found = vec![];
        walk(&root, &root, &mut found);
        found.sort();
        let mut want: Vec<(String, usize)> = ALLOWED.iter().map(|(f, n)| (f.to_string(), *n)).collect();
        want.sort();
        assert_eq!(found, want, "a page opened with `try_open` / `open_folder` would replace a pinned tab's: use `open_in`");
    }

    #[test]
    fn cancelling_a_history_read_on_the_current_page_keeps_the_next_click_a_new_visit() {
        use crate::nav_history::{Dir, NavHistory};
        for dir in [Dir::Back, Dir::Forward] {
            let mut layout = Layout::default();
            let mut tab = NavHistory::default();
            for trail in [&mut tab, &mut layout.visits] {
                for id in ["folder", "A", "B", "C", "subfolder"] { trail.visit(id); }
                for id in ["C", "B"] {
                    assert_eq!(trail.target(Dir::Back, |_| true).as_deref(), Some(id));
                    trail.visit(id);
                }
                trail.target(dir, |_| true).unwrap();
            }
            let target = if dir == Dir::Back { "A" } else { "C" };
            let mut read = Some(target.to_string());
            assert!(!layout.cancel_other_read(&mut tab, &mut read, target));
            assert!(tab.going.is_some() && layout.visits.going.is_some());
            assert!(layout.cancel_other_read(&mut tab, &mut read, "B"));
            assert!(read.is_none());
            for trail in [&mut tab, &mut layout.visits] {
                assert!(trail.going.is_none());
                assert_eq!(trail.at.as_deref(), Some("B"));
                assert_eq!(trail.back, ["folder", "A"]);
                assert_eq!(trail.forward, ["subfolder", "C"]);
                trail.visit(target);
                assert!(!trail.can_go(Dir::Forward));
                assert_eq!(trail.target(Dir::Back, |_| true).as_deref(), Some("B"));
            }
        }
    }

    #[test]
    fn abandoning_a_read_keeps_the_newer_history_step() {
        use crate::nav_history::{Dir, NavHistory};
        let mut layout = Layout::default();
        let mut tab = NavHistory::default();
        for id in ["folder", "B", "C"] { tab.visit(id); }
        tab.target(Dir::Back, |_| true).unwrap();
        tab.visit("B");
        let mut read = tab.target(Dir::Back, |_| true);
        let next = tab.target(Dir::Forward, |_| true).unwrap();
        assert!(layout.cancel_other_read(&mut tab, &mut read, &next));
        assert_eq!(tab.going, Some((Dir::Forward, next.clone())));
        tab.visit(&next);
        assert_eq!(tab.target(Dir::Back, |_| true).as_deref(), Some("B"));
    }

    #[test]
    fn a_parked_folder_keeps_the_focused_panes_forward_history() {
        use crate::nav_history::{Dir, NavHistory};
        let mut layout = Layout::default();
        let mut tab = NavHistory::default();
        for id in ["first", "folder", "linked"] { layout.visits.visit(id); }
        assert_eq!(layout.visits.target(Dir::Back, |_| true).as_deref(), Some("folder"));
        layout.visits.visit("folder");
        layout.parked.set(true);
        layout.visit_folder(&mut tab, "default");
        assert_eq!(tab.at.as_deref(), Some("default"));
        assert_eq!(layout.visits.at.as_deref(), Some("folder"));
        assert_eq!(layout.visits.target(Dir::Forward, |_| true).as_deref(), Some("linked"));
        layout.visits.visit("linked");
        layout.parked.set(false);
        layout.visit_folder(&mut tab, "default");
        assert_eq!(layout.visits.target(Dir::Back, |_| true).as_deref(), Some("linked"));
        assert_eq!(tab.target(Dir::Back, |_| true), None);
    }

    /// #692: pages opened one after another in the same tab are each written down, 设置 left for one too.
    #[test]
    fn another_page_in_the_same_tab_is_a_change() {
        let mut l = Layout::default();
        let page = |s: &str| Some(s.to_string());
        assert!(!l.moved(page(super::SETTINGS)), "the first frame shows what was just read back");
        assert!(!l.moved(page(super::SETTINGS)));
        assert!(l.moved(page("a")));
        assert!(!l.moved(page("a")));
        assert!(l.moved(page("b")));
        assert!(l.moved(None), "the default page");
    }

    /// #692: quitting or closing from 设置 writes the page behind it instead of `view:settings`,
    /// and going into 设置 and back over the same page does not trigger a tab save.
    #[test]
    fn settings_keeps_the_page_behind_it_for_startup() {
        let (doc, folder) = (Some("doc-b".to_string()), Some("folder-1".to_string()));
        assert_eq!(target_of(View::Settings, &doc, &folder), Some(SETTINGS.into()));
        assert_eq!(saved_target_of(View::Settings, View::Doc, &doc, &folder), doc);
        assert_eq!(saved_target_of(View::Settings, View::Folder, &doc, &folder), folder);
        assert_eq!(saved_target_of(View::Settings, View::Default, &doc, &folder), None);
        assert_eq!(saved_target_of(View::Settings, View::Settings, &doc, &folder), None);
        assert_eq!(saved_target_of(View::Trash, View::Doc, &doc, &folder), Some(TRASH.into()));
        assert_eq!(non_settings(Some(SETTINGS.into())), None);
        assert_eq!(non_settings(Some(TRASH.into())), Some(TRASH.into()));
        assert_eq!(non_settings(doc.clone()), doc);

        let mut l = Layout::default();
        assert!(!l.moved(saved_target_of(View::Doc, View::Default, &doc, &folder)));
        assert!(!l.moved(saved_target_of(View::Settings, View::Doc, &doc, &folder)));
        assert!(!l.moved(saved_target_of(View::Doc, View::Doc, &doc, &folder)));
    }

    /// #692: `Layout::close` clears the window's panes after saving and marks `window_closed`, so a
    /// subsequent `on_app_quit` cannot overwrite the saved layout with a blank one-tab default.
    #[test]
    fn closing_the_window_freezes_what_was_saved() {
        let mut l = Layout::default();
        l.panes.push(Pane { id: 4, tabs: vec![Tab { id: 5, pinned: true, state: None }], active: 0, anchors: Anchors::default() });
        assert!(l.root.split(1, 4, Axis::Row, false));
        let front = Some("doc-b".to_string());
        assert_eq!(l.saved(&front), Some(SavedNode::Split {
            axis: Axis::Row, ratio: 0.5,
            a: Box::new(SavedNode::Pane { tabs: vec![SavedTab { target: front.clone(), pinned: false }], active: 0, focus: true }),
            b: Box::new(SavedNode::Pane { tabs: vec![SavedTab { target: front.clone(), pinned: true }], active: 0, focus: false }),
        }));
        l.close();
        assert!(l.window_closed);
        assert_eq!(l.saved(&front), None);
    }
}
