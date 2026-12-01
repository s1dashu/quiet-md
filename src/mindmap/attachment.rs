//! Lightweight, lazy-loaded attachment preview backend for MindMap nodes.
//!
//! Zero new dependencies and zero idle memory overhead:
//! - External files are copied into `<library>/.assets/files/<uuid>/<name>` (Quiet.md's native convention).
//! - Library notes (`.md` / `.xml` / `.txt`) are resolved directly in `Store::active_dir()` without copying.
//! - On macOS, PDFs render on background threads via CoreGraphics (`CGPDFDocument` + `CGContextDrawPDFPage`),
//!   with a strict 6-page LRU texture cache that clears completely the moment the drawer closes.

use crate::store::Store;
use fdl_core::mindmap::NodeImage;
use fdl_core::model::Document;
use gpui::RenderImage;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Hard upper bound on decoded PDF page textures kept in memory at once (~15-25 MB max).
const MAX_CACHED_PDF_PAGES: usize = 6;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct DrawerPrefs {
    #[serde(default)]
    pub dock_right: bool,
    #[serde(default = "default_drawer_width")]
    pub width: f32,
}

fn default_drawer_width() -> f32 { 460.0 }

impl Default for DrawerPrefs {
    fn default() -> Self {
        Self { dock_right: false, width: default_drawer_width() }
    }
}

fn drawer_prefs_path() -> PathBuf {
    Store::settings_dir().join("mindmap_drawer.json")
}

pub fn load_drawer_prefs() -> DrawerPrefs {
    let Ok(raw) = std::fs::read_to_string(drawer_prefs_path()) else {
        return DrawerPrefs::default();
    };
    let mut p: DrawerPrefs = serde_json::from_str(&raw).unwrap_or_default();
    p.width = p.width.clamp(340.0, 740.0);
    p
}

pub fn save_drawer_prefs(dock_right: bool, width: f32) {
    let p = DrawerPrefs { dock_right, width: width.clamp(340.0, 740.0) };
    if let Ok(json) = serde_json::to_string_pretty(&p) {
        let path = drawer_prefs_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, json);
    }
}

#[derive(Clone, Debug)]
pub struct LibraryNoteEntry {
    pub name: String,
    pub rel_path: String,
}

/// Scan the active Quiet.md library for linkable notes (`.md`, `.markdown`, `.xml`, `.txt`),
/// skipping hidden folders (`.assets`, `.quiet`, `.trash`) and non-note formats.
pub fn list_library_notes() -> Vec<LibraryNoteEntry> {
    let root = Store::active_dir();
    let mut out = vec![];
    fn walk(root: &Path, dir: &Path, out: &mut Vec<LibraryNoteEntry>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|s| s.to_str()) else { continue };
            if fname.starts_with('.') { continue; }
            if path.is_dir() {
                walk(root, &path, out);
                continue;
            }
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
            if !matches!(ext.as_str(), "md" | "markdown" | "xml" | "txt") { continue; }
            let Ok(rel) = path.strip_prefix(root) else { continue };
            let rel_path = rel.to_string_lossy().replace('\\', "/");
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(fname).to_string();
            out.push(LibraryNoteEntry { name: stem, rel_path });
        }
    }
    walk(&root, &root, &mut out);
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.rel_path.cmp(&b.rel_path)));
    out
}

/// Copy an external file into `<library>/.assets/files/<uuid>/<name>` and return `(name, rel_path)`.
pub fn import_external_attachment(src: &Path) -> anyhow::Result<(String, String)> {
    let name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid file name"))?
        .to_string();
    let uid = uuid::Uuid::new_v4().to_string();
    let dir = Store::assets_dir().join("files").join(&uid);
    fdl_core::vfs::create_dir_all(&dir)?;
    let dest = dir.join(&name);
    fdl_core::vfs::copy(src, &dest)?;
    let rel = format!(".assets/files/{uid}/{name}");
    Ok((name, rel))
}

/// Resolve a stored attachment path (library-relative or absolute) to a local `PathBuf`.
pub fn resolve_attachment_path(stored: &str) -> Option<PathBuf> {
    let p = Path::new(stored);
    if p.is_absolute() && p.exists() {
        return Some(p.to_path_buf());
    }
    let rel = Store::active_dir().join(stored);
    if rel.exists() {
        return Some(rel);
    }
    crate::store::image_path(stored).filter(|q| q.exists())
}

pub struct LoadedLibraryNote {
    pub doc: Document,
    pub front_matter: String,
    pub is_xml: bool,
    pub abs_path: PathBuf,
}

/// Load a library `.md` / `.xml` / `.txt` note into a Quiet.md `Document` for the docked drawer.
pub fn load_library_note(abs_path: &Path) -> anyhow::Result<LoadedLibraryNote> {
    let raw = fdl_core::vfs::read_to_string(abs_path)?;
    let ext = abs_path.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    if ext == "xml" {
        let doc = fdl_core::docxml::parse(&raw)?;
        Ok(LoadedLibraryNote {
            doc,
            front_matter: String::new(),
            is_xml: true,
            abs_path: abs_path.to_path_buf(),
        })
    } else {
        let stem = abs_path.file_stem().and_then(|s| s.to_str()).unwrap_or("未命名");
        let (front, body) = fdl_core::markdown::front_matter(&raw);
        let doc = fdl_core::markdown::parse_file(body, stem, abs_path.parent());
        Ok(LoadedLibraryNote {
            doc,
            front_matter: front.to_string(),
            is_xml: false,
            abs_path: abs_path.to_path_buf(),
        })
    }
}

/// Persist edits made to a library note inside the docked drawer back to disk.
pub fn save_library_note(meta: &LoadedLibraryNote, doc: &Document) -> anyhow::Result<()> {
    let content = if meta.is_xml {
        fdl_core::docxml::serialize(doc)
    } else {
        fdl_core::markdown::write_file(doc, &meta.front_matter, meta.abs_path.parent())
    };
    fdl_core::vfs::write(&meta.abs_path, content.as_bytes())?;
    Ok(())
}

/// Create a new standalone Quiet.md DocxXML document (`.xml`) inside `Store::active_dir()` from a
/// converted Knowledge Card `Document`, picking a non-colliding filename and returning its entry.
pub fn create_library_note_from_doc(raw_title: &str, doc: &Document) -> anyhow::Result<LibraryNoteEntry> {
    let root = Store::active_dir();
    std::fs::create_dir_all(&root)?;
    let sanitized: String = raw_title
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' => ' ',
            _ => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(64)
        .collect();
    let base = if sanitized.is_empty() { "知识卡片笔记".to_string() } else { sanitized };
    let mut candidate = base.clone();
    let mut n = 2usize;
    while root.join(format!("{candidate}.xml")).exists() {
        candidate = format!("{base} ({n})");
        n += 1;
    }
    let rel_path = format!("{candidate}.xml");
    let abs_path = root.join(&rel_path);
    let content = fdl_core::docxml::serialize(doc);
    fdl_core::vfs::write(&abs_path, content.as_bytes())?;
    Ok(LibraryNoteEntry { name: candidate, rel_path })
}

/// Bounded LRU cache of rendered PDF page textures (`(path, page_1based, width_px)`).
#[derive(Default)]
pub struct PdfPageCache {
    pages: HashMap<(PathBuf, u32, u32), Arc<RenderImage>>,
    order: VecDeque<(PathBuf, u32, u32)>,
    in_flight: HashSet<(PathBuf, u32, u32)>,
}

impl PdfPageCache {
    pub fn peek(&self, key: &(PathBuf, u32, u32)) -> Option<Arc<RenderImage>> {
        self.pages.get(key).cloned()
    }

    pub fn mark_in_flight(&mut self, key: (PathBuf, u32, u32)) -> bool {
        if self.pages.contains_key(&key) { return false; }
        self.in_flight.insert(key)
    }

    pub fn insert(&mut self, key: (PathBuf, u32, u32), img: Option<Arc<RenderImage>>) {
        self.in_flight.remove(&key);
        let Some(img) = img else { return };
        if self.pages.insert(key.clone(), img).is_none() {
            self.order.push_back(key);
            while self.order.len() > MAX_CACHED_PDF_PAGES {
                if let Some(old) = self.order.pop_front() {
                    self.pages.remove(&old);
                }
            }
        }
    }

    pub fn is_loading(&self, key: &(PathBuf, u32, u32)) -> bool {
        self.in_flight.contains(key)
    }

    pub fn clear(&mut self) {
        self.pages.clear();
        self.order.clear();
        self.in_flight.clear();
    }
}

/// Number of pages in a PDF file (`None` if unreadable or on non-macOS builds).
#[cfg(target_os = "macos")]
pub fn pdf_page_count(path: &Path) -> Option<u32> {
    macos_pdf::page_count(path)
}

#[cfg(not(target_os = "macos"))]
pub fn pdf_page_count(_path: &Path) -> Option<u32> {
    None
}

/// Rasterize a single `1`-based PDF page into a GPUI `RenderImage` at `target_width_px`.
/// Intended to be called from a background thread so UI frames stay 60fps.
#[cfg(target_os = "macos")]
pub fn render_pdf_page(path: &Path, page: u32, target_width_px: u32) -> Option<Arc<RenderImage>> {
    macos_pdf::render_page(path, page, target_width_px)
}

#[cfg(not(target_os = "macos"))]
pub fn render_pdf_page(_path: &Path, _page: u32, _target_width_px: u32) -> Option<Arc<RenderImage>> {
    None
}

/// Crop a normalized `[x0, y0, x1, y1]` (`0.0..=1.0`) region from a `1`-based PDF page into
/// a self-contained PNG `NodeImage` for MarginNote-style visual excerpt study cards.
#[cfg(target_os = "macos")]
pub fn crop_pdf_page_to_node_image(path: &Path, page: u32, norm_rect: [f32; 4]) -> Option<NodeImage> {
    use base64::Engine;
    let (w, h, bgra) = macos_pdf::render_page_bgra(path, page, 1280)?;
    let x0 = (norm_rect[0].min(norm_rect[2]).clamp(0., 1.) * w as f32).floor() as u32;
    let y0 = (norm_rect[1].min(norm_rect[3]).clamp(0., 1.) * h as f32).floor() as u32;
    let x1 = (norm_rect[0].max(norm_rect[2]).clamp(0., 1.) * w as f32).ceil() as u32;
    let y1 = (norm_rect[1].max(norm_rect[3]).clamp(0., 1.) * h as f32).ceil() as u32;
    let cw = x1.saturating_sub(x0).min(w - x0);
    let ch = y1.saturating_sub(y0).min(h - y0);
    if cw < 12 || ch < 12 { return None; }

    let mut rgba = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y0..y0 + ch {
        let row_start = ((row * w + x0) * 4) as usize;
        let slice = &bgra[row_start..row_start + (cw * 4) as usize];
        for px in slice.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }

    let mut png_bytes = vec![];
    {
        let mut enc = png::Encoder::new(&mut png_bytes, cw, ch);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Some(NodeImage {
        data_url: format!("data:image/png;base64,{b64}"),
        width: cw,
        height: ch,
        scale_pct: Some(150),
    })
}

#[cfg(not(target_os = "macos"))]
pub fn crop_pdf_page_to_node_image(_path: &Path, _page: u32, _norm_rect: [f32; 4]) -> Option<NodeImage> {
    None
}

#[cfg(target_os = "macos")]
mod macos_pdf {
    use core_foundation::base::TCFType;
    use core_foundation::url::{CFURL, CFURLRef};
    use core_graphics::geometry::{CGAffineTransform, CGPoint, CGRect, CGSize};
    use gpui::RenderImage;
    use std::ffi::c_void;
    use std::path::Path;
    use std::sync::Arc;

    const K_CG_PDF_CROP_BOX: i32 = 1;
    // BGRA premultiplied little-endian matches GPUI's native RenderImage byte order directly.
    const K_CG_BITMAP_BGRA_PREMULTIPLIED: u32 = (2u32 << 12) | 2u32;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPDFDocumentCreateWithURL(url: CFURLRef) -> *mut c_void;
        fn CGPDFDocumentRelease(doc: *mut c_void);
        fn CGPDFDocumentGetNumberOfPages(doc: *mut c_void) -> usize;
        fn CGPDFDocumentGetPage(doc: *mut c_void, page_number: usize) -> *mut c_void;
        fn CGPDFPageGetBoxRect(page: *mut c_void, box_type: i32) -> CGRect;
        fn CGPDFPageGetRotationAngle(page: *mut c_void) -> i32;
        fn CGPDFPageGetDrawingTransform(
            page: *mut c_void,
            box_type: i32,
            rect: CGRect,
            rotate: i32,
            preserve_aspect_ratio: bool,
        ) -> CGAffineTransform;
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(space: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGContextRelease(ctx: *mut c_void);
        fn CGContextSetRGBFillColor(ctx: *mut c_void, r: f64, g: f64, b: f64, a: f64);
        fn CGContextFillRect(ctx: *mut c_void, rect: CGRect);
        fn CGContextScaleCTM(ctx: *mut c_void, sx: f64, sy: f64);
        fn CGContextConcatCTM(ctx: *mut c_void, transform: CGAffineTransform);
        fn CGContextDrawPDFPage(ctx: *mut c_void, page: *mut c_void);
        fn CGContextSetInterpolationQuality(ctx: *mut c_void, quality: i32);
    }

    pub fn page_count(path: &Path) -> Option<u32> {
        let cf_url = CFURL::from_path(path, false)?;
        unsafe {
            let doc = CGPDFDocumentCreateWithURL(cf_url.as_concrete_TypeRef());
            if doc.is_null() { return None; }
            let n = CGPDFDocumentGetNumberOfPages(doc);
            CGPDFDocumentRelease(doc);
            (n > 0).then_some(n.min(u32::MAX as usize) as u32)
        }
    }

    pub fn render_page(path: &Path, page_num: u32, target_width_px: u32) -> Option<Arc<RenderImage>> {
        let (w, h, buf) = render_page_bgra(path, page_num, target_width_px)?;
        let rgba = image::RgbaImage::from_raw(w, h, buf)?;
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
    }

    pub fn render_page_bgra(path: &Path, page_num: u32, target_width_px: u32) -> Option<(u32, u32, Vec<u8>)> {
        let cf_url = CFURL::from_path(path, false)?;
        unsafe {
            let doc = CGPDFDocumentCreateWithURL(cf_url.as_concrete_TypeRef());
            if doc.is_null() { return None; }
            let total = CGPDFDocumentGetNumberOfPages(doc);
            if total == 0 {
                CGPDFDocumentRelease(doc);
                return None;
            }
            let clamped = (page_num.max(1) as usize).min(total);
            let page = CGPDFDocumentGetPage(doc, clamped);
            if page.is_null() {
                CGPDFDocumentRelease(doc);
                return None;
            }
            let box_rect = CGPDFPageGetBoxRect(page, K_CG_PDF_CROP_BOX);
            let rot = CGPDFPageGetRotationAngle(page).rem_euclid(360);
            let (raw_w, raw_h) = if rot == 90 || rot == 270 {
                (box_rect.size.height.abs(), box_rect.size.width.abs())
            } else {
                (box_rect.size.width.abs(), box_rect.size.height.abs())
            };
            if raw_w < 1. || raw_h < 1. {
                CGPDFDocumentRelease(doc);
                return None;
            }

            let w = target_width_px.clamp(320, 1600);
            let aspect = raw_h / raw_w;
            let h = ((w as f64) * aspect).round().clamp(160., 2400.) as u32;
            let bytes_per_row = (w as usize) * 4;
            let mut buf = vec![0u8; bytes_per_row * (h as usize)];

            let cs = CGColorSpaceCreateDeviceRGB();
            let ctx = CGBitmapContextCreate(
                buf.as_mut_ptr() as *mut c_void,
                w as usize,
                h as usize,
                8,
                bytes_per_row,
                cs,
                K_CG_BITMAP_BGRA_PREMULTIPLIED,
            );
            CGColorSpaceRelease(cs);
            if ctx.is_null() {
                CGPDFDocumentRelease(doc);
                return None;
            }

            let dest = CGRect::new(&CGPoint::new(0., 0.), &CGSize::new(w as f64, h as f64));
            CGContextSetRGBFillColor(ctx, 1.0, 1.0, 1.0, 1.0);
            CGContextFillRect(ctx, dest);
            CGContextSetInterpolationQuality(ctx, 3); // kCGInterpolationHigh
            // `CGPDFPageGetDrawingTransform` never scales up past 1.0, so scale the CTM up to
            // Retina pixel dimensions first and fit into the page's natural `(raw_w, raw_h)` box.
            let scale_x = (w as f64) / raw_w;
            let scale_y = (h as f64) / raw_h;
            CGContextScaleCTM(ctx, scale_x, scale_y);
            let natural = CGRect::new(&CGPoint::new(0., 0.), &CGSize::new(raw_w, raw_h));
            let xform = CGPDFPageGetDrawingTransform(page, K_CG_PDF_CROP_BOX, natural, 0, true);
            CGContextConcatCTM(ctx, xform);
            CGContextDrawPDFPage(ctx, page);

            CGContextRelease(ctx);
            CGPDFDocumentRelease(doc);

            Some((w, h, buf))
        }
    }
}
