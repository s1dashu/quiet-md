//! The pictures lying in an ordinary folder beside its notes, no document's: each a card of its own on
//! the folder's page after its pages, in the page's order, opening in the 瀑布流's viewer (the maintainer,
//! 2026-12-27, over one stacked card for them all). In the 列表 each is a row; the 表格, whose columns
//! are the notes' properties, has one row for them all.
use super::cards::{CardAct, CardEnv, pictures_count};
use super::{Col, FolderPage, weight3};
use crate::design::Pointer;
use crate::masonry::{Pic, decode_long};
pub(crate) use crate::masonry::PICTURES;
use crate::shared_store::SharedStore;
use crate::theme::Theme;
use crate::trash::{row_hover, row_line};
use gpui::{prelude::FluentBuilder, *};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// A card's corners: a circle's radius as near a document card's squircle as one comes.
const R: f32 = 18.;

/// The pictures of ordinary folder `folder`: by their names until they are read (a page's first frame).
#[derive(Clone)]
pub(crate) struct Loose { pub folder: String, names: Rc<Vec<Arc<Path>>>, read: Option<(Rc<Vec<Pic>>, Rc<Vec<usize>>)> }

impl Loose {
    pub(crate) fn len(&self) -> usize { self.read.as_ref().map_or(self.names.len(), |(_, o)| o.len()) }
    fn pic(&self, k: usize) -> Option<&Pic> { self.read.as_ref().map(|(p, o)| &p[o[k]]) }
    fn path(&self, k: usize) -> Arc<Path> { self.pic(k).map_or_else(|| self.names[k].clone(), |p| p.path.clone()) }
    pub(crate) fn id(&self, k: usize) -> String { format!("{PICTURES}{}", self.path(k).display()) }
}

impl FolderPage {
    pub(crate) fn loose_cards(&self, folder: &str, store: &SharedStore, cx: &mut Context<Self>) -> Option<Loose> {
        let dir = Self::picture_dir(store, folder)?;
        let l = match self.pictures(&dir, false, store, cx) {
            Some(pics) => { let order = self.masonry_cards(&pics).pics.clone(); Loose { folder: folder.into(), names: Default::default(), read: Some((pics, order)) } }
            None => Loose { folder: folder.into(), names: Rc::new(self.loose_pictures(folder, usize::MAX, store, cx).0), read: None },
        };
        (l.len() > 0).then(|| { self.masonry.on_page(folder, l.read.clone()); l })
    }

    /// What a picture's card and row share: its box noted for the viewer, a click opens it, a right click its menu.
    fn picture_base(&self, l: &Loose, k: usize, env: &CardEnv, cx: &App) -> Stateful<Div> {
        let path = l.path(k);
        let to = env.to.clone();
        div().id(("page-picture", k)).relative().w_full().min_w_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .map(|d| if env.batch_on(cx) { d.opacity(0.5) } else {
                d.on_click(env.ask(CardAct::Picture(l.id(k))))
                    .on_mouse_down(MouseButton::Right, move |ev, window, cx| to(CardAct::PictureMenu(path.clone(), ev.position), window, cx))
            })
    }

    /// Picture `k`, filling a card of the grid's.
    pub(super) fn picture_card(&self, l: &Loose, k: usize, w: f32, h: f32, env: &CardEnv, cx: &App) -> AnyElement {
        const RING: f32 = 3.;
        let path = l.path(k);
        // what the crop leaves shown is as sharp as the card
        let ratio = l.pic(k).map_or(1., Pic::ratio).clamp(0.25, 4.);
        let col = w.max(h * ratio);
        let menu_on = self.pic_menu.as_ref().is_some_and(|(p, _)| *p == path);
        self.picture_base(l, k, env, cx).h(px(h)).group("page-card").cursor_control()
            .child(div().absolute().left(px(6.)).right(px(6.)).top(px(10.)).bottom_0().rounded(px(R)).shadow(crate::design::shadow::sheet()))
            .child(div().absolute().inset_0().rounded(px(R)).bg(crate::design::color::card())
                .child(self.masonry.record(&path))
                .when(!self.masonry.out_of_card(&path), |d| d.child(crate::pictures::picture(&path, decode_long(col, ratio)).size_full().rounded(px(R)).object_fit(ObjectFit::Cover))))
            .child(div().absolute().inset_0().rounded(px(R)).border(px(0.5)).border_color(Theme::line_sheet()))
            .child(div().absolute().inset(px(-RING)).rounded(px(R + RING)).border(px(RING)).border_color(Theme::ring_sheet())
                .when(!menu_on, |d| d.opacity(0.).group_hover("page-card", |s| s.opacity(1.))))
            .children(crate::devtools::anchor_probe(format!("card:{}", name(&path))))
            .into_any_element()
    }

    /// Picture `k` as a row of the list: small, its name, its times under `cols`.
    pub(super) fn picture_row(&self, l: &Loose, k: usize, line: bool, cols: &[Col], env: &CardEnv, cx: &App) -> AnyElement {
        let path = l.path(k);
        let cell = || div().flex_grow_1().flex_shrink_1().flex_basis(relative(0.));
        let mut row = self.picture_base(l, k, env, cx).h(px(56.)).flex().items_center().cursor_default().hover(row_hover)
            .when(line, |d| d.border_t_1().border_color(row_line(false)))
            .child(weight3(cell().min_w(px(200.))).pl(px(24.)).pr(px(16.)).flex().items_center()
                .child(div().relative().size(px(24.)).mr(px(12.)).flex_none().child(self.masonry.record(&path))
                    .child(crate::pictures::picture(&path, 48.).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover)))
                .child(div().min_w_0().text_size(px(15.)).line_height(px(22.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(name(&path))));
        for c in cols {
            let at = l.pic(k).and_then(|p| match c { Col::Modified => Some(p.modified), Col::Created => Some(p.created), Col::Visited => None });
            row = row.child(cell().max_w(px(240.)).min_w(px(120.)).pl(px(24.)).text_size(px(13.)).text_color(Theme::text_caption()).whitespace_nowrap().overflow_hidden().children(at.map(crate::ui::format_visit)));
        }
        row.child(div().w(px(60.)).flex_none()).children(crate::devtools::anchor_probe(format!("list:{}", name(&path)))).into_any_element()
    }

    /// Over the 表格: the pictures as one row, which opens them on the page.
    pub(crate) fn pictures_row(&self, l: &Loose, env: &CardEnv) -> AnyElement {
        div().id("page-pictures").relative().h(px(56.)).flex().items_center().pl(px(24.)).pr(px(16.)).cursor_default().hover(row_hover)
            .on_click(env.ask(CardAct::Pictures(l.folder.clone())))
            .child(crate::pictures::picture(&l.path(0), 48.).size(px(24.)).mr(px(12.)).flex_none().rounded(px(5.)).object_fit(ObjectFit::Cover))
            .child(div().text_size(px(15.)).line_height(px(22.)).child(crate::l10n::tr("图片", "Pictures")))
            .child(div().ml(px(8.)).text_size(px(13.)).text_color(Theme::text_caption()).child(pictures_count(l.len())))
            .children(crate::devtools::anchor_probe("list:pictures"))
            .into_any_element()
    }
}

fn name(path: &Path) -> String { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
