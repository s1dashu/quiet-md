//! 回收站's page: the list of deleted pages, each row's ⋯ menu and 自动删除's dropdown. An entity
//! of its own; the window lists the pages (where each goes back to beside it), draws the header's
//! base and answers what it asks (`TrashAsk`).
use super::{DAY_CHOICES, RowIcon, TRASH_MENU_W, empty_state, remaining, row_icon};
use crate::design::{Button, ButtonSize, MenuItem, MenuLabel, MenuSeparator, Popover};
use crate::l10n::display_title;
use crate::search::doc_icon_named;
use crate::store::{TRASH_DAYS, TrashEntry};
use crate::theme::{self, Theme};
use crate::ui::{ROW_RADIUS, TipExt, TitleBarExt, icon, list_header_text, row_hover, row_line, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// What the page asks the window.
pub(crate) enum TrashAsk {
    /// The confirmation first: 恢复, 彻底删除 (a page), 清空回收站.
    Restore(String),
    Purge(String),
    Empty,
    /// 自动删除 changed: the 回收站 read again.
    Relist,
}

pub(crate) struct TrashPage {
    /// The deleted pages, each with where it goes back to, as the window lists them.
    pub(crate) rows: Vec<(TrashEntry, String)>,
    menu: Option<(String, Point<Pixels>, Anchor)>,
    days_menu: bool,
    hover: Option<SharedString>,
    anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    more_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    store: crate::shared_store::SharedStore,
    window: AnyWindowHandle,
    /// The page header's base (the window's buttons), its title given.
    header: Rc<dyn Fn(&'static str, &mut Window, &mut App) -> Stateful<Div>>,
}

impl EventEmitter<TrashAsk> for TrashPage {}

impl TrashPage {
    /// `anchors`: where the window records the buttons pages draw (scripts find them there too).
    pub(crate) fn new(store: crate::shared_store::SharedStore, anchors: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>, header: Rc<dyn Fn(&'static str, &mut Window, &mut App) -> Stateful<Div>>, window: &Window) -> Self {
        TrashPage { rows: vec![], menu: None, days_menu: false, hover: None, anchors, more_bounds: Rc::default(), store, window: window.window_handle(), header }
    }

    pub(crate) fn close_menus(&mut self) { self.menu = None; self.days_menu = false; }

    fn track(&self, key: &'static str) -> impl IntoElement {
        let rec = self.anchors.clone();
        canvas(move |b, _, _| { rec.borrow_mut().insert(key, b); }, |_, _, _, _| {}).absolute().inset_0()
    }

    fn close(cx: &Context<Self>, f: impl Fn(&mut Self) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {
        let me = cx.entity().downgrade();
        move |_, cx| { let _ = me.update(cx, |p, cx| { f(p); cx.notify() }); }
    }
}

impl Render for TrashPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.render_trash(window, cx);
        let menu = self.render_trash_menu(cx);
        div().flex_1().min_w_0().h_full().flex().child(page).children(menu)
    }
}

impl TrashPage {
    fn render_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // 清空回收站: a labelled button, only when there is something to empty.
        let empty = (!self.rows.is_empty()).then(|| Button::ghost("trash-empty").no_drag().mr(px(8.)).icon("bin").label(crate::l10n::text("清空回收站"))
            .on_click(cx.listener(|w, _, _, cx| { w.menu = None; cx.emit(TrashAsk::Empty); cx.notify(); })));
        // 自动删除: how long a page waits, a dropdown beside 清空回收站 (#410).
        let days = self.store.trash_days();
        let open = self.days_menu;
        let auto = Button::ghost("trash-days").no_drag().mr(px(4.)).has_popup().selected(open)
            .label(crate::localized_count!(days, "{} 天后自动删除", "Delete after {} day", "Delete after {} days", days)).icon_end("chevron-down")
            .relative().child(self.track("trash-days"))
            .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.menu = None; w.days_menu = !open; cx.notify(); }))
            .on_click(crate::design::focus::keyboard_click(cx.listener(move |w, _, _, cx| { w.menu = None; w.days_menu = !open; cx.notify(); })))
            .on_key_down(crate::design::menu::arrows_open(cx.listener(|w, _, _, cx| { w.menu = None; w.days_menu = true; cx.notify(); })));
        let header = (self.header)("回收站", window, cx).child(auto).children(empty).child(
            crate::ui::header_icon("trash-search", "search").has_popup()
                .tip_label(crate::shortcuts::keys(crate::l10n::text("搜索(⌘ + J)")).into(), crate::ui::TipSide::Below)
                .on_click(cx.listener(|_, _, window, cx| window.dispatch_action(Box::new(crate::shell::FocusSearch), cx))),
        );
        let mut page = div().flex_1().min_w_0().h_full().flex().flex_col().child(header);
        if self.rows.is_empty() {
            return page.child(empty_state("illus/empty-trash.svg", crate::l10n::text("回收站暂无内容"))).into_any_element();
        }
        // The list: 13pt tertiary headers over a hairline,
        // 15pt titles, 13pt secondary cells.
        let col = |w: Option<f32>, label: &'static str| {
            div()
                .when_some(w, |d, w| d.w(px(w)).flex_none())
                .when(w.is_none(), |d| d.flex_1().min_w_0())
                .pl(px(20.))
                .text_size(px(13.))
                .line_height(px(24.))
                .text_color(list_header_text())
                .child(crate::l10n::label(label))
        };
        // A row is lit while hovered or holding its menu; the lines touching it hide.
        let lit = |i: usize| self.rows.get(i).is_some_and(|(t, _)| {
            self.hover.as_ref().is_some_and(|h| *h == format!("trash-row-{}", t.id))
                || self.menu.as_ref().is_some_and(|(m, _, _)| *m == t.id)
        });
        let table_header = div()
            .h(px(33.))
            .flex_none()
            .mx(px(24.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(row_line(lit(0)))
            .child(col(None, "标题"))
            .child(col(Some(168.), "位置"))
            .child(col(Some(168.), "剩余时间"))
            .child(div().w(px(48.)).flex_none());
        let scroll = crate::design::scroll::handle("trash-list");
        let mut list = div().id("trash-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll).px(px(24.)).pb(px(24.));
        for (i, (t, location)) in self.rows.iter().enumerate() {
            let (id, id2) = (t.id.clone(), t.id.clone());
            let menu_open = self.menu.as_ref().is_some_and(|(m, _, _)| *m == t.id);
            let title = display_title(&t.title);
            let slot = format!("trash-more-{}", t.id);
            let (record, lookup, slot2) = (self.more_bounds.clone(), self.more_bounds.clone(), slot.clone());
            let more = Button::ghost(SharedString::from(slot.clone()))
                .sized(ButtonSize::Xs)
                .icon("ellipsis")
                .has_popup().selected(menu_open)
                .relative()
                .child(canvas(move |b, _, _| { record.borrow_mut().insert(slot.clone(), b); }, |_, _, _, _| {}).absolute().inset_0())
                .on_click(cx.listener(move |w, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    // hung from the measured button, never the pointer
                    let Some(b) = lookup.borrow().get(&slot2).copied() else { return };
                    let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
                    w.menu = Some((id.clone(), pos, corner));
                    cx.notify();
                }));
            let key = SharedString::from(format!("trash-row-{}", t.id));
            list = list.child(
                div()
                    .id(key.clone())
                    .h(px(56.))
                    .flex()
                    .items_center()
                    .when(i > 0, |d| d.border_t_1().border_color(row_line(lit(i - 1) || lit(i))))
                    .hover(row_hover)
                    .on_hover(cx.listener(move |w, on: &bool, _, cx| {
                        let was = w.hover.clone();
                        if *on { w.hover = Some(key.clone()) } else if w.hover.as_ref() == Some(&key) { w.hover = None }
                        if was != w.hover { cx.notify() }
                    }))
                    .when(menu_open, |d| d.bg(Theme::fill_hover()).rounded(px(ROW_RADIUS)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                            w.menu = Some((id2.clone(), crate::design::menu::at_pointer(ev.position), Anchor::TopLeft));
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(24.))
                            .flex()
                            .items_center()
                            .child(match row_icon(t) {
                                RowIcon::Emoji(e) => div().size(px(24.)).mr(px(10.)).flex_none().flex().items_center().justify_center().text_size(px(18.)).child(e.to_string()),
                                RowIcon::Glyph(g) => doc_icon_named(g),
                            })
                            .child(div().min_w_0().text_size(px(15.)).line_height(px(22.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(title))),
                    )
                    .child(
                        div()
                            .w(px(168.))
                            .flex_none()
                            .pl(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon("folder", 16., Theme::icon()))
                            .child(div().min_w_0().text_size(px(13.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(location.clone()))),
                    )
                    .child(div().w(px(168.)).flex_none().pl(px(20.)).text_size(px(13.)).text_color(Theme::text_caption()).child(remaining(t.deleted, days)))
                    .child(div().w(px(48.)).flex_none().flex().justify_end().pr(px(12.)).child(more)),
            );
        }
        // the shared scrollbar, down to the window's corner (the rows keep 24 from the side: room enough)
        page = page.child(table_header).child(list.child(crate::design::scroll::bar_corners("trash-list", &scroll, 0., crate::design::scroll::WINDOW_R)));
        page.into_any_element()
    }

    fn render_trash_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.days_menu { return self.render_trash_days_menu(cx) }
        let (id, pos, corner) = self.menu.clone()?;
        let item = |key: &'static str, ic: &'static str, label: &'static str, danger: bool| crate::design::MenuItem::new(key).icon(ic).label(crate::l10n::label(label)).destructive(danger);
        let (a, b) = (id.clone(), id);
        let menu = crate::design::Popover::new("trash-menu")
            .menu()
            // At least TRASH_MENU_W, wider when a label needs it (English
            // "Delete permanently" ran into the edge).
            .w(px(TRASH_MENU_W))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| {
                w.menu = None;
                cx.notify();
            }))
            .keyboard(Self::close(cx, |w| w.menu = None))
            .child(item("tm-restore", "restore", crate::l10n::text("恢复"), false).on_click(cx.listener(move |w, _, _, cx| {
                w.menu = None;
                cx.emit(TrashAsk::Restore(a.clone()));
                cx.notify();
            })))
            .child(item("tm-purge", "bin", crate::l10n::text("彻底删除"), true).on_click(cx.listener(move |w, _, _, cx| {
                w.menu = None;
                cx.emit(TrashAsk::Purge(b.clone()));
                cx.notify();
            })));
        Some(
            deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner))))
                .with_priority(crate::design::layer::MENU)
                .into_any_element(),
        )
    }

    /// 自动删除's menu: the usual days, then 自定义 a day at a time (1–30).
    fn render_trash_days_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.anchors.borrow().get("trash-days").copied()?;
        let days = self.store.trash_days();
        let set = |n: u64, close: bool| cx.listener(move |w: &mut TrashPage, _: &ClickEvent, _: &mut Window, cx: &mut Context<TrashPage>| {
            if w.store.set_trash_days(n).is_err() { crate::design::toast::show(w.window, crate::design::Toast::new(crate::ui::ToastKind::Success, crate::l10n::tr("设置保存失败", "Saving the setting failed").to_string()), cx); }
            if close { w.days_menu = false; }
            cx.emit(TrashAsk::Relist);
            cx.notify();
        });
        let mut menu = Popover::new("trash-days-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(|w, _, _, cx| { w.days_menu = false; cx.notify(); }))
            .keyboard(Self::close(cx, |w| w.days_menu = false))
            .child(MenuLabel::new(crate::l10n::tr("自动删除", "Auto-delete")));
        for n in DAY_CHOICES {
            menu = menu.child(MenuItem::new(SharedString::from(format!("trash-days-{n}"))).checked(days == n)
                .label(crate::localized_count!(n, "{} 天后", "After {} day", "After {} days", n)).on_click(set(n, true)));
        }
        let step = |id: &'static str, ic: &'static str, n: u64, on: bool| Button::ghost(id).sized(ButtonSize::Xs).icon(ic).disabled(!on).on_click(set(n, false));
        let custom = div().pl(px(12.)).pr(px(4.)).h(px(32.)).flex().items_center().gap(px(4.))
            .child(div().flex_1().text_size(px(theme::ui_font())).child(crate::l10n::tr("自定义", "Custom")))
            .child(step("trash-days-minus", "minus", days.saturating_sub(1).max(1), days > 1))
            .child(div().w(px(56.)).flex().justify_center().text_size(px(theme::ui_font())).child(crate::localized_count!(days, "{} 天", "{} day", "{} days", days)))
            .child(step("trash-days-plus", "plus", (days + 1).min(TRASH_DAYS), days < TRASH_DAYS));
        menu = menu.child(MenuSeparator::new()).child(custom);
        let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None);
        Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(crate::design::menu::margin()).child(menu.fit(crate::design::room(pos, corner)))).with_priority(crate::design::layer::MENU).into_any_element())
    }
}
