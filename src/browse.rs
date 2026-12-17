//! Optional sidebar browser. The file tree, its selection and its scroll handle stay untouched.
use crate::app::{View, Workspace};
use crate::browse_index::{BrowseIndex, BrowseRow};
use crate::design::{Pointer, color, icon, scroll};
use crate::input::{TextField, TextFieldEvent};
use crate::settings::{display_title, tr};
use crate::sidebar::{ROW_GAP, ROW_H, ROW_ICON, ROW_R, SB_X};
use crate::theme::Theme;
use crate::ui::{TipExt, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Browse {
    search_open: bool,
    properties_only: bool,
    tags: Pane,
    search: Option<(Entity<TextField>, Subscription)>,
    generation: Option<u64>,
    index: BrowseIndex,
    positions: HashMap<String, usize>,
}

#[derive(Default)]
struct Pane {
    expanded: HashSet<String>,
    rows: Option<Vec<BrowseRow>>,
    selected: Option<String>,
    summary: bool,
    tree: UniformListScrollHandle,
    results: UniformListScrollHandle,
    notes: UniformListScrollHandle,
}

impl Browse {
    pub(crate) fn show_tree(&mut self) { self.tags.selected = None; }

    fn refresh(&mut self, entries: &crate::entries::Entries) {
        if self.generation == Some(entries.generation()) { return }
        self.generation = Some(entries.generation());
        self.index = BrowseIndex::new(entries, self.properties_only);
        self.positions.clear();
        for (i, e) in entries.iter().enumerate().filter(|(_, e)| !e.meta.local()) {
            self.positions.entry(e.id.clone()).or_insert(i);
        }
        self.tags.rows = None;
    }
}

impl Workspace {
    pub(crate) fn render_browse(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let b = &mut self.browse;
        b.refresh(&self.entries);
        let panel = div().flex_1().min_h_0().flex().flex_col().overflow_hidden().gap(px(4.)).text_size(px(13.)).text_color(Theme::sidebar_text());
        let pane = &mut b.tags;
        if let Some((id, path)) = pane.selected.as_ref().and_then(|id| b.index.path(id).map(|path| (id, path))) {
            let count = b.index.notes(id).len();
            let summary = pane.summary;
            let mut style = div().flex().gap(px(2.));
            for (show, label) in [(false, tr("紧凑", "Compact")), (true, tr("摘要", "Summary"))] {
                style = style.child(tab(("browse-style", usize::from(show)), label, show == summary)
                    .on_click(cx.listener(move |w, _, _, cx| {
                        let pane = &mut w.browse.tags;
                        if pane.summary == show { return }
                        let y = -f32::from(pane.notes.0.borrow().base_handle.offset().y);
                        let first = (y / (note_height(pane.summary) + ROW_GAP)) as usize;
                        pane.notes.scroll_to_item_strict(first, ScrollStrategy::Top);
                        pane.summary = show;
                        cx.notify();
                    })));
            }
            let header = div().flex_none().mx(px(SB_X)).flex().flex_col().gap(px(4.))
                .child(div().flex().items_center().gap(px(4.))
                    .child(action("browse-back", "arrow-left", false).tip(tr("返回", "Back"), None)
                        .on_click(cx.listener(move |w, _, _, cx| { w.browse.tags.selected = None; cx.notify(); })))
                    .child(div().id("browse-path").flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).tip(path, None).child(ui_text(path.to_owned())))
                    .child(counter(count))).child(style);
            return panel.child(header).child(list("browse-notes", count, &pane.notes, cx.processor(move |w, range: std::ops::Range<usize>, _, cx| {
                let b = &w.browse;
                let pane = &b.tags;
                let Some(id) = &pane.selected else { return Vec::new() };
                let ids = b.index.notes(id);
                range.filter_map(|i| {
                    let e = w.entries.get(*b.positions.get(ids.get(i)?)?)?;
                    let active = w.view == View::Doc && w.current.as_ref() == Some(&e.id);
                    Some(note(e, active, summary, cx))
                }).collect()
            }))).into_any_element();
        }
        pane.selected = None;
        let mut search_row = None;
        let (field, _) = b.search.get_or_insert_with(|| {
            let field = cx.new(|cx| TextField::new("搜索", cx));
            let sub = cx.subscribe_in(&field, window, |w, field, event: &TextFieldEvent, window, cx| {
                match event {
                    TextFieldEvent::Changed => (),
                    TextFieldEvent::Cancel if field.read(cx).text.is_empty() => { w.browse.search_open = false; window.focus(&w.focus, cx); cx.notify(); return }
                    TextFieldEvent::Cancel => field.update(cx, |f, cx| f.set_text("", cx)),
                    _ => return,
                }
                w.browse.tags.rows = None;
                w.browse.tags.results = UniformListScrollHandle::new();
                cx.notify();
            });
            (field, sub)
        });
        let query = field.read(cx).query().trim().trim_start_matches('#').to_owned();
        let searching = !query.is_empty();
        let tools = div().flex_none().mx(px(SB_X)).flex().items_center().gap(px(2.))
                .child(div().flex_1().pl(px(8.)).font_weight(FontWeight::SEMIBOLD).child(ui_text(tr("标签", "Tags"))))
            .child(action("browse-search", "search", b.search_open).tip(tr("搜索", "Search"), None)
                .on_click(cx.listener(|w, _, window, cx| {
                    let b = &mut w.browse;
                    b.search_open = !b.search_open;
                    if let Some((field, _)) = &b.search {
                        if b.search_open { window.focus(&field.focus_handle(cx), cx); }
                        else {
                            field.update(cx, |f, cx| f.set_text("", cx));
                            b.tags.rows = None;
                            window.focus(&w.focus, cx);
                        }
                    }
                    cx.notify();
                })))
            .child(action("browse-properties", "view-settings", b.properties_only).tip(tr("只看属性标签", "Property tags only"), None)
                .on_click(cx.listener(|w, _, _, cx| {
                    w.browse.properties_only = !w.browse.properties_only;
                    w.browse.generation = None;
                    cx.notify();
                })));
        if b.search_open {
            search_row = Some(div().flex_none().mx(px(SB_X)).h(px(ROW_H)).rounded(px(ROW_R)).bg(Theme::sidebar_selected())
                .flex().items_center().pl(px(8.)).child(div().flex_1().min_w_0().flex().child(field.clone()))
                .child(action("browse-clear", "x", false).tip(tr("清除", "Clear"), None)
                    .on_click(cx.listener(|w, _, window, cx| {
                        if let Some((field, _)) = &w.browse.search {
                            field.update(cx, |f, cx| f.set_text("", cx));
                        }
                        w.browse.search_open = false;
                        w.browse.tags.rows = None;
                        window.focus(&w.focus, cx);
                        cx.notify();
                    }))));
        }
        let panel = panel.child(tools).children(search_row);
        let count = pane.rows.get_or_insert_with(|| b.index.rows(&query, &pane.expanded)).len();
        let scroll = if searching { &pane.results } else { &pane.tree };
        panel.child(list("browse-tree", count, scroll, cx.processor(move |w, range: std::ops::Range<usize>, _, cx| {
            let pane = &mut w.browse.tags;
            let Some(rows) = &pane.rows else { return Vec::new() };
            range.filter_map(|i| rows.get(i)).map(|row| node(row, searching, pane.expanded.contains(&row.id), cx)).collect()
        }))).into_any_element()
    }
}

fn tab(id: (&'static str, usize), label: &'static str, active: bool) -> Stateful<Div> {
    div().id(id).flex().min_w_0().items_center().h(px(ROW_H)).px(px(8.)).rounded(px(ROW_R)).cursor_control()
        .text_color(Theme::text_caption()).hover(|s| s.bg(Theme::sidebar_hover()))
        .when(active, |d| d.text_color(Theme::sidebar_text_on()).font_weight(FontWeight::SEMIBOLD).bg(Theme::sidebar_selected()))
        .child(div().truncate().child(ui_text(label)))
}

fn action(id: &'static str, glyph: &'static str, active: bool) -> Stateful<Div> {
    div().id(id).flex_none().size(px(ROW_H)).flex().items_center().justify_center().rounded(px(ROW_R)).cursor_control()
        .hover(|s| s.bg(Theme::sidebar_hover())).when(active, |d| d.bg(Theme::sidebar_selected()))
        .child(icon(glyph, 15., if active { Theme::link() } else { Theme::sidebar_text() }))
}

fn list(key: &'static str, count: usize, handle: &UniformListScrollHandle,
    rows: impl Fn(std::ops::Range<usize>, &mut Window, &mut App) -> Vec<Div> + 'static) -> Div {
    let area = div().relative().flex_1().min_h_0().flex().flex_col();
    if count == 0 { return area.items_center().pt(px(16.)).text_color(color::muted_foreground()).child(tr("无结果", "No results")) }
    area.child(uniform_list(key, count, rows).flex_1().min_h_0().track_scroll(handle))
        .child(scroll::bar(key, &handle.0.borrow().base_handle, 0.))
}

fn counter(n: usize) -> Div { div().flex_none().text_size(px(12.)).text_color(color::muted_foreground()).child(n.to_string()) }

fn slot(row: Stateful<Div>, h: f32) -> Div {
    div().w_full().h(px(h + ROW_GAP)).px(px(SB_X)).child(row.h(px(h)).w_full().flex().items_center().rounded(px(ROW_R)).pr(px(8.)))
}

fn node(row: &BrowseRow, searching: bool, expanded: bool, cx: &mut Context<Workspace>) -> Div {
    let id = row.id.clone();
    let mut line = div().id(SharedString::from(format!("browse-node-{id}"))).pl(px(row.depth.min(5) as f32 * 12.))
        .hover(|s| s.bg(Theme::sidebar_hover()));
    if row.has_children && !searching {
        let key = id.clone();
        line = line.child(div().id("browse-expand").flex_none().w(px(24.)).h_full().flex().items_center().justify_center().cursor_control()
            .child(icon(if expanded { "chevron-down" } else { "chevron-right" }, 12., Theme::sidebar_chevron()))
            .on_click(cx.listener(move |w, _, _, cx| {
                let pane = &mut w.browse.tags;
                if !pane.expanded.remove(&key) { pane.expanded.insert(key.clone()); }
                pane.rows = None;
                cx.notify();
            })));
    } else if !searching { line = line.child(div().flex_none().w(px(24.))); }
    let name = if searching { &row.path } else { &row.title };
    let open = div().id("browse-select").flex_1().min_w_0().h_full().flex().items_center().gap(px(6.)).cursor_control().tip(&row.path, None)
        .child(div().flex_none().text_color(color::muted_foreground()).child("#"))
        .child(div().flex_1().min_w_0().truncate().child(ui_text(name.clone()))).child(counter(row.count))
        .on_click(cx.listener(move |w, _, window, cx| {
            let pane = &mut w.browse.tags;
            pane.selected = Some(id.clone());
            pane.notes = UniformListScrollHandle::new();
            window.focus(&w.focus, cx);
            cx.notify();
        }));
    slot(line.child(open), ROW_H)
}

fn note_height(summary: bool) -> f32 { ROW_H + if summary { 20. } else { 0. } }

fn note(e: &crate::store::Entry, active: bool, summary: bool, cx: &mut Context<Workspace>) -> Div {
    let id = e.id.clone();
    let middle = id.clone();
    let title = display_title(&e.title);
    let mut text = div().flex_1().min_w_0().flex().flex_col().child(div().truncate().child(ui_text(title.clone())));
    if summary {
        let prefix: String = e.body.chars().take(256).collect();
        let snippet = prefix.lines().map(str::trim).find(|s| !s.is_empty() && *s != title).unwrap_or_default();
        text = text.child(div().truncate().text_size(px(12.)).text_color(color::muted_foreground()).child(ui_text(snippet.to_owned())));
    }
    let row = div().id(SharedString::from(format!("browse-note-{id}"))).pl(px(8.)).gap(px(6.)).cursor_control().tip(&title, None)
        .when(active, |d| d.bg(Theme::sidebar_selected()).text_color(Theme::sidebar_text_on()))
        .when(!active, |d| d.hover(|s| s.bg(Theme::sidebar_hover())))
        .child(icon("doc", ROW_ICON, color::muted_foreground()).flex_none()).child(text)
        .on_mouse_up(MouseButton::Middle, cx.listener(move |w, _, window, cx| w.open_in_new_tab(&middle, false, window, cx)))
        .on_click(cx.listener(move |w, ev: &ClickEvent, window, cx| {
            if ev.modifiers().secondary(cx) { w.open_in_new_tab(&id, false, window, cx); } else { w.open(&id, window, cx); }
        }));
    slot(row, note_height(summary))
}
