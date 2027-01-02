//! A folder page's cards and list rows: a document's card, a folder's (its papers, springs and
//! glass), the list with its sortable headers, and the grid. What the window knows of them this
//! frame comes in a `CardEnv`; what they ask goes back as `CardAct`.
use super::{CHECK_ROOM, COLS, Col, FolderPage, GRID_ROOM, Loose, Order, PageSort, THUMB_TITLE, cell_text, entry_icon, fetch_card_grids, sort_col, sort_glyph, thumb_page_with, weight3};
use crate::design::Pointer;
use crate::entries::Entries;
use crate::folder_card::{Face, FolderFx, PAPERS, Paper, Papers, Coat, Pose, TAB, back_plate_in, glass_in, seed};
use crate::folder_cover;
use crate::l10n::display_title;
use crate::shared_store::SharedStore;
use crate::sidebar_batch::Batch;
use crate::store::Entry;
use crate::theme::Theme;
use crate::trash::{empty_state, list_header_text, row_hover, row_line};
use crate::ui::{ROW_RADIUS, TipExt, icon, ui_text};
use gpui::{prelude::FluentBuilder, *};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

fn down(a: Hsla, from: f32, b: Hsla, to: f32) -> Background { linear_gradient(180., linear_color_stop(a, from), linear_color_stop(b, to)) }
/// A document's card, its colour at the top and the bottom: the page's white; in the dark raised off it, the light from above.
fn paper() -> (Hsla, Hsla) {
    let c = Theme::bg_body();
    if crate::theme::dark() { (c.blend(gpui::white().opacity(0.062)), c.blend(gpui::white().opacity(0.012))) } else { (c, c) }
}
/// Its hairline, firmer below; in the dark the light caught along its top.
fn paper_edge(radius: f32) -> Vec<AnyElement> {
    let (w, k) = (|a: f32| gpui::white().opacity(a), |a: f32| gpui::black().opacity(a));
    if !crate::theme::dark() { return vec![crate::ui::squircle_outline(radius, 0.5, down(k(0.07), 0., k(0.10), 1.)).into_any_element()] }
    vec![crate::ui::squircle_outline(radius, 1., down(w(0.14), 0., w(0.), 0.4)).into_any_element(), crate::ui::squircle_outline(radius, 0.5, down(w(0.13), 0., w(0.05), 1.)).into_any_element()]
}

/// What a card or a list row asks; the window does it.
#[derive(Clone)]
pub(crate) enum CardAct {
    Previews,
    /// Pressed at a point: carried once it moves (`FolderCards::arm`).
    Arm(String, Point<Pixels>),
    /// A carried card just started moving: menus shut.
    Lifted,
    /// Clicked with these modifiers; `folder`: a folder's card, which opens as a link does.
    Click { id: String, modifiers: Modifiers, folder: bool },
    /// A middle click: opened behind.
    Behind(String),
    /// A right click at a point: its menu there.
    Menu(String, Point<Pixels>),
    FolderMenu(String, Point<Pixels>),
    /// Its "…" (the button's key, whose bounds it hangs from).
    More(String, String),
    /// A folder's "+": a new document inside.
    NewChild(String),
    /// A list header: sort by its column (the sorted one flips).
    Sort(PageSort),
    /// The 表格's 「图片」 row: the folder's own pictures, on its page.
    Pictures(String),
    /// A picture's card or row (`Loose::id`): it opens.
    Picture(String),
    /// A right click on a picture, at a point.
    PictureMenu(std::sync::Arc<std::path::Path>, Point<Pixels>),
    /// These notes out of a 图库, to the folder it is in.
    NotesOut(String, Vec<String>),
}

pub(crate) fn pictures_count(n: usize) -> String { crate::localized_count!(n, "{} 张", "{} picture", "{} pictures", n) }

pub(crate) type OnCard = Rc<dyn Fn(CardAct, &mut Window, &mut App)>;

/// What the window says about the cards this frame.
#[derive(Clone)]
pub(crate) struct CardEnv {
    pub rename: Option<(String, Entity<crate::input::TextField>)>,
    pub entries: Entries,
    pub store: SharedStore,
    pub batch: Entity<Batch>,
    /// The row menu open: on this id, from this "…" (`None`: a right click).
    pub menu: Option<(String, Option<String>)>,
    /// The keyboard's cursor item (`page_keys`), read as each card is drawn.
    pub lit: Rc<RefCell<Option<String>>>,
    /// The "…" buttons' bounds, by key, for the menu to hang from.
    pub more_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Touch: a long press that picks a card up (`id`'s).
    pub hold: Rc<dyn Fn(&str) -> AnyElement>,
    pub to: OnCard,
}

impl CardEnv {
    pub(super) fn ask(&self, a: CardAct) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let to = self.to.clone();
        move |_, window, cx| to(a.clone(), window, cx)
    }
    fn menu_on(&self, id: &str) -> bool { self.menu.as_ref().is_some_and(|(m, _)| m == id) }
    pub(super) fn batch_on(&self, cx: &App) -> bool { self.batch.read(cx).on() }
    fn check(&self, e: &Entry, cx: &App) -> Option<crate::design::Checkbox> { self.batch.read(cx).card_check(e) }
    fn lit(&self, id: &str) -> bool { self.lit.borrow().as_deref() == Some(id) }
    /// A click on a card or a row: what it asks.
    fn click(&self, id: &str, folder: bool) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (to, id) = (self.to.clone(), id.to_string());
        move |ev, window, cx| to(CardAct::Click { id: id.clone(), modifiers: ev.modifiers(), folder }, window, cx)
    }
    /// A middle click: opened behind.
    fn behind(&self, id: &str) -> impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static {
        let (to, id) = (self.to.clone(), id.to_string());
        move |_, window, cx| to(CardAct::Behind(id.clone()), window, cx)
    }
    /// A right click: its menu at the pointer.
    fn right(&self, id: &str) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let (to, id) = (self.to.clone(), id.to_string());
        move |ev, window, cx| to(CardAct::Menu(id.clone(), ev.position), window, cx)
    }
    /// A press: carried once it moves.
    fn arm(&self, id: &str) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let (to, id) = (self.to.clone(), id.to_string());
        move |ev, window, cx| to(CardAct::Arm(id.clone(), ev.position), window, cx)
    }
}

impl FolderPage {
    /// The page body under the cards tracks the pointer before a pressed card starts moving.
    fn track_pressed(cx: &Context<Self>, to: &OnCard) -> impl Fn(&MouseMoveEvent, &mut Window, &mut App) + 'static {
        let (page, to) = (cx.weak_entity(), to.clone());
        move |ev, window, cx| {
            if page.update(cx, |p, _| p.folders.track_press(ev)).unwrap_or(false) { to(CardAct::Lifted, window, cx) }
        }
    }

    /// A card's or a row's "…", its menu hanging from it.
    fn card_more(&self, e: &Entry, key: String, env: &CardEnv) -> crate::design::Button {
        let (rec, k2, id, to) = (env.more_bounds.clone(), key.clone(), e.id.clone(), env.to.clone());
        let open = env.menu.as_ref().is_some_and(|(m, from)| *m == e.id && from.as_deref() == Some(key.as_str()));
        crate::design::Button::ghost(SharedString::from(key.clone()))
            .sized(crate::design::ButtonSize::Xs)
            .relative()
            .icon("ellipsis")
            .has_popup().selected(open)
            .child(canvas(move |b, _, _| {
                rec.borrow_mut().insert(key.clone(), b);
            }, |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                to(CardAct::More(id.clone(), k2.clone()), window, cx);
            })
    }

    /// A list header: clicking it sorts by that column; clicking the sorted
    /// one flips the direction. Headers without an order are not clickable.
    fn sort_head(id: SharedString, label: &'static str, sorted: bool, on: Option<PageSort>, order: Order, env: &CardEnv) -> Stateful<Div> {
        let dir = order.dir;
        div()
            .id(id)
            .relative()
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(ROW_RADIUS))
            .text_size(px(13.))
            .line_height(px(24.))
            .text_color(if sorted { Theme::text() } else { list_header_text() })
            .when(sorted, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(on.is_some(), |d| d.cursor_control().hover(|s| s.bg(Theme::fill_hover())))
            .child(crate::l10n::label(label))
            .when(sorted, |d| d.child(sort_glyph(dir, 12.)))
            .when_some(on, |d, field| d.on_click(env.ask(CardAct::Sort(field))))
    }

    fn page_row_lit(&self, entry: &Entry, env: &CardEnv) -> bool {
        self.list_hover.as_ref().is_some_and(|h| *h == format!("page-row-{}", entry.id)) || env.menu_on(&entry.id)
    }

    /// The list: 13pt tertiary headers over a hairline, the sorted column in the text colour,
    /// semibold, with its arrow; a row lit while hovered or holding its menu, the lines touching it
    /// hidden. `order`: the order shown (文件夹级排序 included), for the arrows and the lit title.
    pub(crate) fn page_list(&self, entries: &Rc<Vec<Entry>>, pics: Option<Loose>, order: Order, env: &CardEnv, cx: &mut Context<Self>) -> AnyElement {
        let list_scroll = &self.folder_list_scroll;
        let cols: Vec<Col> = COLS.into_iter().filter(|c| !self.hidden_cols.contains(c)).collect();
        let sort = sort_col(order);
        // The title is sized at about three times a column.
        let title_cell = || div().flex_grow_1().flex_shrink_1().flex_basis(relative(0.)).min_w(px(200.));
        let col_cell = || div().flex_grow_1().flex_shrink_1().flex_basis(relative(0.)).max_w(px(240.)).min_w(px(120.));
        // its top where the grid's first row starts, 64pt down the window
        let mut header = div()
            .h(px(33.))
            .mt(px(8.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(row_line(entries.first().is_some_and(|e| self.page_row_lit(e, env))))
            .child(
                weight3(title_cell()).pl(px(20.)).child(
                    Self::sort_head(SharedString::from("page-col-title"), "标题", order.field == PageSort::Title, Some(PageSort::Title), order, env),
                ),
            );
        for c in &cols {
            let sorted = sort == Some(*c);
            header = header.child(
                col_cell().pl(px(20.)).child(
                    Self::sort_head(SharedString::from(format!("page-col-{}", c.label())), c.label(), sorted, c.sort(), order, env),
                ),
            );
        }
        header = header.child(div().w(px(60.)).flex_none());
        let (entries, env2) = (entries.clone(), env.clone());
        // Nothing here: the illustration in the rows' place, as before the rows were virtual.
        let cells = entries.len() + pics.as_ref().map_or(0, Loose::len);
        let rows = if cells == 0 {
            div().id("page-rows").flex_1().min_h_0().overflow_y_scroll().track_scroll(&list_scroll.0.borrow().base_handle).px(px(24.)).pb(px(24.))
                .child(div().pt(px(72.)).child(empty_state("illus/empty-list.svg", crate::l10n::text("当前列表暂无内容")))).into_any_element()
        } else { uniform_list("page-rows", cells, cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
            let env = &env2;
            p.folders.clear_row_bounds();
            range.map(|cell| {
                if let Some((l, k)) = pics.as_ref().and_then(|l| Some((l, cell.checked_sub(entries.len())?))) {
                    let id = l.id(k);
                    let row = p.picture_row(l, k, cell > 0, &cols, env, cx);
                    return div().px(px(24.)).child(p.folders.motion(&id, row, env.lit(&id))).into_any_element();
                }
                let i = cell;
                let e = &entries[i];
                let menu_on = env.menu_on(&e.id);
                let check = env.check(e, cx);
                let key = SharedString::from(format!("page-row-{}", e.id));
                // Carried away: its place an empty row, as a card's is.
                if p.folders.dragging(&e.id) {
                    let slot = div().id(key).relative().h(px(56.)).child(p.folders.record_card(&e.id))
                        .child(div().absolute().inset_0().rounded(px(ROW_RADIUS)).bg(Theme::fill_hover()));
                    return div().px(px(24.)).child(p.folders.motion(&e.id, slot.into_any_element(), env.lit(&e.id))).into_any_element();
                }
                let over = p.folders.drop_over(&e.id);
                let mut row = div()
                    .id(key.clone())
                    .relative().child(p.folders.record_card(&e.id)).children(crate::devtools::anchor_probe(format!("list:{}", display_title(&e.title))))
                    .when(check.is_none(), |d| d.on_mouse_down(MouseButton::Left, env.arm(&e.id)))
                    // Touch: a long press picks the row up, as a card's.
                    .when(check.is_none() && crate::design::touch(), |d| d.child((env.hold)(&e.id)))
                    .when(over, |d| d.bg(Theme::sidebar_drop()).rounded(px(ROW_RADIUS)))
                    .h(px(56.))
                    .flex()
                    .items_center()
                    .when(cell > 0, |d| d.border_t_1().border_color(row_line(i > 0 && p.page_row_lit(&entries[i - 1], env) || p.page_row_lit(e, env))))
                    .cursor_default()
                    .hover(row_hover)
                    .on_hover(cx.listener(move |p, on: &bool, _, cx| if p.hover_row(&key, *on) { cx.notify() }))
                    .when(menu_on, |d| d.bg(Theme::fill_hover()).rounded(px(ROW_RADIUS)))
                    .on_mouse_up(MouseButton::Middle, env.behind(&e.id))
                    .on_click(env.click(&e.id, false))
                    .when(check.is_none(), |d| d.on_mouse_down(MouseButton::Right, env.right(&e.id)))
                    .child(
                        weight3(title_cell())
                            .pl(px(24.))
                            .pr(px(16.))
                            .flex()
                            .items_center()
                            .when_some(check, |d, c| d.child(c.mr(px(12.))))
                            .child(entry_icon(e))
                            .child(div().min_w_0().text_size(px(15.)).line_height(px(22.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(display_title(&e.title))))
                            .when(e.meta.pinned, |d| d.child(icon("pin-filled", 14., Theme::pinned()).ml(px(6.)))),
                    );
                for c in &cols {
                    row = row.child(col_cell().pl(px(24.)).text_size(px(13.)).text_color(Theme::text_caption()).whitespace_nowrap().overflow_hidden().child(cell_text(e, *c)));
                }
                row = row.child(div().w(px(60.)).flex_none().flex().justify_end().pr(px(12.)).when(!env.batch_on(cx), |d| d.child(p.card_more(e, format!("page-more-{}", e.id), env))));
                div().px(px(24.)).child(p.folders.motion(&e.id, row.into_any_element(), env.lit(&e.id))).into_any_element()
            }).collect::<Vec<_>>()
        })).flex_1().min_h_0().pb(px(24.)).track_scroll(list_scroll).into_any_element() };
        div().flex_1().min_h_0().flex().flex_col().child(header.mx(px(24.)))
            .child(div().relative().flex_1().min_h_0().flex().flex_col()
                .on_mouse_move(Self::track_pressed(cx, &env.to))
                .child(rows).child(self.list_scrollbar.render(&list_scroll.0.borrow().base_handle))).into_any_element()
    }

    /// The grid of cards, `main_w` wide; how many cards a row holds comes back with it.
    pub(crate) fn page_grid(&self, entries: &Rc<Vec<Entry>>, pics: Option<Loose>, main_w: f32, env: &CardEnv, cx: &mut Context<Self>) -> (AnyElement, usize) {
        let grid_scroll = &self.folder_grid_scroll;
        let avail = (main_w - 48.).max(1.);
        let (entries, env2) = (entries.clone(), env.clone());
        let mixed = entries.iter().any(|e| e.meta.folder.is_some() && e.note.is_none());
        // Folders spill past their cell (shadow, tab, the front flaring open), so
        // a level holding them gets more air between cells.
        let gap = if mixed { 24. } else { 16. };
        let wide_cols = (((avail + gap) / (200. + gap)).floor() as usize).max(1);
        let n = if wide_cols >= 4 { (((avail + gap) / (240. + gap)).floor() as usize).max(4) } else { (((avail + gap) / (160. + gap)).floor() as usize).clamp(1, 3) };
        // A card is always 5:6 at its column's width, a folder's too: its tab
        // inside that height, so folders and documents share top and bottom
        // edges (the maintainer, 2026-11-27).
        let col_w = (avail - gap * (n - 1) as f32) / n as f32;
        let card_h = col_w * (6. / 5.);
        let cells = entries.len() + pics.as_ref().map_or(0, Loose::len);
        let rows = cells.div_ceil(n);
        let grid = uniform_list("page-grid-area", rows, cx.processor(move |p, range: std::ops::Range<usize>, window, cx| {
            let env = &env2;
            let was = p.thumb_deferred.replace(!cfg!(target_family = "wasm"));
            let cards: Vec<AnyElement> = range.map(|row| {
                let start = row * n;
                let end = (start + n).min(cells);
                div().w_full().h(px(card_h + gap)).px(px(24.)).pb(px(gap))
                    .grid().grid_cols(n as u16).gap(px(gap))
                    .children((start..end).map(|i| {
                        if let Some((l, k)) = pics.as_ref().and_then(|l| Some((l, i.checked_sub(entries.len())?))) {
                            let id = l.id(k);
                            return p.folders.motion(&id, p.picture_card(l, k, col_w, card_h, env, cx), env.lit(&id));
                        }
                        let e = &entries[i];
                        // A folder with a 正文 is a document with child pages: a document's card (#357).
                        let card = if e.meta.folder.is_some() && e.note.is_none() { p.folder_card(e, col_w, card_h, true, env, window, cx) }
                        else { p.doc_card(e, card_h, true, env, cx) };
                        p.folders.motion(&e.id, card, env.lit(&e.id))
                    }))
                    .into_any_element()
            }).collect();
            p.thumb_deferred.set(was);
            if p.thumb_task.is_none() && !p.thumb_queue.borrow().is_empty() {
                let to = env.to.clone();
                window.defer(cx, move |window, cx| to(CardAct::Previews, window, cx));
            }
            fetch_card_grids(cx);
            cards
        }))
        // The last row's own 16 plus 32 more: 48 below the cards at the end,
        // clear of the window's rounded corner. (32: GPUI 0.2's uniform_list
        // counted its padding twice, and the cards end where that put them.)
        // The top padding sits inside the list's clip, so a folder's papers can
        // rise above the first row without being cut off — and that clip line is
        // where a row scrolling out of sight stops. It used to sit 4pt higher,
        // the list lifted into the tab row above it, so a scrolling row drew over
        // the tabs and the buttons beside them (#238). 16 under the header (the
        // maintainer, 2026-11-26): the first row's top 64pt down the window, the list
        // view's header where it starts; rows scroll right up to the header.
        .flex_1().min_h_0().pt(px(16.)).pb(px(32.)).track_scroll(grid_scroll);
        let scroll = grid_scroll.0.borrow().base_handle.clone();
        let el = div().relative().flex_1().min_h_0().flex().flex_col()
            .on_mouse_move(Self::track_pressed(cx, &env.to))
            .child(grid).child(self.grid_scrollbar.render(&scroll)).into_any_element();
        (el, n)
    }

    /// A document's first page in miniature: a card's face, and the papers
    /// in a folder that show one. `pad`: its margin.
    pub(crate) fn thumb_page(&self, e: &Entry, pad: f32, env: &CardEnv) -> Div {
        let thumb = self.thumb(e, &env.store, &env.entries);
        thumb_page_with(e, &thumb, pad, 0., GRID_ROOM, THUMB_TITLE)
    }

    /// A document's card, `card_h` tall. `drag`: pressed, it starts a drag (not in a 瀑布流,
    /// whose order is the sort's).
    pub(crate) fn doc_card(&self, e: &Entry, card_h: f32, drag: bool, env: &CardEnv, cx: &App) -> AnyElement {
            const RING: f32 = 3.;
            let thumb = self.thumb(e, &env.store, &env.entries);
            let radius = 32.;
            let menu_on = env.menu_on(&e.id);
            let check = env.check(e, cx);
            // 批量管理: the title steps aside for the checkbox, which sits on its first line.
            // A narrow card (a phone's, three in a small window) sets its page tighter.
            let (pad, title) = if card_h < 240. { (16., 15.) } else { (22., 17.) };
            let page = thumb_page_with(e, &thumb, pad, if check.is_some() { CHECK_ROOM } else { 0. }, card_h, title);
            // A page of words runs out softly at the foot, over when it was changed; a PDF's cover and an empty page are the whole face.
            let foot = !super::thumb_blank(e, &thumb) && super::pdf_cover::face(&thumb.blocks, 18.).is_none();
            let (top, bottom) = paper();
            // Carried away as a paper: its place stays as an empty slot of the
            // card's shape (no page, no cover), so nothing half-shows through.
            if self.folders.dragging(&e.id) {
                return div().id(SharedString::from(format!("page-card-{}", e.id))).w_full().min_w_0().h(px(card_h)).relative()
                    .child(self.folders.record_card(&e.id))
                    .child(crate::ui::squircle_surface(radius, Theme::fill_hover()).size_full())
                    .into_any_element();
            }
                div()
                    .id(SharedString::from(format!("page-card-{}", e.id)))
                    .when(check.is_none() && drag, |d| d.on_mouse_down(MouseButton::Left, env.arm(&e.id)))
                    .child(self.folders.record_card(&e.id)).children(crate::devtools::anchor_probe(format!("card:{}", display_title(&e.title))))
                    .when(check.is_none(), |d| d.child((env.hold)(&e.id)))
                    .w_full().min_w_0().h(px(card_h)).relative().group("page-card")
                    .flex_none()
                    // A loose sheet on a folder page: squircle corners, a hairline a little
                    // firmer below and a near, soft shadow (the maintainer, 2026-12-28).
                    .cursor_control()
                    // (the rounded box nearest the squircle)
                    .child(div().absolute().inset_0().rounded(px(radius * 0.55)).shadow(crate::design::shadow::paper()))
                    .on_mouse_up(MouseButton::Middle, env.behind(&e.id))
                    .on_click(env.click(&e.id, false))
                    .when(check.is_none(), |d| d.on_mouse_down(MouseButton::Right, env.right(&e.id)))
                    .child(crate::ui::squircle_surface(radius, down(top, 0., bottom, 1.)).size_full().overflow_hidden()
                        // cut where the fade is whole: `overflow_hidden` clips square, and the words showed past the round corners under it
                        .child(div().absolute().top_0().left_0().right_0().h(relative(if foot { 0.9 } else { 1. })).overflow_hidden().child(page.relative()))
                        .when(foot, |d| d.child(crate::ui::squircle_surface(radius, down(bottom.opacity(0.), 0.66, bottom, 0.9)).absolute().inset_0())
                            .child(div().absolute().left(px(pad)).bottom(px(pad - 6.)).text_size(px(11.)).line_height(px(16.)).text_color(Theme::text_caption()).child(cell_text(e, Col::Modified)))))
                    .children(paper_edge(radius))
                    // Hovered, or its menu open: a soft grey ring around the card.
                    .child(div().absolute().left(px(-RING)).right(px(-RING)).top(px(-RING)).bottom(px(-RING))
                        .when(!menu_on, |d| d.opacity(0.).group_hover("page-card", |s| s.opacity(1.)))
                        .child(crate::ui::squircle_outline(radius + RING, RING, Theme::ring_sheet())))
                    .when_some(check, |d, c| d.child(div().absolute().top(px(pad)).left(px(pad)).h(px(title + 6.)).flex().items_center().child(c)))
                    .when(!env.batch_on(cx) && !crate::design::touch(), |d| d.child(
                        div().absolute().top(px(8.)).right(px(8.))
                            .when(!menu_on, |d| d.opacity(0.).group_hover("page-card", |s| s.opacity(1.)))
                            .child(self.card_more(e, format!("page-gmore-{}", e.id), env).rounded_full().bg(Theme::bg_overlay())),
                    ))
            .into_any_element()
    }

    fn folder_papers(&self, entries: &Entries, id: &str, front: Option<&String>) -> (Rc<[Entry]>, usize) {
        let key = entries.generation();
        let mut p = self.folders.papers.borrow_mut();
        if p.key != Some(key) {
            let _s = crate::devtools::span("papers-index");
            let mut children: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, e) in entries.iter().enumerate() {
                if let Some(parent) = &e.meta.parent { children.entry(parent.clone()).or_default().push(i); }
            }
            *p = Papers { key: Some(key), children, cards: HashMap::new() };
        }
        if let Some(c) = p.cards.get(&(id.to_string(), front.cloned())) { return c.clone(); }
        let n = p.children.get(id).map_or(0, Vec::len);
        // Papers stand for documents. A folder drawn as a paper reads as a note
        // with the folder's name on it, so only documents are painted — but a
        // folder usually holds folders for a while before a document appears,
        // and its documents usually sit deeper, so look all the way down and
        // paint the newest ones (#123).
        // Keep the same stable order on ties without sorting or retaining a whole subtree.
        let mut kids: Vec<&Entry> = Vec::with_capacity(PAPERS);
        let rank = |e: &Entry| (front == Some(&e.id), e.meta.opened.max(e.meta.modified));
        documents_below(entries, &p.children, id, &mut |e| {
            let at = kids.partition_point(|k| rank(k) >= rank(e));
            if at < PAPERS {
                if kids.len() == PAPERS { kids.pop(); }
                kids.insert(at, e);
            }
        }, 0);
        let card = (Rc::<[Entry]>::from_iter(kids.into_iter().cloned()), n);
        p.cards.insert((id.to_string(), front.cloned()), card.clone());
        card
    }

    /// A folder's card, `w` wide (the grid's column width, this frame's: the recorded bounds are last
    /// frame's, stale for a frame after the sidebar opens or closes). `counted`: its count under
    /// its name (not in the 瀑布流's row of subfolders).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn folder_card(&mut self, e: &Entry, w: f32, card_h: f32, counted: bool, env: &CardEnv, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id = e.id.clone();
        let h = card_h;
        // Carried away: its place an empty slot of a card's shape, below the tab as a document's.
        if self.folders.dragging(&id) {
            return div().id(SharedString::from(format!("page-folder-{id}"))).relative().w_full().min_w_0().h(px(h)).flex().flex_col().justify_end()
                .child(self.folders.record_card(&id))
                .child(crate::ui::squircle_surface(32., Theme::fill_hover()).w_full().h(px(h * (1. - TAB))))
                .into_any_element();
        }
        // Touch has no hover: a tap only opens the folder (the papers rise for a card held over it).
        let hot = self.folders.hovered.as_ref() == Some(&id) && self.folders.drag.is_none() && !crate::design::touch();
        let over = self.folders.drop_over(&id) || self.folders.file_over(&id);
        let front = self.folders.fx.get(&id).and_then(|f| f.front.clone());
        let (kids, count) = self.folder_papers(&env.entries, &id, front.as_ref());
        // A folder of pictures and no pages: its papers are its first pictures, the front one shown
        // and the two behind it blank, like prints in a stack (`loose_pictures`).
        let (photos, pictured) = self.loose_pictures(&id, if kids.is_empty() { PAPERS } else { 0 }, &env.store, cx);
        let count = count + pictured;
        // 封面 (`folder_cover`): what the card's back and front are made of.
        let dir = env.store.folder_dir(Some(&id)).unwrap_or_default();
        let cover = folder_cover::of(&dir);
        let baked = cover.as_ref().and_then(|c| folder_cover::baked(c, &dir, w, h, !kids.is_empty() || !photos.is_empty(), cx));

        // ---- Springs.
        let mut fx = self.folders.fx.remove(&id).unwrap_or_else(FolderFx::new);
        let now = crate::design::motion::now();
        let dt = fx.last.replace(now).map_or(1. / 120., |t| now.duration_since(t).as_secs_f32().min(0.032));
        fx.open.to = if hot || over { 1. } else { 0. };
        fx.mouth.to = if over { 1. } else { 0. };
        for p in &mut fx.papers { p.to = fx.open.to + 0.35 * fx.mouth.to; }
        // Reduce Motion keeps the hover and drop cues, without a trail of settling springs.
        let animate = crate::folder_card::hover_motion();
        let mut moving = fx.settle(dt, animate);
        let (o, m, dip) = (fx.open.p, fx.mouth.p, fx.dip.p);
        let lift = -5. * o - 2. * m + 3. * dip;
        let pose_of = |i: usize, r: f32| -> Paper {
            // (dx, top, tilt°) at rest; how far hover moves them; how far a held card parts them.
            let (rest, rise, part) = [
                // Kept inside the card: tilted corners stay clear of the neighbours.
                ((0.0, 0.16, 0.0), (0.0, -0.07, 0.0), (0.0, -0.03, 0.0)),
                ((0.03, 0.135, 2.5), (0.03, -0.055, 2.0), (0.01, -0.02, 1.5)),
                ((-0.035, 0.115, -3.0), (-0.03, -0.05, -2.5), (-0.01, -0.02, -1.5)),
            ][i];
            let (pw, ph) = (0.80 * w, 0.64 * h);
            let dx = (rest.0 + rise.0 * r + part.0 * m) * w;
            let top = (rest.1 + rise.1 * r + part.1 * m) * h + lift;
            Paper { cx: w / 2. + dx, cy: top + ph / 2., w: pw, h: ph, rot: (rest.2 + rise.2 * r + part.2 * m).to_radians(), seed: 0 }
        };
        let mut papers: Vec<Paper> = if photos.is_empty() { kids.iter().enumerate().map(|(i, k)| Paper { seed: seed(&k.id), ..pose_of(i, fx.papers[i].p) }).collect() }
            else { photos.iter().enumerate().map(|(i, p)| Paper { seed: seed(&p.to_string_lossy()), ..pose_of(i, fx.papers[i].p) }).collect() };
        if !animate { fx.arrival = None; }
        if let Some((aid, s)) = &mut fx.arrival {
            let t = pose_of(0, fx.papers[0].p);
            s.target = [t.cx - t.w / 2., t.cy - t.h / 2., t.w, t.h];
            let still = !s.step(dt);
            moving |= !still;
            if let Some(first) = papers.first_mut().filter(|_| kids.first().is_some_and(|k| &k.id == aid)) {
                let [x, y, pw, ph] = s.p;
                *first = Paper { cx: x + pw / 2., cy: y + ph / 2., w: pw, h: ph, rot: 0., seed: first.seed };
            }
            if still { fx.arrival = None; }
        }
        self.folders.fx.insert(id.clone(), fx);
        if moving { window.request_animation_frame(); }
        let lean = 0.03 * h * o + 0.045 * h * m + 0.05 * h * dip;
        let pose = Pose { w, h, lift, open: o, yl: folder_cover::YL * h + lean, yr: folder_cover::YR * h + lean, inset: -(3. * o + 7. * m), papers };

        // ---- Elements: back canvas, the front paper's title, the glass, the labels.
        let record = self.folders.bounds.clone();
        let rid = id.clone();
        // The front paper is never tilted, so it carries the document's real first page.
        let front_face = if kids.first().is_some_and(|k| k.meta.folder.is_none()) || !photos.is_empty() { Face::Content } else { Face::Titled };
        let blank = !photos.is_empty();
        let tint = cover.as_ref().filter(|c| c.picture.is_empty()).and_then(|c| c.hue());
        let (back_coat, front_coat) = match (&baked, tint) {
            (Some(b), _) => (Coat::Picture(b.back.clone()), Coat::Glass(b.front.clone(), b.sides.clone())),
            (None, Some(t)) => (Coat::Tint(t), Coat::Tint(t)),
            _ => (Coat::Bare, Coat::Bare),
        };
        let back = { let pose = pose.clone(); canvas(move |b, _, _| { record.borrow_mut().insert(rid.clone(), b); }, move |b, _, window, _| {
            back_plate_in(b.origin, &pose, &back_coat, window);
            for (i, p) in pose.papers.iter().enumerate().rev() { p.paint(b.origin, if i == 0 || blank { front_face } else { Face::Sketch }, window); }
        }).absolute().inset_0() };
        let photo = pose.papers.first().zip(photos.first()).map(|(p, path)| {
            // a hairline inside the print's edge, so a white picture still reads as a print
            div().absolute().left(px(p.cx - p.w / 2.)).top(px(p.cy - p.h / 2.)).w(px(p.w)).h(px(p.h)).p(px(4.)).rounded(px(10.)).overflow_hidden()
                .child(crate::pictures::picture(path, p.w.max(p.h)).size_full().rounded(px(7.)).object_fit(ObjectFit::Cover))
        });
        let title = pose.papers.first().zip(kids.first()).map(|(p, k)| if front_face == Face::Content {
            div().absolute().left(px(p.cx - p.w / 2.)).top(px(p.cy - p.h / 2.)).w(px(p.w)).h(px(p.h)).rounded(px(10.)).overflow_hidden()
                .child(self.thumb_page(k, 12., env))
        } else {
            div().absolute().left(px(p.cx - p.w / 2. + 12.)).top(px(p.cy - p.h / 2. + 10.)).w(px(p.w - 24.))
                .flex().items_center().gap(px(4.)).overflow_hidden()
                .text_size(px(11.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::text())
                .when_some(k.icon.clone(), |d, em| d.child(div().flex_none().child(em)))
                .when(k.meta.folder.is_some(), |d| d.child(icon("folder", 12., Theme::icon())))
                .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(display_title(&k.title))))
        });
        let front_glass = { let pose = pose.clone(); canvas(|_, _, _| {}, move |b, _, window, _| glass_in(b.origin, &pose, &front_coat, window)).absolute().inset_0() };
        let counted_as = if e.meta.is_gallery() && kids.is_empty() { pictures_count(count) } else { crate::localized_count!(count, "{} 项", "{} item", "{} items", count) };
        let front = front_glass.into_any_element();
        let (ink, ink2) = baked.as_ref().map(|b| b.ink).or(tint.map(folder_cover::ink)).unwrap_or((Theme::text(), Theme::text_caption()));
        let menu_on = env.menu_on(&id);
        // The buttons come with hover only, not under a carried card.
        let reveal = if menu_on { 1. } else { (o - m).clamp(0., 1.) };
        let hover_id = id.clone();
        // Named alone, the buttons float over the label's end and the name gives way to them only
        // as they come, so a narrow card's name reads whole at rest.
        let batch = env.batch_on(cx);
        let float = !counted && !batch;
        let room = if float { reveal * (2. * crate::design::geo().tool_h + 8.) } else { 0. };
        let field = env.rename.as_ref().filter(|(target, _)| *target == id);
        let name = if let Some((_, field)) = field {
            field.update(cx, |f, _| f.color = ink);
            div().id("rename-folder-card").relative().h(px(22.)).w_full().overflow_hidden()
                .children(crate::devtools::anchor_probe("rename-card")).child(field.clone())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation()).into_any_element()
        } else {
            div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(ink)
                .overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui_text(display_title(&e.title))).into_any_element()
        };
        let label = div().absolute().left(px(16.)).right(px(14.)).bottom(px(14. - lift)).flex().items_end().gap(px(8.))
            .child(div().flex_1().min_w_0().mr(px(room)).flex().flex_col()
                .child(name)
                .when(counted, |d| d.child(div().text_size(px(12.)).line_height(px(18.)).text_color(ink2).child(counted_as))))
            // touch: no hover to show them by (a long press is the folder's menu), and they would take the name's room
            .when(!batch && !crate::design::touch(), |d| d.child(div().flex().items_end().gap(px(8.)).when(float, |b| b.absolute().right_0().bottom_0())
                // Outline buttons floating on the tile, round.
                .child(crate::design::Button::outline(SharedString::from(format!("page-fnew-{id}"))).sized(crate::design::ButtonSize::Tool).rounded_full().opacity(reveal)
                    .tip(if e.meta.is_gallery() { super::masonry_page::add_label() } else { crate::l10n::tr("新建文档", "New document") }, None)
                    .child(crate::design::icon("plus", 16., if cover.is_some() { ink } else { crate::design::color::muted_foreground() }).with_transformation(Transformation::scale(size(0.7 + 0.3 * reveal, 0.7 + 0.3 * reveal))))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click({ let to = env.to.clone(); let id = id.clone(); move |_, window, cx| { cx.stop_propagation(); to(CardAct::NewChild(id.clone()), window, cx); } }))
                .child(self.card_more(e, format!("page-fmore-{id}"), env).variant(crate::design::ButtonVariant::Outline).sized(crate::design::ButtonSize::Tool).rounded_full().opacity(reveal))));
        // 批量管理: checked like a document card, its box where a card's is (12 into the folder's body).
        let check = env.check(e, cx).map(|c| div().absolute().left(px(12.)).top(px(TAB * h + 12. + lift)).child(c));
        div().id(SharedString::from(format!("page-folder-{id}"))).relative().w_full().min_w_0().h(px(h)).cursor_control()
            .on_hover(cx.listener(move |p, on: &bool, _, cx| {
                if *on { p.folders.hovered = Some(hover_id.clone()); }
                else if p.folders.hovered.as_ref() == Some(&hover_id) { p.folders.hovered = None; }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, { let (page, id, to, batch) = (cx.weak_entity(), id.clone(), env.to.clone(), env.batch.clone()); move |ev: &MouseDownEvent, window, cx| {
                // A press sinks the front a little; the release springs it back (not a tap, which just opens it).
                let _ = page.update(cx, |p, cx| { if !crate::design::touch() && let Some(f) = p.folders.fx.get_mut(&id) { f.dip.v += 2.2; } cx.notify(); });
                // Picked up like a document card (not in 批量管理, where a press checks it).
                if !batch.read(cx).on() { to(CardAct::Arm(id.clone(), ev.position), window, cx); }
            }})
            .on_mouse_up(MouseButton::Middle, env.behind(&id))
            .on_click(env.click(&id, true))
            .when(!batch, |d| d.on_mouse_down(MouseButton::Right, {
                let (id, to) = (id.clone(), env.to.clone());
                move |ev, window, cx| to(CardAct::FolderMenu(id.clone(), ev.position), window, cx)
            }))
            .child(back).children(photo).children(title).child(front).child(label).children(check)
            // Touch: a long press picks it up (a phone's page: its menu first, `phone.rs`).
            .when(!batch && crate::design::touch(), |d| d.child((env.hold)(&id)))
            .children(crate::devtools::anchor_probe(format!("card:{}", display_title(&e.title))))
            .into_any_element()
    }
}

/// Every document anywhere under `id`, newest first once sorted by the caller.
fn documents_below<'a>(entries: &'a [Entry], children: &HashMap<String, Vec<usize>>, id: &str, out: &mut impl FnMut(&'a Entry), depth: usize) {
    // A folder that contains itself would otherwise recurse forever.
    if depth > 32 {
        return;
    }
    for &i in children.get(id).map_or(&[][..], Vec::as_slice) {
        let e = &entries[i];
        if e.meta.folder.is_some() {
            documents_below(entries, children, &e.id, out, depth + 1);
        } else {
            out(e);
        }
    }
}
