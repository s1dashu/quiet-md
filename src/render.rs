//! `quiet_md --render REQUEST`, started by `quiet render` (crates/cli/src/render.rs): one document
//! drawn as the app draws it, into a PNG, then quit. Nothing shows on screen (the window is never
//! shown, macOS keeps the app out of the Dock and from ever being active), nothing in the library
//! is written: the document comes as DocxXML beside the request, its pictures from its folder.
//!
//! A page is drawn in a window `width` points wide made as tall as the page (`list` heights, as
//! measured), offscreen (`Window::render_offscreen`), and its blank foot trimmed; a block is cut
//! out of that by its bounds. Taller than one picture can be (`MAX_PX`), it is drawn in slices,
//! scrolled one window down each time, and put together. A 画板 is the board's own picture
//! (its image export: `export_to_svg` measured by the app's text system, drawn by resvg with
//! the board's fonts), all of it, some elements, a frame or a rectangle of the scene.

use std::path::PathBuf;
use std::time::Duration;

use gpui::*;
use serde_json::{Value, json};

use crate::editor::view::Editor;

/// The tallest picture one offscreen frame may be, in pixels (Metal's and Direct3D's textures).
const MAX_PX: f32 = 16000.;
/// Blank kept under the last line, points.
const FOOT: f32 = 40.;
/// Around a block cut out, points.
const MARGIN: f32 = 16.;

/// The request file, when this run is one.
pub fn wanted() -> Option<PathBuf> {
    let mut a = std::env::args_os().skip(1);
    (a.next()? == "--render").then(|| a.next().map(PathBuf::from)).flatten()
}

struct Req {
    v: Value,
    result: PathBuf,
}

impl Req {
    fn s(&self, k: &str) -> &str { self.v[k].as_str().unwrap_or_default() }
    fn f(&self, k: &str, d: f32) -> f32 { self.v[k].as_f64().map_or(d, |x| x as f32) }
    fn dark(&self) -> bool { self.s("theme") == "dark" }

    fn done(&self, v: Value) {
        let _ = std::fs::write(&self.result, v.to_string());
    }
    fn fail(&self, code: &str, message: impl Into<String>) {
        self.done(json!({ "error": { "code": code, "message": message.into() } }));
    }
}

pub fn run(request: PathBuf) {
    let v: Value = match std::fs::read(&request).ok().and_then(|b| serde_json::from_slice(&b).ok()) { Some(v) => v, None => { eprintln!("render: cannot read {}", request.display()); std::process::exit(2) } };
    let req = std::rc::Rc::new(Req { result: PathBuf::from(v["result"].as_str().unwrap_or_default()), v });
    if req.result.as_os_str().is_empty() { std::process::exit(2) }
    if !SUPPORTED { req.fail("unsupported", "rendering needs macOS or Windows (this system can't draw a window offscreen yet)"); std::process::exit(1) }
    let app = crate::platform_application().with_assets(crate::assets::Assets);
    app.run(move |cx: &mut App| {
        hide_app();
        cx.set_cursor_hide_mode(CursorHideMode::Never);
        // its pictures, and the library's own look (crate::prefs::load reads it from there)
        let root = PathBuf::from(req.s("root"));
        if !root.as_os_str().is_empty() { crate::store::Store::set_active_dir(&root); }
        crate::rich_text::math::load_fonts(cx);
        crate::font_downloads::init(cx);
        crate::board::fonts::load(cx);
        crate::pictures::init_pictures(cx);
        crate::prefs::load();
        crate::settings::apply_appearance(req.s("theme"));
        crate::theme::set_dark(req.dark());
        crate::themes::load(&crate::prefs::prefs().theme_id(), false, || cx.text_system().all_font_names());
        crate::themes::touch();
        crate::emoji_style::init(cx);
        let req2 = req.clone();
        if let Err(e) = open(req.clone(), cx) { req2.fail("render", format!("{e:#}")); cx.quit(); }
    });
}

#[cfg(any(target_os = "macos", windows))]
const SUPPORTED: bool = true;
#[cfg(not(any(target_os = "macos", windows)))]
const SUPPORTED: bool = false;

/// No Dock icon, no menu bar, never the active app: a run nobody sees.
fn hide_app() {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc::{class, msg_send, sel, sel_impl};
        let app: *mut objc::runtime::Object = msg_send![class!(NSApplication), sharedApplication];
        let _: bool = msg_send![app, setActivationPolicy: 2isize]; // NSApplicationActivationPolicyProhibited
    }
}

/// What the window holds: the page alone on the note's surface.
struct Page { editor: Entity<Editor> }

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(crate::editor_theme::Theme::bg_body()).child(self.editor.clone())
    }
}

fn open(req: std::rc::Rc<Req>, cx: &mut App) -> anyhow::Result<()> {
    let xml = std::fs::read_to_string(req.s("xml"))?;
    let doc = fdl_core::docxml::parse(&xml)?;
    let board = req.s("kind") == "board";
    let width = req.f("width", 900.);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(-30000.), px(-30000.)), size(px(width), px(if board { 400. } else { 1200. }))))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        ..Default::default()
    };
    let r = req.clone();
    let r0 = req.clone();
    let opening = cx.open_window(options, move |window, cx| {
        let editor = cx.new(|cx| {
            let mut e = Editor::new(doc.clone(), crate::time::now(), None, window, cx);
            e.markdown = r0.s("kind") == "md";
            e.core.markdown = e.markdown;
            // Reveal the requested range only in this disposable render copy.
            for key in ["block", "block_end"] {
                if let Some(n) = r0.v[key].as_u64()
                    && let Some(id) = fdl_core::block_ref::items(&doc).get(n as usize).map(|it| it.block.id) {
                    e.core.unfold_to(id);
                }
            }
            e.focus_mode = true; // no outline, nor its button
            e.set_read_only(true, cx);
            // the documents it mentions by their titles; no 反向引用 panel under it
            let docs = r0.v["titles"].as_array().into_iter().flatten().map(|t| crate::editor::links::DocRef { home: String::new(), rel: String::new(),
                id: t["id"].as_str().unwrap_or_default().into(), title: t["title"].as_str().unwrap_or_default().into(), icon: t["icon"].as_str().map(Into::into),
                folder: false, glyph: None, modified: 0, opened: 0, aliases: vec![], path: String::new(), top: false,
            }).collect();
            e.set_links(String::new(), docs, vec![], vec![], true, cx);
            e
        });
        let page = cx.new(|_| Page { editor: editor.clone() });
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let out = if board { draw_board(&r, &doc, handle, cx).await } else { draw_page(&r, &editor, handle, cx).await };
            match out {
                Ok(v) => r.done(v),
                Err(e) => r.fail("render", format!("{e:#}")),
            }
            cx.update(|cx| cx.quit());
        }).detach();
        page
    });
    cx.spawn(async move |cx| if let Err(e) = opening.await { req.fail("render", format!("no window to draw in: {e:#}")); cx.update(|cx| cx.quit()); }).detach();
    Ok(())
}

/// One frame offscreen, as RGBA.
fn frame(handle: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<image::RgbaImage> {
    handle.update(cx, |_, window, cx| window.render_offscreen(cx))?
}

/// Frames until the page stops changing (pictures decoded, formulas and diagrams drawn), a few
/// seconds at most; the last one.
async fn settled(handle: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<image::RgbaImage> {
    let (mut last, mut same) = (frame(handle, cx)?, 0);
    for _ in 0..60 {
        cx.background_executor().timer(Duration::from_millis(150)).await;
        let now = frame(handle, cx)?;
        if !crate::mermaid::drawing() && now.dimensions() == last.dimensions() && now.as_raw() == last.as_raw() { same += 1 } else { same = 0 }
        last = now;
        if same >= 4 { break }
    }
    anyhow::ensure!(!crate::mermaid::drawing(), "timed out waiting for a Mermaid diagram");
    Ok(last)
}

async fn draw_page(req: &Req, editor: &Entity<Editor>, handle: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<Value> {
    let width = req.f("width", 900.);
    let scale = handle.update(cx, |_, w, _| w.scale_factor())?;
    let cap = (MAX_PX / scale).floor();
    // the window as tall as one picture may be, so every block on it is laid out and measured;
    // then as tall as the page (beyond that, slices)
    handle.update(cx, |_, w, _| w.resize(size(px(width), px(cap))))?;
    settled(handle, cx).await?;
    let measure = |cx: &mut AsyncApp| cx.update(|cx| { let l = &editor.read(cx).list; f32::from(l.viewport_bounds().size.height + l.max_offset_for_scrollbar().y) });
    let mut tall = measure(cx);
    for _ in 0..30 {
        frame(handle, cx)?;
        let h = measure(cx);
        if (h - tall).abs() < 0.5 { break }
        tall = h;
    }
    handle.update(cx, |_, w, _| w.resize(size(px(width), px(tall.min(cap)))))?;
    let block = req.v["block"].as_u64().map(|n| n as usize);
    let last = req.v["block_end"].as_u64().map(|n| n as usize).or(block);
    let mut warning = None;
    let img = match (block, last) {
        // Bring the requested range into view. A long section can span several frames.
        (Some(n), Some(e)) => {
            let label = req.v["ref"].as_str().map(str::to_owned).unwrap_or_else(|| format!("#{}", n + 1));
            let first = block_id(editor, n, cx).ok_or_else(|| anyhow::anyhow!("block {label} is not in this document"))?;
            let end = block_id(editor, e, cx).unwrap_or(first);
            // Virtual rows may still be unmeasured even when the estimated height fits.
            if tall > cap || rect(editor, first, handle, cx)?.is_none() {
                cx.update(|cx| editor.update(cx, |ed, cx| ed.scroll_to_block(first, cx)));
            }
            let img = settled(handle, cx).await?;
            let (Some(a), b) = (rect(editor, first, handle, cx)?, rect(editor, end, handle, cx)?) else { anyhow::bail!("block {label} is not drawn in this document") };
            let shown = img.height() as f32 / scale;
            if first != end && b.is_none_or(|b| b.bottom().as_f32() > shown + 0.5) {
                long_section(editor, handle, cx, img, a, end, req.f("scale", 2.)).await?
            } else {
                let b = b.unwrap_or(a);
                let (top, bottom) = (a.top().as_f32().min(b.top().as_f32()), a.bottom().as_f32().max(b.bottom().as_f32()));
                let (left, right) = (a.left().as_f32().min(b.left().as_f32()), a.right().as_f32().max(b.right().as_f32()));
                if bottom > shown + 0.5 { warning = Some(format!("block {label} is taller than one picture ({} points): it is cut at the window's foot", cap as u32)); }
                let (x, y) = ((left - MARGIN).max(0.), (top - MARGIN).max(0.));
                crop(&img, x * scale, y * scale, (right - left + 2. * MARGIN).min(width - x) * scale, (bottom.min(shown) - y + MARGIN) * scale)
            }
        }
        _ if tall <= cap => trim_foot(settled(handle, cx).await?, scale),
        _ => {
            // slices one window tall, scrolled down by what each showed
            let mut parts = vec![];
            let mut at = 0.;
            while at < tall && parts.len() < 40 {
                let part = settled(handle, cx).await?;
                let top = cx.update(|cx| f32::from(-editor.read(cx).list.scroll_px_offset_for_scrollbar().y));
                // blocks below were only guessed at until they came into the window
                tall = tall.max(measure(cx));
                parts.push((top, part));
                at = top + cap;
                if at >= tall { break }
                cx.update(|cx| editor.update(cx, |e, cx| { e.list.scroll_by(px(cap)); cx.notify(); }));
            }
            if at < tall { warning = Some(format!("the page is longer than {} slices: only its first {} points are drawn", parts.len(), at as u32)); }
            trim_foot(stitch(&parts, scale, tall), scale)
        }
    };
    // drawn at the screen's scale; another asked for is that picture resized
    let want = req.f("scale", 2.);
    let img = if (want - scale).abs() < 0.01 { img } else {
        let (w, h) = ((img.width() as f32 * want / scale).round().max(1.) as u32, (img.height() as f32 * want / scale).round().max(1.) as u32);
        image::imageops::resize(&img, w, h, image::imageops::FilterType::Lanczos3)
    };
    save(req, img, want, warning)
}

/// Append only newly exposed rows. The last scroll often moves less than a viewport,
/// and a virtual list's estimated total height may change as each row is measured.
async fn long_section(editor: &Entity<Editor>, handle: AnyWindowHandle, cx: &mut AsyncApp, mut img: image::RgbaImage,
    first: Bounds<Pixels>, end: fdl_core::model::BlockId, want: f32) -> anyhow::Result<image::RgbaImage> {
    let scale = handle.update(cx, |_, w, _| w.scale_factor())?;
    let offset = |cx: &mut AsyncApp| cx.update(|cx| f32::from(-editor.read(cx).list.scroll_px_offset_for_scrollbar().y));
    let mut from = ((first.top().as_f32() - MARGIN) * scale).max(0.) as u32;
    let x = ((first.left().as_f32() - MARGIN) * scale).max(0.) as u32;
    let w = (((first.size.width.as_f32() + 2. * MARGIN) * scale) as u32).min(img.width().saturating_sub(x));
    anyhow::ensure!(w > 0, "section is outside the window");
    let mut data = vec![];
    let mut height = 0;
    for _ in 0..40 {
        let bottom = rect(editor, end, handle, cx)?.map(|b| b.bottom().as_f32() * scale);
        let done = bottom.is_some_and(|y| y <= img.height() as f32 + 0.5);
        // Cut at a measured block rather than at the estimated scrollbar offset.
        // Align that same block in the next frame, including when the last scroll is clamped.
        let anchor = if done { None } else { cx.update(|cx| {
            let e = editor.read(cx);
            e.block_bounds.borrow().iter().filter_map(|(&id, r)| {
                let y = (r.top().as_f32() * scale).round() as u32;
                (y > from + 8 && y < img.height() * 9 / 10).then_some((id, y))
            }).max_by_key(|&(_, y)| y)
        }) };
        let to = if let Some((_, y)) = anchor { y } else {
            bottom.map_or(img.height(), |y| ((y + MARGIN * scale).ceil() as u32).min(img.height()))
        };
        anyhow::ensure!(from < to && x + w <= img.width(), "could not measure the end of this section");
        height += to - from;
        // Bound the working and requested images even for an unexpectedly large section.
        let pixels = f64::from(w) * f64::from(height) * f64::from((want / scale).max(1.)).powi(2);
        anyhow::ensure!(pixels <= 80_000_000., "section too large to render at this scale; render a smaller range");
        let stride = w as usize * 4;
        data.try_reserve_exact(stride * (to - from) as usize)?;
        for y in from..to {
            let i = (y as usize * img.width() as usize + x as usize) * 4;
            data.extend_from_slice(&img.as_raw()[i..i + stride]);
        }
        if done { return image::RgbaImage::from_raw(w, height, data).ok_or_else(|| anyhow::anyhow!("invalid section dimensions")) }
        let shown = img.height() as f32 / scale;
        drop(img);
        let top = offset(cx);
        cx.update(|cx| editor.update(cx, |e, cx| {
            if let Some((id, _)) = anchor { e.scroll_to_block(id, cx); }
            else { e.list.scroll_by(px(shown * 0.8)); cx.notify(); }
        }));
        img = settled(handle, cx).await?;
        from = if let Some((id, y)) = anchor {
            let r = rect(editor, id, handle, cx)?.ok_or_else(|| anyhow::anyhow!("lost section anchor at {y}"))?;
            let at = (r.top().as_f32() * scale).round();
            anyhow::ensure!(at >= 0. && at < y as f32, "section anchor did not advance ({y} to {at})");
            at as u32
        } else {
            // A single item can itself be taller than the window.
            let moved = offset(cx) - top;
            anyhow::ensure!(moved > 0.5 && moved <= shown + 0.5, "could not scroll to the end of this section ({moved} of {shown})");
            ((shown - moved) * scale).round().max(0.) as u32
        };
    }
    anyhow::bail!("section exceeds 40 slices; render a smaller range")
}

/// Block `n` of `block_ref::items`.
fn block_id(editor: &Entity<Editor>, n: usize, cx: &mut AsyncApp) -> Option<fdl_core::model::BlockId> {
    cx.update(|cx| fdl_core::block_ref::items(&editor.read(cx).core.doc).get(n).map(|it| it.block.id))
}

/// Where a block is in the window, after a frame that looks.
fn rect(editor: &Entity<Editor>, id: fdl_core::model::BlockId, handle: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<Option<Bounds<Pixels>>> {
    for _ in 0..3 {
        let r = cx.update(|cx| editor.read(cx).block_rect(id));
        if r.is_some() { return Ok(r) }
        frame(handle, cx)?;
    }
    Ok(None)
}

/// The slices drawn at page offsets `top`, one picture `tall` points high.
fn stitch(parts: &[(f32, image::RgbaImage)], scale: f32, tall: f32) -> image::RgbaImage {
    let w = parts.first().map_or(1, |p| p.1.width());
    let mut out = image::RgbaImage::new(w, (tall * scale).ceil() as u32);
    for (top, part) in parts {
        image::imageops::overlay(&mut out, part, 0, (top * scale).round() as i64);
    }
    out
}

/// The page without its blank foot (the room left to scroll past the end), `FOOT` kept.
fn trim_foot(img: image::RgbaImage, scale: f32) -> image::RgbaImage {
    let bg = *img.get_pixel(img.width() - 1, img.height() - 1);
    let blank = |y: u32| (0..img.width()).all(|x| img.get_pixel(x, y) == &bg);
    let mut last = img.height();
    while last > 1 && blank(last - 1) { last -= 1 }
    let keep = (last as f32 + FOOT * scale).min(img.height() as f32) as u32;
    image::imageops::crop_imm(&img, 0, 0, img.width(), keep.max(1)).to_image()
}

fn crop(img: &image::RgbaImage, x: f32, y: f32, w: f32, h: f32) -> image::RgbaImage {
    let x = (x.max(0.) as u32).min(img.width() - 1);
    let y = (y.max(0.) as u32).min(img.height() - 1);
    let w = (w as u32).clamp(1, img.width() - x);
    let h = (h as u32).clamp(1, img.height() - y);
    image::imageops::crop_imm(img, x, y, w, h).to_image()
}

/// The board's own picture, cut as asked.
async fn draw_board(req: &Req, doc: &fdl_core::model::Document, handle: AnyWindowHandle, cx: &mut AsyncApp) -> anyhow::Result<Value> {
    let root = PathBuf::from(req.s("root"));
    let bd = fdl_core::whiteboard::board_of(doc).cloned().unwrap_or_default().with_inline_files(&root, false);
    let mut els = bd.elements.clone();
    let ids: Vec<&str> = req.v["elements"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if !ids.is_empty() {
        let missing: Vec<&&str> = ids.iter().filter(|i| !els.iter().any(|e| e.id == **i && !e.is_deleted)).collect();
        if !missing.is_empty() { anyhow::bail!("no element {} on this board (quiet board DOC lists them)", missing.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", ")) }
        // bound text goes with its shape, an arrow's label with the arrow
        els.retain(|e| ids.contains(&e.id.as_str()) || e.container_id().is_some_and(|c| ids.contains(&c)));
    }
    let frame = match req.v["frame"].as_str() {
        None => None,
        Some(f) => Some(els.iter().find(|e| e.is_frame_like() && !e.is_deleted && (e.id == f || e.frame_name() == Some(f))).map(|e| e.id.clone())
            .ok_or_else(|| anyhow::anyhow!("no frame {f:?} on this board"))?),
    };
    let area = req.v["region"].as_array().map(|r| { let n: Vec<f64> = r.iter().filter_map(Value::as_f64).collect(); [n[0], n[1], n[0] + n[2], n[1] + n[3]] });
    if els.iter().all(|e| e.is_deleted) && area.is_none() { anyhow::bail!("the board is empty: nothing to draw") }
    let m = handle.update(cx, |_, window, _| crate::board::render::measure(window))?;
    let opts = fdl_core::board::export_svg::SvgExportOpts { background: bd.app.view_background_color.clone(), dark: req.dark(), exporting_frame: frame, area, ..Default::default() };
    let svg = fdl_core::board::export_svg::export_to_svg(&els, &bd.files, &*m, &opts);
    let scale = req.f("scale", 2.);
    let png = crate::board::run::rasterize(&svg, scale).ok_or_else(|| anyhow::anyhow!("the board's picture could not be drawn"))?;
    let img = image::load_from_memory(&png)?.to_rgba8();
    save(req, img, scale, None)
}

fn save(req: &Req, img: image::RgbaImage, scale: f32, warning: Option<String>) -> anyhow::Result<Value> {
    let out = PathBuf::from(req.s("out"));
    img.save_with_format(&out, image::ImageFormat::Png)?;
    let mut v = json!({ "file": out, "width": img.width(), "height": img.height(), "scale": scale, "theme": if req.dark() { "dark" } else { "light" } });
    if let Some(w) = warning { v["warning"] = json!(w); }
    Ok(v)
}
