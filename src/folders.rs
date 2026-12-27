 
use gpui::*;

/// What a 新建 row makes.
#[derive(Clone, Copy)]
pub(crate) enum Make { Doc, Markdown, Wall, Gallery, Table, Board, MindMap, Folder }

/// The 新建 menu's submenus: 更多 (the kinds still unfinished), 从模板新建, 导入.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sub { More, Template, Import }

/// The 新建 menu's keyboard and its submenus (`render_create_menu`), afresh each time it opens.
#[derive(Default)]
pub(crate) struct CreateNav {
    /// The submenu open.
    pub(crate) sub: Option<Sub>,
    /// The keyboard's row in the menu (the last three are 更多, 从模板新建 and 导入), and in the submenu.
    pub(crate) sel: Option<usize>,
    pub(crate) sub_sel: Option<usize>,
    /// Where the 更多, 从模板新建 and 导入 rows and the submenu were last painted.
    pub(crate) row: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) more_row: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) template_row: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    pub(crate) sub_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The menu has the keys while it is open (Radix focuses `DropdownMenuContent`), then hands them back.
    pub(crate) focus: Option<FocusHandle>,
    pub(crate) back: Option<FocusHandle>,
}

/// Where a breadcrumb goes: the default page (None), or a page or folder by id.
pub(crate) type Crumb = (String, Option<String>);

pub(crate) mod row_menu;

use crate::design::{MenuItem, MenuSeparator, Popover, menu_w};
use crate::l10n::tr;
use crate::ui::icon;
use gpui::prelude::FluentBuilder;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// Where a "+" opened the 新建 menu: what it makes in (None: the top level), where it hangs, and
/// the "+" by its anchor's name (`doc-new`, `create-folder`, `phone-new`, a sidebar row's slot).
pub(crate) type CreateAt = (Option<String>, Point<Pixels>, SharedString);

/// The 新建 menu every "+" opens: the kinds to make, then 从模板新建 and 导入 with their submenus.
/// An entity of its own; what it makes the window makes (`CreateAsk`).
pub(crate) struct CreateMenu {
    pub(crate) open: Option<CreateAt>,
    nav: CreateNav,
    store: crate::shared_store::SharedStore,
    window: AnyWindowHandle,
    /// Where the window's buttons were drawn (the header's "+" hangs it by its right edge).
    anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// The templates 从模板新建 lists, as last drawn: the keyboard picks among them.
    templates: Vec<String>,
    /// The menu leads with 新标签页 (a page's header "+", where there are tabs), as last drawn.
    tab_row: bool,
    host: CreateHost,
}

/// What the window lends its 新建 menu: 导入's rows, bringing things into a folder (`parent`), each
/// shutting the menu (`close`) first; how many there are.
pub(crate) struct CreateHost {
    pub imports: Rc<dyn Fn(Option<String>, Rc<dyn Fn(&mut App)>) -> Vec<MenuItem>>,
    pub import_count: usize,
}

/// What the 新建 menu asks the window.
pub(crate) enum CreateAsk {
    Make(Make, Option<String>),
    NewTab,
    /// 导入's row `i` (the keyboard's pick), into `parent`.
    Import(usize, Option<String>),
    /// A template was picked: whatever menu the 新建 menu came from shuts too.
    Picked,
}

impl EventEmitter<CreateAsk> for CreateMenu {}

/// The kinds the 新建 menu makes, in order: id, illustration, label, what it makes.
fn create_list() -> Vec<(&'static str, &'static str, &'static str, Make)> {
    vec![
        ("create-document", "doc", tr("文档", "Document"), Make::Doc),
        ("create-markdown", "markdown", "Markdown", Make::Markdown),
        // 数据库 above 画板 (the maintainer, 2026-11-25: the more finished of the two first).
        ("create-table", "datatable", crate::l10n::text("数据库"), Make::Table),
        ("create-board", "board", crate::l10n::text("画板"), Make::Board),
        ("create-mindmap", "mindmap", tr("思维导图", "Mind Map"), Make::MindMap),
        ("create-folder", "folder", tr("文件夹", "Folder"), Make::Folder),
        // a folder of 卡片笔记, made where the others are (the maintainer, 2026-12-26: no card outside one)
        ("create-wall", "wall", crate::card_wall::wall_label(), Make::Wall),
    ]
}

/// 更多's kinds: those not finished yet, each marked Beta.
fn more_list() -> Vec<(&'static str, &'static str, &'static str, Make)> {
    // a folder of pictures (the maintainer, 2026-12-26: the view goes with the kind; 2026-12-27: in here until it is finished)
    vec![("create-gallery", "gallery", crate::folder_page::gallery_label(), Make::Gallery)]
}

impl CreateMenu {
    pub(crate) fn new(store: crate::shared_store::SharedStore, anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>, host: CreateHost, window: &Window) -> Self {
        CreateMenu { open: None, nav: CreateNav::default(), store, window: window.window_handle(), anchors, templates: vec![], tab_row: false, host }
    }

    /// Open from the "+" anchored `slot`.
    pub(crate) fn open_from(&self, slot: &str) -> bool { self.open.as_ref().is_some_and(|m| m.2.as_ref() == slot) }

    /// Shut, without a word to anyone.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) { if self.open.take().is_some() { cx.notify() } }

    /// Whether the menu has the keys (its own Esc shuts its submenu first).
    pub(crate) fn has_keys(&self, window: &Window) -> bool { self.nav.focus.as_ref().is_some_and(|f| f.is_focused(window)) }

    /// Opens the menu at `at` (None shuts it), its keys its own while it is open.
    pub(crate) fn set(&mut self, at: Option<CreateAt>, window: &mut Window, cx: &mut Context<Self>) {
        self.open = at;
        let nav = &mut self.nav;
        (nav.sub, nav.sel, nav.sub_sel) = (None, None, None);
        if self.open.is_some() {
            let f = nav.focus.get_or_insert_with(|| cx.focus_handle()).clone();
            if !f.is_focused(window) { nav.back = window.focused(cx); }
            window.focus(&f, cx);
        }
        cx.notify();
    }

    fn make(&mut self, make: Make, parent: Option<String>, cx: &mut Context<Self>) {
        self.open = None;
        cx.emit(CreateAsk::Make(make, parent));
        cx.notify();
    }

    /// `list`'s rows, making things in `parent`.
    fn rows(&self, list: Vec<(&'static str, &'static str, &'static str, Make)>, parent: Option<String>, cx: &mut Context<Self>) -> Vec<MenuItem> {
        // each kind its own solid, coloured mark (assets/illus/kinds), so a glance tells them apart
        list.into_iter().map(|(id, kind, label, make)| {
            let parent = parent.clone();
            MenuItem::new(id).leading(img(format!("illus/kinds/{kind}.svg")).flex_none().size(px(18.))).label(label)
                .on_click(cx.listener(move |m, _, _, cx| m.make(make, parent.clone(), cx)))
        }).collect()
    }

    /// The menu, open, over the library's rows `entries`; `tabs`: the window has tabs.
    pub(crate) fn render_menu(&mut self, entries: &crate::entries::Entries, tabs: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some((parent, pos, _)) = self.open.clone() else {
            // closed by a click or a key: the keys go back where they were (Radix returns focus)
            let nav = &self.nav;
            if let (Some(f), Some(back)) = (&nav.focus, &nav.back) && f.is_focused(window) { window.focus(back, cx); }
            return None;
        };
        // A header "+" sits at the right edge, so its menu hangs by its right edge.
        let anchor = |k: &str| self.anchors.borrow().get(k).copied();
        let header_new = ["create-folder", "doc-new"].iter().any(|k| anchor(k).is_some_and(|b| crate::design::hang(b, crate::design::Align::End, None).0 == pos));
        // A phone's 新建 sits at the bottom right: its menu rises from it.
        let phone_new = anchor("phone-new").is_some_and(|b| point(b.right(), b.top() - px(8.)) == pos);
        let corner = if header_new { Anchor::TopRight } else if phone_new { Anchor::BottomRight } else { Anchor::TopLeft };
        // Only a folder's "+" opens this menu (the sidebar's opens a folder straight away), and a page's
        // header's, which makes beside the page (at the top level when it has no folder) and opens a tab.
        let doc_new = self.open_from("doc-new");
        self.tab_row = doc_new && tabs;
        let tab_row = self.tab_row;
        let parent = if doc_new { parent } else { Some(parent?) };
        self.templates = crate::templates::templates_in(&self.store, entries, parent.as_deref()).into_iter().map(|t| t.0).collect();
        let nav = &self.nav;
        let o = tab_row as usize;
        let (sel, sub, n) = (nav.sel, nav.sub, create_list().len());
        let made = self.rows(create_list(), parent.clone(), cx);
        let more = self.rows(more_list(), parent.clone(), cx);
        // hovering 更多, 从模板新建 or 导入 opens its submenu, any other row shuts it (on the way to it, after the grace)
        let hover_sub = |open: Option<Sub>| crate::design::sub_hover(cx.listener(move |m: &mut CreateMenu, hovered: &bool, _, cx| {
            if *hovered && m.nav.sub != open { m.nav.sub = open; m.nav.sub_sel = None; cx.notify(); }
        }));
        let nav = &self.nav;
        let (row_at, more_at, tpl_at, sub_at) = (nav.row.clone(), nav.more_row.clone(), nav.template_row.clone(), nav.sub_bounds.clone());
        if sub.is_none() { sub_at.set(None); }
        let more_row = MenuItem::new("create-more")
            .leading(div().flex_none().w(px(18.)).flex().justify_center().child(icon("ellipsis", 16., crate::design::color::foreground()))).label(crate::l10n::text("更多")).submenu(true).open(sub == Some(Sub::More)).selected(sel == Some(n + o))
            .child(canvas(move |b, _, _| more_at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .on_hover(hover_sub(Some(Sub::More)))
            .on_click(cx.listener(|m, _, _, cx| { m.nav.sub = Some(Sub::More); cx.notify(); }));
        let template = MenuItem::new("create-template")
            .leading(div().flex_none().w(px(18.)).flex().justify_center().child(icon("template", 16., crate::design::color::foreground()))).label(tr("从模板新建", "From Template")).submenu(true).open(sub == Some(Sub::Template)).selected(sel == Some(n + o + 1))
            .child(canvas(move |b, _, _| tpl_at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .on_hover(hover_sub(Some(Sub::Template)))
            .on_click(cx.listener(|m, _, _, cx| { m.nav.sub = Some(Sub::Template); cx.notify(); }));
        // The kinds to make, then one 导入 row whose submenu holds the ways to bring things in, into
        // the same place: the same rows each time it opens, whichever "+" opened it.
        let import = MenuItem::new("create-import")
            // the glyph in an 18pt slot, so its label lines up with the kinds' 18pt marks above
            .leading(div().flex_none().w(px(18.)).flex().justify_center().child(icon("import", 16., crate::design::color::foreground()))).label(tr("导入", "Import")).submenu(true).open(sub == Some(Sub::Import)).selected(sel == Some(n + o + 2))
            .child(canvas(move |b, _, _| row_at.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .on_hover(hover_sub(Some(Sub::Import)))
            .on_click(cx.listener(|m, _, _, cx| { m.nav.sub = Some(Sub::Import); cx.notify(); }));
        let focus = nav.focus.clone();
        let me = cx.entity().downgrade();
        let menu = Popover::new("create-items").menu().fit(crate::design::room(pos, corner)).w(px(menu_w::SM))
            .modal({ let me = me.clone(); move |_, cx: &mut App| { let _ = me.update(cx, |m, cx| m.close(cx)); } })
            .when_some(focus, |d, f| d.track_focus(&f))
            .on_key_down(cx.listener(|m, ev: &KeyDownEvent, _, cx| if m.key(&ev.keystroke.key, cx) { cx.stop_propagation(); }))
            .on_mouse_down_out(cx.listener(move |m, ev: &MouseDownEvent, _, cx| {
                if sub_at.get().is_none_or(|b| !b.contains(&ev.position)) { m.close(cx); }
            }))
            // 新标签页 first, set apart from the kinds (Chrome's menu opens with New Tab)
            .when(tab_row, |m| m.child(MenuItem::new("create-new-tab")
                .leading(div().flex_none().w(px(18.)).flex().justify_center().child(icon("plus", 16., crate::design::color::foreground())))
                .label(tr("新标签页", "New Tab")).shortcut(crate::shortcuts::hint("tabs::NewTab", "⌘ + T")).selected(sel == Some(0))
                .on_hover(hover_sub(None))
                .on_click(cx.listener(|m, _, _, cx| { m.open = None; cx.emit(CreateAsk::NewTab); cx.notify(); })))
                .child(MenuSeparator::new()))
            .children(made.into_iter().enumerate().map(|(i, r)| r.selected(sel == Some(i + o)).on_hover(hover_sub(None))))
            .child(more_row)
            .child(MenuSeparator::new()).child(template).child(import);
        let mut out = div().child(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu)).with_priority(crate::design::layer::DIALOG));
        // `DropdownMenuSubContent`: beside the menu, its first row level with its row; on the left where the right has no room
        let row = match sub { Some(Sub::More) => nav.more_row.get(), Some(Sub::Template) => nav.template_row.get(), Some(Sub::Import) => nav.row.get(), None => None };
        if let (Some(which), Some(row)) = (sub, row) {
            let record = nav.sub_bounds.clone();
            let sub_sel = nav.sub_sel;
            let items = if which == Sub::More {
                more.into_iter().map(|r| r.child(crate::design::Badge::secondary("Beta"))).collect()
            } else if which == Sub::Template {
                let me = me.clone();
                crate::templates::items(&self.store, entries, parent, self.window, Rc::new(move |_, cx| { let _ = me.update(cx, |m, cx| { m.open = None; cx.emit(CreateAsk::Picked); cx.notify(); }); }))
            } else {
                (self.host.imports)(parent, Rc::new(move |cx| { let _ = me.update(cx, |m, cx| m.close(cx)); }))
            };
            let rows = items.into_iter().enumerate().map(|(i, r)| r.selected(sub_sel == Some(i)));
            let menu = Bounds::new(point(row.left() - px(crate::design::menu::PAD), row.top() - px(crate::design::menu::SUB_RISE)), size(px(menu_w::SM), px(0.)));
            out = out.child(deferred(crate::design::beside(menu, crate::design::menu::SUB_GAP, false).child(
                Popover::new(match which { Sub::More => "create-more-menu", Sub::Template => "create-template-menu", Sub::Import => "create-import-menu" }).menu().submenu().w(px(if which == Sub::More { menu_w::SM } else { menu_w::MD }))
                    .child(canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                    .children(rows)
            )).with_priority(crate::design::layer::DIALOG));
        }
        Some(out.into_any_element())
    }

    /// The menu's keys (Radix's DropdownMenu): ↑ ↓ Home End move, ↩ or Space picks, → opens
    /// 更多's, 从模板新建's or 导入's submenu, ← and Esc shut it, then Esc (or Tab) the menu.
    fn key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some((parent, _, _)) = self.open.clone() else { return false };
        let o = self.tab_row as usize;
        let n = create_list().len() + o;
        let m = match self.nav.sub { Some(Sub::More) => more_list().len(), Some(Sub::Template) => self.templates.len() + 1, _ => self.host.import_count };
        let step = |at: Option<usize>, len: usize| match key {
            "down" => Some(at.map_or(0, |i| (i + 1).min(len - 1))),
            "up" => Some(at.map_or(len - 1, |i| i.saturating_sub(1))),
            "home" => Some(0),
            _ => Some(len - 1),
        };
        // the rows with a submenu, from n on
        const SUBS: [Sub; 3] = [Sub::More, Sub::Template, Sub::Import];
        let opens = |i: Option<usize>| i.and_then(|i| SUBS.get(i.checked_sub(n)?)).copied();
        let nav = &mut self.nav;
        match key {
            "up" | "down" | "home" | "end" => if nav.sub.is_some() { nav.sub_sel = step(nav.sub_sel, m) } else { nav.sel = step(nav.sel, n + SUBS.len()) },
            "right" if nav.sub.is_none() && opens(nav.sel).is_some() => (nav.sub, nav.sub_sel) = (opens(nav.sel), Some(0)),
            "left" | "escape" if nav.sub.is_some() => { let back = n + SUBS.iter().position(|s| nav.sub == Some(*s)).unwrap_or(0); (nav.sub, nav.sub_sel, nav.sel) = (None, None, Some(back)) }
            "escape" | "tab" => self.open = None,
            "enter" | "space" => match (nav.sub, nav.sub_sel, nav.sel) {
                (Some(Sub::More), Some(i), _) => { let make = more_list()[i].3; self.make(make, parent, cx); }
                (Some(Sub::Import), Some(i), _) => { self.open = None; cx.emit(CreateAsk::Import(i, parent)); }
                (Some(Sub::Template), Some(i), _) => {
                    self.open = None;
                    cx.emit(CreateAsk::Picked);
                    match self.templates.get(i) {
                        Some(id) => crate::templates::new_from(&self.store, id, parent, self.window, cx),
                        None => crate::templates::open_folder(&self.store, parent, self.window, cx),
                    }
                }
                (None, _, sel) if opens(sel).is_some() => (nav.sub, nav.sub_sel) = (opens(sel), Some(0)),
                (None, _, Some(i)) if i < o => { self.open = None; cx.emit(CreateAsk::NewTab); }
                (None, _, Some(i)) => { let make = create_list()[i - o].3; self.make(make, parent, cx); }
                _ => {}
            },
            "left" | "right" => {}
            _ => return false,
        }
        cx.notify();
        true
    }
}
