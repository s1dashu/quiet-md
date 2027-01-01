//! The folder selection belongs to the list. Reading a chapter inside a volume
//! must not narrow the selection from the whole book to that volume.
use crate::app::{Confirm, Workspace};
use crate::design::{Button, Pointer};
use crate::l10n::{display_title, tr};
use crate::page_order::{FolderSorts, Order, PageSort};
use crate::shell::View;
use crate::store::Entry;
use crate::theme::{self, Theme};
use crate::ui::{TipExt, TitleBarExt};
use gpui::{prelude::FluentBuilder, *};
use std::{collections::{HashMap, HashSet}, rc::Rc};

#[derive(PartialEq)]
struct Key {
    generation: (u64, u64),
    root: String,
    order: Order,
    overrides: Rc<FolderSorts>,
    direct: bool,
}

struct Note { id: String, index: usize, path: Rc<str> }

pub(crate) struct Notes {
    /// As drawn this frame: 0 when the column isn't shown (`render_notes`).
    pub(crate) width: f32,
    /// As dragged (`notes_width` in the library's settings).
    want: f32,
    pub(crate) dragging: bool,
    pub(crate) folder: Option<String>,
    pub(crate) focus: FocusHandle,
    list: ListState,
    rows: Vec<Note>,
    key: Option<Key>,
    selected: Option<usize>,
    /// Picked with ⌘ or ⇧ besides the open note (Finder's selection): what ⌫ and a drag take.
    picked: Vec<String>,
    /// Where a ⇧-click's run starts.
    anchor: Option<usize>,
    /// The "⋯" button's bounds, its menu hung from them.
    more: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    manual: bool,
    title: String,
}

impl Notes {
    pub(crate) fn new(want: Option<f32>, cx: &mut App) -> Self {
        Self { width: 0., want: want.unwrap_or(WIDTH).clamp(MIN, MAX), dragging: false, folder: None, focus: cx.focus_handle(), list: ListState::new(0, ListAlignment::Top, px(180.)),
            rows: vec![], key: None, picked: vec![], anchor: None, more: Default::default(), manual: true, selected: None, title: String::new() }
    }
}

fn collect(entries: &[Entry], key: &Key, order: Order) -> Vec<Note> {
    let tree = crate::tree::Tree::with_overrides(entries, Some(key.order), Some(&key.overrides));
    let index: HashMap<_, _> = entries.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let Some(&root) = index.get(key.root.as_str()) else { return vec![] };
    let mut stack = vec![(&entries[root], Rc::<str>::from(""))];
    let mut seen = HashSet::new();
    let mut rows = vec![];
    while let Some((e, path)) = stack.pop() {
        if !seen.insert(&e.id) { continue }
        if e.meta.folder.is_none() {
            rows.push(Note { id: e.id.clone(), index: index[e.id.as_str()], path });
            continue
        }
        if let Some(id) = &e.note && let Some(&i) = index.get(id.as_str()) {
            rows.push(Note { id: id.clone(), index: i, path: path.clone() });
        }
        for child in tree.children(Some(&e.id)).iter().rev() {
            if child.meta.folder.is_none() { stack.push((child, path.clone())); }
            else if !key.direct {
                let name = display_title(&child.title);
                stack.push((child, if path.is_empty() { name.into() } else { format!("{path} / {name}").into() }));
            }
        }
    }
    if order.field != PageSort::Manual { rows.sort_by(|a, b| order.cmp(&entries[a.index], &entries[b.index])); }
    rows
}

fn excerpt(body: &str, title: &str) -> String {
    let start: String = body.chars().take(480).collect();
    start.lines().map(str::trim).filter(|s| !s.is_empty()).skip_while(|s| s.trim_start_matches('#').trim() == title.trim())
        .flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ")
}

/// The column's width beside the sidebar, `room` the window's width less the sidebar's: as
/// dragged while the note keeps `NOTE_MIN`; a narrower window takes from the note first, then
/// from the column down to `MIN`, then puts the column away (Notes, Bear).
fn width(room: f32, want: f32) -> f32 {
    let w = want.min(room - NOTE_MIN);
    if w < MIN { 0. } else { w }
}

/// The column's default, narrowest and widest (dragged), and the least the note keeps beside it.
const WIDTH: f32 = 280.;
const MIN: f32 = 220.;
const MAX: f32 = 440.;

/// Whether the header has room for the folder's name, and for its count after it, in a column `w`
/// wide whose name starts at `left`: the count goes first, then the name, never under the buttons.
fn head_fits(w: f32, left: f32, count: usize) -> (bool, bool) {
    let room = w - left - (3. * 6. + 2. * 28. + 8.) - 12.;
    let number = 6. + 8. * count.to_string().len() as f32;
    (room >= 40., room >= 40. + number)
}
const NOTE_MIN: f32 = 420.;

// The glass is transparent. Move with the page so the sidebar never paints under the list.
fn notes_pane(width: f32, slide: Option<f32>) -> Stateful<Div> {
    div().id("notes-pane").flex_none().w(px(width)).h_full().flex().flex_col().overflow_hidden()
        .when_some(slide, |d, x| d.relative().left(px(x)))
}

impl Workspace {
    fn note_rows(&mut self, root: String, direct: bool, cx: &App) {
        let page = self.folder_page.read(cx);
        let key = Key { generation: self.list_key(), order: page.order(), overrides: page.overrides().clone(), root, direct };
        if self.notes.key.as_ref() == Some(&key) { return }
        let order = self.level_order(Some(&key.root), cx);
        let rows = collect(&self.entries, &key, order);
        let n = &mut self.notes;
        if n.folder.as_ref() != Some(&key.root) {
            n.list.reset_with_uniform_height(rows.len(), px(96.));
            n.selected = None;
            n.picked.clear();
            n.anchor = None;
        } else if rows.len() != n.rows.len() || rows.iter().zip(&n.rows).any(|(a, b)| a.id != b.id || a.path != b.path) {
            // made, put away, moved or renamed here: the rows measured again, the scroll kept
            n.list.splice(0..n.rows.len(), rows.len());
            n.picked.retain(|id| rows.iter().any(|r| &r.id == id));
        }
        n.title = self.entries.iter().find(|e| e.id == key.root).map(|e| display_title(&e.title)).unwrap_or_default();
        n.folder = Some(key.root.clone());
        n.rows = rows;
        n.manual = order.field == PageSort::Manual;
        n.key = Some(key);
    }

    /// The keys on the column: ↑↓ the next note (⇧ picking the run), ↩ or ⇥ into the note, F2 its
    /// name, ⌘⌫ or ⌦ to the trash, ⇧F10 its menu, ⌘A every note here. Esc goes to the note, as from
    /// the sidebar (`escape_to_page`).
    fn notes_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.rename.is_some() || self.row_menu.is_some() || self.confirm.is_some() { return false }
        let m = &k.modifiers;
        let n = &self.notes;
        let at = n.selected;
        let id_at = |i: usize| n.rows.get(i).map(|r| r.id.clone());
        match k.key.as_str() {
            "up" | "down" if !m.platform && !m.control && !m.alt => {
                let last = n.rows.len().saturating_sub(1);
                let next = if k.key == "up" { at.map_or(0, |i| i.saturating_sub(1)) } else { at.map_or(0, |i| (i + 1).min(last)) };
                let Some(id) = id_at(next) else { return true };
                if m.shift {
                    let from = n.anchor.or(at).unwrap_or(next);
                    let run: Vec<String> = (from.min(next)..=from.max(next)).filter_map(id_at).collect();
                    self.notes.anchor = Some(from);
                    self.notes.picked = run;
                } else { self.notes.picked.clear(); self.notes.anchor = None; }
                self.read_note(&id, window, cx);
                true
            }
            "enter" | "tab" if !m.modified() => { self.focus_page(window, cx); true }
            "f2" if !m.modified() => { if let Some(id) = at.and_then(id_at) { self.start_rename(&id, window, cx); } true }
            "backspace" if m.platform && !m.shift => { self.notes_delete(window, cx); true }
            "delete" if !m.modified() => { self.notes_delete(window, cx); true }
            "a" if m.secondary(cx) && !m.shift && !m.alt => {
                self.notes.picked = n.rows.iter().map(|r| r.id.clone()).collect();
                cx.notify();
                true
            }
            "f10" if m.shift && !m.platform && !m.control && !m.alt => { self.notes_menu_at_row(window, cx); true }
            "menu" => { self.notes_menu_at_row(window, cx); true }
            _ => false,
        }
    }

    /// What ⌫ and a drag take: the picked notes, else the open one.
    fn notes_taken(&self) -> Vec<String> {
        let n = &self.notes;
        if n.picked.len() > 1 { return n.picked.clone() }
        n.selected.and_then(|i| n.rows.get(i)).map(|r| vec![r.id.clone()]).unwrap_or_default()
    }

    fn notes_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.notes_taken().as_slice() {
            [] => {}
            [id] => { let id = id.clone(); self.ask_delete(&id, window, cx); }
            ids => { self.confirm = Some(Confirm::Delete { ids: ids.to_vec(), batch: true }); cx.notify(); }
        }
    }

    /// ⇧F10: the open note's menu, hung under its row's start as the sidebar's is.
    fn notes_menu_at_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.notes.selected else { return };
        let Some(b) = self.notes.list.bounds_for_item(i) else { return };
        let Some(id) = self.notes.rows.get(i).map(|r| r.id.clone()) else { return };
        self.row_menu = Some(self.row_menu_at(id, point(b.left() + px(24.), b.bottom()), false, window));
        cx.notify();
    }

    /// A click on a row: ⌘ picks it as well (or lets it go), ⇧ the run from the last one picked
    /// (Finder's list), else the note opens and is the only one picked.
    fn note_click(&mut self, i: usize, m: &Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.notes.rows.get(i).map(|r| r.id.clone()) else { return };
        let n = &mut self.notes;
        if m.secondary(cx) {
            if n.picked.is_empty() && let Some(open) = n.selected.and_then(|s| n.rows.get(s)) { n.picked.push(open.id.clone()); }
            if let Some(p) = n.picked.iter().position(|x| *x == id) { n.picked.remove(p); } else { n.picked.push(id); }
            n.anchor = Some(i);
            window.focus(&n.focus, cx);
            return cx.notify()
        }
        if m.shift {
            let from = n.anchor.or(n.selected).unwrap_or(i);
            n.picked = (from.min(i)..=from.max(i)).filter_map(|j| n.rows.get(j).map(|r| r.id.clone())).collect();
            n.anchor = Some(from);
            window.focus(&n.focus, cx);
            return cx.notify()
        }
        n.picked.clear();
        n.anchor = Some(i);
        self.read_note(&id, window, cx);
    }

    fn read_note(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let how = self.sidebar_open_in(id);
        let ok = if how == crate::shell::OpenIn::Tab || self.tabs.front_pinned() || self.tab_showing(id).is_some() {
            self.open_in(id, how, window, cx)
        } else { self.try_open(id, window, cx) };
        if ok { window.focus(&self.notes.focus, cx); cx.notify(); }
        ok
    }

    pub(crate) fn browse_folder(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.note_rows(id.into(), crate::prefs::note_layout().1, cx);
        let keep = self.current.as_ref().filter(|id| self.view == View::Doc && self.notes.rows.iter().any(|r| &r.id == *id));
        let first = keep.cloned().or_else(|| self.notes.rows.first().map(|r| r.id.clone()));
        if let Some(first) = first { self.read_note(&first, window, cx); }
        else { self.open_in(id, self.sidebar_open_in(id), window, cx); }
        if crate::prefs::prefs().folder_name_unfolds { self.sidebar.update(cx, |s, _| s.expanded.insert(id.into())); }
        self.sidebar.update(cx, |s, _| s.here_from = None);
        cx.notify();
    }

    pub(crate) fn render_notes(&mut self, slide: Option<f32>, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (enabled, direct) = crate::prefs::note_layout();
        let previous = self.notes.width;
        self.notes.width = 0.;
        if !cfg!(mobile) && enabled && !self.drawer(window) && !self.focus_mode.on() && matches!(self.view, View::Doc | View::Folder) {
            self.notes.width = width(f32::from(window.viewport_size().width) - self.sidebar_room(window), self.notes.want);
        }
        if self.notes.width == 0. {
            if previous > 0. {
                self.sidebar.update(cx, |s, _| s.here_from = None);
                if self.notes.focus.is_focused(window) { window.focus(&self.focus, cx); }
            }
            return None
        }
        let before = self.notes.folder.clone();
        let current = (self.view == View::Doc).then(|| self.current.clone()).flatten();
        let root = if self.view == View::Folder { self.folder_current.clone() } else { before.clone() };
        if let Some(root) = root { self.note_rows(root, direct, cx); }
        let find = |n: &Notes| {
            let id = current.as_ref()?;
            n.selected.filter(|&i| n.rows.get(i).is_some_and(|r| &r.id == id)).or_else(|| n.rows.iter().position(|r| &r.id == id))
        };
        let mut at = find(&self.notes);
        if at.is_none() && let Some(id) = current.as_ref() {
            let parent = self.entries.iter().find(|e| &e.id == id).and_then(|e| e.meta.parent.clone());
            if let Some(parent) = parent {
                self.note_rows(parent, direct, cx);
                at = find(&self.notes);
            } else {
                self.notes.width = 0.;
                self.sidebar.update(cx, |s, _| s.here_from = None);
                return None
            }
        }
        let n = &mut self.notes;
        if previous == 0. || before != n.folder { self.sidebar.update(cx, |s, _| s.here_from = None); }
        if let Some(i) = at && (n.selected != at || previous == 0.) { n.list.scroll_to_reveal_item(i); }
        n.selected = at;
        let count = n.rows.len();
        // A title bar as the sidebar's and the note's are: its blank drags the window and a double
        // click zooms it; the folder's name opens its page. With the sidebar put away it is the
        // window's corner, as Notes' and Mail's list is: the traffic lights, then 展开侧栏 where the
        // page header has it in two columns, then the folder, on the one top line with the tabs.
        let lights = !self.sidebar_open;
        let folder = n.folder.clone();
        let (named, counted) = head_fits(n.width, if lights { theme::traffic_lights_w() + 4. + 28. + 6. } else { PAD_X + ROW_X - 6. }, count);
        let (new_in, more_in, more_at) = (n.folder.clone(), n.folder.clone(), n.more.clone());
        let record = n.more.clone();
        let header = div().id("notes-header").flex_none().flex().items_center().gap(px(6.)).h(px(if lights { crate::tabs::STRIP_H } else { crate::design::HEADER_H }))
            // beside the lights, laid as the tab strip is: its top kept, its content centred on the
            // lights' line (HEADER_H / 2), whatever height the strip has
            .when(lights, |d| d.pt(px(crate::tabs::STRIP_TOP)).pb(px(crate::tabs::STRIP_H - crate::design::HEADER_H + crate::tabs::STRIP_TOP)))
            .pl(px(if lights { theme::traffic_lights_w() } else { PAD_X + ROW_X - 6. })).pr(px(8.)).title_bar()
            .when(lights, |d| d.child(crate::ui::sidebar_opener("open-sidebar-notes").ml(px(4.)).no_drag().icon(crate::sidebar::toggle_glyph(false))
                .tip(tr("展开侧栏", "Show sidebar"), Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
                .on_click(cx.listener(|w, _, _, cx| w.set_sidebar(true, cx)))))
            .when(named, |d| d.child(div().id("notes-folder").no_drag().min_w_0().overflow_hidden().flex().items_baseline().gap(px(6.)).px(px(6.)).py(px(3.)).rounded(px(crate::sidebar::ROW_R)).cursor_control()
                .hover(|s| s.bg(Theme::sidebar_hover()))
                .child(div().min_w_0().truncate().text_size(px(theme::ui_font())).font_weight(FontWeight::MEDIUM).text_color(Theme::sidebar_text_on()).child(n.title.clone()))
                .when(counted, |d| d.child(div().flex_none().text_size(px(theme::ui_font_small())).text_color(Theme::notes_secondary()).child(count.to_string())))
                .tip(tr("打开文件夹", "Open Folder"), None)
                .on_click(cx.listener(move |w, _, window, cx| { if let Some(id) = &folder { w.open(id, window, cx); } }))))
            .child(div().flex_1())
            // the 新建 menu a folder's "+" opens in the sidebar and on its page (`folders::CreateMenu`),
            // making in this folder; what it makes opens, so the column lights it
            .child({
                let open = self.create.read(cx).open_from("notes-new");
                Button::ghost("notes-new").on_wash().no_drag().relative().icon("plus").has_popup().selected(open)
                    .child(self.folder_page.read(cx).track("notes-new"))
                    .tip(tr("新建", "New"), None)
                    .on_click(cx.listener(move |w, _, window, cx| {
                        let (Some(f), Some(b)) = (new_in.clone(), w.folder_page.read(cx).anchor("notes-new")) else { return };
                        w.row_menu = None;
                        let pos = crate::design::hang(b, crate::design::Align::End, None).0;
                        w.set_create_menu(if open { None } else { Some((Some(f), pos, "notes-new".into())) }, window, cx);
                    }))
            })
            // the folder's own menu, as its row's "⋯" in the sidebar: 排序 (the folder's own or the
            // one above it), 新建, 重命名…
            .child(Button::ghost("notes-more").on_wash().no_drag().icon("ellipsis").has_popup().selected(self.row_menu.as_ref().is_some_and(|m| m.from.as_deref() == Some("notes")))
                .tip(tr("更多", "More"), None)
                .child(canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                .on_click(cx.listener(move |w, _, window, cx| {
                    let (Some(id), Some(b)) = (more_in.clone(), more_at.get()) else { return };
                    if w.row_menu.as_ref().is_some_and(|m| m.from.as_deref() == Some("notes")) { w.row_menu = None; return cx.notify() }
                    crate::design::menu::set_viewport(window);
                    let (pos, corner) = crate::design::hang(b, crate::design::Align::End, Some(w.row_menu_h(&id)));
                    w.row_menu = Some(crate::shell::RowMenu { id, pos, corner, sub: false, more: false, batch: false, from: Some("notes".into()) });
                    cx.notify();
                })));
        let body = if count == 0 {
            div().size_full().pb(px(48.)).flex().items_center().justify_center().text_size(px(theme::ui_font_small())).text_color(Theme::notes_secondary()).child(tr("这个文件夹还是空的", "This folder is empty")).into_any_element()
        } else { list(n.list.clone(), cx.processor(Self::note_row)).size_full().pb(px(8.)).into_any_element() };
        // The sidebar's own glass (`native_header` runs it under the column), no wash or shade of
        // its own: one device pixel of line parts it from the sidebar (the maintainer, 2026-12-22).
        let hair = px(1. / window.scale_factor());
        Some(notes_pane(n.width, slide)
            .track_focus(&n.focus).text_color(Theme::sidebar_text())

            // a note carried out over the pages: where it would open there, as a sidebar row's
            // (`doc_drop_at`: a tab, or split off by a pane's edge); let go there, `drop_notes`
            .on_drag_move(cx.listener(|w, ev: &DragMoveEvent<NoteDrag>, _, cx| {
                let at = w.doc_drop_at(ev.event.position, false);
                if at.is_some() || w.tabs.doc_drop.is_some() { w.tabs.doc_drop = at; cx.notify(); }
            }))
            // against the window's edge with the sidebar put away, no line
            .when(self.sidebar_open, |d| d.border_l(hair).border_color(Theme::notes_edge()))
            .on_key_down(cx.listener(|w, ev: &KeyDownEvent, window, cx| if w.notes_key(&ev.keystroke, window, cx) { cx.stop_propagation(); }))
            .child(header).child(div().flex_1().min_h_0().child(body)).into_any_element())
    }

    /// The edge between the column and the note: dragged as the sidebar's is (`render_resize_handle`).
    pub(crate) fn render_notes_handle(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.notes.width == 0. { return None }
        let x = self.sidebar_room(window);
        let dragging = self.notes.dragging;
        Some(div().id("notes-resize").absolute().top_0().bottom_0().left(px(x - 6.)).w(px(15.)).group("notes-resize").cursor(CursorStyle::ResizeLeftRight)
            .child(div().absolute().top_0().bottom_0().left(px(5.)).w(px(2.)).rounded(px(1.))
                .when(dragging, |d| d.bg(Theme::primary())).group_hover("notes-resize", |s| s.bg(Theme::primary())))
            .on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.notes.want = w.notes.width; w.notes.dragging = true; cx.notify(); }))
            .into_any_element())
    }

    /// While the edge is dragged: the cursor kept over the whole window, the width following it,
    /// kept for the library when let go.
    /// Notes let go over the pages (the note's `on_drop`): opened where the shade showed.
    pub(crate) fn drop_notes(&mut self, d: &NoteDrag, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.tabs.doc_drop.take() { self.open_dropped(d.ids.clone(), at, window, cx); }
        cx.notify();
    }

    pub(crate) fn render_notes_drag(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // a note carried over the pages: the shade where it would open (the sidebar's own drag
        // and a folder page's card draw theirs); nothing here takes the pointer
        if !self.notes.dragging {
            if !cx.has_active_drag() || self.tabs.doc_drop.is_none() { return None }
            let layer = div().absolute().inset_0().children(self.render_doc_drop(false, window)).children(self.render_doc_drop(true, window));
            return Some(deferred(layer).with_priority(crate::design::layer::PAGE).into_any_element());
        }
        let end = |w: &mut Workspace, cx: &mut Context<Workspace>| {
            w.notes.dragging = false;
            let mut s = w.store.settings();
            s.notes_width = Some(w.notes.want);
            let _ = w.store.save_settings(&s);
            cx.notify();
        };
        Some(deferred(div().id("notes-resize-overlay").absolute().inset_0().occlude().cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_move(cx.listener(move |w, ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button != Some(MouseButton::Left) { return end(w, cx) }
                let left = w.sidebar_room(window) - w.notes.width;
                let room = f32::from(window.viewport_size().width) - left;
                w.notes.want = (f32::from(ev.position.x) - left).clamp(MIN, MAX.min(room - NOTE_MIN).max(MIN));
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |w, _, _, cx| end(w, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |w, _, _, cx| end(w, cx))))
            .with_priority(crate::design::layer::LIFT).into_any_element())
    }

    fn note_row(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let n = &self.notes;
        let r = &n.rows[i];
        let Some(e) = self.entries.get(r.index).filter(|e| e.id == r.id) else { return div().into_any_element() };
        let manual = n.manual;
        let heading = manual && (i > 0 && n.rows[i - 1].path != r.path || i == 0 && !r.path.is_empty());
        let small = |s: SharedString| div().min_w_0().truncate().text_size(px(theme::ui_font_small())).text_color(Theme::notes_secondary()).child(s);
        let id = r.id.clone();
        let selected = n.selected == Some(i);
        // picked with ⌘ or ⇧ besides the open one: the sidebar's 批量 wash
        let picked = n.picked.len() > 1 && n.picked.contains(&id);
        let lit = |j: usize| n.selected == Some(j) || n.picked.len() > 1 && n.rows.get(j).is_some_and(|r| n.picked.contains(&r.id));
        // a hairline between notes, as a list's rows are parted; none beside a lit one, whose
        // wash parts it, nor under a heading
        let rule = i > 0 && !heading && !lit(i) && !lit(i - 1);
        let ring = selected && crate::design::focus::visible() && n.focus.is_focused(window);
        let menu = self.row_menu.as_ref().is_some_and(|m| m.id == id && m.from.is_none());
        let renaming = self.rename.as_ref().filter(|x| x.id == id).map(|x| x.field.clone());
        let when = if e.meta.modified > 0 { e.meta.modified } else { e.meta.opened };
        let excerpt = excerpt(&e.body, &e.title);
        let parent = e.meta.parent.clone();
        let drag = NoteDrag { ids: if n.picked.len() > 1 && picked { n.picked.clone() } else { vec![id.clone()] }, title: display_title(&e.title).to_string(), parent: parent.clone() };
        let (click_id, menu_id, drop_id, behind_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        let title = match renaming {
            // the sidebar's field (`doc_row`): a white well with a thin edge in a soft ring
            Some(field) => div().relative().h(px(24.)).mx(px(-6.)).child(div().absolute().inset(px(-3.)).rounded(px(crate::sidebar::ROW_R + 1.)).bg(Theme::sidebar_field_ring()))
                .child(div().absolute().inset_0().px(px(6.)).flex().items_center().rounded(px(crate::sidebar::ROW_R - 2.)).bg(theme::raised(Theme::bg_body()))
                    .border_1().border_color(Theme::sidebar_field_edge()).text_size(px(theme::ui_font())).child(field)).into_any_element(),
            None => {
                // what it is, kept quiet as Notes' list: a board's, a table's, a Markdown file's glyph,
                // a page's own emoji; a plain document none
                let glyph = crate::search::file_glyph(&e.meta);
                let mark = match &e.icon {
                    _ if e.meta.named_by_file() => (glyph != "doc").then(|| crate::ui::icon(glyph, 14., Theme::icon()).into_any_element()),
                    Some(em) => Some(div().text_size(px(theme::ui_font_small())).child(em.clone()).into_any_element()),
                    None => None,
                };
                div().flex().items_center().gap(px(6.)).min_w_0()
                    .children(mark.map(|m| div().flex_none().size(px(16.)).flex().items_center().justify_center().child(m)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(theme::ui_font())).font_weight(FontWeight::MEDIUM).text_color(Theme::sidebar_text_on()).child(display_title(&e.title)))
                    .into_any_element()
            }
        };
        div().w_full().px(px(PAD_X))
            .when(heading, |d| d.child(small(if r.path.is_empty() { n.title.clone().into() } else { r.path.to_string().into() })
                .font_weight(FontWeight::MEDIUM).px(px(ROW_X)).pt(px(if i == 0 { 4. } else { 14. })).pb(px(6.))))
            .child(div().h(px(1.)).mx(px(ROW_X)).when(rule, |d| d.bg(Theme::line_divider())))
            .child(div().id(("note-preview", i)).relative().px(px(ROW_X)).py(px(10.)).rounded(px(crate::sidebar::ROW_R)).cursor_control()
                // the open note in the sidebar's selected grey, a step fainter by default
                // (`NOTES_SELECTED`); kept when the focus leaves the column: it is the note open,
                // not a focus highlight (that is the ring), as Notes keeps its row lit
                .when(selected, |d| d.bg(Theme::notes_selected()))
                .when(menu && !selected, |d| d.bg(Theme::sidebar_selected()))
                .when(picked && !selected, |d| d.bg(Theme::sidebar_hover()))
                .when(!selected && !menu, |d| d.hover(|s| s.bg(Theme::sidebar_hover())))
                .when(ring, |d| d.child(crate::design::focus::ring(crate::sidebar::ROW_R)))
                .child(title)
                // when it was last changed, then how it begins: two lines, as a mail list's rows
                .child(div().mt(px(4.)).text_size(px(theme::ui_font_small())).line_height(px(18.)).line_clamp(2).text_ellipsis().text_color(Theme::notes_secondary())
                    .child({
                        // listed from a subfolder (包含子文件夹, sorted as one list): its folder's name
                        // after the date, fainter, as Notes shows it
                        let date = if when > 0 { crate::ui::format_visit(when) } else { String::new() };
                        let folder = if manual { "" } else { r.path.rsplit(" / ").next().unwrap_or("") };
                        let body = if excerpt.is_empty() && e.meta.pdf() { "PDF".to_string() } else if e.meta.code() { crate::rich_text::file_kind::ext_of(e.meta.file_name()).to_uppercase() } else if excerpt.is_empty() { tr("没有正文", "No text").to_string() } else { excerpt };
                        let head = [date.as_str(), folder].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ");
                        let text = if head.is_empty() { body } else { format!("{head}  {body}") };
                        let at = date.len() + if date.is_empty() { 0 } else { 2 };
                        StyledText::new(text).with_highlights([
                            (0..date.len(), HighlightStyle { color: Some(Theme::sidebar_text()), ..Default::default() }),
                            (at..at + folder.len(), HighlightStyle { color: Some(Theme::notes_secondary()), ..Default::default() }),
                        ])
                    }))
                // carried onto a folder in the sidebar, or (by hand-kept order) before another
                // note of its own folder here
                .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                .when(manual, |d| d.drag_over::<NoteDrag>({ let p = parent.clone(); move |s, d: &NoteDrag, _, _| if d.parent == p { s.border_t_2().border_color(Theme::primary()) } else { s } })
                    .on_drop(cx.listener(move |w, d: &NoteDrag, _, cx| {
                        let here = w.entries.iter().find(|e| e.id == drop_id).and_then(|e| e.meta.parent.clone());
                        if d.parent != here { return }
                        for id in d.ids.iter().filter(|x| **x != drop_id) { w.reorder_page_item(id, Some(drop_id.clone()), cx); }
                    })))
                // a middle click: in a tab of its own, behind, as the sidebar's rows
                .on_mouse_up(MouseButton::Middle, cx.listener(move |w, _, window, cx| { w.open_in(&behind_id, crate::shell::OpenIn::Behind, window, cx); }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |w, ev: &MouseDownEvent, window, cx| {
                    window.focus(&w.notes.focus, cx);
                    w.row_menu = Some(w.row_menu_at(menu_id.clone(), ev.position, false, window));
                    cx.notify();
                }))
                .on_click(cx.listener(move |w, ev: &ClickEvent, window, cx| {
                    if w.rename.as_ref().is_some_and(|r| r.id == click_id) { return }
                    if ev.click_count() == 2 && !ev.modifiers().modified() { return w.start_rename(&click_id, window, cx) }
                    let Some(i) = w.notes.rows.iter().position(|r| r.id == click_id) else { return };
                    w.note_click(i, &ev.modifiers(), window, cx);
                })))
            .into_any_element()
    }

    /// 「…」› 包含子文件夹: the column lists the subfolders' notes too (the default), or this folder's own.
    pub(crate) fn toggle_note_subfolders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_pref(|p| p.direct_notes_only = !p.direct_notes_only, cx);
        if let Some(id) = self.notes.folder.clone() { self.browse_folder(&id, window, cx); }
    }

    /// Whether the traffic lights sit over the note: the sidebar put away and no column of notes
    /// before it (which takes the window's corner then, `render_notes`).
    pub(crate) fn lights_over_note(&self) -> bool { !self.sidebar_open && self.notes.width == 0. }

    /// Whether the column shows `id`'s row, where its name is edited then (`start_rename`).
    pub(crate) fn notes_shows(&self, id: &str) -> bool { self.notes.width > 0. && self.notes.rows.iter().any(|r| r.id == id) }
}

/// Notes carried from the column (GPUI's drag payload), drawn as the row lifted: dropped on a
/// folder in the sidebar they go into it (`doc_row`), on a row here before it.
#[derive(Clone)]
pub(crate) struct NoteDrag { pub(crate) ids: Vec<String>, title: String, parent: Option<String> }

impl Render for NoteDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let more = self.ids.len() > 1;
        div().h(px(32.)).max_w(px(240.)).px(px(10.)).flex().items_center().gap(px(8.)).rounded(px(crate::sidebar::ROW_R))
            .bg(theme::raised(Theme::bg_body())).shadow(crate::design::shadow::toast()).opacity(0.96)
            .font_family(theme::ui_family()).text_size(px(theme::ui_font())).text_color(Theme::text())
            .child(div().flex_1().min_w_0().truncate().child(self.title.clone()))
            .when(more, |d| d.child(div().flex_none().px(px(6.)).rounded_full().bg(Theme::primary()).text_color(gpui::white()).text_size(px(theme::ui_font_small())).child(self.ids.len().to_string())))
    }
}

/// The list's inset from the column's edges, and a row's text from its wash: the sidebar's.
const PAD_X: f32 = 8.;
const ROW_X: f32 = 10.;

#[cfg(test)]
mod tests {
    use super::{Entry, Key, MAX, MIN, Order, PageSort, collect, excerpt, head_fits, width};
    use crate::{page_order::SortDir, store::Meta};

    fn entry(id: &str, parent: &str, folder: bool, place: u64) -> Entry {
        let meta = Meta { folder: folder.then(|| id.into()), parent: (!parent.is_empty()).then(|| parent.into()), order: place, top_order: Some(place), modified: place, ..Meta::default() };
        Entry { id: id.into(), meta, title: id.into(), icon: None, body: "".into(), props: None, reminders: vec![], links: vec![], note: None, top: String::new(), tags: vec![], aliases: vec![] }
    }

    #[gpui::test]
    fn notes_follow_the_sidebar_edge_in_both_directions(cx: &mut gpui::TestAppContext) {
        use gpui::{canvas, div, point, px, size, prelude::*};
        use std::{cell::Cell, rc::Rc};
        let window = cx.add_empty_window();
        for open in [false, true] {
            for out in [0., 0.25, 0.5, 1.] {
                let shift = crate::sidebar_slide::shift(open, out, 280.);
                let left = Rc::new(Cell::new(px(-1.)));
                let seen = left.clone();
                window.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, _| {
                    div().size_full().flex().child(div().w(px(if open { 280. } else { 0. })))
                        .child(super::notes_pane(260., Some(shift)).child(canvas(move |b, _, _| seen.set(b.left()), |_, _, _, _| {}).size_full()))
                });
                assert_eq!(left.get(), px(280. * out));
            }
        }
    }

    #[test]
    fn gallery_cards_fit_beside_the_notes_column() {
        use crate::masonry::{Look, SIDE, layout};
        let look = Look::default();
        for room in [639., 640., 700., 898., 1024.5, 1320.] {
            let pane = room - width(room, 280.);
            let cards = layout::layout(&[1., 0.6, 1.5, 1., 2., 1.], pane - 2. * SIDE, look.column(), look.spacing());
            assert!(cards.rects.iter().all(|r| r[0] + r[2] + 2. * SIDE <= pane));
            assert!(cards.width + 2. * SIDE > pane - 5.);
        }
    }

    #[test]
    fn a_narrow_header_gives_up_the_count_then_the_name() {
        // beside the traffic lights, 展开侧栏 after them
        let corner = 92. + 4. + 28. + 6.;
        assert_eq!(head_fits(MIN, corner, 465), (false, false));
        assert_eq!(head_fits(275., corner, 465), (true, false));
        assert_eq!(head_fits(MAX, corner, 465), (true, true));
        assert_eq!(head_fits(MIN, 20., 465), (true, true), "the sidebar open: room for both");
    }

    #[test]
    fn chapters_follow_volumes_and_folder_notes_appear_once() {
        let mut book = vec![entry("book", "", true, 0), entry("outline", "book", false, 1), entry("I", "book", true, 2),
            entry("II", "book", true, 3), entry("three", "II", false, 8), entry("two", "I", false, 7), entry("one", "I", false, 6),
            entry("other", "", false, 9), entry("empty", "book", true, 4)];
        book[2].note = Some("one".into());
        let mut key = Key { generation: (0, 0), root: "book".into(), order: Order { field: PageSort::Manual, dir: SortDir::Desc, folders_first: false }, overrides: Default::default(), direct: false };
        let ids = |k: &Key| collect(&book, k, k.order).into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(&key), ["outline", "one", "two", "three"]);
        key.order.field = PageSort::Modified;
        assert_eq!(ids(&key), ["three", "two", "one", "outline"]);
        assert_eq!(&*collect(&book, &key, key.order)[0].path, "II");
        key.direct = true;
        assert_eq!(ids(&key), ["outline"]);
        key.root = "I".into();
        assert_eq!(ids(&key), ["two", "one"]);
        key.root = "empty".into();
        assert!(ids(&key).is_empty());
    }

    #[test]
    fn preview_starts_with_prose() {
        assert_eq!(excerpt("\n # 第一章\n\n雪落了。\n 故人来访。", "第一章"), "雪落了。 故人来访。");
        assert_eq!(excerpt(&"雪".repeat(1000), "").chars().count(), 480);
    }

    /// ⌘⇧\ as macOS hands it over (key "|", the shift folded in), typed with the focus anywhere
    /// in the window, asks for 切换双栏 / 三栏布局 (the maintainer's report, 2026-12-22: it did nothing).
    #[gpui::test]
    fn the_layout_key_as_macos_reports_it(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, FocusHandle, Render, Window, div, prelude::*};
        struct Probe { focus: FocusHandle, toggled: usize }
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(div().key_context("Editor").track_focus(&self.focus).size_full())
                    .on_action(cx.listener(|p, _: &crate::shell::ToggleLayout, _, _| p.toggled += 1))
            }
        }
        cx.update(crate::app::bind_keys);
        let (probe, vcx) = cx.add_window_view(|_, cx| Probe { focus: cx.focus_handle(), toggled: 0 });
        vcx.update(|window, cx| { let f = probe.read(cx).focus.clone(); window.focus(&f, cx); });
        vcx.simulate_keystrokes("cmd-|");
        vcx.simulate_keystrokes("cmd-shift-\\");
        assert_eq!(probe.read_with(vcx, |p, _| p.toggled), 2);
    }

    #[test]
    fn layout_preferences_and_narrow_window() {
        let mut p: crate::prefs::Preferences = serde_json::from_str(r#"{"theme":"craft"}"#).unwrap();
        assert!(!p.three_pane && !p.direct_notes_only);
        p.three_pane = true;
        let back: crate::prefs::Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(back.three_pane);
        // the note keeps 420; the column gives way down to 220, then goes
        assert_eq!(width(1500., 280.), 280.);
        assert_eq!(width(660., 280.), 240.);
        assert_eq!(width(639., 280.), 0.);
    }
}
