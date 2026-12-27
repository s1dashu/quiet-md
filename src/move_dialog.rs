//! 移动到: a dialog of its own with where the pages are from on the left and the top-level folders'
//! trees on the right (no 我的文档 above them: each top-level folder is a place of its own), a
//! search field over them, and the modal buttons. The window moves them (`MoveAsk`).

use crate::design::{Button, Dialog, Field, FieldSize, Separator, scrim};
use crate::design::Pointer;
use crate::design::Input;
use crate::input::TextFieldEvent;
use crate::l10n::display_title;
use crate::store::Entry;
use crate::theme::{self, Theme};
use crate::tree::Tree;
use crate::ui::{ROW_RADIUS, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashSet;
use std::sync::Arc;

/// What the dialog asks the window: each ends it.
pub(crate) enum MoveAsk {
    Close,
    /// Hang each of `ids` under `target`.
    Move { ids: Vec<String>, target: Option<String> },
}

pub(crate) struct MoveDialog {
    /// Pages being moved (each with its subtree).
    ids: Vec<String>,
    /// The library's rows as the window lists them.
    rows: Arc<Vec<Entry>>,
    /// The top-level folder they are from, by name; `None` when from several.
    from: Option<String>,
    /// Chosen destination: a folder, or a top-level folder's row (`top_row`, its top level).
    /// Never `Some(None)`: there is no 我的文档 above the top-level folders to move to.
    target: Option<Option<String>>,
    expanded: HashSet<String>,
    search: Entity<Input>,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<MoveAsk> for MoveDialog {}

impl MoveDialog {
    /// `expanded`: the rows open at first (the top-level folder the pages are from). The search
    /// field takes the keys; Esc in it closes the dialog.
    pub(crate) fn new(ids: Vec<String>, rows: Arc<Vec<Entry>>, from: Option<String>, expanded: HashSet<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Input::new("搜索目标位置", window, cx));
        let subs = vec![cx.subscribe_in(&search, window, |_, _, ev: &TextFieldEvent, _, cx| {
            if let TextFieldEvent::Cancel = ev { cx.emit(MoveAsk::Close); }
            cx.notify();
        })];
        window.focus(&search.focus_handle(cx), cx);
        MoveDialog { ids, rows, from, target: None, expanded, search, scroll: ScrollHandle::new(), _subs: subs }
    }
}

impl Render for MoveDialog {
    /// Quiet selection fills, a 30pt search field, the modal buttons.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dlg = &*self;
        let tree = Tree::new(&dlg.rows);
        let from = dlg.from.clone();
        // nor a 图库, which holds pictures only
        let hidden: HashSet<String> = dlg.ids.iter().chain(dlg.rows.iter().filter(|e| e.meta.is_gallery()).map(|e| &e.id)).flat_map(|id| tree.subtree(id)).collect();
        let q = dlg.search.read(cx).query().trim().to_lowercase();
        let border = crate::design::color::border();

        let search = Field::new("move-search")
            .sized(FieldSize::Sm)
            .mt(px(12.))
            .mx(px(8.))
            .mb(px(10.))
            .child(crate::design::icon("search", 16., crate::design::color::muted_foreground()))
            .child(div().flex_1().min_w_0().flex().child(dlg.search.clone()));
        // The location column reads like a sidebar: a grey surface and
        // a quiet pill for the selected location.
        let left = div()
            .w(px(240.))
            .flex_none()
            .flex()
            .flex_col()
            .bg(Theme::bg_overlay())
            .rounded_l(px(9.))
            .child(search)
            .children(from.clone().map(|name|
                div()
                    .mx(px(8.))
                    .h(px(30.))
                    .pl(px(10.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(9.))
                    .bg(Theme::fill_hover_strong())
                    .child(icon("folder", 15., Theme::icon()))
                    .child(div().ml(px(8.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).child(ui_text(name)))));

        let row = |key: String, selected: bool| {
            div()
                .id(SharedString::from(key))
                .h(px(30.))
                .mb(px(2.))
                .pr(px(5.))
                .flex()
                .items_center()
                .rounded(px(ROW_RADIUS))
                .cursor_default()
                .when(selected, |d| d.bg(Theme::fill_hover_strong()))
                .when(!selected, |d| d.hover(|s| s.bg(Theme::fill_hover())))
        };
        let title = |t: String| div().ml(px(9.)).flex_1().min_w_0().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(t));
        let page_icon = |e: &Entry| match &e.icon {
            _ if e.meta.folder.is_some() && e.note.is_none() => icon(crate::search::folder_glyph(&e.meta), 16., Theme::icon()).into_any_element(),
            Some(em) => div().size(px(16.)).flex_none().flex().items_center().justify_center().text_size(px(14.)).child(em.clone()).into_any_element(),
            None => icon(crate::search::file_glyph(&e.meta), 16., Theme::icon()).into_any_element(),
        };
        // rows 8 from the side: while the tree scrolls it makes room for the shared scrollbar's lane
        let mut list = crate::design::scroll::make_room(div().id("move-tree").flex_1().min_w_0().px(px(8.)).py(px(12.)).overflow_y_scroll().track_scroll(&dlg.scroll), "move-tree", 8.);
        if q.is_empty() {
            // The top-level folders' rows (`top_row`) are the tree's first level.
            for (e, depth) in tree.rows(|id| dlg.expanded.contains(id)) {
                if hidden.contains(&e.id) || e.meta.folder.is_none() {
                    continue;
                }
                let kids = tree.children(Some(&e.id)).iter().any(|c| !hidden.contains(&c.id));
                let open = dlg.expanded.contains(&e.id);
                let (pick, toggle) = (e.id.clone(), e.id.clone());
                list = list.child(
                    row(format!("move-{}", e.id), dlg.target.as_ref().is_some_and(|t| t.as_deref() == Some(e.id.as_str())))
                        .pl(px(16. + 20. * depth as f32))
                        .child(
                            div()
                                .id(SharedString::from(format!("move-arrow-{}", e.id)))
                                .size(px(20.))
                                .p(px(5.))
                                .mr(px(8.))
                                .flex_none()
                                .rounded(px(5.))
                                .when(kids, |d| {
                                    d.cursor_control().hover(|s| s.bg(Theme::fill_hover_strong()))
                                        .child(icon("tree-triangle", 10., Theme::icon_muted()).when(open, |s| s.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))))
                                        .on_click(cx.listener(move |d, _, _, cx| {
                                            cx.stop_propagation();
                                            if !d.expanded.remove(&toggle) { d.expanded.insert(toggle.clone()); }
                                            cx.notify();
                                        }))
                                }),
                        )
                        .child(page_icon(e))
                        .child(title(display_title(&e.title)))
                        .relative().children(crate::devtools::anchor_probe(format!("move:{}", display_title(&e.title))))
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.target = Some(Some(pick.clone()));
                            cx.notify();
                        })),
                );
            }
        } else {
            let hits: Vec<&Entry> = dlg.rows.iter().filter(|e| e.meta.folder.is_some() && !hidden.contains(&e.id) && { let t = display_title(&e.title); t.to_lowercase().contains(&q) || fdl_core::spell::matches(&t, &q) }).collect();
            if hits.is_empty() {
                list = list.child(div().pt(px(80.)).flex().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text_caption()).child(crate::l10n::text("无搜索结果")));
            }
            for e in hits {
                let pick = e.id.clone();
                list = list.child(
                    row(format!("move-hit-{}", e.id), dlg.target.as_ref().is_some_and(|t| t.as_deref() == Some(e.id.as_str())))
                        .pl(px(16.))
                        .child(page_icon(e))
                        .child(title(display_title(&e.title)))
                        .relative().children(crate::devtools::anchor_probe(format!("move:{}", display_title(&e.title))))
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.target = Some(Some(pick.clone()));
                            cx.notify();
                        })),
                );
            }
        }

        let ready = dlg.target.is_some();
        // 确定 waits for a target.
        let ok = Button::primary("move-ok").label(crate::l10n::text("确定")).disabled(!ready).relative().children(crate::devtools::anchor_probe("move-ok"));
        let dialog = Dialog::new("move-dialog")
            .relative()
            .w(px(828.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(match &from { Some(name) => crate::localized_format!("从「{}」移动到", "Move from {} to", name), None => crate::l10n::text("移动到…").to_string() })
            .closable(cx.listener(|_, _, _, cx| cx.emit(MoveAsk::Close)))
            .child(
                div()
                    .h(px(512.))
                    .flex()
                    .border_1()
                    .border_color(border)
                    .rounded(px(crate::design::geo().button_r))
                    .overflow_hidden()
                    .child(left)
                    .child(Separator::new().vertical())
                    .child(list.child(crate::design::scroll::bar("move-tree", &dlg.scroll, crate::design::geo().button_r))),
            )
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::outline("move-cancel").label(crate::l10n::text("取消")).on_click(cx.listener(|_, _, _, cx| cx.emit(MoveAsk::Close))))
                    .child(ok.on_click(cx.listener(|d, _, _, cx| {
                        let Some(target) = d.target.clone() else { return };
                        cx.emit(MoveAsk::Move { ids: d.ids.clone(), target });
                    }))),
            );
        deferred(
            scrim()
                .id("move-mask")
                .on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(MoveAsk::Close)))
                .child(dialog),
        )
        .with_priority(crate::design::layer::DIALOG)
    }
}
