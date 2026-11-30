//! PNG / PDF export of the open board (the hamburger menu's 导出 PNG /
//! 导出 PDF). The scene goes through the standalone SVG export
//! (`fdl_core::board::export_svg`): common bounds of the roots plus frame
//! labels, frame clip paths (nested frames included), images as data URLs.
//! Text is written as the app's own glyph outlines, so the rasterizer needs
//! no fonts and CJK falls back exactly as on screen; color glyphs (emoji)
//! are embedded as the bitmaps the screen draws. The raster is 2× with the
//! long edge capped at 4096 px; the PDF is one page at the content's size
//! in points, the image at 72 × the render scale dpi.

use super::render::{GpuiMeasure, emoji_bitmaps, glyph_path, measure};
use super::text_measure::{Font as BFont, Measure};
use crate::whiteboard::Board;
use fdl_core::board::display::TextRun;
use fdl_core::board::export_svg::{SvgExportOpts, TextImage, export_to_svg};
use fdl_core::board::types::TextAlign;
use gpui::{Window, WindowTextSystem};
use std::path::Path;

/// The raster scale (2×, Excalidraw's default export scale).
pub(crate) const SCALE: f64 = 2.;
/// The raster's long edge cap, px.
pub(crate) const MAX_EDGE: f64 = 4096.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind { Png, Pdf }

impl Kind {
    pub(crate) fn extension(self) -> &'static str { match self { Kind::Png => "png", Kind::Pdf => "pdf" } }
}

/// `SCALE`, reduced so the long edge stays within `MAX_EDGE`.
pub(crate) fn export_scale(width: f64, height: f64) -> f64 {
    let long = width.max(height);
    if long <= 0. || !long.is_finite() { return SCALE }
    SCALE.min(MAX_EDGE / long)
}

/// The standalone SVG for `board`, with text as outlines from `window`'s
/// font system (the board's own fonts and fallbacks).
pub(crate) fn svg(board: &Board, root: &Path, dark: bool, window: &Window) -> String {
    use base64::Engine;
    // Only this library's files, as `Board::svg_in`.
    let href = |f: &fdl_core::board::types::FileData| -> Option<String> {
        if let Some(u) = &f.data_url { return Some(u.clone()); }
        let p = crate::store::export_path_in(root, f.path.as_deref()?)?;
        let bytes = crate::store::read_bounded(&p, crate::store::EXPORT_FILE_LIMIT).ok()?;
        Some(format!("data:{};base64,{}", f.mime_type, base64::engine::general_purpose::STANDARD.encode(bytes)))
    };
    let ts = window.text_system().clone();
    let m = measure(window);
    let m2 = m.clone();
    let ts2 = ts.clone();
    let paths = move |t: &TextRun| text_outlines(t, &ts, &m2);
    let m3 = m.clone();
    let emoji = move |t: &TextRun| emoji_images(t, &ts2, &m3);
    let opts = SvgExportOpts {
        background: board.app.view_background_color.clone(),
        dark,
        image_href: Some(&href),
        text_paths: Some(&paths),
        text_images: Some(&emoji),
        ..Default::default()
    };
    export_to_svg(&board.elements, &board.files, &*m, &opts)
}

/// A text run's lines as one path (element-local coordinates).
fn text_outlines(t: &TextRun, ts: &WindowTextSystem, m: &GpuiMeasure) -> Option<String> {
    let font = BFont::new(t.font_size, t.font_family);
    let mut d = String::new();
    for l in &t.lines {
        if l.text.is_empty() { continue; }
        let w = m.line_width(&l.text, font);
        let left = match t.align { TextAlign::Left => l.x, TextAlign::Center => l.x - w / 2., TextAlign::Right => l.x - w };
        d.push_str(&glyph_path(ts, &l.text, t.font_family, t.font_size, left, l.baseline));
    }
    (!d.is_empty()).then_some(d)
}

/// A text run's color glyphs as embedded PNGs, where the text outlines leave
/// their gaps.
fn emoji_images(t: &TextRun, ts: &WindowTextSystem, m: &GpuiMeasure) -> Vec<TextImage> {
    use base64::Engine;
    emoji_bitmaps(t, ts, m).into_iter().map(|e| TextImage {
        href: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&e.png)),
        x: e.x,
        y: e.y,
        width: e.w,
        height: e.h,
    }).collect()
}

/// The rasterized PNG and the scale it used.
pub(crate) struct Raster { pub bytes: Vec<u8>, pub width: u32, pub height: u32, pub scale: f64 }

/// Rasterizes `svg` at [`export_scale`] (2×, long edge ≤ 4096).
pub(crate) fn png(svg: &str) -> anyhow::Result<Raster> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())
        .map_err(|e| anyhow::anyhow!("导出的图形无法解析：{e}"))?;
    let size = tree.size();
    let (w, h) = (size.width() as f64, size.height() as f64);
    anyhow::ensure!(w > 0. && h > 0. && w.is_finite() && h.is_finite(), "没有可导出的内容");
    let scale = export_scale(w, h);
    let width = ((w * scale).ceil() as u32).max(1);
    let height = ((h * scale).ceil() as u32).max(1);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or_else(|| anyhow::anyhow!("无法分配导出画布（{width}×{height}）"))?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale as f32, scale as f32), &mut pixmap.as_mut());
    let bytes = pixmap.encode_png().map_err(|e| anyhow::anyhow!("PNG 编码失败：{e}"))?;
    Ok(Raster { bytes, width, height, scale })
}

/// A single-page PDF of `png`, the page at the image's size in points
/// (72 dpi × `scale`). `printpdf` (MIT) embeds the PNG as a FlateDecode
/// image XObject.
pub(crate) fn pdf(png: &[u8], scale: f64) -> anyhow::Result<Vec<u8>> {
    use printpdf::*;
    let dpi = (72. * scale) as f32;
    let mut document = PdfDocument::new("Quiet.md board");
    let image = RawImage::decode_from_bytes(png, &mut Vec::new()).map_err(|e| anyhow::anyhow!("Cannot create PDF page image: {e}"))?;
    let id = document.add_image(&image);
    let (width, height) = (Pt(image.width as f32 * 72. / dpi), Pt(image.height as f32 * 72. / dpi));
    document.with_pages(vec![PdfPage {
        media_box: Rect::from_wh(width, height), trim_box: Rect::from_wh(width, height), crop_box: Rect::from_wh(width, height),
        ops: vec![Op::UseXobject { id, transform: XObjectTransform { dpi: Some(dpi), ..Default::default() } }],
    }]);
    // Full page pixels, lossless Flate; printpdf's defaults would shrink
    // pages over 2 MB and leave the bitmap uncompressed.
    let options = PdfSaveOptions {
        image_optimization: Some(ImageOptimizationOptions {
            quality: None, max_image_size: None, dither_greyscale: None, convert_to_greyscale: Some(false), auto_optimize: Some(false), format: Some(ImageCompression::Flate),
        }),
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let bytes = document.save(&options, &mut warnings);
    if !warnings.is_empty() { log::warn!("board pdf warnings: {warnings:?}"); }
    anyhow::ensure!(!bytes.is_empty(), "Cannot encode PDF");
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_long_edge_caps_at_4096() {
        assert_eq!(export_scale(100., 50.), 2.);
        assert_eq!(export_scale(2048., 1000.), 2.);
        assert!((export_scale(4096., 1000.) - 1.).abs() < 1e-9);
        assert!((export_scale(8192., 1000.) - 0.5).abs() < 1e-9);
        assert_eq!(export_scale(0., 0.), 2.);
    }

    #[test]
    fn a_png_is_two_times_the_svg_size() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#ff0000"/></svg>"##;
        let r = png(svg).unwrap();
        assert_eq!((r.width, r.height), (240, 160));
        assert_eq!(r.scale, 2.);
        assert!(r.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        let im = image::load_from_memory(&r.bytes).unwrap().to_rgba8();
        assert_eq!(im.dimensions(), (240, 160));
        assert_eq!(im.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn a_pdf_has_one_page_at_the_content_size() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#ffffff"/></svg>"##;
        let r = png(svg).unwrap();
        let bytes = pdf(&r.bytes, r.scale).unwrap();
        let doc = printpdf::PdfDocument::parse(&bytes, &printpdf::PdfParseOptions { fail_on_error: false }, &mut Vec::new()).unwrap();
        assert_eq!(doc.pages.len(), 1);
        let page = &doc.pages[0];
        assert!((page.media_box.width.0 - 120.).abs() < 0.01, "width {}", page.media_box.width.0);
        assert!((page.media_box.height.0 - 80.).abs() < 0.01, "height {}", page.media_box.height.0);
    }

    #[test]
    fn nothing_to_export_and_bad_encodes_are_errors() {
        let empty = r##"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"></svg>"##;
        assert!(png(empty).is_err(), "an empty drawing has no raster");
        assert!(pdf(b"not a png", 2.).is_err(), "garbage is not a PDF page");
    }
}
