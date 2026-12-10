//! 搜索's 语义相关 (实验功能 › 语义搜索, branch exp/gemini-embedding; docs/design/semantic-search-gemini-2026-12-10.md):
//! while it is on, each top-level folder's index is brought up to date in the background
//! (`fdl_core::semantic::index_library`: only changed documents are read, only new content sent),
//! again every few minutes; a query typed into 搜索 is sent once it rests for 300 ms, its
//! vector kept, and the nearest blocks, pictures and files are listed under the word matches.
//! No key, offline, a failed call: only the word matches, no message.

use std::{cell::RefCell, collections::HashMap, path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::Duration};

use fdl_core::semantic::{self as sem, Item, Loaded, Progress};
use gpui::Context;

use crate::app::Workspace;

/// How long a query rests before it is sent.
const PAUSE: Duration = Duration::from_millis(300);
/// How often an index is brought up to date while the switch is on.
const AGAIN: Duration = Duration::from_secs(180);
/// Hits listed: at most 2 passages of a document, pictures and files each.
pub const SHOWN: usize = 7;
/// A 语义相关 row's height (fixed, so the list's spacers and the keyboard's scrolling can count it), and the heading's.
pub const ROW_H: f32 = 74.;
pub const HEAD_H: f32 = 36.;
/// A hit below this is not listed: nothing in the library is about the query.
const FLOOR: f32 = 0.45;

pub fn about() -> &'static str {
    crate::settings::tr("搜索时也按意思找文字和图片（跨语言）。开启后，文档的文字和图片会发送到 Google（Gemini API）生成向量，向量只存在这台电脑上。需要 Gemini API 密钥。",
        "Search also finds text and pictures by meaning, across languages. Turned on, your notes' text and pictures are sent to Google (Gemini API) to be embedded; the vectors stay on this computer. Needs a Gemini API key.")
}

#[derive(Clone)]
pub struct Hit { pub score: f32, pub top: String, pub item: Item }

#[derive(Default)]
struct State {
    /// The indexes as last loaded, each with its top-level folder's key.
    libs: Arc<Vec<(String, Loaded)>>,
    /// The pass running now: its progress per library, and how to stop it.
    running: Option<(Arc<Vec<Progress>>, Arc<AtomicBool>)>,
    /// A pass scheduled or running: a second isn't started.
    started: bool,
    key: Option<Option<String>>,
    vectors: HashMap<String, Vec<f32>>,
    /// The query last typed, and which turn it is (a later one cancels a waiting one).
    wanted: String,
    turn: u64,
    /// The hits of a query.
    shown: Option<(String, Vec<Hit>)>,
}

thread_local! { static ST: RefCell<State> = RefCell::default(); }

fn on() -> bool { crate::settings::prefs().semantic_search }

fn key() -> Option<String> {
    ST.with(|s| { let mut s = s.borrow_mut(); s.key.get_or_insert_with(sem::key).clone() })
}

/// The switch was flipped.
pub fn switched(w: &mut Workspace, on: bool, cx: &mut Context<Workspace>) {
    if on { ST.with(|s| s.borrow_mut().key = None); ensure(w, cx); return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if let Some((_, stop)) = s.running.take() { stop.store(true, Ordering::Relaxed); }
        s.shown = None;
        s.started = false;
    });
    cx.notify();
}

/// While the switch is on: the indexes loaded, and a pass started unless one is under way.
pub fn ensure(w: &mut Workspace, cx: &mut Context<Workspace>) {
    if !on() || ST.with(|s| s.borrow().started) { return; }
    let Some(key) = key() else { return };
    let roots: Vec<(String, PathBuf)> = w.store.top_folders().into_iter().filter(|r| r.3.is_none()).map(|r| (r.0, r.2)).collect();
    if roots.is_empty() { return; }
    let progress: Arc<Vec<Progress>> = Arc::new(roots.iter().map(|_| Progress::default()).collect());
    let stop = Arc::new(AtomicBool::new(false));
    ST.with(|s| { let mut s = s.borrow_mut(); s.started = true; s.running = Some((progress.clone(), stop.clone())); });
    // What is there already, to search while the pass runs.
    let r1 = roots.clone();
    let first = cx.background_spawn(async move { load_all(&r1) });
    cx.spawn(async move |_, cx| { let libs = first.await; cx.update(|_| ST.with(|s| { let mut s = s.borrow_mut(); if s.libs.is_empty() { s.libs = Arc::new(libs) } })); }).detach();
    let (p2, s2, r2) = (progress.clone(), stop.clone(), roots.clone());
    let pass = cx.background_spawn(async move {
        for (n, (_, root)) in r2.iter().enumerate() {
            if s2.load(Ordering::Relaxed) { break; }
            if let Err(e) = sem::index_library(root, &key, &p2[n], &s2) { log::warn!("semantic index {}: {e}", root.display()); }
        }
        load_all(&r2)
    });
    cx.spawn(async move |this, cx| {
        let libs = pass.await;
        let _ = this.update(cx, |_, cx| {
            ST.with(|s| { let mut s = s.borrow_mut(); s.libs = Arc::new(libs); s.running = None; s.shown = None; });
            cx.notify();
        });
        cx.background_executor().timer(AGAIN).await;
        let _ = this.update(cx, |w, cx| { ST.with(|s| s.borrow_mut().started = false); ensure(w, cx) });
    }).detach();
    // While it runs, 搜索's 「语义索引 N/M」 moves.
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(700)).await;
            let running = ST.with(|s| s.borrow().running.as_ref().is_some_and(|(p, _)| Arc::ptr_eq(p, &progress)));
            if this.update(cx, |w, cx| if w.search_open { cx.notify() }).is_err() || !running { break; }
        }
    }).detach();
}

fn load_all(roots: &[(String, PathBuf)]) -> Vec<(String, Loaded)> {
    roots.iter().filter_map(|(k, root)| {
        let id = fdl_core::store::Store::open_for_tools(root.clone()).ok()?.library_id();
        sem::load(&sem::dir_for(&id)).map(|l| (k.clone(), l))
    }).collect()
}

/// 「语义索引 N/M」 for 搜索's footer while the switch is on.
pub fn progress() -> Option<(usize, usize, bool)> {
    if !on() { return None; }
    ST.with(|s| {
        let s = s.borrow();
        match &s.running {
            Some((p, _)) => {
                let (d, t) = p.iter().fold((0, 0), |(d, t), p| (d + p.done.load(Ordering::Relaxed), t + p.total.load(Ordering::Relaxed)));
                Some((d, t.max(d), true))
            }
            None => { let n: usize = s.libs.iter().map(|(_, l)| l.items.len()).sum(); (n > 0).then_some((n, n, false)) }
        }
    })
}

/// 搜索's query changed: once it rests, its hits (`hits`).
pub fn typed(q: &str, cx: &mut Context<Workspace>) {
    if !on() { return; }
    let q = q.trim().to_string();
    let turn = ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.wanted == q { return None; }
        s.wanted = q.clone();
        s.turn += 1;
        Some(s.turn)
    });
    let Some(turn) = turn else { return };
    if q.chars().count() < 2 || q.starts_with('#') || q.starts_with("tag:") { return; }
    let Some(key) = key() else { return };
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(PAUSE).await;
        if ST.with(|s| s.borrow().turn) != turn { return; }
        let cached = ST.with(|s| s.borrow().vectors.get(&q).cloned());
        let v = match cached {
            Some(v) => Some(v),
            None => {
                let q2 = q.clone();
                let v = cx.background_spawn(async move { sem::embed_query(&key, sem::Query::Words(&q2), &Mutex::new(sem::Usage::default())).ok() }).await;
                if let Some(v) = &v { ST.with(|s| s.borrow_mut().vectors.insert(q.clone(), v.clone())); }
                v
            }
        };
        let Some(v) = v else { return };
        let libs = ST.with(|s| s.borrow().libs.clone());
        let mut per_doc: HashMap<(String, String), usize> = HashMap::new();
        let hits: Vec<Hit> = sem::nearest(&libs, &v, 60, None).into_iter().filter(|(s, _, _)| *s >= FLOOR)
            .filter(|(_, top, it)| it.kind != "text" || { let n = per_doc.entry(((*top).clone(), it.rel.clone())).or_default(); *n += 1; *n <= 2 })
            .take(SHOWN).map(|(score, top, item)| Hit { score, top: top.clone(), item: item.clone() }).collect();
        let _ = this.update(cx, |w, cx| {
            if ST.with(|s| s.borrow().turn) != turn { return; }
            ST.with(|s| s.borrow_mut().shown = Some((q, hits)));
            if w.search_sel.is_none() { w.search_sel = w.default_search_sel(cx).or(Some(0)); }
            cx.notify();
        });
    }).detach();
}

/// The hits for `q`, when they have come.
pub fn hits(q: &str) -> Vec<Hit> {
    if !on() { return vec![]; }
    ST.with(|s| match &s.borrow().shown { Some((sq, h)) if sq == q.trim() => h.clone(), _ => vec![] })
}

/// The entry a hit is in: its document (by id in its top-level folder, else by path).
pub fn entry_of(w: &Workspace, h: &Hit) -> Option<usize> {
    let doc = h.item.doc.as_deref()?;
    w.entries.iter().position(|e| e.top == h.top && e.id == doc)
        .or_else(|| w.entries.iter().position(|e| e.top == h.top && e.meta.rel == h.item.rel))
}

use gpui::{prelude::FluentBuilder, *};
use crate::theme::Theme;
use crate::ui::{ROW_RADIUS, ui_text};

impl Workspace {
    /// The 语义相关 section under the word matches, its rows numbered from `first` (keyboard selection).
    /// The heading, then a row per hit (each a child of the list, as the word matches' rows are).
    pub(crate) fn semantic_section(&self, q: &str, first: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hits = hits(q);
        if hits.is_empty() { return vec![]; }
        let mut d: Vec<AnyElement> = vec![div().flex_none().h(px(HEAD_H)).pt(px(2.)).px(px(12.)).flex().items_center().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption())
                .child(crate::settings::tr("语义相关", "Related by meaning")).into_any_element()];
        for (j, h) in hits.iter().enumerate() {
            let ix = first + j;
            let e = entry_of(self, h).map(|i| &self.entries[i]);
            let title = e.map(|e| crate::settings::display_title(&e.title)).unwrap_or_else(|| h.item.title.clone());
            let (lead, caption, body): (AnyElement, String, String) = match h.item.kind.as_str() {
                "text" => {
                    let body = h.item.text.strip_prefix(&h.item.heads).unwrap_or(&h.item.text).trim().replace('\n', " ");
                    let lead = match e { Some(e) => crate::search::entry_icon(e).into_any_element(), None => crate::search::doc_icon().into_any_element() };
                    (lead, h.item.heads.clone(), body)
                }
                "image" => {
                    let thumb = div().flex_none().w(px(56.)).h(px(42.)).mr(px(10.)).rounded(px(4.)).overflow_hidden().bg(Theme::fill_hover())
                        .child(img(PathBuf::from(h.item.file.clone().unwrap_or_default())).size_full().object_fit(ObjectFit::Cover));
                    let cap = if h.item.doc.is_some() { h.item.text.clone() } else { crate::settings::tr("没有文档引用的图片", "A picture no note shows").to_string() };
                    (thumb.into_any_element(), cap, String::new())
                }
                k => {
                    let what = match k { "pdf" => "PDF", "audio" => crate::settings::tr("音频", "Audio"), _ => crate::settings::tr("视频", "Video") };
                    (crate::search::doc_icon().into_any_element(), what.to_string(), h.item.rel.clone())
                }
            };
            let sel = self.search_sel == Some(ix);
            d.push(div().id(("search-semantic", ix)).flex_none().h(px(ROW_H)).pr(px(8.)).pl(px(12.)).flex().items_center().rounded(px(ROW_RADIUS)).cursor_default()
                .when(sel, |d| d.bg(Theme::fill_hover()))
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && w.search_sel != Some(ix) { w.search_sel = Some(ix); cx.notify(); }))
                .on_click(cx.listener(move |w, _, window, cx| w.pick_search(ix, window, cx)))
                .child(lead)
                .child(div().flex_1().min_w_0().flex().flex_col()
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text())
                        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title)))
                        .child(div().flex_none().text_size(px(11.)).text_color(Theme::text_caption()).child(format!("{:.2}", h.score))))
                    .when(!caption.is_empty(), |d| d.child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(caption))))
                    .when(!body.is_empty(), |d| d.child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.)).line_height(px(18.)).text_color(crate::design::color::foreground()).child(ui_text(body.chars().take(240).collect::<String>())))))
                .into_any_element());
        }
        d
    }

    /// Open semantic hit `j`: its document at the block (selected), a picture's block too.
    pub(crate) fn pick_semantic(&mut self, j: usize, q: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = hits(q).into_iter().nth(j) else { return };
        let Some(i) = entry_of(self, &h) else {
            self.show_toast(crate::settings::tr("这个文件不在任何文档里", "This file isn't in any note"), cx);
            return;
        };
        let id = self.entries[i].id.clone();
        self.close_search(window, cx);
        self.open(&id, window, cx);
        if let Some(ed) = &self.editor && self.current.as_deref() == Some(id.as_str()) {
            let path = h.item.block.clone();
            ed.update(cx, |e, cx| {
                let found = fdl_core::block_ref::items(&e.core.doc).into_iter().find(|it| it.path == path).map(|it| it.block.id);
                if let Some(b) = found {
                    e.scroll_to_block(b, cx);
                    e.core.block_sel = Some(fdl_core::editor::core::BlockSel { anchor: b, head: b });
                }
            });
            let f = ed.read(cx).focus.clone();
            window.focus(&f, cx);
        }
    }
}
