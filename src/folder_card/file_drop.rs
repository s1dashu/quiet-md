//! Files dragged in from the Finder over a folder's page, the state's side: the folder under
//! them, the drop, and the veil with its tray (`FileDrop`). The window says what the page shows
//! and imports what a drop asks.
use super::{ART_H, ART_W, Face, FileDrop, FolderCards, PAPERS, Paper, Pose, back_plate, glass};
use crate::store::Entry;
use crate::theme::{self, Theme, craft, ca};
use crate::ui::{icon, ui_text};
use fdl_core::vfs::PathExt as _;
use gpui::{prelude::FluentBuilder, *};
use std::path::PathBuf;

impl FolderCards {
    /// Files dragged off the page (over the sidebar): the tray steps back. True when there was one.
    pub(crate) fn file_leave(&mut self) -> bool { self.file_drop.as_mut().map(|d| d.leave()).is_some() }

    /// Files `paths` dragged to `at` over the level `shown`: the folder card under them notices.
    pub(crate) fn file_at(&mut self, at: Point<Pixels>, paths: Vec<PathBuf>, shown: &[Entry], (gallery, wall): (bool, bool)) {
        if self.file_drop.as_ref().is_none_or(|d| d.landed.is_some()) { self.file_drop = Some(FileDrop::new(paths)); }
        let over = shown.iter().filter(|e| e.meta.folder.is_some() && e.note.is_none())
            .find(|e| self.bounds.borrow().get(&e.id).is_some_and(|b| b.contains(&at)))
            .map(|e| (e.id.clone(), e.meta.is_gallery(), e.meta.wall));
        let Some(d) = self.file_drop.as_mut() else { return };
        d.leaving = false;
        (d.gallery, d.wall) = over.as_ref().map_or((gallery, wall), |o| (o.1, o.2));
        let over = over.map(|o| o.0);
        if over != d.over {
            // The folder notices, as it does for a dragged card.
            if let Some(f) = over.as_ref().and_then(|k| self.fx.get_mut(k)) { f.dip.v -= 1.6; }
            d.over = over;
        }
        d.at = at;
        d.inside = d.zone.get().is_some_and(|z| z.contains(&at));
    }

    /// Let go: into the folder under the pointer, else `page` (the folder page shown; `None`: the
    /// top of 我的文档). `None`: nothing was dragged; `Some(None)`: nothing to import, a shake;
    /// else where to and what to import.
    pub(crate) fn file_drop(&mut self, paths: Vec<PathBuf>, page: Option<String>) -> Option<Option<(Option<String>, Vec<PathBuf>)>> {
        if self.file_drop.is_none() { self.file_drop = Some(FileDrop::new(paths)); }
        let d = self.file_drop.as_mut()?;
        if d.importable() == 0 {
            d.shake.v += 34.;
            d.leaving = true;
            return Some(None);
        }
        let target = d.over.clone().or(page);
        d.landed = Some(target.clone());
        d.drop_at = d.at;
        d.land.to = 1.;
        d.dip.v += 5.5;
        if let Some(f) = d.over.as_ref().and_then(|k| self.fx.get_mut(k)) { f.dip.v += 5.5; }
        if d.gallery { return Some(Some((target, crate::masonry::files::only_pictures(&d.paths)))) }
        // Files and folders in one import: one at a time, a second would be dropped while the first runs.
        let paths: Vec<_> = d.paths.iter().filter(|p| d.wall && !crate::masonry::files::only_pictures(std::slice::from_ref(*p)).is_empty() || p.fs_is_dir() || crate::local_files::is_markdown_path(p) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml"))
            || crate::transfer::is_csv_path(p) || crate::transfer::is_siyuan_zip(p)).cloned().collect();
        Some(Some((target, paths)))
    }

    /// Files held over folder `id`, which would take them.
    pub(crate) fn file_over(&self, id: &str) -> bool {
        self.file_drop.as_ref().is_some_and(|d| d.landed.is_none() && !d.leaving && d.importable() > 0 && d.over.as_deref() == Some(id))
    }

    /// The folder the files would land in or landed in, if a card took them.
    pub(crate) fn file_target(&self) -> Option<Option<String>> {
        self.file_drop.as_ref().map(|d| d.landed.clone().flatten().or(d.over.clone()))
    }

    /// The veil and the tray, a frame on, `place` named where they land; `dragging`: the drag
    /// still goes on. `None` once they're gone (and the drop forgotten).
    pub(crate) fn file_layer(&mut self, dragging: bool, place: SharedString, window: &mut Window) -> Option<AnyElement> {
        let d = self.file_drop.as_mut()?;
        let el = file_drop_layer(d, dragging, place, window);
        if el.is_none() { self.file_drop = None; }
        el
    }
}

/// The veil and the tray of files dragged in, `d` stepped a frame on; None once they're gone.
fn file_drop_layer(d: &mut FileDrop, dragging: bool, place: SharedString, window: &mut Window) -> Option<AnyElement> {
    // The drag went away without a drop here (left the window, or let go elsewhere).
    if !dragging && d.landed.is_none() { d.leaving = true; }
    let now = crate::design::motion::now();
    let dt = d.last.replace(now).map_or(1. / 120., |t| now.duration_since(t).as_secs_f32().min(0.032));
    let reject = d.importable() == 0;
    // Over a folder card (and after a drop into one) the folder answers; the tray steps back.
    let over = d.over.is_some() && !reject && d.landed.as_ref().is_none_or(|t| t.is_some() && *t == d.over);
    d.show.to = if d.leaving { 0. } else { 1. };
    d.veil.to = if d.leaving { 0. } else if over { 0.12 } else { 1. };
    d.arm.to = if !reject && !d.leaving && (d.inside || d.landed.is_some()) { 1. } else { 0. };
    for (i, r) in d.rise.iter_mut().enumerate() { r.to = if d.leaving && d.landed.is_none() { 0. } else { 1. - 0.12 * i as f32 }; }
    let zone = d.zone.get();
    d.tilt.target = match zone.filter(|_| d.inside && d.landed.is_none()) {
        Some(z) => [((d.at.x - z.center().x) / (z.size.width / 2.)).clamp(-1., 1.), ((d.at.y - z.center().y) / (z.size.height / 2.)).clamp(-1., 1.)],
        None => [0., 0.],
    };
    for f in [&mut d.show, &mut d.veil, &mut d.arm, &mut d.dip, &mut d.land, &mut d.shake] { f.step(dt); }
    d.tilt.step(dt);
    for r in &mut d.rise { r.step(dt); }
    // Landed and settled: the tray goes.
    if d.landed.is_some() && d.land.p > 0.97 && !d.leaving { d.leaving = true; }
    if d.leaving && d.show.p < 0.01 && d.veil.p < 0.01 { return None; }
    // The tray breathes while it waits, so it draws every frame while shown.
    window.request_animation_frame();

    // ---- The illustration's pose.
    // `lit`: the pane's glow, full while the pointer is over it. The glass folder
    // opens only a little with it, so it keeps its shape.
    let (show, lit, land, dip) = (d.show.unit(), d.arm.p, d.land.p, d.dip.p);
    let arm = 0.3 * lit;
    let t = d.born.elapsed().as_secs_f32();
    let breath = 0.5 + 0.5 * (t * std::f32::consts::TAU / 1.8).sin();
    let shake = d.shake.p * (t * 46.).sin() * 0.35;
    let n = d.importable().clamp(1, PAPERS);
    let (w, h) = (ART_W, ART_H);
    let (o, m) = (arm.max(0.35 * show), arm);
    let lift = -5. * o - 2. * m + 3. * dip + 6. * land;
    let [tx, ty] = d.tilt.p;
    let pose_of = |i: usize, r: f32| -> Paper {
        let (rest, rise, part) = [
            ((0.0, 0.16, 0.0), (0.0, -0.07, 0.0), (0.0, -0.03, 0.0)),
            ((0.03, 0.135, 2.5), (0.03, -0.055, 2.0), (0.06, -0.02, 4.0)),
            ((-0.035, 0.115, -3.0), (-0.03, -0.05, -2.5), (-0.06, -0.02, -4.0)),
        ][i];
        let (pw, ph) = (0.62 * w, 0.62 * h);
        // Out of the folder by `r`, higher while armed, sunk back in by `land`.
        let up = r * (1.6 + 1.1 * arm) - 2.4 * land;
        let dx = (rest.0 + rise.0 * up + part.0 * m) * w + tx * (5. + 3. * i as f32) * (1. - land);
        let top = (rest.1 + rise.1 * up + part.1 * m) * h + lift + ty * 3. * (1. - land);
        Paper { cx: w / 2. + dx, cy: top + ph / 2., w: pw, h: ph, rot: (rest.2 + rise.2 * up + part.2 * m + 2.5 * tx * (1. - land)).to_radians(), seed: 7 + i as u64 }
    };
    let papers: Vec<Paper> = (0..n).map(|i| pose_of(i, d.rise[i].p)).collect();
    let lean = 0.03 * h * o + 0.045 * h * m + 0.05 * h * dip;
    let pose = Pose { w, h, lift, open: o, yl: 0.49 * h + lean, yr: 0.54 * h + lean, inset: -(3. * o + 7. * m), papers };
    let tag = d.tag();
    // The front paper's name: the first file of the kind it shows.
    let first = d.paths.iter().find(|p| match tag { Some("MD") => crate::local_files::is_markdown_path(p), Some("CSV") => crate::transfer::is_csv_path(p), Some(_) => p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")), None => p.fs_is_dir() })
        .or(d.paths.first()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let summary = d.summary();
    let record = d.zone.clone();
    let gallery = d.gallery;
    let wall_pics = d.wall && d.pics > 0;
    let (at, drop_at, landed, veil_p, shake_x) = (d.at, d.drop_at, d.landed.is_some(), d.veil.p, shake * 18.);

    // ---- Elements.
    let accent = Theme::primary();
    let quiet = if reject { 1. } else { 0. };
    let (title, sub) = if reject && gallery {
        (crate::l10n::tr("图库里只能放图片", "A gallery holds pictures only").to_string(), String::new())
    } else if reject {
        (crate::l10n::tr("这些文件不能导入", "These files can't be imported").to_string(), crate::l10n::tr("支持 Markdown、DocxXML 文件和文件夹", "Markdown, DocxXML files and folders are supported").to_string())
    } else if d.landed.is_some() {
        (crate::localized_format!("已复制到「{}」", "Copied into “{}”", place), crate::l10n::tr("原文件没有改动", "The originals are untouched").to_string())
    } else {
        // 导入 copies: say so where the drop lands, and that the originals stay as they are.
        let _ = over;
        (crate::localized_format!("松手即复制到「{}」", "Release to copy into “{}”", place), crate::localized_format!("{} · 原文件不变", "{} · originals untouched", summary))
    };
    let back = { let pose = pose.clone(); canvas(|_, _, _| {}, move |b, _, window, _| {
        back_plate(b.origin, &pose, window);
        // The front paper is the first file: its kind and name in place of a heading.
        for (i, p) in pose.papers.iter().enumerate().rev() { p.paint(b.origin, if i == 0 { Face::Titled } else { Face::Sketch }, window); }
    }).absolute().inset_0() };
    let chip = pose.papers.first().copied().map(|p| div().absolute().left(px(p.cx - p.w / 2. + 10.)).top(px(p.cy - p.h / 2. + 9.)).w(px(p.w - 20.))
        .flex().items_center().gap(px(5.)).overflow_hidden()
        .map(|d| match tag {
            Some(t) => d.child(div().flex_none().px(px(4.)).h(px(14.)).rounded(px(4.)).bg(accent).flex().items_center()
                .text_size(px(8.5)).line_height(px(12.)).font_weight(FontWeight::BOLD).text_color(gpui::white()).child(t)),
            None => d.child(icon(if gallery || wall_pics { "folder-image" } else { "folder" }, 12., Theme::icon())),
        })
        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(10.)).line_height(px(14.))
            .font_weight(FontWeight::SEMIBOLD).text_color(Theme::text()).child(ui_text(first.clone()))));
    let front = { let pose = pose.clone(); canvas(|_, _, _| {}, move |b, _, window, _| glass(b.origin, &pose, window)).absolute().inset_0() };
    let grow = 0.9 + 0.1 * show + 0.05 * lit;
    let art = div().relative().flex_none().w(px(w)).h(px(h)).ml(px(shake_x)).opacity(1. - 0.35 * quiet)
        .child(back).children(chip).child(front);
    // The middle: the glass folder on a halo of the accent, the line under it. No box:
    // the whole pane is the place to drop.
    let middle = div().relative().flex().flex_col().items_center().gap(px(6.))
        .opacity(show * (0.08 + 0.92 * ((veil_p - 0.12) / 0.88).clamp(0., 1.)).min(show))
        .child(div().relative().flex_none().w(px(w * grow)).h(px(h * grow)).flex().items_center().justify_center()
            .child(div().absolute().left(px(w * grow / 2. - 40.)).top(px(h * grow / 2. - 30.)).size(px(80.)).rounded_full()
                .shadow(vec![BoxShadow { color: if reject { ca(craft::N1000, 0.06) } else { accent.opacity(0.10 + 0.10 * lit + 0.06 * breath) }, offset: point(px(0.), px(0.)), blur_radius: px(90.), spread_radius: px(40. + 24. * lit), inset: false }]))
            .child(art))
        .child(div().mt(px(14.)).text_size(px(18.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD)
            .text_color(if reject { Theme::text_caption() } else { Theme::text() }).child(ui_text(title)))
        .child(div().text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(ui_text(sub)));
    // The pane's edge: a glow breathing in from every side, a dashed line settling
    // onto it, a halo under the pointer, and on a drop a
    // ripple from where it landed while the edge flares.
    let flare = if landed { (land * std::f32::consts::PI).sin().max(0.) } else { 0. };
    let edge = canvas(move |b, _, _| record.set(Some(b)), move |b, _, window, _| window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
        let tint = if reject { ca(craft::N1000, 1.) } else { accent };
        let clear = tint.opacity(0.);
        let (x0, y0, wd, ht) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
        let rect = |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))));
        // A dashed edge, set in from the pane: the place to let go. It settles
        // from further inside onto its place as it shows.
        let inset = 22. + 30. * (1. - show);
        let r: f32 = 88.;
        let ring = rect(x0 + inset + shake_x * 0.4, y0 + inset, wd - 2. * inset, ht - 2. * inset);
        // The glow starts at the dashed line and fades inward: the blurred shadow of a
        // frame just outside it, seen only inside. Blur keeps the falloff continuous
        // and rounds the corners.
        let depth = (46. + 34. * lit + 30. * flare) * show;
        let a = if reject { 0.10 } else { (0.16 + 0.06 * breath + 0.16 * lit + 0.2 * flare) * show };
        let (l, t, rw, rh, big) = (f32::from(ring.left()), f32::from(ring.top()), f32::from(ring.size.width), f32::from(ring.size.height), 400.);
        let glow = [BoxShadow { color: tint.opacity(a), offset: point(px(0.), px(0.)), blur_radius: px(depth), spread_radius: px(0.), inset: false }];
        // Masks are only rectangles, so the ring's squircle inside (see `ui::squircle_path`)
        // is cut in 1px rows through the corner bands (the dashed line covers the steps);
        // one rect between.
        let rr = r.min(rw / 2.).min(rh / 2.).max(0.);
        let n = rr.ceil() as usize;
        let rows = (0..n).flat_map(|i| {
            let (y, hh) = (i as f32, (rr - i as f32).min(1.));
            let dx = rr - (rr.powi(4) - (rr - y - hh / 2.).powi(4)).max(0.).powf(0.25);
            [rect(l + dx, t + y, rw - 2. * dx, hh), rect(l + dx, t + rh - y - hh, rw - 2. * dx, hh)]
        }).chain([rect(l, t + rr, rw, rh - 2. * rr)]);
        for clip in rows {
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                // Each strip reaches a point inside, or GPUI culls a shadow wholly outside the clip.
                for side in [rect(l - big, t - big, rw + 2. * big, big + 1.), rect(l - big, t + rh - 1., rw + 2. * big, big + 1.), rect(l - big, t, big + 1., rh), rect(l + rw - 1., t, big + 1., rh)] {
                    window.paint_drop_shadows(side, px(0.).into(), &glow);
                }
            });
        }
        // The halo under the pointer.
        if !reject && !landed {
            let c = point(at.x.max(b.left()).min(b.right()), at.y.max(b.top()).min(b.bottom()));
            window.paint_drop_shadows(Bounds::centered_at(c, size(px(40.), px(40.))), px(20.).into(),
                &[BoxShadow { color: accent.opacity(0.12 * lit * show), offset: point(px(0.), px(0.)), blur_radius: px(120.), spread_radius: px(70.), inset: false }]);
        }
        let ring_a = if reject { 0.22 } else { (0.40 + 0.12 * breath + 0.35 * lit + 0.2 * flare).min(1.) } * show;
        if let Some(p) = crate::ui::squircle_path(ring, r, 1., PathBuilder::stroke(px(2.)).dash_array(&[px(6.), px(5.)])) { window.paint_path(p, tint.opacity(ring_a)); }
        // The ripple from the drop.
        if landed {
            let far = wd.hypot(ht);
            for (k, delay) in [(0, 0.), (1, 0.18)] {
                let q = ((land - delay) / (1. - delay)).clamp(0., 1.);
                if q <= 0. { continue; }
                let e = 1. - (1. - q).powi(3);
                let rad = 30. + e * far * 0.8;
                let c = point(drop_at.x, drop_at.y);
                window.paint_quad(quad(Bounds::centered_at(c, size(px(2. * rad), px(2. * rad))), px(rad), clear, px(3. - k as f32), accent.opacity(0.5 * (1. - q)), BorderStyle::Solid));
            }
        }
    })).absolute().inset_0();
    let veil = theme::raised(Theme::bg_body()).opacity(0.86 * d.veil.p.clamp(0., 1.));
    Some(div().absolute().inset_0().bg(veil).child(edge).flex().items_center().justify_center().child(middle).into_any_element())
}
