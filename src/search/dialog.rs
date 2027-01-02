//! 搜索's dialog (a page over the window on a phone): the field, 最近浏览 or the hits, the 标签
//! line, the options and 搜索范围. An entity of its own; the window gives it the pages it lists
//! (`entries`, the unsaved text of open pages in them) and opens what it picks (`SearchAsk`).
use crate::entries::Entries;
use crate::input::{TextField, TextFieldEvent};
use crate::l10n::display_title;
use crate::store::Entry;
use crate::design::{Button, ButtonSize, Dialog, Segment, Segmented, Separator, scrim};
use crate::theme::{self, Theme};
use crate::ui::{ROW_RADIUS, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::{cell::RefCell, rc::Rc};
use super::{INFO_INSET, MORE_H, PHONE_ROWS, PHONE_ROW_H, RECENT, ROW_H, SearchCache, SearchOptions, TAGS_SHOWN, TagChip, body_hit, clean_query, complete_tag, entry_icon, find_all, find_ci, hit_anchor, hit_line, last_tag, min_width, option_toggle, result_info, snippet, snippet_folded, snippet_text, summary_lines, summary_style, swap_last_tag, tag_counts, tag_level, tag_matches, tag_prefix};

// An external edit must not move an old note ahead of a recent visit.
// Modification time still orders a fresh library with no visits.
fn recent_key(opened: u64, modified: u64) -> std::cmp::Reverse<(u64, u64)> {
    std::cmp::Reverse((opened, modified))
}

/// What the dialog asks the window.
pub(crate) enum SearchAsk {
    /// Esc, 取消, a click outside.
    Close,
    /// Open page `id` where `how` says, at the hit `anchor` (term, line, nth) when there is one;
    /// `OpenIn::Behind` leaves the dialog open.
    Open { id: String, how: crate::shell::OpenIn, anchor: Option<(String, String, usize)> },
}

pub(crate) struct SearchDialog {
    /// The window's search field.
    pub(crate) field: Entity<TextField>,
    /// The pages listed, as the window holds them now.
    pub(crate) entries: Entries,
    store: crate::shared_store::SharedStore,
    pub(crate) sel: Option<usize>,
    menu: Option<(usize, Point<Pixels>)>,
    scroll: ScrollHandle,
    cache: RefCell<SearchCache>,
    scrollbar: Rc<crate::design::ScrollBar>,
    /// The size asked for (`Settings::search_size`), drawn as `dialog_size` fits it.
    size: Option<[f32; 2]>,
    drag: Option<EdgeDrag>,
    _sub: Subscription,
}

impl EventEmitter<SearchAsk> for SearchDialog {}

/// The dialog's size until it is dragged, and the least it is dragged to.
const SIZE: [f32; 2] = [540., 630.];
const MIN_SIZE: [f32; 2] = [420., 320.];
/// A resize strip along an edge: how far it reaches out of the dialog and into it.
const EDGE_OUT: f32 = 7.;
const EDGE_IN: f32 = 2.;

/// An edge or a corner being dragged.
#[derive(Clone, Copy)]
struct EdgeDrag {
    /// The way it pulls: −1 left / up, 1 right / down, 0 not along that axis.
    pull: [f32; 2],
    /// At the press: the pointer, the size drawn and the size asked for.
    from: Point<Pixels>,
    size: [f32; 2],
    kept: Option<[f32; 2]>,
}

impl EdgeDrag {
    /// The size with the pointer at `to`, an axis not pulled left as asked for (a small window may
    /// draw it smaller). The dialog stays centred, so it grows by twice the pointer's travel.
    fn size_at(&self, to: Point<Pixels>, view: Size<Pixels>) -> Option<[f32; 2]> {
        if to == self.from { return self.kept }
        let by = [f32::from(to.x - self.from.x), f32::from(to.y - self.from.y)];
        let asked = std::array::from_fn(|i| self.size[i] + 2. * self.pull[i] * by[i]);
        let (w, h) = dialog_size(Some(asked), view);
        let kept = self.kept.unwrap_or(SIZE);
        Some([if self.pull[0] == 0. { kept[0] } else { w }, if self.pull[1] == 0. { kept[1] } else { h }])
    }
}

/// The dialog's width and height in a window of `view`: as `asked`, 60 of the window left round it.
fn dialog_size(asked: Option<[f32; 2]>, view: Size<Pixels>) -> (f32, f32) {
    let [w, h] = asked.unwrap_or(SIZE);
    let (vw, vh) = (f32::from(view.width), f32::from(view.height));
    // Measure result rows and start a drag at the width Dialog actually draws.
    let max_w = (vw - 120.).max(SIZE[0]).min(crate::design::dialog::max_width(vw));
    (w.max(MIN_SIZE[0]).min(max_w.max(MIN_SIZE[0])), h.max(MIN_SIZE[1]).min(vh - 120.).max(200.))
}

impl SearchDialog {
    pub(crate) fn new(field: Entity<TextField>, store: crate::shared_store::SharedStore, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let sub = cx.subscribe_in(&field, window, |this, _, ev: &TextFieldEvent, window, cx| {
            match ev {
                TextFieldEvent::Changed => {
                    this.sel = this.default_search_sel(cx);
                    this.scroll.set_offset(point(px(0.), px(0.)));
                }
                TextFieldEvent::Tab => this.search_tab(window, cx),
                TextFieldEvent::Up => this.move_search_sel(-1, cx),
                TextFieldEvent::Down => this.move_search_sel(1, cx),
                TextFieldEvent::Submit => {
                    if let Some(ix) = this.sel {
                        this.pick_search(ix, crate::shell::OpenIn::Here, window, cx)
                    }
                }
                // ⌘Enter (Ctrl+Enter): in a new tab (Obsidian's 快速切换)
                TextFieldEvent::SecondarySubmit => {
                    if let Some(ix) = this.sel {
                        this.pick_search(ix, crate::shell::OpenIn::Tab, window, cx)
                    }
                }
                TextFieldEvent::Cancel => cx.emit(SearchAsk::Close),
                _ => {}
            }
            cx.notify();
        });
        SearchDialog { field, entries: Entries::default(), store, sel: None, menu: None, scroll: ScrollHandle::new(), cache: Default::default(), scrollbar: Default::default(), size: None, drag: None, _sub: sub }
    }

    /// Opened: an empty field, focused, the first row selected, the list at its top.
    pub(crate) fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sel = Some(0);
        self.size = self.store.settings().search_size;
        let phone = theme::compact(f32::from(window.viewport_size().width));
        self.field.update(cx, |s, cx| {
            // The dialog's query reads at body size, above the 13pt rows.
            s.size = 15.;
            s.line_height = 22.;
            // A phone's field, as iOS sets it.
            if phone { s.size = 16.; }
            s.set_text("", cx)
        });
        window.focus(&self.field.focus_handle(cx), cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn closed(&mut self) { self.menu = None; self.drag = None; }
}

impl Render for SearchDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_search(window, cx)
    }
}

impl SearchDialog {

    /// A result row's clicks: plain or ⌘ (`OpenIn::click`), the middle button for a tab behind, a
    /// right click for its menu.
    fn result_clicks(&self, d: Stateful<Div>, row: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        d.on_click(cx.listener(move |w, ev: &ClickEvent, window, cx| w.pick_search(row, crate::shell::OpenIn::click(&ev.modifiers(), cx), window, cx)))
            .on_mouse_up(MouseButton::Middle, cx.listener(move |w, _, window, cx| w.pick_search(row, crate::shell::OpenIn::Behind, window, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |w, ev: &MouseDownEvent, _, cx| { cx.stop_propagation(); w.sel = Some(row); w.menu = Some((row, ev.position)); cx.notify(); }))
    }

    /// A result's right-click menu: where to open it, as a sidebar row's menu words and orders it.
    fn search_result_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::design::{MenuItem, Popover};
        use crate::shell::OpenIn;
        let (row, pos) = self.menu?;
        let go = |id: &'static str, icon: &'static str, label: &'static str, how: OpenIn| MenuItem::new(id).icon(icon).label(label)
            .on_click(cx.listener(move |w, _, window, cx| w.pick_search(row, how, window, cx)));
        let menu = Popover::new("search-result-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.menu = None; cx.notify(); }))
            .child(go("sr-tab", "plus", crate::l10n::tr("在新标签页中打开", "Open in New Tab"), OpenIn::Tab))
            .child(go("sr-side", "page-width", crate::l10n::tr("在右侧打开", "Open to the Side"), OpenIn::Side))
            .when(!cfg!(any(target_family = "wasm", mobile)), |m| m.child(go("sr-window", "copy", crate::l10n::text("在新窗口中打开"), OpenIn::Window)));
        // over the dialog, in its scrim (already above the window)
        Some(anchored().anchor(Anchor::TopLeft).position(crate::design::menu::at_pointer(pos)).snap_to_window_with_margin(crate::design::menu::margin())
            .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(menu.fit(crate::design::room(pos, Anchor::TopLeft)))).into_any_element())
    }

    /// First result is selected; an empty result list has no selection.
    pub(crate) fn default_search_sel(&self, cx: &App) -> Option<usize> {
        (!self.search_results(cx).is_empty()).then_some(0)
    }

    /// Result `row` picked, opened where `how` says: Enter or a click here (a pinned tab keeps its
    /// page), ⌘Enter in a new tab; a ⌘ or middle click in a tab behind, the search left open for
    /// the next (a browser's way).
    pub(crate) fn pick_search(&mut self, row: usize, how: crate::shell::OpenIn, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let (q, o) = (self.search_query(cx), self.search_options());
        let Some(&(i, at)) = self.search_items(&q).get(row) else { return };
        let e = &self.entries[i];
        let id = e.id.clone();
        // Found in the body: open at that hit, selected (#64) — a further hit's
        // own (#467), else the first. A title hit opens where the document was
        // left, as before.
        let at = at.or_else(|| body_hit(e, &q, o).then_some(0));
        let anchor = at.and_then(|at| hit_anchor(&e.body, at, &q, o));
        cx.emit(SearchAsk::Open { id, how, anchor });
        cx.notify();
    }

    pub(crate) fn move_search_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.search_items(&self.search_query(cx)).len();
        if n == 0 { self.sel = None; return; }
        let next = match self.sel {
            Some(i) => (i as isize + delta).rem_euclid(n as isize) as usize,
            None if delta > 0 => 0,
            None => n - 1,
        };
        self.sel = Some(next);
        let title = usize::from(self.search_query(cx).is_empty());
        self.scroll.scroll_to_item(next + title);
        cx.notify();
    }

    /// Title hits first, then body hits; with no query, 最近浏览.
    pub fn search_results(&self, cx: &App) -> Vec<&Entry> {
        self.search_rows(&self.search_query(cx)).into_iter().map(|i| &self.entries[i]).collect()
    }

    /// The query: trimmed, invisible chars stripped, and lowercased unless 区分大小写.
    fn search_query(&self, cx: &App) -> String {
        if self.cache.borrow().options.case { clean_query(&self.field.read(cx).text, true) } else { clean_query(&self.field.read(cx).text, false) }
    }

    fn search_options(&self) -> SearchOptions {
        self.cache.borrow().options
    }

    /// Flip one toggle; the list starts over at its first hit.
    fn toggle_search_option(&mut self, flip: fn(&mut SearchOptions), window: &mut Window, cx: &mut Context<Self>) {
        flip(&mut self.cache.borrow_mut().options);
        self.sel = self.default_search_sel(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        window.focus(&self.field.focus_handle(cx), cx);
        cx.notify();
    }

    /// The entries the search leaves out: twins of others through a nested top-level folder (one
    /// row, the active one's: workspaces.md 2.6), and with 搜索范围 at the folder in front (#744)
    /// whatever another top-level folder holds.
    fn search_mask(&self) -> Vec<bool> {
        let top = self.store.active_top().unwrap_or_default();
        let mut mask = self.store.twins(&self.entries, &top);
        if self.search_options().here && self.search_scopes().is_some() {
            for (m, e) in mask.iter_mut().zip(&self.entries) { *m |= e.top != top; }
        }
        mask
    }

    /// The top-level folder in front's name, when there are others to leave out (#744).
    fn search_scopes(&self) -> Option<String> {
        let tops = self.store.shown_tops();
        if tops.len() < 2 { return None }
        let top = self.store.active_top()?;
        tops.into_iter().find(|t| t.0 == top).map(|t| t.1)
    }

    /// [`Self::search_results`] as indices into `entries`.
    fn search_rows(&self, q: &str) -> Vec<usize> {
        // A file in two nested top-level folders is one row: the active one's (workspaces.md 2.6).
        let twins = self.search_mask();
        if q.is_empty() {
            // An attachment opened in its own window belongs to its page, not to 最近浏览.
            let mut recent: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries[i].note.is_none() && !self.entries[i].meta.attachment() && !twins[i]).collect();
            recent.sort_by_key(|&i| recent_key(self.entries[i].meta.opened, self.entries[i].meta.modified));
            recent.truncate(RECENT);
            return recent;
        }
        self.cache.borrow_mut().rows(&self.entries, q, twins).rows.clone()
    }

    /// What the list shows for `q`, a row per item: each result's entry, and
    /// for a hit its further hits in the body (#467).
    fn search_items(&self, q: &str) -> Vec<(usize, Option<usize>)> {
        if q.is_empty() { return self.search_rows(q).into_iter().map(|i| (i, None)).collect() }
        let twins = self.search_mask();
        self.cache.borrow_mut().rows(&self.entries, q, twins).items.clone()
    }

    /// Each hit row's height for `q` (not empty): the summary's line count
    /// decides it, so only rows near the view need building.
    fn search_heights(&self, q: &str, info_w: f32, window: &Window) -> Vec<f32> {
        let twins = self.search_mask();
        let mut cache = self.cache.borrow_mut();
        let cache = &mut *cache;
        if let Some((font, w, h)) = &cache.rows(&self.entries, q, twins).heights && *font == theme::ui_family() && *w == info_w {
            return h.clone();
        }
        let SearchCache { docs, hits, ascii, options, .. } = cache;
        let o = *options;
        let hits = hits.as_mut().unwrap();
        let style = summary_style(window);
        let mut heights = Vec::with_capacity(hits.items.len());
        for &(i, at) in &hits.items {
            let d = &docs[i];
            if at.is_some() { heights.push(MORE_H); continue }
            heights.push(match snippet_text(&d.body, d.body_l(), q, o) {
                None => ROW_H,
                // Clearly wider than a line: two lines, cut by `summary_text` if longer.
                Some(text) if min_width(ascii, &text, &style, window) > info_w + 12. => ROW_H + 40.,
                // Else shaped as `summary_text` and the row will.
                Some(text) if summary_lines(&text, &style, &[], info_w, window) > 2 => ROW_H + 40.,
                Some(text) => {
                    let hits = find_all(&text, q, o);
                    ROW_H + 20. * summary_lines(&text, &style, &hits, info_w, window) as f32
                }
            });
        }
        hits.heights = Some((theme::ui_family(), info_w, heights.clone()));
        heights
    }

    /// Result `ix`, the entry at `i`.
    fn search_row(&self, i: usize, ix: usize, q: &str, info_w: f32, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let e = &self.entries[i];
        let o = self.search_options();
        let summary = match self.cache.borrow().docs.get(i) {
            Some(d) if d.holds(e) && !o.title_only => snippet_folded(&d.body, d.body_l(), q, o),
            _ => snippet(&e.body, q, o),
        };
        // Result indices match keyboard selection.
        let row = ix;
        div()
            .id(("search-hit", ix))
            .flex_none()
            .pt(px(8.))
            .pr(px(8.))
            .pb(px(8.))
            .pl(px(12.))
            .flex()
            .items_center()
            .rounded(px(ROW_RADIUS))
            .cursor_default()
            .when(self.sel == Some(row), |d| d.bg(Theme::fill_hover()))
            .on_hover(cx.listener(move |w, hovered: &bool, _, cx| {
                if *hovered && w.sel != Some(row) {
                    w.sel = Some(row);
                    cx.notify();
                }
            }))
            .map(|d| self.result_clicks(d, row, cx))
            .child(entry_icon(e))
            .child(result_info(e, crate::entries::path_line(&self.entries.folder_path(&e.id)), q, o, summary, info_w, window))
    }

    /// Item `ix`, a further hit of the entry at `i`, at `at` in its body (#467):
    /// its line, under the result's text column, opening the page at it.
    fn search_more_row(&self, i: usize, at: usize, ix: usize, q: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, hits) = hit_line(&self.entries[i].body, at, q, self.search_options());
        div()
            .id(("search-more", ix))
            .flex_none()
            .h(px(MORE_H))
            .pr(px(8.))
            // Under the summary: row padding 12 + icon 24 + 10.
            .pl(px(46.))
            .flex()
            .items_center()
            .rounded(px(ROW_RADIUS))
            .cursor_default()
            .when(self.sel == Some(ix), |d| d.bg(Theme::fill_hover()))
            .on_hover(cx.listener(move |w, hovered: &bool, _, cx| {
                if *hovered && w.sel != Some(ix) {
                    w.sel = Some(ix);
                    cx.notify();
                }
            }))
            .map(|d| self.result_clicks(d, ix, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(Theme::text_caption())
                    .child(ui_text(text).hits(hits, crate::design::color::foreground())),
            )
    }

    /// The tags the search offers now, and the tag they are nested under (#592): with nothing
    /// typed the top level (`读书`, not `读书/科幻`); with the search narrowed to a tag that has
    /// tags nested under it, those; while a `#…` or `tag:…` is typed, those it completes to.
    fn search_tags(&self, cx: &App) -> Option<(Option<String>, Vec<TagChip>)> {
        let raw = self.field.read(cx).text.clone();
        let twins = self.search_mask();
        let pages = || self.entries.iter().zip(&twins).filter(|(e, t)| !**t && e.note.is_none()).map(|(e, _)| e.tags.as_slice());
        let (under, list): (Option<String>, Vec<TagChip>) = if raw.trim().is_empty() {
            (None, tag_level(pages(), None))
        } else if let Some(t) = last_tag(&raw) {
            let list = tag_level(pages(), Some(t));
            if list.is_empty() { return None }
            // as the tag is written in the pages, not as typed
            let shown = list[0].tag.get(..t.len()).unwrap_or(t).to_string();
            (Some(shown), list)
        } else {
            let list = tag_matches(&tag_counts(pages()), tag_prefix(&raw)?).into_iter().map(|(t, n)| TagChip { label: t.clone(), tag: t, n, nested: false }).collect();
            (None, list)
        };
        let list: Vec<TagChip> = list.into_iter().take(TAGS_SHOWN).collect();
        (!list.is_empty()).then_some((under, list))
    }

    /// A chip of the 标签 line: a tag nested under the one searched for takes its place, any
    /// other is taken as `search_take_tag` takes it.
    fn search_pick_chip(&mut self, t: &str, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.field.read(cx).text.clone();
        if last_tag(&raw).is_some() && tag_prefix(&raw).is_none() { self.search_set(&swap_last_tag(&raw, t), window, cx) } else { self.search_take_tag(t, window, cx) }
    }

    /// The path over the chips (`标签 › 读书 › 科幻`): a part goes back up to that tag, 标签 to none.
    fn search_tag_up(&mut self, t: &str, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.field.read(cx).text.clone();
        self.search_set(&swap_last_tag(&raw, t), window, cx);
    }

    fn search_set(&mut self, next: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |s, cx| s.set_text(next, cx));
        window.focus(&self.field.focus_handle(cx), cx);
        self.sel = self.default_search_sel(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Take tag `t`: the search becomes for it (the word being typed, or added at the end).
    pub(crate) fn search_take_tag(&mut self, t: &str, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.field.read(cx).text.clone();
        let next = if tag_prefix(&raw).is_some() { complete_tag(&raw, t) } else if raw.trim().is_empty() { format!("tag:{t} ") } else { format!("{} tag:{t} ", raw.trim_end()) };
        self.field.update(cx, |s, cx| s.set_text(&next, cx));
        window.focus(&self.field.focus_handle(cx), cx);
        self.sel = self.default_search_sel(cx);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    /// Tab in the field: a tag being typed completes to the first it can be.
    pub(crate) fn search_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if tag_prefix(&self.field.read(cx).text).is_none() { return }
        if let Some((_, list)) = self.search_tags(cx) && let Some(c) = list.first() { let t = c.tag.clone(); self.search_take_tag(&t, window, cx) }
    }

    /// The 标签 line over the results: a chip per tag, how many pages beside it; a click
    /// searches for it. One line, cut at the dialog's edge: the rows carry each page's own tags.
    /// Nested tags (#592, `读书/科幻`) show a level at a time: a chip with tags under it leads on
    /// (›), and the path over the chips (`标签 › 读书`) goes back up.
    fn search_tag_section(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (under, list) = self.search_tags(cx)?;
        let mut chips = div().flex_1().min_w_0().flex().items_center().gap(px(6.)).overflow_hidden();
        for (i, c) in list.into_iter().enumerate() {
            let tag = c.tag.clone();
            let shown = if under.is_some() { c.label.clone() } else { format!("#{}", c.tag) };
            chips = chips.child(div().id(("search-tag", i)).flex_none().flex().items_center().gap(px(4.)).cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.search_pick_chip(&tag, window, cx) }))
                .child(crate::design::Badge::chip(shown, crate::editor::props::slot(&c.tag)).max_w(px(180.)))
                .child(div().text_size(px(11.)).text_color(Theme::text_caption()).child(c.n.to_string()))
                .when(c.nested, |d| d.child(icon("chevron-right", 10., Theme::text_caption()).ml(px(-2.)))));
        }
        let caption = |id: ElementId, text: String, live: bool, to: String| div().id(id).flex_none().text_size(px(12.)).line_height(px(18.))
            .text_color(if live { Theme::text_caption() } else { crate::design::color::foreground() })
            .when(live, |d| d.cursor_pointer().hover(|d| d.text_color(crate::design::color::foreground()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.search_tag_up(&to, window, cx) })))
            .child(text);
        let mut path = div().flex_none().flex().items_center().gap(px(4.));
        match &under {
            None => path = path.child(div().flex_none().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).child(crate::l10n::tr("标签", "Tags"))),
            Some(u) => {
                path = path.child(caption("search-tag-root".into(), crate::l10n::tr("标签", "Tags").into(), true, String::new()));
                let parts: Vec<&str> = u.split('/').collect();
                for (k, part) in parts.iter().enumerate() {
                    let to = parts[..=k].join("/");
                    path = path.child(icon("chevron-right", 10., Theme::text_caption()))
                        .child(caption(("search-tag-up", k).into(), part.to_string(), k + 1 < parts.len(), to));
                }
            }
        }
        Some(div().flex_none().h(px(36.)).px(px(12.)).flex().items_center().gap(px(10.)).child(path).child(chips))
    }

    fn render_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if theme::compact(f32::from(window.viewport_size().width)) { return self.render_search_page(window, cx); }
        let q = self.search_query(cx);
        let o = self.search_options();
        let has_text = !self.field.read(cx).text.is_empty();
        let results = self.search_items(&q);
        // over the list, not scrolling with it (the rows' heights and positions stay the list's own)
        let tags = self.search_tag_section(cx).map(|d| d.border_b_1().border_color(Theme::line_divider()));
        let (dialog_w, dialog_h) = dialog_size(self.size, window.viewport_size());
        let info_w = dialog_w - INFO_INSET;
        // Room for 搜索范围's track (#744) when there is a choice of folders.
        let footer_h = if self.search_scopes().is_some() { 44. } else { 36. };

        let input = div()
            .flex_none()
            .h(px(46.))
            .pl(px(12.))
            .pr(px(8.))
            .flex()
            .items_center()
            .child(
                // The glyph's ink fills 14.6 of the 16px box; Lucide's fills 20/24.
                div()
                    .relative()
                    .flex_none()
                    .size(px(16.))
                    .ml(px(4.))
                    .mr(px(10.))
                    .child(icon("search", 17.5, Theme::icon_muted()).absolute().top(px(-0.75)).left(px(-0.75))),
            )
            .child(div().flex_1().min_w_0().pl(px(2.)).flex().child(self.field.clone()))
            .when(has_text, |d| {
                d.child(Button::ghost("search-clear").icon("search-clear").sized(ButtonSize::Xs).ml(px(8.)).on_click(cx.listener(
                    |w, _, window, cx| {
                        w.field.update(cx, |s, cx| s.set_text("", cx));
                        window.focus(&w.field.focus_handle(cx), cx);
                        w.sel = Some(0);
                        w.scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    },
                )))
            })
            // Aa / ab / T: 区分大小写, 全词匹配, 只搜标题 — styled as 文档内查找's `.*`.
            .child(div().flex_none().ml(px(8.)).flex().items_center().gap(px(2.))
                .child(option_toggle("search-case", "Aa", false, o.case, crate::l10n::tr("区分大小写", "Match case"))
                    .on_click(cx.listener(|w, _, window, cx| w.toggle_search_option(|o| o.case = !o.case, window, cx))))
                .child(option_toggle("search-word", "ab", true, o.word, crate::l10n::tr("全词匹配", "Match whole word"))
                    .on_click(cx.listener(|w, _, window, cx| w.toggle_search_option(|o| o.word = !o.word, window, cx))))
                .child(option_toggle("search-title", "T", false, o.title_only, crate::l10n::tr("只搜标题", "Titles only"))
                    .on_click(cx.listener(|w, _, window, cx| w.toggle_search_option(|o| o.title_only = !o.title_only, window, cx)))));

        let mut list = div()
            .id("search-results")
            .flex_1()
            .min_h_0()
            .pt(px(4.))
            .px(px(6.))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        // the rows keep 6 from the side: while the list scrolls, the scrollbar's lane beside them
        list = self.scrollbar.make_room(list, 6.);
        if q.is_empty() && !results.is_empty() {
            list = list.child(
                div()
                    .flex_none()
                    .h(px(36.))
                    .pt(px(2.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(Theme::text_caption())
                    .child(crate::l10n::tr("最近浏览", "Recently viewed")),
            );
        }
        if results.is_empty() && !q.is_empty() {
            list = list.child(
                div()
                    .flex_none()
                    .m(px(8.))
                    .px(px(10.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(Theme::text_caption())
                    .child(crate::l10n::text("没有找到匹配的结果，尝试其他关键词进行搜索")),
            );
        }
        if q.is_empty() {
            for (ix, &(i, _)) in results.iter().enumerate() {
                list = list.child(self.search_row(i, ix, &q, info_w, window, cx).into_any_element());
            }
        } else {
            // Hits can number thousands: rows away from the view and the
            // selection (which a keyboard move scrolls to this frame) are
            // spacers of the row's height, so the scrollbar and scroll
            // positions stay the same.
            let heights = self.search_heights(&q, info_w, window);
            let view = dialog_h - 46. - 1. - footer_h;
            let top = -f32::from(self.scroll.offset().y);
            let (mut y, mut sel) = (4., None);
            if let Some(s) = self.sel.filter(|&s| s < heights.len()) {
                let (y0, y1) = (4. + heights[..s].iter().sum::<f32>(), 4. + heights[..=s].iter().sum::<f32>());
                // Off screen, it is scrolled to the top or bottom edge.
                if y0 < top || y1 > top + view { sel = Some((y0 - view, y1 + view)) }
            }
            for (ix, (&(i, at), &h)) in results.iter().zip(&heights).enumerate() {
                let near = |(a, b): (f32, f32)| y + h > a && y < b;
                list = if near((top - 100., top + view + 100.)) || sel.is_some_and(near) {
                    match at {
                        Some(at) => list.child(self.search_more_row(i, at, ix, &q, cx).into_any_element()),
                        None => list.child(self.search_row(i, ix, &q, info_w, window, cx).into_any_element()),
                    }
                } else {
                    list.child(div().flex_none().h(px(h)).into_any_element())
                };
                y += h;
            }
        }

        let footer = div()
            .flex_none()
            .h(px(footer_h))
            .pl(px(14.))
            .pr(px(8.))
            .flex()
            .items_center()
            // GPUI clips children to the dialog's rect, not its rounded corners.
            .rounded_b(px(crate::design::geo().dialog_r))
            .border_t_1()
            .border_color(Theme::line_divider())
            .bg(Theme::bg_overlay())
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(Theme::text_caption())
            .whitespace_nowrap()
            .overflow_hidden()
            .child(div().flex_1().min_w_0().overflow_hidden().child(ui_text(crate::l10n::tr("支持 ↑↓ 键选择、Enter 键打开", "Use ↑↓ to select, Enter to open"))))
            // 搜索范围 (#744): every top-level folder, or the one in front; with one there is no choice.
            .children(self.search_scopes().map(|name| {
                let here = o.here;
                Segmented::new("search-scope").flex_none()
                    .child(Segment::new(("search-scope", 0usize), crate::l10n::tr("全部文件夹", "All folders")).selected(!here)
                        .on_click(cx.listener(|w, _, window, cx| if w.search_options().here { w.toggle_search_option(|o| o.here = false, window, cx) })))
                    .child(Segment::new(("search-scope", 1usize), name).selected(here)
                        .on_click(cx.listener(|w, _, window, cx| if !w.search_options().here { w.toggle_search_option(|o| o.here = true, window, cx) })))
            }));

        // The dialog's shell only: the input row, list and footer run edge to edge.
        let modal = Dialog::new("search-dialog")
            .w(px(dialog_w))
            .h(px(dialog_h))
            .p_0()
            .gap_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(input)
            .child(Separator::new())
            .children(tags)
            // The thumb sits in the list's right padding (`make_room`), over no row.
            .child(div().flex_1().min_h_0().relative().flex().flex_col().child(list).child(self.scrollbar.render(&self.scroll)))
            .child(footer);

        let menu = self.search_result_menu(cx);
        deferred(
            scrim()
                .id("search-mask")
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(SearchAsk::Close)))
                // Its edges over it, the strips mostly outside it (the scrollbar keeps its lane).
                .child(div().relative().child(modal).children(self.resize_edges(cx)))
                .children(menu)
                .children(self.resize_overlay(cx)),
        )
        .with_priority(crate::design::layer::DIALOG)
        .into_any_element()
    }

    /// The strips the dialog is resized by: its four edges, and its corners over their ends.
    fn resize_edges(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let strip = |ix: usize, x: f32, y: f32| {
            let (thick, corner) = (EDGE_OUT + EDGE_IN, x != 0. && y != 0.);
            let len = if corner { EDGE_OUT + 10. } else { thick };
            div().id(("search-resize", ix)).absolute().occlude().cursor(edge_cursor([x, y]))
                .map(|d| if x < 0. { d.left(px(-EDGE_OUT)).w(px(len)) } else if x > 0. { d.right(px(-EDGE_OUT)).w(px(len)) } else { d.left_0().right_0() })
                .map(|d| if y < 0. { d.top(px(-EDGE_OUT)).h(px(len)) } else if y > 0. { d.bottom(px(-EDGE_OUT)).h(px(len)) } else { d.top_0().bottom_0() })
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let (w, h) = dialog_size(this.size, window.viewport_size());
                    this.menu = None;
                    this.drag = Some(EdgeDrag { pull: [x, y], from: ev.position, size: [w, h], kept: this.size });
                    cx.notify();
                }))
                .into_any_element()
        };
        [(-1., 0.), (1., 0.), (0., -1.), (0., 1.), (-1., -1.), (1., -1.), (-1., 1.), (1., 1.)].into_iter().enumerate().map(|(ix, (x, y))| strip(ix, x, y)).collect()
    }

    /// While an edge is dragged, a layer over the window keeps its cursor and follows the pointer
    /// (as the sidebar's `render_resize_overlay`).
    fn resize_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let drag = self.drag?;
        Some(div().id("search-resize-overlay").absolute().inset_0().occlude().cursor(edge_cursor(drag.pull))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, window, cx| {
                // The release can land before this layer exists.
                if ev.pressed_button != Some(MouseButton::Left) { return this.end_resize(cx) }
                this.size = drag.size_at(ev.position, window.viewport_size());
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_resize(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_resize(cx)))
            .into_any_element())
    }

    fn end_resize(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_none() { return }
        let mut s = self.store.settings();
        if s.search_size != self.size {
            s.search_size = self.size;
            let _ = self.store.save_settings(&s);
        }
        cx.notify();
    }

    /// A phone's search (`theme::compact`), as iOS searches: a page over the
    /// whole window, the field at the top with 取消 beside it, and the results
    /// below, each its title and one line (the hit in the text, or when it
    /// was modified). No keyboard hints, no selection: a row is tapped.
    fn render_search_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let size = window.viewport_size();
        let insets = window.insets();
        let (vw, vh) = (f32::from(size.width), f32::from(size.height));
        let (top, bottom, keyboard) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom), f32::from(insets.ime.bottom));
        let (q, o) = (self.search_query(cx), self.search_options());
        let has_text = !self.field.read(cx).text.is_empty();
        // Thousands of hits read no better on a phone; the first ones are what is looked at.
        let results: Vec<usize> = self.search_rows(&q).into_iter().take(PHONE_ROWS).collect();
        let field = div()
            .flex_1().min_w_0().h(px(36.)).px(px(10.)).flex().items_center().gap(px(6.))
            .rounded(px(10.)).bg(crate::design::color::muted())
            .child(icon("search", 16., Theme::text_caption()).flex_none())
            .child(div().flex_1().min_w_0().flex().child(self.field.clone()))
            .when(has_text, |d| d.child(Button::ghost("search-clear").icon("search-clear").sized(ButtonSize::Xs).on_click(cx.listener(|w, _, window, cx| {
                w.field.update(cx, |s, cx| s.set_text("", cx));
                window.focus(&w.field.focus_handle(cx), cx);
                w.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }))));
        let cancel = div().id("search-cancel").flex_none().h(px(36.)).pl(px(12.)).flex().items_center().cursor_pointer()
            .text_size(px(16.)).text_color(crate::design::color::foreground()).child(crate::l10n::text("取消"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SearchAsk::Close)));
        let mut list = div().id("search-results").flex_1().min_h_0().flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll).pb(px(if keyboard > 0. { 8. } else { bottom }));
        if q.is_empty() && !results.is_empty() {
            list = list.child(div().flex_none().px(px(16.)).pt(px(12.)).pb(px(4.)).text_size(px(13.)).text_color(Theme::text_caption()).child(crate::l10n::tr("最近浏览", "Recently viewed")));
        }
        if results.is_empty() && !q.is_empty() {
            list = list.child(div().flex_none().px(px(16.)).pt(px(16.)).text_size(px(14.)).line_height(px(20.)).text_color(Theme::text_caption()).child(crate::l10n::text("没有找到匹配的结果，尝试其他关键词进行搜索")));
        }
        for (ix, &i) in results.iter().enumerate() {
            let e = &self.entries[i];
            let title = display_title(&e.title);
            let title_hit = find_ci(&title, &q);
            let line = (!q.is_empty()).then(|| snippet(&e.body, &q, o)).flatten().map(|(t, _)| t)
                // As `extra_line`: the folders it is in (a top-level folder: nothing).
                .unwrap_or_else(|| crate::entries::path_line(&self.entries.folder_path(&e.id)));
            list = list.child(div().id(("search-hit", ix)).flex_none().h(px(PHONE_ROW_H)).pl(px(16.)).flex().items_center().gap(px(12.)).cursor_pointer()
                .on_click(cx.listener(move |w, _, window, cx| w.pick_search(ix, crate::shell::OpenIn::Here, window, cx)))
                .child(entry_icon(e))
                .child(div().flex_1().min_w_0().h_full().pr(px(16.)).flex().flex_col().justify_center().border_b_1().border_color(Theme::line_divider())
                    .child(div().text_size(px(16.)).line_height(px(22.)).text_color(Theme::text()).overflow_hidden().whitespace_nowrap().text_ellipsis()
                        .child(ui_text(title).hits(title_hit.into_iter().collect(), crate::design::color::foreground())))
                    .when(!line.is_empty(), |d| d.child(div().text_size(px(13.)).line_height(px(18.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis()
                        .child(ui_text(line))))));
        }
        // To the window's bottom edge, behind the keyboard too (its round corners show the page).
        let page = div().id("search-page").w(px(vw)).h(px(vh)).pt(px(top)).pb(px(keyboard)).flex().flex_col().bg(Theme::bg_body())
            .font_family(theme::ui_family())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex_none().px(px(16.)).py(px(8.)).flex().items_center().child(field).child(cancel))
            .child(list);
        deferred(anchored().position(point(px(0.), px(0.))).child(page)).with_priority(crate::design::layer::DIALOG).into_any_element()
    }
}

fn edge_cursor(pull: [f32; 2]) -> CursorStyle {
    match pull {
        [_, 0.] => CursorStyle::ResizeLeftRight,
        [0., _] => CursorStyle::ResizeUpDown,
        [x, y] if x == y => CursorStyle::ResizeUpLeftDownRight,
        _ => CursorStyle::ResizeUpRightDownLeft,
    }
}

#[cfg(test)]
mod tests {
    use super::{EdgeDrag, dialog_size};
    use gpui::{Pixels, Size, point, px, size};

    fn view(w: f32, h: f32) -> Size<Pixels> { size(px(w), px(h)) }

    #[test]
    fn recent_visits_outrank_external_edits_and_unopened_files() {
        let mut rows = [(0, 999), (10, 500), (0, 1000), (40, 2), (10, 600)];
        rows.sort_by_key(|&(opened, modified)| super::recent_key(opened, modified));
        assert_eq!(rows, [(40, 2), (10, 600), (10, 500), (0, 1000), (0, 999)]);
    }

    #[test]
    fn the_dialog_opens_as_dragged_and_fits_the_window() {
        assert_eq!(dialog_size(None, view(1600., 1000.)), (540., 630.));
        assert_eq!(dialog_size(None, view(480., 480.)), (448., 360.));
        assert_eq!(dialog_size(Some([900., 800.]), view(480., 480.)), (448., 360.));
        assert_eq!(dialog_size(Some([430., 400.]), view(480., 480.)), (430., 360.));
        assert_eq!(dialog_size(None, view(572., 750.)), (540., 630.));
        assert_eq!(dialog_size(Some([900., 800.]), view(1600., 1000.)), (900., 800.));
        assert_eq!(dialog_size(Some([900., 800.]), view(800., 600.)), (680., 480.));
        assert_eq!(dialog_size(Some([10., 10.]), view(1600., 1000.)), (420., 320.));
    }

    #[test]
    fn a_dragged_edge_follows_the_pointer() {
        let drag = |pull, kept| EdgeDrag { pull, from: point(px(100.), px(100.)), size: [540., 480.], kept };
        let at = |d: EdgeDrag, x, y| d.size_at(point(px(x), px(y)), view(1600., 1000.));
        assert_eq!(at(drag([1., 1.], None), 150., 130.), Some([640., 540.]));
        assert_eq!(at(drag([-1., -1.], None), 50., 70.), Some([640., 540.]));
        assert_eq!(at(drag([1., 0.], None), 5000., 100.), Some([1480., 630.]));
        // The height a small window cut to 480 stays the 800 asked for.
        assert_eq!(at(drag([1., 0.], Some([540., 800.])), 150., 300.), Some([640., 800.]));
        // A press let go where it was leaves the size as it was.
        assert_eq!(at(drag([1., 1.], None), 100., 100.), None);
        assert_eq!(at(drag([1., 1.], Some([900., 800.])), 100., 100.), Some([900., 800.]));
    }
}
