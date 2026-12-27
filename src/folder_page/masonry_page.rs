//! A folder page as a 瀑布流: its pictures laid out in rows, each carried to its place by a
//! spring, decoded nearest first, leaning in under the pointer; the subfolders in a row above.
use super::FolderPage;
use super::cards::{CardAct, CardEnv};
use crate::design::{color, shadow};
use crate::l10n::tr;
use crate::design::motion::Spring;
use crate::store::Entry;
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashMap;
use std::rc::Rc;
use web_time::Instant;
use crate::masonry::{AHEAD, AHEAD_LEAD, AHEAD_TRAIL, DWELL, FADE, HOVER_IN, HOVER_OUT, HOVER_STILL, HOVER_ZOOM, Kind, Lean, Motion, RADIUS, SIDE, TILE, TILE_ROOM, TILE_SHADOW, TOP, decode_long, is_subfolder, layout, rung};

/// A 图库's 「＋」.
pub(crate) fn add_label() -> &'static str { tr("添加图片", "Add Pictures") }
/// The names people see, in one place.
pub(crate) fn gallery_label() -> &'static str { tr("图库", "Gallery") }
pub(crate) fn untitled_gallery() -> &'static str { tr("未命名图库", "Untitled Gallery") }

impl FolderPage {
    /// 图库 `folder` (`gallery`), or an ordinary folder's own pictures (`entries` empty then). `None` while its pictures are first read.
    /// `main_w`: the page's width; `env`: what the cards in the row above know of the window.
    pub(crate) fn masonry_page(&mut self, folder: &str, gallery: bool, entries: &Rc<Vec<Entry>>, main_w: f32, env: &CardEnv, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mz = self.masonry.clone();
        let look = mz.look(folder);
        let dir = Self::picture_dir(&env.store, folder);
        let pics = match &dir { Some(d) => self.pictures(d, look.deep && gallery, &env.store, cx)?, None => Rc::new(vec![]) };
        let cards = self.masonry_cards(&pics);
        // the row above the pictures: the subfolders, then the notes put in from outside, once asked for
        let notes: Vec<String> = entries.iter().filter(|e| !is_subfolder(e)).map(|e| e.id.clone()).collect();
        let subs: Vec<&Entry> = entries.iter().filter(|e| is_subfolder(e)).chain(entries.iter().filter(|e| !is_subfolder(e) && self.gallery_notes)).collect();
        if cards.list.is_empty() && entries.is_empty() { return Some(self.empty_gallery(folder, gallery, env)) }
        let width = (main_w - SIDE * 2.).max(1.);
        let (target, gap) = (look.column(), look.spacing());
        let mut m = mz.motion.borrow_mut();
        if m.folder.as_deref() != Some(folder) { *m = Motion { folder: Some(folder.to_string()), cards: m.cards.take(), ..Default::default() }; }
        // ---- layout, and the springs that carry each card to its place
        let stamp = { use std::hash::{Hash, Hasher}; let mut h = rustc_hash::FxHasher::default(); (Rc::as_ptr(&cards) as usize, width.to_bits(), target.to_bits(), gap.to_bits()).hash(&mut h); h.finish() };
        let changed = m.layout.as_ref().is_none_or(|(s, _)| *s != stamp);
        let had = m.layout.is_some();
        if changed {
            let ratios: Vec<f32> = cards.list.iter().map(|c| c.ratio).collect();
            m.layout = Some((stamp, Rc::new(layout::layout(&ratios, width, target, gap))));
        }
        let lay = m.layout.as_ref().map(|(_, l)| l.clone()).unwrap_or_else(|| Rc::new(layout::layout(&[], width, target, gap)));
        let vp = mz.scroll.bounds();
        let view_h = if vp.size.height > px(0.) { f32::from(vp.size.height) } else { f32::from(window.viewport_size().height) };
        let offset = mz.scroll.offset();
        let mut top = -f32::from(offset.y) - mz.above.get();
        let mut shift = 0.;
        if changed {
            // the card at the top of the view stays where it is; the page scrolls under it
            if had && top > 0. && let Some((i, old)) = cards.list.iter().enumerate().find_map(|(i, c)| m.targets.get(&c.key).filter(|r| r[1] + r[3] > top).map(|r| (i, *r))) {
                shift = lay.rects[i][1] - old[1];
                if shift != 0. { mz.scroll.set_offset(point(offset.x, offset.y - px(shift))); top += shift; }
            }
            if shift != 0. { for s in m.springs.values_mut() { s.p[1] += shift; } }
        }
        // The window resized: the cards go to their places at once, as the 宫格's do; the springs
        // chasing a width that moves every frame would lag and overshoot it. (A slider, a
        // new picture or a column more still carries them.)
        let resized = changed && had && m.width != width;
        m.width = width;
        let old_targets = if changed { std::mem::replace(&mut m.targets, cards.list.iter().zip(&lay.rects).map(|(c, r)| (c.key.clone(), *r)).collect()) } else { HashMap::new() };
        let now = crate::design::motion::now();
        let dt = m.last.map_or(0., |t| now.duration_since(t).as_secs_f32()).min(1. / 30.);
        m.last = Some(now);
        if (top - m.top).abs() > 0.5 { m.heading = (top - m.top).signum(); m.scrolled = Some(now); }
        m.top = top;
        let (before, after) = match m.heading { h if h > 0. => (AHEAD_TRAIL, AHEAD_LEAD), h if h < 0. => (AHEAD_LEAD, AHEAD_TRAIL), _ => (AHEAD, AHEAD) };
        let (lo, hi) = (top - view_h * before, top + view_h * (1. + after));
        let meets = |r: &[f32; 4]| r[1] + r[3] >= lo && r[1] <= hi;
        let mut moving = false;
        let mut seen = std::collections::HashSet::new();
        let mut shown: Vec<(usize, [f32; 4])> = vec![];
        // The shortest column only grows, so tops are sorted. During reflow a spring
        // can still be in sight far from its new target: keep the full pass then.
        let range = if changed || m.springs.values().any(|s| s.p != s.target) {
            0..lay.rects.len()
        } else {
            let tallest = layout::card_h(lay.col_w, layout::MIN_RATIO);
            lay.rects.partition_point(|r| r[1] + tallest < lo)..lay.rects.partition_point(|r| r[1] <= hi)
        };
        for i in range {
            let (c, t) = (&cards.list[i], &lay.rects[i]);
            let near = meets(t) || m.springs.get(&c.key).is_some_and(|s| meets(&s.p));
            if !near { continue }
            // a card coming into view as the layout changes starts from where it was, if that was near
            let start = old_targets.get(&c.key).map(|r| [r[0], r[1] + shift, r[2], r[3]]).filter(|r| (r[1] - t[1]).abs() < view_h * 1.5).unwrap_or(*t);
            let s = m.springs.entry(c.key.clone()).or_insert_with(|| Spring::new(start));
            s.target = *t;
            if resized { s.p = *t; s.v = [0.; 4]; }
            moving |= s.step(dt);
            seen.insert(c.key.clone());
            shown.push((i, s.p));
        }
        m.springs.retain(|k, _| seen.contains(k));
        // ---- decoding: more decoders while this shows, those on screen first (nearest the
        // middle), then those coming
        crate::pictures::boost_decoders();
        let mid = top + view_h / 2.;
        // the viewer's picture and its neighbours before all, then the one under the pointer
        // the picture the pointer rests on (not one passing under it as the view scrolls): it leans
        // in, and after `DWELL` it decodes at the viewer's size
        let still = m.scrolled.is_none_or(|t| now.duration_since(t) > HOVER_STILL);
        let resting = mz.hover.get().filter(|_| still);
        let dwelt = resting.filter(|(_, at)| now.duration_since(*at) >= DWELL).map(|(pi, _)| pi);
        if (resting.is_some() && dwelt.is_none()) || (mz.hover.get().is_some() && !still) { window.request_animation_frame(); }
        let first: Vec<std::sync::Arc<std::path::Path>> = match mz.viewer.borrow().as_ref() {
            Some(v) => v.near().into_iter().map(|p| p.path.clone()).collect(),
            None => dwelt.and_then(|pi| pics.get(pi)).map(|p| p.path.clone()).into_iter().collect(),
        };
        let mut ranks: HashMap<_, u32> = shown.iter().map(|(i, p)| {
            let Kind::Pic(pi) = cards.list[*i].kind;
            let d = (p[1] + p[3] / 2. - mid).abs();
            let on = p[1] + p[3] >= top && p[1] <= top + view_h;
            (pics[pi].path.clone(), 4 + d as u32 + if on { 0 } else { 1 << 20 })
        }).collect();
        for (r, p) in first.into_iter().enumerate() { ranks.insert(p, r as u32); }
        crate::pictures::rank_pictures(ranks);
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width) - mz.left.get(), f32::from(vp.height));
        // ---- decode size: held while a slider is; the last size drawn while the next decodes
        let held = mz.held.get().is_some();
        let want = rung(lay.col_w);
        if m.decode.0 == 0. { m.decode = (want, want); }
        else if !held && !moving && m.decode.0 != want { m.decode = (want, m.decode.0); }
        let (dec, dec_prev) = m.decode;
        // ---- cards
        let origin = mz.origin.get();
        if mz.viewer.borrow().as_ref().is_some_and(|v| v.ended) { *mz.viewer.borrow_mut() = None; }
        let hidden = mz.viewer.borrow().as_ref().and_then(|v| v.hides());
        let mut boxes = HashMap::new();
        let mut els: Vec<AnyElement> = Vec::with_capacity(shown.len());
        let mut fading = false;
        let animate = crate::folder_card::hover_motion();
        for (i, p) in shown {
            let c = &cards.list[i];
            let [x, y, w, h] = p;
            boxes.insert(c.key.clone(), Bounds::new(point(origin.x + px(x), origin.y + px(y)), size(px(w), px(h))));
            if hidden.as_ref() == Some(&c.key) { continue }
            let place = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h));
            els.push(match c.kind {
                Kind::Pic(pi) => {
                    let pic = &pics[pi];
                    let (path, path2, ratio) = (pic.path.clone(), pic.path.clone(), pic.ratio());
                    let key = c.key.clone();
                    let (all, order) = (pics.clone(), cards.pics.clone());
                    // Until it decodes: its last decode a few pixels a side, stretched soft as a blur
                    // (or its colour); then it comes in over it. Once in, the card has no fill: the
                    // picture's edge pixels are sampled half transparent, and a dark picture's mean
                    // colour showed through them as a black rim.
                    let tiny = crate::pictures::tiny(&path);
                    let t = crate::pictures::picture_ready(&path, decode_long(dec, ratio), cx).map_or(0., |r| (now.duration_since(r).as_secs_f32() / FADE).min(1.));
                    if t < 1. { fading = true; }
                    let shown_a = 1. - (1. - t) * (1. - t);
                    // under the pointer: in slowly, out quickly, from wherever it is
                    let on = resting.is_some_and(|(h, _)| h == pi) && hidden.is_none();
                    let hz = if !animate {
                        if on { 1. } else { 0. }
                    } else if on || m.hovers.contains_key(&c.key) {
                        let f = m.hovers.entry(c.key.clone()).or_insert(Lean { from: 0., to: 0., at: now, dur: HOVER_OUT });
                        if (f.to == 1.) != on { *f = Lean { from: f.value(now), to: if on { 1. } else { 0. }, at: now, dur: if on { HOVER_IN } else { HOVER_OUT } }; }
                        fading |= !f.done(now);
                        f.value(now)
                    } else { 0. };
                    let zoom = 1. + HOVER_ZOOM * hz;
                    let zoomed = hz > 0. && shown_a >= 1.;
                    let (path3, long) = (pic.path.clone(), decode_long(dec, ratio));
                    place.id(("masonry-pic", i)).rounded(px(RADIUS)).when(t < 1., |d| d.bg(tiny.as_ref().map_or(color::muted(), |t| t.1))).shadow(shadow::frame()).cursor_pointer()
                        .children(tiny.filter(|_| t < 1.).map(|(im, _)| img(ImageSource::Render(im)).absolute().inset_0().size_full().rounded(px(RADIUS)).object_fit(ObjectFit::Cover)))
                        // grown, the picture is painted past the card's box and clipped to its round corners
                        .when(zoomed, |d| d.child(canvas(|_, _, _| {}, move |b, _, window, cx| {
                            let Some(im) = crate::pictures::board_picture(&path3, long * 1.5, window, cx).or_else(|| crate::pictures::board_picture(&path3, long, window, cx)) else { return };
                            let fit = ObjectFit::Cover.get_bounds(b, im.size(0));
                            let (w, h) = (fit.size.width * zoom, fit.size.height * zoom);
                            let c = fit.center();
                            let _ = window.paint_image(b, Bounds::new(point(c.x - w / 2., c.y - h / 2.), size(w, h)), Corners::all(px(RADIUS)), im, 0, false);
                        }).absolute().inset_0()))
                        .child(crate::pictures::picture_eager(&path, decode_long(dec, ratio)).absolute().inset_0().size_full().rounded(px(RADIUS)).object_fit(ObjectFit::Cover).opacity(if zoomed { 0. } else { shown_a })
                            .when(dec_prev != dec, |im| im.with_loading(move || crate::pictures::picture_eager(&path2, decode_long(dec_prev, ratio)).size_full().rounded(px(RADIUS)).object_fit(ObjectFit::Cover).into_any_element())))
                        // under the pointer, it decodes at the viewer's size, so it opens sharp
                        .when(dwelt == Some(pi), |d| d.child(crate::pictures::picture_eager(&pic.path, crate::masonry::viewer::shown_long(pic, vw, vh)).absolute().size_0().opacity(0.)))
                        .on_hover(cx.listener(move |p, on: &bool, _, cx| {
                            let h = &p.masonry.hover;
                            if *on { h.set(Some((pi, Instant::now()))); cx.notify(); } else if h.get().is_some_and(|(p, _)| p == pi) { h.set(None); cx.notify(); }
                        }))
                        .on_mouse_down(MouseButton::Right, { let (to, path) = (env.to.clone(), pic.path.clone()); move |ev, window, cx| to(CardAct::PictureMenu(path.clone(), ev.position), window, cx) })
                        .on_click(cx.listener(move |p, _, window, cx| {
                            let Some(at) = order.iter().position(|o| *o == pi) else { return };
                            let from = p.masonry.motion.borrow().shown.get(&key).copied();
                            let mz = p.masonry.clone(); mz.open_picture(all.clone(), order.clone(), at, from, window, cx); cx.notify();
                        }))
                        .into_any_element()
                }
            });
        }
        m.hovers.retain(|_, f| animate && (f.to != 0. || !f.done(now)));
        m.shown = boxes;
        drop(m);
        if moving || fading { window.request_animation_frame(); }
        // ---- the page: subfolders, then the cards
        let (origin_rec, above_rec, scroll) = (mz.origin.clone(), mz.above.clone(), mz.scroll.clone());
        let area = div().relative().w(px(lay.width)).h(px(lay.height)).flex_none()
            .child(canvas(move |b, _, _| origin_rec.set(b.origin), |_, _, _, _| {}).absolute().inset_0())
            .children(els);
        let line = (!notes.is_empty()).then(|| self.notes_line(folder, notes, env, cx));
        let strip = (!subs.is_empty()).then(|| self.subfolder_strip(&subs, main_w, env, cx));
        let content = div().id("masonry").size_full().overflow_y_scroll().track_scroll(&mz.scroll)
            .child(div().flex().flex_col().px(px(SIDE)).pt(px(TOP)).pb(px(48.))
                .children(line)
                .children(strip.map(|s| div().flex_none().mt(px(-TILE_ROOM.min(TOP))).pb(px(gap.max(12.) + 4.)).mb(px(6. - TILE_SHADOW)).child(s)))
                .child(div().relative().child(canvas(move |b, _, _| {
                    // how far below the content's top the cards begin (the scroll offset taken out)
                    let top = f32::from(b.origin.y - scroll.bounds().origin.y - scroll.offset().y);
                    above_rec.set(top.max(0.));
                }, |_, _, _, _| {}).absolute().top_0().left_0().size(px(1.))).child(area))
                // no pictures here: the row above holds all there is
                // as the other empty states draw it (`trash::empty_state`), with a line on what it shows
                .when(cards.list.is_empty(), |d| d.child(div().pt(px(if subs.is_empty() { 120. } else { 56. })).flex().flex_col().items_center()
                    .child(img(crate::trash::illus_for("illus/empty-pictures.svg")).size(px(120.)))
                    .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(crate::theme::Theme::text_caption()).child(tr("这里还没有图片", "No pictures here yet"))))));
        let left = mz.left.clone();
        Some(div().relative().flex_1().min_h_0().flex().flex_col().child(canvas(move |b, _, _| left.set(f32::from(b.left())), |_, _, _, _| {}).absolute().inset_0()).child(content).child(mz.bar.render(&mz.scroll))
            .children(self.masonry.render_viewer(window)).into_any_element())
    }

    /// A 图库 with nothing in it: how to put pictures in.
    fn empty_gallery(&self, folder: &str, gallery: bool, env: &CardEnv) -> AnyElement {
        let (to, id) = (env.to.clone(), folder.to_string());
        div().flex_1().flex().flex_col().items_center().justify_center().pb(px(64.))
            .child(img(crate::trash::illus_for("illus/empty-pictures.svg")).size(px(120.)))
            .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(crate::theme::Theme::text_caption())
                .child(if gallery && !crate::design::touch() { tr("把图片拖进来，或者粘贴到这里", "Drag pictures here, or paste them") } else { tr("这里还没有图片", "No pictures here yet") }))
            .when(gallery, |d| d.child(crate::design::Button::outline("gallery-add").sized(crate::design::ButtonSize::Sm).mt(px(12.)).icon("plus").label(add_label())
                .on_click(move |_, window, cx| to(CardAct::NewChild(id.clone()), window, cx))))
            .into_any_element()
    }

    /// 「这里还有 2 篇笔记」 over a 图库: notes put in from outside (the Finder, sync), never hidden.
    fn notes_line(&self, folder: &str, notes: Vec<String>, env: &CardEnv, cx: &mut Context<Self>) -> AnyElement {
        use crate::design::{Button, ButtonSize};
        let (to, id, n, open) = (env.to.clone(), folder.to_string(), notes.len(), self.gallery_notes);
        div().flex_none().mb(px(12.)).flex().items_center().gap(px(4.)).text_size(px(13.)).line_height(px(20.)).text_color(crate::theme::Theme::text_caption())
            .child(div().mr(px(4.)).child(crate::localized_count!(n, "这里还有 {} 篇笔记", "{} note is in here too", "{} notes are in here too", n)))
            .child(Button::ghost("gallery-notes").sized(ButtonSize::Xs).label(if open { tr("收起", "Hide") } else { tr("查看", "Show") })
                .on_click(cx.listener(|p, _, _, cx| { p.gallery_notes = !p.gallery_notes; cx.notify(); })))
            .child(Button::ghost("gallery-notes-out").sized(ButtonSize::Xs).label(tr("移到上一级", "Move Up One Level"))
                .on_click(move |_, window, cx| to(CardAct::NotesOut(id.clone(), notes.clone()), window, cx)))
            .into_any_element()
    }

    /// The subfolders above a 瀑布流, one row however many there are, scrolled sideways: the
    /// 宫格's folder and page cards a size down. Built in a one-row list so the
    /// folder cards get the window and the workspace mutably, as the 宫格's do.
    fn subfolder_strip(&self, subs: &[&Entry], view_w: f32, env: &CardEnv, cx: &mut Context<Self>) -> AnyElement {
        let subs: Rc<Vec<Entry>> = Rc::new(subs.iter().map(|e| (*e).clone()).collect());
        // tiles: room above the cards for their papers rising on hover, as the 宫格's list keeps
        let h = TILE_ROOM + TILE.1 + TILE_SHADOW;
        let (scroll, env) = (self.masonry.subs_scroll.clone(), env.clone());
        // how far it runs past the page, estimated (the row's own measure is a frame late)
        let off = -f32::from(scroll.offset().x);
        let max = (subs.len() as f32 * (TILE.0 + 16.) - 16. + 2. * SIDE - view_w).max(0.);
        // the row fades out at an edge with more beyond it
        let fade = |left: bool| {
            let (bg, clear) = (color::background(), { let mut c = color::background(); c.a = 0.; c });
            div().absolute().top_0().bottom_0().w(px(SIDE + 24.)).when(left, |d| d.left_0()).when(!left, |d| d.right_0())
                .bg(linear_gradient(if left { 90. } else { 270. }, linear_color_stop(bg, 0.3), linear_color_stop(clear, 1.)))
        };
        let list = uniform_list("masonry-subs", 1, cx.processor(move |p, _range: std::ops::Range<usize>, window, cx| {
            vec![p.subfolder_row(&subs, &scroll, &env, window, cx)]
        })).h(px(h)).w_full();
        div().relative().mx(px(-SIDE)).h(px(h)).child(list)
            .when(off > 1., |d| d.child(fade(true)))
            .when(max - off > 1., |d| d.child(fade(false)))
            .into_any_element()
    }

    fn subfolder_row(&mut self, subs: &[Entry], scroll: &ScrollHandle, env: &CardEnv, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut row = div().flex().flex_none().px(px(SIDE)).gap(px(16.)).pt(px(TILE_ROOM)).pb(px(TILE_SHADOW));
        for e in subs {
            row = row.child(div().flex_none().w(px(TILE.0)).h(px(TILE.1)).child(if is_subfolder(e) { self.folder_card(e, TILE.0, TILE.1, false, env, window, cx) }
                else { self.doc_card(e, TILE.1, false, env, cx) }));
        }
        div().id("masonry-subs-row").w_full().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(scroll).child(row).into_any_element()
    }
}
