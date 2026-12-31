//! GPUI canvas renderer for mind maps (themes, edge styles, node shapes, bold,
//! embedded images, priority badges, links, child todo progress, tags, checkboxes,
//! titled boundaries, brace summaries, timeline/fishbone spines, focus mode, search, drag preview).

use crate::design;
use crate::theme::dark;
use fdl_core::mindmap::{
    ApproxMeasure, BADGE_RADIUS, CARD_BODY_FONT_SIZE, CARD_BODY_LINE_RATIO, CARD_BODY_PAD_X, CARD_BODY_PAD_Y,
    CARD_BULLET_W, CARD_INDENT_W, CARD_LINE_GAP, CanvasBg, CardBulletKind, DropPosition, DropTarget, EdgeStyle,
    GridStyle, HighlightColor, LINE_HEIGHT_RATIO, Layout, MindMap, NOTE_FONT_SIZE, NOTE_GAP, NOTE_INDICATOR_W,
    NOTE_LINE_HEIGHT_RATIO, NOTE_MAX_LINES, NodeBox, NodeId, NodeShape, PROGRESS_W, Relationship, Side,
    TABLE_CELL_PX, TABLE_CELL_PY, TABLE_FONT_SIZE, TABLE_GAP, TAG_ROW_GAP, TAG_ROW_H, TableAlign, TableVAlign,
    TextMeasure, ThemeKind, compute, inline_cloze_count, node_metrics, parse_inline_rich, strip_inline_formatting,
};
use gpui::*;
use rustc_hash::{FxHashMap, FxHasher};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

/// Cache of decoded `RenderImage`s keyed by hash of the image's data URL.
pub type ImageCache = Rc<RefCell<HashMap<u64, Option<Arc<RenderImage>>>>>;

/// Screen-space hit boxes of every rendered inline cloze blank `(node_id, cloze_index, bounds)`.
pub type ClozeHitMap = Rc<RefCell<Vec<(NodeId, usize, Bounds<Pixels>)>>>;

/// Screen-space hit boxes of every rendered tag pill / inline `#tag` `(tag_name, bounds)`.
pub type TagHitMap = Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>;

/// Screen-space hit boxes of every rendered Knowledge Card body todo checkbox `(node_id, todo_ordinal, bounds)`.
pub type CardTodoHitMap = Rc<RefCell<Vec<(NodeId, usize, Bounds<Pixels>)>>>;

/// Screen-space hit boxes of every rendered Knowledge Card body line `(node_id, line_index, bounds)`.
pub type CardLineHitMap = Rc<RefCell<Vec<(NodeId, usize, Bounds<Pixels>)>>>;

pub fn new_image_cache() -> ImageCache {
    Rc::new(RefCell::new(HashMap::new()))
}

pub fn new_tag_hit_map() -> TagHitMap {
    Rc::new(RefCell::new(Vec::new()))
}

fn data_url_key(url: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.len().hash(&mut h);
    url.hash(&mut h);
    h.finish()
}

pub fn decode_image_bytes(bytes: &[u8]) -> Option<image::RgbaImage> {
    if let Ok(dyn_img) = image::load_from_memory(bytes) {
        return Some(dyn_img.into_rgba8());
    }
    // Fallback JPEG decode (root Cargo.toml links `jpeg-decoder` separately from `image`).
    let mut dec = jpeg_decoder::Decoder::new(bytes);
    let pixels = dec.decode().ok()?;
    let info = dec.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            for ch in pixels.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[ch[0], ch[1], ch[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &g in &pixels {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        _ => return None,
    }
    image::RgbaImage::from_raw(w, h, rgba)
}

fn decode_data_url(url: &str) -> Option<Arc<RenderImage>> {
    use base64::Engine;
    let (_, b64) = url.split_once(";base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let mut rgba = decode_image_bytes(&bytes)?;
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

fn cached_image(cache: Option<&ImageCache>, data_url: &str) -> Option<Arc<RenderImage>> {
    let Some(c) = cache else { return decode_data_url(data_url); };
    let key = data_url_key(data_url);
    let mut map = c.borrow_mut();
    if !map.contains_key(&key) && map.len() >= 64 {
        map.clear();
    }
    map.entry(key).or_insert_with(|| decode_data_url(data_url)).clone()
}

/// Cached 12×12 dot-grid tile (576×576 @2× Retina) so `GridStyle::Dots` draws an entire
/// 2K canvas in ~20 `paint_image` calls instead of 3,000–14,000 individual `paint_quad` calls.
fn dot_grid_tile(is_dark: bool) -> Arc<RenderImage> {
    thread_local! {
        static LIGHT_TILE: RefCell<Option<Arc<RenderImage>>> = const { RefCell::new(None) };
        static DARK_TILE: RefCell<Option<Arc<RenderImage>>> = const { RefCell::new(None) };
    }
    let build = || {
        const CELLS: u32 = 12;
        const CELL_PX: u32 = 48; // 24pt × 2× Retina
        const DIM: u32 = CELLS * CELL_PX;
        let mut buf = vec![0u8; (DIM * DIM * 4) as usize];
        let rgb_val: u8 = if is_dark { 255 } else { 0 };
        let max_alpha: f32 = if is_dark { 22. } else { 20. };
        for cy in 0..CELLS {
            let py0 = (cy * CELL_PX + CELL_PX / 2) as i32;
            for cx in 0..CELLS {
                let px0 = (cx * CELL_PX + CELL_PX / 2) as i32;
                for dy in -3..=3 {
                    for dx in -3..=3 {
                        let dist = ((dx * dx + dy * dy) as f32).sqrt();
                        let cov = (2.0 - dist).clamp(0.0, 1.0);
                        if cov <= 0.0 { continue; }
                        let x = (px0 + dx) as u32;
                        let y = (py0 + dy) as u32;
                        let idx = ((y * DIM + x) * 4) as usize;
                        buf[idx] = rgb_val;
                        buf[idx + 1] = rgb_val;
                        buf[idx + 2] = rgb_val;
                        buf[idx + 3] = (max_alpha * cov).round() as u8;
                    }
                }
            }
        }
        let img = image::RgbaImage::from_raw(DIM, DIM, buf).expect("dot tile buffer size");
        Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
    };
    let slot = if is_dark { &DARK_TILE } else { &LIGHT_TILE };
    slot.with(|cell| cell.borrow_mut().get_or_insert_with(build).clone())
}

fn hash_hsla(h: &mut FxHasher, c: Hsla) {
    use std::hash::Hash;
    c.h.to_bits().hash(h);
    c.s.to_bits().hash(h);
    c.l.to_bits().hash(h);
    c.a.to_bits().hash(h);
}

fn shape_cache_key(text: &str, font_sz: Pixels, runs: &[TextRun], wrap_w: Option<Pixels>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = FxHasher::default();
    text.hash(&mut h);
    f32::from(font_sz).to_bits().hash(&mut h);
    wrap_w.map(|w| f32::from(w).to_bits()).hash(&mut h);
    runs.len().hash(&mut h);
    for r in runs {
        r.len.hash(&mut h);
        r.font.family.as_ref().hash(&mut h);
        r.font.weight.0.to_bits().hash(&mut h);
        (r.font.style as u8).hash(&mut h);
        hash_hsla(&mut h, r.color);
        if let Some(bg) = r.background_color {
            1u8.hash(&mut h);
            hash_hsla(&mut h, bg);
        } else {
            0u8.hash(&mut h);
        }
        if let Some(u) = &r.underline {
            1u8.hash(&mut h);
            f32::from(u.thickness).to_bits().hash(&mut h);
            u.wavy.hash(&mut h);
            if let Some(uc) = u.color {
                hash_hsla(&mut h, uc);
            }
        } else {
            0u8.hash(&mut h);
        }
        if let Some(st) = &r.strikethrough {
            1u8.hash(&mut h);
            f32::from(st.thickness).to_bits().hash(&mut h);
            if let Some(sc) = st.color {
                hash_hsla(&mut h, sc);
            }
        } else {
            0u8.hash(&mut h);
        }
    }
    h.finish()
}

/// Memoized `shape_line` so panning, hovering, and live window resizing incur zero CoreText shaping.
fn cached_shape_line(window: &Window, text: &str, font_sz: Pixels, runs: &[TextRun]) -> Rc<ShapedLine> {
    thread_local! {
        static LINE_CACHE: RefCell<FxHashMap<u64, Rc<ShapedLine>>> = RefCell::new(FxHashMap::default());
    }
    let key = shape_cache_key(text, font_sz, runs, None);
    LINE_CACHE.with(|cell| {
        if let Some(hit) = cell.borrow().get(&key) {
            return hit.clone();
        }
        let shaped = Rc::new(window.text_system().shape_line(text.to_string().into(), font_sz, runs, None));
        let mut map = cell.borrow_mut();
        if map.len() >= 16_384 {
            map.clear();
        }
        map.insert(key, shaped.clone());
        shaped
    })
}

/// Memoized single-paragraph `shape_text` (`WrappedLine`) so live window resizing & panning stay <1ms.
fn cached_shape_text(window: &Window, text: &str, font_sz: Pixels, runs: &[TextRun], wrap_w: Pixels) -> Option<Rc<WrappedLine>> {
    thread_local! {
        static WRAP_CACHE: RefCell<FxHashMap<u64, Rc<WrappedLine>>> = RefCell::new(FxHashMap::default());
    }
    let key = shape_cache_key(text, font_sz, runs, Some(wrap_w));
    WRAP_CACHE.with(|cell| {
        if let Some(hit) = cell.borrow().get(&key) {
            return Some(hit.clone());
        }
        let mut wrapped = window.text_system().shape_text(text.to_string().into(), font_sz, runs, Some(wrap_w), None).ok()?;
        let wl = Rc::new(wrapped.pop()?);
        let mut map = cell.borrow_mut();
        if map.len() >= 16_384 {
            map.clear();
        }
        map.insert(key, wl.clone());
        Some(wl)
    })
}

/// Exact GPUI font measurer using the window's native text system (CoreText / DirectWrite / Swash),
/// backed by a bounded memoization cache so live typing in 300-5000 node maps stays O(1) for unchanged nodes.
#[derive(Clone)]
pub struct GpuiTextMeasure {
    ts: Rc<WindowTextSystem>,
    cache: Rc<RefCell<FxHashMap<(u64, usize, u32, bool, u32), (f32, f32)>>>,
}

impl GpuiTextMeasure {
    pub fn new(ts: Rc<WindowTextSystem>) -> Self {
        Self { ts, cache: Rc::new(RefCell::new(FxHashMap::default())) }
    }
}

fn measure_text_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in s.as_bytes() {
        h = h.wrapping_mul(0x100000001b3) ^ (b as u64);
    }
    h
}

impl TextMeasure for GpuiTextMeasure {
    fn measure(&self, text: &str, font_size: f32, bold: bool, max_width: f32) -> (f32, f32) {
        let key = (
            measure_text_hash(text),
            text.len(),
            (font_size * 10.).round() as u32,
            bold,
            max_width.round().max(0.) as u32,
        );
        if let Some(&hit) = self.cache.borrow().get(&key) {
            return hit;
        }
        let font_sz = px(font_size);
        let line_h = (font_size * LINE_HEIGHT_RATIO).ceil();
        let line_h_px = px(line_h);
        let font = Font {
            family: crate::theme::DOC_UI_FONT.into(),
            weight: if bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL },
            ..Default::default()
        };
        let display = if text.is_empty() { " " } else { text };
        let mut max_w: f32 = 0.;
        let mut rows: usize = 0;
        for raw in display.split('\n') {
            let s = if raw.is_empty() { " " } else { raw };
            let run = TextRun { len: s.len(), font: font.clone(), color: black(), background_color: None, underline: None, strikethrough: None };
            if let Ok(lines) = self.ts.shape_text(s.to_string().into(), font_sz, &[run], Some(px(max_width)), None) {
                for l in lines {
                    let sz = l.size(line_h_px);
                    max_w = max_w.max(f32::from(sz.width));
                    rows += 1 + l.wrap_boundaries.len();
                }
            } else {
                rows += 1;
            }
        }
        let total_h = (rows.max(1) as f32) * line_h;
        let result = (max_w.max(font_size * 1.6).ceil(), total_h.ceil());
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= 32_768 {
            cache.clear();
        }
        cache.insert(key, result);
        result
    }
}

const PALETTE_RAINBOW: [(u32, u32); 6] = [
    (0x4f46e5, 0x818cf8), (0x0284c7, 0x38bdf8), (0x059669, 0x34d399),
    (0xd97706, 0xfbbf24), (0xe11d48, 0xfb7185), (0x7c3aed, 0xa78bfa),
];
const PALETTE_MONO: [(u32, u32); 6] = [
    (0x3f3f46, 0xa1a1aa), (0x52525b, 0xd4d4d8), (0x27272a, 0x9ca3af),
    (0x52525b, 0xa1a1aa), (0x3f3f46, 0xd4d4d8), (0x27272a, 0x9ca3af),
];
const PALETTE_OCEAN: [(u32, u32); 6] = [
    (0x0369a1, 0x38bdf8), (0x0e7490, 0x22d3ee), (0x1d4ed8, 0x60a5fa),
    (0x0f766e, 0x2dd4bf), (0x4338ca, 0x818cf8), (0x0284c7, 0x7dd3fc),
];
const PALETTE_FOREST: [(u32, u32); 6] = [
    (0x15803d, 0x4ade80), (0x0f766e, 0x2dd4bf), (0x4d7c0f, 0xa3e635),
    (0x047857, 0x34d399), (0x3f6212, 0x84cc16), (0x059669, 0x6ee7b7),
];
const PALETTE_SUNSET: [(u32, u32); 6] = [
    (0xea580c, 0xfb923c), (0xe11d48, 0xfb7185), (0xd97706, 0xfbbf24),
    (0xdb2777, 0xf472b6), (0xdc2626, 0xf87171), (0xc2410c, 0xfdba74),
];

pub fn branch_color(theme: ThemeKind, branch_index: usize) -> Hsla {
    let pal = match theme {
        ThemeKind::Rainbow => &PALETTE_RAINBOW,
        ThemeKind::Monochrome => &PALETTE_MONO,
        ThemeKind::Ocean => &PALETTE_OCEAN,
        ThemeKind::Forest => &PALETTE_FOREST,
        ThemeKind::Sunset => &PALETTE_SUNSET,
    };
    let (l, d) = pal[branch_index % pal.len()];
    rgb(if dark() { d } else { l }).into()
}

pub fn priority_color(p: u8) -> Hsla {
    let hex = match p {
        1 => if dark() { 0xfb7185 } else { 0xe11d48 },
        2 => if dark() { 0xfbbf24 } else { 0xd97706 },
        _ => if dark() { 0x38bdf8 } else { 0x0284c7 },
    };
    rgb(hex).into()
}

pub fn parse_hex_color(s: &str) -> Option<Hsla> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 { return None; }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(v).into())
}

/// Resolve a stored node fill hex color for the active light/dark theme.
/// Keeps light-authored pastel fills soft and low-glare in dark mode without mutating stored data.
/// Composite `fg` at opacity `a` over opaque `bg`, returning an opaque `Hsla` so
/// tinted node cards cleanly mask tucked edge endpoints without bleed-through.
fn blend_over(fg: Hsla, a: f32, bg: Hsla) -> Hsla {
    let f = fg.to_rgb();
    let b = bg.to_rgb();
    let inv = 1. - a;
    Rgba {
        r: f.r * a + b.r * inv,
        g: f.g * a + b.g * inv,
        b: f.b * a + b.b * inv,
        a: 1.,
    }
    .into()
}

pub fn resolve_fill_color(s: &str) -> Option<Hsla> {
    let base = parse_hex_color(s)?;
    if !dark() {
        return Some(base);
    }
    let mapped = match s.trim().to_ascii_lowercase().as_str() {
        "#eef2ff" => Some(0x232544u32),
        "#ecfdf5" => Some(0x182e27),
        "#fffbeb" => Some(0x332a18),
        "#fff1f2" => Some(0x361e24),
        "#f0f9ff" => Some(0x182b3a),
        "#f4f4f5" => Some(0x2a2a2f),
        _ => None,
    };
    if let Some(hex) = mapped {
        return Some(rgb(hex).into());
    }
    if base.l > 0.72 {
        Some(Hsla {
            h: base.h,
            s: (base.s * 0.45).min(0.45),
            l: (0.20 + (1.0 - base.l) * 0.16).clamp(0.16, 0.28),
            a: base.a,
        })
    } else {
        Some(base)
    }
}

/// Resolve a stored node text hex color for the active light/dark theme.
/// Lifts dark-ink presets (like `#18181b`) to high-contrast light shades in dark mode.
pub fn resolve_text_color(s: &str) -> Option<Hsla> {
    let base = parse_hex_color(s)?;
    if !dark() {
        return Some(base);
    }
    let mapped = match s.trim().to_ascii_lowercase().as_str() {
        "#18181b" => Some(0xf4f4f5u32),
        "#4f46e5" => Some(0x818cf8),
        "#059669" => Some(0x34d399),
        "#b45309" => Some(0xfbbf24),
        "#be123c" => Some(0xfb7185),
        "#64748b" => Some(0x94a3b8),
        _ => None,
    };
    if let Some(hex) = mapped {
        return Some(rgb(hex).into());
    }
    if base.l < 0.45 {
        Some(Hsla {
            h: base.h,
            s: base.s.clamp(0.0, 0.82),
            l: (1.0 - base.l * 0.75).clamp(0.62, 0.92),
            a: base.a,
        })
    } else {
        Some(base)
    }
}

pub fn selection_ring_color() -> Hsla {
    rgb(if dark() { 0x818cf8 } else { 0x4f46e5 }).into()
}

pub fn search_ring_color() -> Hsla {
    rgb(if dark() { 0xfbbf24 } else { 0xd97706 }).into()
}

pub fn canvas_bg() -> Hsla {
    canvas_bg_color(CanvasBg::Default)
}

/// Canvas background colors aligned with Quiet's board (`src/board/chrome/colors.rs::CANVAS_BACKGROUND_PICKS`
/// and `fdl_core::board::display::canvas_color` dark mode filter).
pub fn canvas_bg_color(bg: CanvasBg) -> Hsla {
    match (bg, dark()) {
        (CanvasBg::Default, false) => rgb(0xffffff).into(),
        (CanvasBg::Default, true) => rgb(0x121212).into(),
        (CanvasBg::Gray, false) => rgb(0xf8f9fa).into(),
        (CanvasBg::Gray, true) => rgb(0x161718).into(),
        (CanvasBg::Blue, false) => rgb(0xf5faff).into(),
        (CanvasBg::Blue, true) => rgb(0x13171b).into(),
        (CanvasBg::Warm, false) => rgb(0xfffce8).into(),
        (CanvasBg::Warm, true) => rgb(0x181604).into(),
        (CanvasBg::Bronze, false) => rgb(0xfdf8f6).into(),
        (CanvasBg::Bronze, true) => rgb(0x1b1715).into(),
    }
}

/// Scene-to-screen coordinate transform.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub zoom: f32,
    pub origin: Point<Pixels>,
}

impl View {
    pub fn to_screen(&self, p: [f32; 2]) -> Point<Pixels> {
        point(self.origin.x + px(p[0] * self.zoom), self.origin.y + px(p[1] * self.zoom))
    }

    pub fn to_scene(&self, p: Point<Pixels>) -> [f32; 2] {
        [f32::from(p.x - self.origin.x) / self.zoom, f32::from(p.y - self.origin.y) / self.zoom]
    }

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(self.to_screen([x, y]), size(px(w * self.zoom), px(h * self.zoom)))
    }
}

#[derive(Clone, Debug)]
pub struct DragPreview {
    pub dragged_id: NodeId,
    pub dragged_ids: HashSet<NodeId>,
    pub cursor_scene: [f32; 2],
    pub drop_target: Option<DropTarget>,
}

pub struct PaintState<'a> {
    pub theme: ThemeKind,
    pub edge_style: EdgeStyle,
    pub grid_style: GridStyle,
    pub relationships: &'a [Relationship],
    pub selected: &'a str,
    pub multi_selected: &'a HashSet<NodeId>,
    pub editing: Option<&'a str>,
    pub editing_card_body: Option<&'a str>,
    pub editing_cell: Option<(&'a str, usize, usize)>,
    pub table_sel: Option<(&'a str, (usize, usize, usize, usize))>,
    pub hover: Option<&'a str>,
    pub hovered_summary_handle: Option<(&'a str, bool)>,
    pub focus_set: Option<&'a HashSet<NodeId>>,
    pub search_hits: Option<&'a HashSet<NodeId>>,
    pub drag: Option<&'a DragPreview>,
    pub marquee: Option<[f32; 4]>,
    pub linking: Option<(&'a str, [f32; 2])>,
    pub images: Option<&'a ImageCache>,
    pub cloze_mode: bool,
    pub cloze_revealed: Option<&'a HashSet<(NodeId, usize)>>,
    pub cloze_cursor: Option<&'a (NodeId, usize)>,
    pub cloze_weak: Option<&'a HashSet<(NodeId, usize)>>,
    pub cloze_hits: Option<&'a ClozeHitMap>,
    pub tag_hits: Option<&'a TagHitMap>,
    pub card_todo_hits: Option<&'a CardTodoHitMap>,
    pub card_line_hits: Option<&'a CardLineHitMap>,
    pub visible_set: Option<&'a HashSet<NodeId>>,
    pub present_spotlight: Option<&'a str>,
    pub active_attachment_id: Option<&'a str>,
}

/// Paint the full interactive mind map inside `bounds`.
pub fn paint_mindmap(
    bounds: Bounds<Pixels>,
    layout: &Layout,
    state: &PaintState<'_>,
    view: View,
    window: &mut Window,
    cx: &mut App,
) {
    // Reset per-frame inline cloze & clickable tag hit boxes before painting nodes
    if let Some(hits) = state.cloze_hits {
        hits.borrow_mut().clear();
    }
    if let Some(thits) = state.tag_hits {
        thits.borrow_mut().clear();
    }
    if let Some(cthits) = state.card_todo_hits {
        cthits.borrow_mut().clear();
    }
    if let Some(clhits) = state.card_line_hits {
        clhits.borrow_mut().clear();
    }

    // Interactive `#mindmap-view` already paints `canvas_bg_color` via `.bg(...)`;
    // `paint_fit` fills its own thumbnail background before calling `paint_mindmap`.
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        paint_mindmap_contents(bounds, layout, state, view, window, cx);
    });
}

fn paint_mindmap_contents(
    bounds: Bounds<Pixels>,
    layout: &Layout,
    state: &PaintState<'_>,
    view: View,
    window: &mut Window,
    cx: &mut App,
) {

    // Canvas background texture (dots / square grid / none)
    if view.zoom >= 0.45 && state.grid_style != GridStyle::None {
        let max_w = f32::from(bounds.size.width);
        let max_h = f32::from(bounds.size.height);
        match state.grid_style {
            GridStyle::Dots => {
                let mut step = 24. * view.zoom;
                while step < 14. { step *= 2.; }
                let tile_px = step * 12.;
                let ox = f32::from(view.origin.x - bounds.origin.x).rem_euclid(tile_px) - tile_px;
                let oy = f32::from(view.origin.y - bounds.origin.y).rem_euclid(tile_px) - tile_px;
                let tile = dot_grid_tile(dark());
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    let mut x = ox;
                    while x < max_w {
                        let mut y = oy;
                        while y < max_h {
                            let r = Bounds::new(
                                point(bounds.origin.x + px(x), bounds.origin.y + px(y)),
                                size(px(tile_px), px(tile_px)),
                            );
                            let _ = window.paint_image(r, r, Corners::default(), tile.clone(), 0, false);
                            y += tile_px;
                        }
                        x += tile_px;
                    }
                });
            }
            GridStyle::Grid => {
                let mut step = 28. * view.zoom;
                while step < 18. { step *= 2.; }
                let line_col = if dark() { hsla(0., 0., 1., 0.05) } else { hsla(0., 0., 0., 0.045) };
                let ox = f32::from(view.origin.x - bounds.origin.x).rem_euclid(step);
                let oy = f32::from(view.origin.y - bounds.origin.y).rem_euclid(step);
                let mut x = ox;
                while x < max_w {
                    window.paint_quad(fill(
                        Bounds::new(point(bounds.origin.x + px(x), bounds.origin.y), size(px(1.), bounds.size.height)),
                        line_col,
                    ));
                    x += step;
                }
                let mut y = oy;
                while y < max_h {
                    window.paint_quad(fill(
                        Bounds::new(point(bounds.origin.x, bounds.origin.y + px(y)), size(bounds.size.width, px(1.))),
                        line_col,
                    ));
                    y += step;
                }
            }
            GridStyle::None => {}
        }
    }

    // Matrix layout: rounded table container, soft-tinted row header column, vertical separator, and row dividers
    if let Some(mf) = &layout.matrix_frame {
        let [fx, fy, fw, fh] = mf.rect;
        let frame_rect = view.rect(fx, fy, fw, fh);
        let r = px(10. * view.zoom);
        let border_col = design::alpha(design::color::border(), 0.85);
        let col0_rect = view.rect(fx, fy, mf.col0_w, fh);
        // Short clean stem connecting root bottom center to top edge of matrix frame
        if let Some(root) = layout.nodes.first() {
            let stem_top = view.to_screen([root.cx(), root.bottom()]);
            let stem_bot = view.to_screen([root.cx(), fy]);
            let stem_h = (stem_bot.y - stem_top.y).max(px(0.));
            if stem_h > px(0.5) {
                let sw = px((1.6 * view.zoom).max(1.));
                window.paint_quad(fill(
                    Bounds::new(point(stem_top.x - sw * 0.5, stem_top.y), size(sw, stem_h)),
                    border_col,
                ));
            }
        }
        // Table surface
        window.paint_quad(PaintQuad {
            bounds: frame_rect,
            corner_radii: Corners::all(r),
            background: design::alpha(design::color::background(), if dark() { 0.72 } else { 0.92 }).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        // Soft-tinted Column 0 band (left corners rounded to match outer frame)
        window.paint_quad(PaintQuad {
            bounds: col0_rect,
            corner_radii: Corners { top_left: r, bottom_left: r, top_right: px(0.), bottom_right: px(0.) },
            background: design::alpha(design::color::muted(), if dark() { 0.42 } else { 0.55 }).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        // Vertical separator between Column 0 and content columns
        let sep_top = view.to_screen([fx + mf.col0_w, fy]);
        window.paint_quad(fill(
            Bounds::new(sep_top, size(px(1.), frame_rect.size.height)),
            border_col,
        ));
        // Horizontal row dividers flush inside outer frame
        for &[x1, y1, x2, _y2] in &layout.matrix_dividers {
            let p1 = view.to_screen([x1, y1]);
            let p2 = view.to_screen([x2, y1]);
            window.paint_quad(fill(
                Bounds::new(p1, size((p2.x - p1.x).max(px(1.)), px(1.))),
                border_col,
            ));
        }
        // Crisp 1px outer frame border painted last so corners stay clean
        window.paint_quad(PaintQuad {
            bounds: frame_rect,
            corner_radii: Corners::all(r),
            background: transparent_black().into(),
            border_widths: Edges::all(px(1.)),
            border_color: border_col,
            border_style: BorderStyle::Solid,
        });
    } else {
        for &[x1, y1, x2, y2] in &layout.matrix_dividers {
            let p1 = view.to_screen([x1, y1]);
            let p2 = view.to_screen([x2, y2]);
            let div_col = design::alpha(design::color::border(), 0.75);
            window.paint_quad(fill(
                Bounds::new(p1, size((p2.x - p1.x).max(px(1.)), px(1.))),
                div_col,
            ));
        }
    }

    // 0. Paint subtree boundaries (behind edges and nodes) + optional title pill
    for bd in &layout.boundaries {
        if state.visible_set.is_some_and(|vis| !vis.contains(&bd.node_id)) { continue; }
        let rect = view.rect(bd.x, bd.y, bd.w, bd.h);
        if !rect.intersects(&bounds) { continue; }
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&bd.node_id));
        let fade = if dimmed { 0.22 } else { 1.0 };
        let accent = branch_color(state.theme, bd.branch_index);
        window.paint_quad(PaintQuad {
            bounds: rect,
            corner_radii: Corners::all(px(12. * view.zoom)),
            background: design::alpha(accent, (if dark() { 0.10 } else { 0.06 }) * fade).into(),
            border_widths: Edges::all(px((1.4 * view.zoom).max(1.))),
            border_color: design::alpha(accent, 0.45 * fade),
            border_style: BorderStyle::Dashed,
        });
        let show_pill = !bd.label.is_empty() || state.selected == bd.node_id || state.hover == Some(bd.node_id.as_str());
        if show_pill && view.zoom >= 0.4 {
            let [lx, ly, lw, lh] = bd.label_rect();
            let pr = view.rect(lx, ly, lw, lh);
            window.paint_quad(PaintQuad {
                bounds: pr,
                corner_radii: Corners::all(pr.size.height * 0.5),
                background: design::alpha(design::color::popover(), 0.96 * fade).into(),
                border_widths: Edges::all(px((1.1 * view.zoom).max(1.))),
                border_color: design::alpha(accent, (if bd.label.is_empty() { 0.35 } else { 0.65 }) * fade),
                border_style: BorderStyle::Solid,
            });
            let font_sz = px((11. * view.zoom).clamp(7., 14.));
            if bd.label.is_empty() {
                let text = "外框标题";
                let fg = design::alpha(design::color::muted_foreground(), 0.7 * fade);
                let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::SEMIBOLD, ..Default::default() };
                let run = TextRun { len: text.len(), font, color: fg, background_color: None, underline: None, strikethrough: None };
                let shaped = cached_shape_line(window, text, font_sz, &[run]);
                let tx = pr.origin.x + (pr.size.width - shaped.width) * 0.5;
                let ty = pr.origin.y + (pr.size.height - font_sz * 1.25) * 0.5;
                let _ = shaped.paint(point(tx, ty), font_sz * 1.25, TextAlign::Left, None, window, cx);
            } else {
                let cctx = ClozePaintCtx {
                    owner_id: &bd.node_id,
                    zoom: view.zoom,
                    fade,
                    pill_col: design::alpha(accent, fade),
                    is_hovered: state.hover == Some(bd.node_id.as_str()),
                    cloze_mode: state.cloze_mode,
                    revealed: state.cloze_revealed,
                    cursor: state.cloze_cursor,
                    weak: state.cloze_weak,
                    hits: state.cloze_hits,
                };
                paint_centered_rich_line(&bd.label, pr, font_sz, FontWeight::SEMIBOLD, design::alpha(accent, fade), bd.cloze_base, cctx, window, cx);
            }
        }
    }

    // 1. Paint edges according to `state.edge_style` (skip edges completely outside viewport)
    for e in &layout.edges {
        if state.visible_set.is_some_and(|vis| !vis.contains(&e.to_id)) { continue; }
        let min_x = e.start[0].min(e.end[0]).min(e.ctrl1[0]).min(e.ctrl2[0]);
        let max_x = e.start[0].max(e.end[0]).max(e.ctrl1[0]).max(e.ctrl2[0]);
        let min_y = e.start[1].min(e.end[1]).min(e.ctrl1[1]).min(e.ctrl2[1]);
        let max_y = e.start[1].max(e.end[1]).max(e.ctrl1[1]).max(e.ctrl2[1]);
        let edge_rect = view.rect(min_x - 6., min_y - 6., (max_x - min_x) + 12., (max_y - min_y) + 12.);
        if !edge_rect.intersects(&bounds) { continue; }
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&e.to_id));
        let half_w = if e.depth == 1 { 1.2 } else { 0.8 };
        let stroke_w = (half_w * 2. * view.zoom).max(1.);
        let mut pb = PathBuilder::stroke(px(stroke_w));
        let p_start = view.to_screen(e.start);
        let p_end = view.to_screen(e.end);
        let is_underline = |id: &str| layout.node(id).is_some_and(|n| n.shape == NodeShape::Underline && n.depth > 0);
        let is_spine_rib = !e.tree_elbow && !e.brace && e.depth == 1 && (e.ctrl1[0] - e.ctrl2[0]).abs() < 1e-3 && (e.ctrl1[1] - e.ctrl2[1]).abs() < 1e-3;
        if e.tree_elbow {
            pb.move_to(p_start);
            pb.line_to(view.to_screen(e.ctrl1));
            pb.line_to(p_end);
        } else if e.brace {
            pb.move_to(p_start);
            let bx = e.ctrl1[0];
            let dy = e.end[1] - e.start[1];
            let dir = if dy >= 0. { 1. } else { -1. };
            let r = (dy.abs() * 0.45)
                .min((bx - e.start[0]).abs() * 0.72)
                .min((e.end[0] - bx).abs() * 0.72)
                .min(14.);
            pb.cubic_bezier_to(
                view.to_screen([bx, e.start[1] + dir * r]),
                view.to_screen([e.start[0] + r * 0.9, e.start[1]]),
                view.to_screen([bx, e.start[1]]),
            );
            pb.line_to(view.to_screen([bx, e.end[1] - dir * r]));
            pb.cubic_bezier_to(
                p_end,
                view.to_screen([bx, e.end[1]]),
                view.to_screen([bx + r * 0.9, e.end[1]]),
            );
        } else if is_spine_rib {
            pb.move_to(p_start);
            pb.line_to(view.to_screen(e.ctrl1));
            let dx = e.end[0] - e.ctrl1[0];
            let dy = e.end[1] - e.ctrl1[1];
            let len = dx.hypot(dy);
            let end_pt = if len > 1e-3 && !is_underline(&e.to_id) {
                let (ux, uy) = (dx / len, dy / len);
                let pad = (half_w * (ux.abs() / uy.abs().max(0.25)) + 0.8).clamp(1.2, 5.0).min(len * 0.3);
                [e.end[0] + ux * pad, e.end[1] + uy * pad]
            } else {
                e.end
            };
            pb.line_to(view.to_screen(end_pt));
        } else {
            match state.edge_style {
                EdgeStyle::Bezier => {
                    pb.move_to(p_start);
                    pb.cubic_bezier_to(p_end, view.to_screen(e.ctrl1), view.to_screen(e.ctrl2));
                }
                EdgeStyle::Orthogonal => {
                    pb.move_to(p_start);
                    let vertical = (e.ctrl1[0] - e.start[0]).abs() < 1e-3 && (e.ctrl1[1] - e.start[1]).abs() > 1.;
                    if vertical {
                        let mid_y = (e.start[1] + e.end[1]) * 0.5;
                        pb.line_to(view.to_screen([e.start[0], mid_y]));
                        pb.line_to(view.to_screen([e.end[0], mid_y]));
                        pb.line_to(p_end);
                    } else {
                        let mid_x = (e.start[0] + e.end[0]) * 0.5;
                        pb.line_to(view.to_screen([mid_x, e.start[1]]));
                        pb.line_to(view.to_screen([mid_x, e.end[1]]));
                        pb.line_to(p_end);
                    }
                }
                EdgeStyle::Straight => {
                    let vertical = (e.ctrl1[0] - e.start[0]).abs() < 1e-3 && (e.ctrl1[1] - e.start[1]).abs() > 1.;
                    let dx = e.end[0] - e.start[0];
                    let dy = e.end[1] - e.start[1];
                    let len = dx.hypot(dy);
                    let (s_pt, e_pt) = if len > 1e-3 {
                        let (ux, uy) = (dx / len, dy / len);
                        let slope = if vertical { ux.abs() / uy.abs().max(0.22) } else { uy.abs() / ux.abs().max(0.22) };
                        let pad = (half_w * slope + 0.8).clamp(1.2, 6.0).min(len * 0.3);
                        let s = if is_underline(&e.from_id) { e.start } else { [e.start[0] - ux * pad, e.start[1] - uy * pad] };
                        let t = if is_underline(&e.to_id) { e.end } else { [e.end[0] + ux * pad, e.end[1] + uy * pad] };
                        (s, t)
                    } else {
                        (e.start, e.end)
                    };
                    pb.move_to(view.to_screen(s_pt));
                    pb.line_to(view.to_screen(e_pt));
                }
            }
        }
        let base_alpha = if e.depth == 1 { 0.85 } else { 0.55 };
        let col = design::alpha(branch_color(state.theme, e.branch_index), if dimmed { base_alpha * 0.22 } else { base_alpha });
        if let Ok(path) = pb.build() {
            window.paint_path(path, col);
        }
        if is_spine_rib {
            let dot_r = px((4.0 * view.zoom).clamp(2.5, 6.5));
            let c = view.to_screen(e.ctrl1);
            window.paint_quad(PaintQuad {
                bounds: Bounds::new(point(c.x - dot_r, c.y - dot_r), size(dot_r * 2., dot_r * 2.)),
                corner_radii: Corners::all(dot_r),
                background: col.into(),
                border_widths: Edges::default(),
                border_color: transparent_black(),
                border_style: BorderStyle::Solid,
            });
        }
    }

    // 2. Paint node cards, images, badges, and text (spatially culled on large maps)
    let scene_tl = view.to_scene(bounds.origin);
    let scene_br = view.to_scene(bounds.bottom_right());
    let vis_nodes = layout.visible_node_indices([scene_tl[0], scene_tl[1], scene_br[0], scene_br[1]]);
    let mut paint_one_node = |n: &NodeBox| {
        if state.visible_set.is_some_and(|vis| !vis.contains(&n.id)) { return; }
        let rect = view.rect(n.x, n.y, n.w, n.h);
        if !rect.intersects(&bounds) { return; }
        let is_selected = n.id == state.selected || state.multi_selected.contains(&n.id);
        let is_hovered = state.hover == Some(n.id.as_str());
        let is_editing = state.editing == Some(n.id.as_str());
        let is_editing_body = state.editing_card_body == Some(n.id.as_str());
        let editing_cell = state.editing_cell.and_then(|(id, r, c)| (id == n.id.as_str()).then_some((r, c)));
        let table_sel = state.table_sel.and_then(|(id, rng)| (id == n.id.as_str()).then_some(rng));
        let is_search_hit = state.search_hits.is_some_and(|hits| hits.contains(&n.id));
        let is_drop_target = state.drag.and_then(|d| d.drop_target.as_ref()).is_some_and(|t| t.position == DropPosition::Into && t.target_id == n.id);
        let is_dragged = state.drag.is_some_and(|d| d.dragged_id == n.id || d.dragged_ids.contains(&n.id));
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&n.id)) || is_dragged;
        let is_spotlight = state.present_spotlight == Some(n.id.as_str());
        paint_node(n, state.theme, rect, view.zoom, is_selected, is_hovered, is_editing, is_editing_body, editing_cell, table_sel, is_search_hit, is_drop_target, is_spotlight, dimmed, state.cloze_mode, state.cloze_revealed, state.cloze_cursor, state.cloze_weak, state.cloze_hits, state.tag_hits, state.card_todo_hits, state.card_line_hits, state.images, state.active_attachment_id, window, cx);
    };
    if let Some(indices) = &vis_nodes {
        for &i in indices {
            paint_one_node(&layout.nodes[i]);
        }
    } else {
        for n in &layout.nodes {
            paint_one_node(n);
        }
    }

    // 3. Paint brace summaries (symmetrical mirror of the root/branch S-curves)
    for sm in &layout.summaries {
        if state.visible_set.is_some_and(|vis| !vis.contains(&sm.node_id)) { continue; }
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&sm.node_id));
        let fade = if dimmed { 0.22 } else { 1.0 };
        let accent = design::alpha(branch_color(state.theme, sm.branch_index), fade);
        let stroke_w = (if sm.brace_depth >= 50. { 2.2 } else { 1.7 } * view.zoom).max(1.1);
        let mut pb = PathBuilder::stroke(px(stroke_w));
        let depth = sm.brace_depth.max(16.);
        let ctrl_off = (depth * 0.48).max(16.);
        if sm.vertical {
            let [x1, x2] = sm.span;
            let mx = (x1 + x2) * 0.5;
            let y = sm.anchor;
            let tip_y = y + depth;
            match state.edge_style {
                EdgeStyle::Bezier => {
                    pb.move_to(view.to_screen([x1, y]));
                    pb.cubic_bezier_to(view.to_screen([mx, tip_y]), view.to_screen([x1, y + ctrl_off]), view.to_screen([mx, tip_y - ctrl_off]));
                    pb.move_to(view.to_screen([x2, y]));
                    pb.cubic_bezier_to(view.to_screen([mx, tip_y]), view.to_screen([x2, y + ctrl_off]), view.to_screen([mx, tip_y - ctrl_off]));
                }
                EdgeStyle::Orthogonal => {
                    let mid_y = y + depth * 0.5;
                    pb.move_to(view.to_screen([x1, y]));
                    pb.line_to(view.to_screen([x1, mid_y]));
                    pb.line_to(view.to_screen([x2, mid_y]));
                    pb.line_to(view.to_screen([x2, y]));
                    pb.move_to(view.to_screen([mx, mid_y]));
                    pb.line_to(view.to_screen([mx, tip_y]));
                }
                EdgeStyle::Straight => {
                    pb.move_to(view.to_screen([x1, y]));
                    pb.line_to(view.to_screen([mx, tip_y]));
                    pb.move_to(view.to_screen([x2, y]));
                    pb.line_to(view.to_screen([mx, tip_y]));
                }
            }
        } else {
            let [y1, y2] = sm.span;
            let my = (y1 + y2) * 0.5;
            let x = sm.anchor;
            let dir = if sm.side == Side::Right { 1. } else { -1. };
            let tip_x = x + dir * depth;
            match state.edge_style {
                EdgeStyle::Bezier => {
                    pb.move_to(view.to_screen([x, y1]));
                    pb.cubic_bezier_to(view.to_screen([tip_x, my]), view.to_screen([x + dir * ctrl_off, y1]), view.to_screen([tip_x - dir * ctrl_off, my]));
                    pb.move_to(view.to_screen([x, y2]));
                    pb.cubic_bezier_to(view.to_screen([tip_x, my]), view.to_screen([x + dir * ctrl_off, y2]), view.to_screen([tip_x - dir * ctrl_off, my]));
                }
                EdgeStyle::Orthogonal => {
                    let mid_x = x + dir * depth * 0.5;
                    pb.move_to(view.to_screen([x, y1]));
                    pb.line_to(view.to_screen([mid_x, y1]));
                    pb.line_to(view.to_screen([mid_x, y2]));
                    pb.line_to(view.to_screen([x, y2]));
                    pb.move_to(view.to_screen([mid_x, my]));
                    pb.line_to(view.to_screen([tip_x, my]));
                }
                EdgeStyle::Straight => {
                    pb.move_to(view.to_screen([x, y1]));
                    pb.line_to(view.to_screen([tip_x, my]));
                    pb.move_to(view.to_screen([x, y2]));
                    pb.line_to(view.to_screen([tip_x, my]));
                }
            }
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, accent);
        }
        if sm.brace_only {
            let show_handles = state.selected == sm.node_id
                || state.multi_selected.contains(&sm.node_id)
                || state.hover == Some(sm.node_id.as_str())
                || state.hovered_summary_handle.is_some_and(|(id, _)| id == sm.node_id);
            if show_handles {
                let (s_pt, e_pt) = sm.handle_positions();
                let r_px = px((4.2 * view.zoom).clamp(3.0, 6.5));
                for (is_start, pt) in [(true, s_pt), (false, e_pt)] {
                    let active = state.hovered_summary_handle == Some((sm.node_id.as_str(), is_start));
                    let scr = view.to_screen(pt);
                    window.paint_quad(PaintQuad {
                        bounds: Bounds::new(point(scr.x - r_px, scr.y - r_px), size(r_px * 2., r_px * 2.)),
                        corner_radii: Corners::all(r_px),
                        background: if active { accent } else { design::color::popover() }.into(),
                        border_widths: Edges::all(px((1.5 * view.zoom).max(1.2))),
                        border_color: accent,
                        border_style: BorderStyle::Solid,
                    });
                }
            }
            continue;
        }
        let r = view.rect(sm.box_rect[0], sm.box_rect[1], sm.box_rect[2], sm.box_rect[3]);
        if r.intersects(&bounds) {
            window.paint_quad(PaintQuad {
                bounds: r,
                corner_radii: Corners::all(px(6. * view.zoom)),
                background: design::alpha(accent, if dark() { 0.18 } else { 0.10 }).into(),
                border_widths: Edges::all(px((1.2 * view.zoom).max(1.))),
                border_color: design::alpha(accent, 0.55),
                border_style: BorderStyle::Solid,
            });
            let font_sz = px((12. * view.zoom).max(7.));
            let cctx = ClozePaintCtx {
                owner_id: &sm.node_id,
                zoom: view.zoom,
                fade,
                pill_col: accent,
                is_hovered: state.hover == Some(sm.node_id.as_str()),
                cloze_mode: state.cloze_mode,
                revealed: state.cloze_revealed,
                cursor: state.cloze_cursor,
                weak: state.cloze_weak,
                hits: state.cloze_hits,
            };
            paint_centered_rich_line(&sm.label, r, font_sz, FontWeight::MEDIUM, design::alpha(design::color::foreground(), fade), sm.cloze_base, cctx, window, cx);
        }
    }

    // 3b. Paint callout speech bubbles above annotated nodes
    for co in &layout.callouts {
        if state.visible_set.is_some_and(|vis| !vis.contains(&co.node_id)) { continue; }
        let r = view.rect(co.x, co.y, co.w, co.h);
        if !r.intersects(&bounds) { continue; }
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&co.node_id));
        let fade = if dimmed { 0.22 } else { 1.0 };
        let accent = design::alpha(branch_color(state.theme, co.branch_index), fade);
        let bubble_bg: Hsla = design::alpha(rgb(if dark() { 0x2d2618 } else { 0xfffbeb }).into(), fade);
        // Little connector stem from bubble bottom to node top
        let mut pb = PathBuilder::stroke(px((1.3 * view.zoom).max(1.)));
        pb.move_to(view.to_screen([co.anchor[0], co.y + co.h]));
        pb.line_to(view.to_screen(co.anchor));
        if let Ok(path) = pb.build() {
            window.paint_path(path, design::alpha(accent, 0.75));
        }
        window.paint_quad(PaintQuad {
            bounds: r,
            corner_radii: Corners::all(px(8. * view.zoom)),
            background: bubble_bg.into(),
            border_widths: Edges::all(px((1.2 * view.zoom).max(1.))),
            border_color: design::alpha(accent, 0.65),
            border_style: BorderStyle::Solid,
        });
        let font_sz = px((11.5 * view.zoom).clamp(7., 15.));
        if f32::from(font_sz) >= 6.5 {
            let fg = design::alpha(design::color::foreground(), fade);
            let cctx = ClozePaintCtx {
                owner_id: &co.node_id,
                zoom: view.zoom,
                fade,
                pill_col: accent,
                is_hovered: state.hover == Some(co.node_id.as_str()),
                cloze_mode: state.cloze_mode,
                revealed: state.cloze_revealed,
                cursor: state.cloze_cursor,
                weak: state.cloze_weak,
                hits: state.cloze_hits,
            };
            paint_centered_rich_line(&co.text, r, font_sz, FontWeight::MEDIUM, fg, co.cloze_base, cctx, window, cx);
        }
    }

    // 4. Paint collapse/expand badges (spatially culled on large maps)
    let mut paint_one_badge = |n: &NodeBox| {
        if state.visible_set.is_some_and(|vis| !vis.contains(&n.id)) { return; }
        let Some([bx, by]) = n.badge_center() else { return };
        let show = n.collapsed || state.hover == Some(n.id.as_str()) || state.selected == n.id;
        if !show { return; }
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&n.id));
        let r = (BADGE_RADIUS * view.zoom).max(6.);
        let center = view.to_screen([bx, by]);
        let badge_rect = Bounds::new(point(center.x - px(r), center.y - px(r)), size(px(r * 2.), px(r * 2.)));
        if !badge_rect.intersects(&bounds) { return; }
        let alpha = if dimmed { 0.25 } else { 1.0 };
        let accent = if n.depth == 0 {
            design::alpha(n.color.as_deref().and_then(parse_hex_color).unwrap_or_else(design::color::primary), alpha)
        } else {
            design::alpha(branch_color(state.theme, n.branch_index), alpha)
        };
        let bg = if n.collapsed { accent } else { design::alpha(design::color::popover(), alpha) };
        let fg = if n.collapsed {
            if n.depth == 0 && n.color.is_none() { design::alpha(design::color::primary_foreground(), alpha) } else { design::alpha(rgb(0xffffff).into(), alpha) }
        } else {
            accent
        };
        window.paint_quad(PaintQuad {
            bounds: badge_rect,
            corner_radii: Corners::all(px(r)),
            background: bg.into(),
            border_widths: Edges::all(px(1.2 * view.zoom.clamp(0.7, 1.4))),
            border_color: accent,
            border_style: BorderStyle::Solid,
        });
        let label = if n.collapsed { n.hidden_count.to_string() } else { "−".to_string() };
        let font_sz = px((10. * view.zoom).clamp(7., 14.));
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::SEMIBOLD, ..Default::default() };
        let run = TextRun { len: label.len(), font, color: fg, background_color: None, underline: None, strikethrough: None };
        let shaped = cached_shape_line(window, &label, font_sz, &[run]);
        let tx = center.x - shaped.width * 0.5;
        let ty = center.y - font_sz * 0.62;
        let _ = shaped.paint(point(tx, ty), font_sz * 1.2, TextAlign::Left, None, window, cx);
    };
    if let Some(indices) = &vis_nodes {
        for &i in indices {
            paint_one_badge(&layout.nodes[i]);
        }
    } else {
        for n in &layout.nodes {
            paint_one_badge(n);
        }
    }

    // 5. Paint drag-reparent ghost card, insertion bar, and smooth Bezier preview
    // 4b. Paint cross-branch relationships & live linking curve ON TOP of nodes so they are never occluded
    let default_rel_color = selection_ring_color();
    for rel in state.relationships {
        if state.visible_set.is_some_and(|vis| !vis.contains(&rel.from) || !vis.contains(&rel.to)) { continue; }
        let Some((start, end, ctrl)) = layout.relationship_geometry(rel) else { continue };
        let dimmed = state.focus_set.is_some_and(|set| !set.contains(&rel.from) && !set.contains(&rel.to));
        let base_col = rel.color.as_deref().and_then(parse_hex_color).unwrap_or(default_rel_color);
        let col = design::alpha(base_col, if dimmed { 0.18 } else { 0.85 });
        let rel_key = MindMap::rel_cloze_key(&rel.id);
        let cctx = ClozePaintCtx {
            owner_id: &rel_key,
            zoom: view.zoom,
            fade: if dimmed { 0.22 } else { 1.0 },
            pill_col: base_col,
            is_hovered: false,
            cloze_mode: state.cloze_mode,
            revealed: state.cloze_revealed,
            cursor: state.cloze_cursor,
            weak: state.cloze_weak,
            hits: state.cloze_hits,
        };
        paint_relationship_curve(start, end, ctrl, rel.dashed, rel.bidirectional, rel.label.as_deref(), col, Some(cctx), view, window, cx);
    }

    if let Some((from_id, cursor)) = state.linking
        && let Some(a) = layout.node(from_id)
    {
        let (ax, ay, bx, by) = (a.cx(), a.cy(), cursor[0], cursor[1]);
        let dx = bx - ax;
        let dy = by - ay;
        let len = (dx * dx + dy * dy).sqrt().max(1.);
        let bend = (len * 0.18).clamp(24., 80.);
        let ctrl = [(ax + bx) * 0.5 - (dy / len) * bend, (ay + by) * 0.5 + (dx / len) * bend];
        paint_relationship_curve([ax, ay], cursor, ctrl, true, false, None, design::alpha(default_rel_color, 0.9), None, view, window, cx);
    }

    if let Some(drag) = state.drag
        && let Some(src) = layout.node(&drag.dragged_id)
    {
        let ghost_x = drag.cursor_scene[0] - src.w * 0.5;
        let ghost_y = drag.cursor_scene[1] - src.h * 0.5;
        let ghost_rect = view.rect(ghost_x, ghost_y, src.w, src.h);
        let ring = selection_ring_color();
        if let Some(drop) = &drag.drop_target {
            // Compute the expected landing box (exact same size as the dragged node `src`) and its parent connector.
            let slot: Option<([f32; 4], Option<([f32; 2], [f32; 2], bool)>)> = match drop.position {
                DropPosition::Before | DropPosition::After => layout.node(&drop.target_id).map(|sib| {
                    let (bx, by) = if sib.vertical {
                        let h_gap = 20.;
                        let x = if drop.position == DropPosition::Before {
                            sib.x - h_gap - src.w
                        } else {
                            sib.right() + h_gap
                        };
                        (x, sib.y)
                    } else {
                        let v_gap = if sib.depth <= 1 { 22. } else { 12. };
                        let x = if sib.side == Side::Left { sib.right() - src.w } else { sib.x };
                        let y = if drop.position == DropPosition::Before {
                            sib.y - v_gap - src.h
                        } else {
                            sib.bottom() + v_gap
                        };
                        (x, y)
                    };
                    let conn = sib.parent_id.as_deref().and_then(|pid| layout.node(pid)).map(|par| {
                        if sib.vertical {
                            ([par.cx(), par.bottom()], [bx + src.w * 0.5, by], true)
                        } else if sib.side == Side::Left {
                            ([par.x, par.cy()], [bx + src.w, by + src.h * 0.5], false)
                        } else {
                            ([par.right(), par.cy()], [bx, by + src.h * 0.5], false)
                        }
                    });
                    ([bx, by, src.w, src.h], conn)
                }),
                DropPosition::Into => layout.node(&drop.target_id).map(|target| {
                    if target.vertical {
                        let v_gap = if target.depth == 0 { 56. } else { 44. };
                        let h_gap = 20.;
                        let mut first_y: Option<f32> = None;
                        let mut max_r: Option<f32> = None;
                        for ch in &layout.nodes {
                            if ch.parent_id.as_deref() == Some(target.id.as_str())
                                && ch.id != drag.dragged_id
                                && !drag.dragged_ids.contains(&ch.id)
                            {
                                first_y = Some(first_y.map_or(ch.y, |y| y.min(ch.y)));
                                max_r = Some(max_r.map_or(ch.right(), |r| r.max(ch.right())));
                            }
                        }
                        let (bx, by) = match (first_y, max_r) {
                            (Some(y), Some(r)) => (r + h_gap, y),
                            _ => (target.cx() - src.w * 0.5, target.bottom() + v_gap),
                        };
                        ([bx, by, src.w, src.h], Some(([target.cx(), target.bottom()], [bx + src.w * 0.5, by], true)))
                    } else {
                        let attach_left = match (target.depth == 0, drop.side) {
                            (true, Some(Side::Left)) => true,
                            (true, Some(Side::Right)) => false,
                            _ => target.side == Side::Left,
                        };
                        let want_side = if attach_left { Side::Left } else { Side::Right };
                        let h_gap = if target.depth == 0 { 64. } else { 44. };
                        let v_gap = if target.depth == 0 { 22. } else { 12. };
                        let mut edge_x: Option<f32> = None;
                        let mut max_b: Option<f32> = None;
                        for ch in &layout.nodes {
                            if ch.parent_id.as_deref() == Some(target.id.as_str())
                                && ch.id != drag.dragged_id
                                && !drag.dragged_ids.contains(&ch.id)
                                && ch.side == want_side
                            {
                                edge_x = Some(if attach_left {
                                    edge_x.map_or(ch.right(), |x| x.max(ch.right()))
                                } else {
                                    edge_x.map_or(ch.x, |x| x.min(ch.x))
                                });
                                max_b = Some(max_b.map_or(ch.bottom(), |b| b.max(ch.bottom())));
                            }
                        }
                        let (bx, by) = match (edge_x, max_b) {
                            (Some(ex), Some(b)) => (if attach_left { ex - src.w } else { ex }, b + v_gap),
                            _ => (
                                if attach_left { target.x - h_gap - src.w } else { target.right() + h_gap },
                                target.cy() - src.h * 0.5,
                            ),
                        };
                        let conn = if attach_left {
                            ([target.x, target.cy()], [bx + src.w, by + src.h * 0.5], false)
                        } else {
                            ([target.right(), target.cy()], [bx, by + src.h * 0.5], false)
                        };
                        ([bx, by, src.w, src.h], Some(conn))
                    }
                }),
            };
            if let Some(([bx, by, bw, bh], conn)) = slot {
                if let Some((p_anchor, slot_pt, vertical)) = conn {
                    let mut cb = PathBuilder::stroke(px((1.8 * view.zoom).max(1.2)));
                    cb.move_to(view.to_screen(p_anchor));
                    if vertical {
                        let mid_y = (p_anchor[1] + slot_pt[1]) * 0.5;
                        cb.cubic_bezier_to(
                            view.to_screen(slot_pt),
                            view.to_screen([p_anchor[0], mid_y]),
                            view.to_screen([slot_pt[0], mid_y]),
                        );
                    } else {
                        let mid_x = (p_anchor[0] + slot_pt[0]) * 0.5;
                        cb.cubic_bezier_to(
                            view.to_screen(slot_pt),
                            view.to_screen([mid_x, p_anchor[1]]),
                            view.to_screen([mid_x, slot_pt[1]]),
                        );
                    }
                    if let Ok(path) = cb.build() {
                        window.paint_path(path, design::alpha(ring, 0.55));
                    }
                }
                let slot_rect = view.rect(bx, by, bw, bh);
                let slot_rad = match src.shape {
                    NodeShape::Pill => slot_rect.size.height * 0.5,
                    NodeShape::Card => px(10. * view.zoom),
                    _ => px(node_metrics(src.depth).radius * view.zoom),
                };
                window.paint_quad(PaintQuad {
                    bounds: slot_rect,
                    corner_radii: Corners::all(slot_rad),
                    background: design::alpha(ring, if dark() { 0.14 } else { 0.08 }).into(),
                    border_widths: Edges::all(px((1.8 * view.zoom).max(1.25))),
                    border_color: design::alpha(ring, 0.90),
                    border_style: BorderStyle::Dashed,
                });
            }
        }
        let rad = px(node_metrics(src.depth).radius * view.zoom);
        let shadow_rect = Bounds::new(point(ghost_rect.origin.x, ghost_rect.origin.y + px(4. * view.zoom)), ghost_rect.size);
        window.paint_quad(PaintQuad {
            bounds: shadow_rect,
            corner_radii: Corners::all(rad),
            background: hsla(0., 0., 0., if dark() { 0.38 } else { 0.12 }).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        window.paint_quad(PaintQuad {
            bounds: ghost_rect,
            corner_radii: Corners::all(rad),
            background: design::alpha(design::color::popover(), 0.92).into(),
            border_widths: Edges::all(px((1.8 * view.zoom).max(1.2))),
            border_color: ring,
            border_style: BorderStyle::Solid,
        });
        let met = node_metrics(src.depth);
        let font_sz = px(met.font_size * view.zoom);
        if f32::from(font_sz) >= 1.5 {
            let line_h = px((met.font_size * LINE_HEIGHT_RATIO).ceil() * view.zoom);
            let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: if src.bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }, ..Default::default() };
            let clean = strip_inline_formatting(&src.text);
            let label = if clean.is_empty() { "主题" } else { clean.as_str() };
            let first_line = label.lines().next().unwrap_or(label);
            let run = TextRun { len: first_line.len(), font, color: design::alpha(design::color::foreground(), 0.9), background_color: None, underline: None, strikethrough: None };
            let shaped = cached_shape_line(window, first_line, font_sz, &[run]);
            let _ = shaped.paint(
                point(ghost_rect.origin.x + px(met.pad_x * view.zoom), ghost_rect.origin.y + (ghost_rect.size.height - line_h) * 0.5),
                line_h, TextAlign::Left, None, window, cx,
            );
        }
        let batch_n = drag.dragged_ids.len();
        if batch_n > 1 {
            let badge_txt = format!("{batch_n}");
            let bh = px((18. * view.zoom).clamp(15., 22.));
            let bw = px(((10. + badge_txt.len() as f32 * 6.5) * view.zoom).max(f32::from(bh)));
            let bx = ghost_rect.origin.x + ghost_rect.size.width - bw * 0.65;
            let by = ghost_rect.origin.y - bh * 0.4;
            window.paint_quad(PaintQuad {
                bounds: Bounds::new(point(bx, by), size(bw, bh)),
                corner_radii: Corners::all(bh * 0.5),
                background: ring.into(),
                border_widths: Edges::all(px(1.2)),
                border_color: design::color::popover(),
                border_style: BorderStyle::Solid,
            });
            let bfs = px((10.5 * view.zoom).clamp(9., 12.));
            let bfont = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::SEMIBOLD, ..Default::default() };
            let brun = TextRun { len: badge_txt.len(), font: bfont, color: white(), background_color: None, underline: None, strikethrough: None };
            let bshaped = cached_shape_line(window, &badge_txt, bfs, &[brun]);
            let _ = bshaped.paint(point(bx + (bw - bshaped.width) * 0.5, by + (bh - bfs * 1.2) * 0.5), bfs * 1.2, TextAlign::Left, None, window, cx);
        }
    }

    // 6. Paint marquee box-selection rectangle
    if let Some([x1, y1, x2, y2]) = state.marquee {
        let (lx, rx) = (x1.min(x2), x1.max(x2));
        let (ty, by) = (y1.min(y2), y1.max(y2));
        let mrect = view.rect(lx, ty, (rx - lx).max(1.), (by - ty).max(1.));
        let ring = selection_ring_color();
        window.paint_quad(PaintQuad {
            bounds: mrect,
            corner_radii: Corners::all(px(4.)),
            background: design::alpha(ring, 0.12).into(),
            border_widths: Edges::all(px(1.2)),
            border_color: design::alpha(ring, 0.85),
            border_style: BorderStyle::Solid,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_node(
    n: &NodeBox,
    theme: ThemeKind,
    rect: Bounds<Pixels>,
    zoom: f32,
    is_selected: bool,
    is_hovered: bool,
    is_editing: bool,
    is_editing_body: bool,
    editing_cell: Option<(usize, usize)>,
    table_sel: Option<(usize, usize, usize, usize)>,
    is_search_hit: bool,
    is_drop_target: bool,
    is_spotlight: bool,
    dimmed: bool,
    cloze_mode: bool,
    cloze_revealed: Option<&HashSet<(NodeId, usize)>>,
    cloze_cursor: Option<&(NodeId, usize)>,
    cloze_weak: Option<&HashSet<(NodeId, usize)>>,
    cloze_hits: Option<&ClozeHitMap>,
    tag_hits: Option<&TagHitMap>,
    card_todo_hits: Option<&CardTodoHitMap>,
    card_line_hits: Option<&CardLineHitMap>,
    images: Option<&ImageCache>,
    active_attachment_id: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    let met = node_metrics(n.depth);
    let is_card = n.is_card();
    let radius = match n.shape {
        NodeShape::Pill => rect.size.height * 0.5,
        NodeShape::Rounded => px(met.radius * zoom),
        NodeShape::Underline => px(4. * zoom),
        NodeShape::Card => px(10. * zoom),
    };
    let custom = n.color.as_deref().and_then(parse_hex_color);
    let custom_fill = n.fill_color.as_deref().and_then(resolve_fill_color);
    let custom_text = n.text_color.as_deref().and_then(resolve_text_color);
    let accent = custom.unwrap_or_else(|| branch_color(theme, n.branch_index));
    let fade = if dimmed { 0.24 } else { 1.0 };

    let (default_bg, border_color, border_w, default_text_color) = match n.depth {
        0 => {
            let root_bg = custom.unwrap_or_else(design::color::primary);
            let root_fg = if custom_fill.is_some() {
                design::color::foreground()
            } else if custom.is_some() {
                rgb(0xffffff).into()
            } else {
                design::color::primary_foreground()
            };
            (
                root_bg,
                design::alpha(if is_drop_target || is_selected { selection_ring_color() } else { root_bg }, fade),
                if is_drop_target || is_selected { 2.5 } else { 1. },
                root_fg,
            )
        }
        1 => {
            let card_bg = custom.map(|c| blend_over(c, if dark() { 0.22 } else { 0.10 }, design::color::popover())).unwrap_or_else(design::color::popover);
            (
                card_bg,
                design::alpha(
                    if is_drop_target || is_selected { selection_ring_color() }
                    else if is_search_hit { search_ring_color() }
                    else if is_hovered || custom.is_some() { accent }
                    else { design::alpha(accent, 0.45) },
                    fade,
                ),
                if is_drop_target || is_selected || is_search_hit { 2.0 } else { 1.4 },
                design::color::foreground(),
            )
        }
        _ => {
            let card_bg = custom.map(|c| blend_over(c, if dark() { 0.20 } else { 0.10 }, design::color::popover())).unwrap_or_else(design::color::popover);
            (
                card_bg,
                design::alpha(
                    if is_drop_target || is_selected { selection_ring_color() }
                    else if is_search_hit { search_ring_color() }
                    else if custom.is_some() { design::alpha(accent, 0.7) }
                    else if is_hovered { design::color::ring() }
                    else { design::color::border() },
                    fade,
                ),
                if is_drop_target || is_selected || is_search_hit { 2.0 } else { 1.0 },
                design::color::foreground(),
            )
        }
    };
    let bg = design::alpha(custom_fill.unwrap_or(default_bg), fade);
    let text_color = design::alpha(custom_text.unwrap_or(default_text_color), fade);

    let underline_mode = n.shape == NodeShape::Underline && n.depth > 0;

    if !underline_mode && (n.depth <= 1 || is_card) && zoom >= 0.35 && !dimmed {
        let shadow_color = if dark() { hsla(0., 0., 0., 0.34) } else { hsla(0., 0., 0., if is_card { 0.08 } else { 0.06 }) };
        let shadow_rect = Bounds::new(point(rect.origin.x, rect.origin.y + px((if is_card { 3. } else { 2. }) * zoom)), rect.size);
        window.paint_quad(PaintQuad {
            bounds: shadow_rect,
            corner_radii: Corners::all(radius),
            background: shadow_color.into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
    }

    let halo_col = if is_drop_target {
        Some(design::alpha(selection_ring_color(), 0.28))
    } else if is_spotlight {
        Some(design::alpha(accent, if dark() { 0.34 } else { 0.24 }))
    } else if is_selected {
        Some(design::alpha(selection_ring_color(), 0.16))
    } else if is_search_hit {
        Some(design::alpha(search_ring_color(), 0.20))
    } else {
        None
    };
    if let Some(hc) = halo_col {
        let halo = px((if is_spotlight { 6. } else { 3. }) * zoom.clamp(0.7, 1.4));
        let halo_rect = Bounds::new(
            point(rect.origin.x - halo, rect.origin.y - halo),
            size(rect.size.width + halo * 2., rect.size.height + halo * 2.),
        );
        window.paint_quad(PaintQuad {
            bounds: halo_rect,
            corner_radii: Corners::all(radius + halo * 0.6),
            background: hc.into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
    }

    if is_card {
        // Two-tone MarginNote-style knowledge card: white body shell + tinted header band + chevron toggle
        let card_body_bg = design::alpha(design::color::popover(), fade);
        let default_hdr_bg: Hsla = if n.depth == 0 {
            custom.unwrap_or_else(design::color::primary)
        } else if let Some(cf) = custom_fill {
            cf
        } else if let Some(c) = custom {
            design::alpha(c, if dark() { 0.28 } else { 0.14 })
        } else if dark() {
            rgb(0x2c2c30).into()
        } else {
            rgb(0xe6e6ea).into()
        };
        let hdr_bg = design::alpha(default_hdr_bg, fade);
        let card_border = if is_spotlight {
            accent
        } else if is_drop_target || is_selected {
            selection_ring_color()
        } else if is_search_hit {
            search_ring_color()
        } else if let Some(c) = custom {
            design::alpha(c, 0.7 * fade)
        } else if is_hovered {
            design::alpha(design::color::ring(), fade)
        } else if dark() {
            design::alpha(design::color::border(), fade)
        } else {
            design::alpha(rgb(0xd4d4d8).into(), fade)
        };
        let card_bw: f32 = if is_spotlight { 2.4 } else if is_drop_target || is_selected || is_search_hit { 2.0 } else { 1.1 };

        // Base white body fill
        window.paint_quad(PaintQuad {
            bounds: rect,
            corner_radii: Corners::all(radius),
            background: card_body_bg.into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });

        // Tinted header band
        if let Some([_hx, _hy, _hw, hh]) = n.card_header_rect() {
            let hdr_h_px = px(hh * zoom);
            let hdr_rect = Bounds::new(rect.origin, size(rect.size.width, hdr_h_px.min(rect.size.height)));
            let hdr_radii = if n.card_collapsed {
                Corners::all(radius)
            } else {
                Corners { top_left: radius, top_right: radius, bottom_right: px(0.), bottom_left: px(0.) }
            };
            window.paint_quad(PaintQuad {
                bounds: hdr_rect,
                corner_radii: hdr_radii,
                background: hdr_bg.into(),
                border_widths: Edges {
                    top: px(0.),
                    right: px(0.),
                    bottom: if n.card_collapsed { px(0.) } else { px((1. * zoom).max(1.)) },
                    left: px(0.),
                },
                border_color: design::alpha(if dark() { design::color::border() } else { rgb(0xd8d8dc).into() }, fade),
                border_style: BorderStyle::Solid,
            });
        }

        // Crisp outer card border on top of header + body
        window.paint_quad(PaintQuad {
            bounds: rect,
            corner_radii: Corners::all(radius),
            background: transparent_black().into(),
            border_widths: Edges::all(px((card_bw * zoom).max(1.))),
            border_color: card_border,
            border_style: BorderStyle::Solid,
        });

        // Top-right Markdown rich-editor drawer button (pen-in-box glyph, shown on hover/select or always subtle)
        if let Some([ex, ey, ew, eh]) = n.card_edit_rect() {
            let cx_e = rect.origin.x + px((ex - n.x + ew * 0.5) * zoom);
            let cy_e = rect.origin.y + px((ey - n.y + eh * 0.5) * zoom);
            let r_e = 4.2 * zoom;
            let pen_col = if n.depth == 0 {
                design::alpha(text_color, (if is_hovered || is_selected { 0.90 } else { 0.45 }) * fade)
            } else {
                design::alpha(design::color::muted_foreground(), (if is_hovered || is_selected { 0.92 } else { 0.45 }) * fade)
            };
            let mut pb = PathBuilder::stroke(px((1.3 * zoom).max(1.0)));
            // Minimalist diagonal pen stroke + baseline
            pb.move_to(point(cx_e - px(r_e * 0.75), cy_e + px(r_e * 0.75)));
            pb.line_to(point(cx_e + px(r_e * 0.75), cy_e - px(r_e * 0.75)));
            pb.move_to(point(cx_e - px(r_e * 0.85), cy_e + px(r_e * 0.95)));
            pb.line_to(point(cx_e + px(r_e * 0.85), cy_e + px(r_e * 0.95)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, pen_col);
            }
        }

        // Top-right `>` (folded) / `⌄` (expanded) fold toggle chevron
        if let Some([tx, ty, tw, th]) = n.card_toggle_rect() {
            let cx_t = rect.origin.x + px((tx - n.x + tw * 0.5) * zoom);
            let cy_t = rect.origin.y + px((ty - n.y + th * 0.5) * zoom);
            let r_c = 3.6 * zoom;
            let chev_col = if n.depth == 0 {
                design::alpha(text_color, 0.78 * fade)
            } else {
                design::alpha(design::color::muted_foreground(), (if is_hovered { 0.95 } else { 0.72 }) * fade)
            };
            let mut pb = PathBuilder::stroke(px((1.5 * zoom).max(1.0)));
            if n.card_collapsed {
                pb.move_to(point(cx_t - px(r_c * 0.5), cy_t - px(r_c)));
                pb.line_to(point(cx_t + px(r_c * 0.7), cy_t));
                pb.line_to(point(cx_t - px(r_c * 0.5), cy_t + px(r_c)));
            } else {
                pb.move_to(point(cx_t - px(r_c), cy_t - px(r_c * 0.45)));
                pb.line_to(point(cx_t, cy_t + px(r_c * 0.65)));
                pb.line_to(point(cx_t + px(r_c), cy_t - px(r_c * 0.45)));
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, chev_col);
            }
        }
    } else if underline_mode {
        if is_hovered || is_selected {
            window.paint_quad(PaintQuad {
                bounds: rect,
                corner_radii: Corners::all(radius),
                background: design::alpha(accent, (if dark() { 0.12 } else { 0.06 }) * fade).into(),
                border_widths: Edges::default(),
                border_color: transparent_black(),
                border_style: BorderStyle::Solid,
            });
        }
        let bar_h = px((2.2 * zoom).max(1.5));
        let bar_rect = Bounds::new(
            point(rect.origin.x, rect.origin.y + rect.size.height - bar_h),
            size(rect.size.width.max(px(4.)), bar_h),
        );
        let bar_col = if is_selected || is_drop_target { selection_ring_color() } else { accent };
        window.paint_quad(PaintQuad {
            bounds: bar_rect,
            corner_radii: Corners::all(bar_h * 0.5),
            background: design::alpha(bar_col, fade).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
    } else {
        let final_border = if is_spotlight { accent } else { border_color };
        let final_bw: f32 = if is_spotlight { f32::max(border_w, 2.4) } else { border_w };
        window.paint_quad(PaintQuad {
            bounds: rect,
            corner_radii: Corners::all(radius),
            background: bg.into(),
            border_widths: Edges::all(px((final_bw * zoom).max(1.))),
            border_color: final_border,
            border_style: BorderStyle::Solid,
        });
    }

    // Embedded image above text
    if let Some([ix, iy, iw, ih]) = n.image_rect()
        && let Some(im) = &n.image
        && let Some(render_img) = cached_image(images, &im.data_url)
    {
        let img_bounds = Bounds::new(
            point(rect.origin.x + px((ix - n.x) * zoom), rect.origin.y + px((iy - n.y) * zoom)),
            size(px(iw * zoom), px(ih * zoom)),
        );
        let r = px(5. * zoom);
        let _ = window.with_element_opacity(Some(fade), |window| {
            window.paint_image(img_bounds, img_bounds, Corners::all(r), render_img, 0, false)
        });
    }

    let line_h_scene = (n.font_size * LINE_HEIGHT_RATIO).ceil();
    let row_top_offset = n.text_top() - n.y;

    // Optional task checkbox (aligned with first line of text)
    if let Some([cx_s, cy_s, cw_s, ch_s]) = n.checkbox_rect() {
        let cb_rect = Bounds::new(
            point(rect.origin.x + px((cx_s - n.x) * zoom), rect.origin.y + px((cy_s - n.y) * zoom)),
            size(px(cw_s * zoom), px(ch_s * zoom)),
        );
        let done = n.todo == Some(true);
        let cb_accent = if n.depth == 0 { design::alpha(text_color, fade) } else { design::alpha(accent, fade) };
        let cb_bg = if done { cb_accent } else { transparent_black() };
        window.paint_quad(PaintQuad {
            bounds: cb_rect,
            corner_radii: Corners::all(px(3.5 * zoom)),
            background: cb_bg.into(),
            border_widths: Edges::all(px((1.4 * zoom).max(1.))),
            border_color: cb_accent,
            border_style: BorderStyle::Solid,
        });
        if done {
            let mut pb = PathBuilder::stroke(px((1.7 * zoom).max(1.1)));
            pb.move_to(point(cb_rect.origin.x + px(3.2 * zoom), cb_rect.origin.y + px(7.2 * zoom)));
            pb.line_to(point(cb_rect.origin.x + px(5.8 * zoom), cb_rect.origin.y + px(9.8 * zoom)));
            pb.line_to(point(cb_rect.origin.x + px(10.8 * zoom), cb_rect.origin.y + px(4.4 * zoom)));
            if let Ok(path) = pb.build() {
                let tick_col = if n.depth == 0 { design::alpha(bg, fade) } else { design::alpha(rgb(0xffffff).into(), fade) };
                window.paint_path(path, tick_col);
            }
        }
    }

    // Optional priority badge (1/2/3 colored circle)
    if let Some(p) = n.priority {
        let pr = (7.5 * zoom).max(5.);
        let cx_p = rect.origin.x + px((n.priority_x() - n.x + 8.) * zoom);
        let cy_p = rect.origin.y + px((row_top_offset + line_h_scene * 0.5) * zoom);
        let p_rect = Bounds::new(point(cx_p - px(pr), cy_p - px(pr)), size(px(pr * 2.), px(pr * 2.)));
        window.paint_quad(PaintQuad {
            bounds: p_rect,
            corner_radii: Corners::all(px(pr)),
            background: design::alpha(priority_color(p), fade).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        let font_sz = px((10. * zoom).clamp(6.5, 14.));
        let txt = p.to_string();
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::BOLD, ..Default::default() };
        let run = TextRun { len: txt.len(), font, color: design::alpha(rgb(0xffffff).into(), fade), background_color: None, underline: None, strikethrough: None };
        let shaped = cached_shape_line(window, &txt, font_sz, &[run]);
        let _ = shaped.paint(point(cx_p - shaped.width * 0.5, cy_p - font_sz * 0.62), font_sz * 1.2, TextAlign::Left, None, window, cx);
    }

    // Optional automatic node number (always visible as structural recall cue)
    if let Some(num) = &n.number {
        let font_sz = px(n.font_size * zoom);
        if f32::from(font_sz) >= 1.5 {
            let line_h = px(line_h_scene * zoom);
            let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::SEMIBOLD, ..Default::default() };
            let num_col = if n.depth == 0 { design::alpha(text_color, 0.85 * fade) } else { design::alpha(accent, fade) };
            let run = TextRun { len: num.len(), font, color: num_col, background_color: None, underline: None, strikethrough: None };
            let shaped = cached_shape_line(window, num, font_sz, &[run]);
            let nx = rect.origin.x + px((n.number_x() - n.x) * zoom);
            let ny = rect.origin.y + px(row_top_offset * zoom);
            let _ = shaped.paint(point(nx, ny), line_h, TextAlign::Left, None, window, cx);
        }
    }

    // Optional leading emoji/icon marker (aligned with first line of text)
    if let Some(ic) = &n.icon {
        let font_sz = px(n.font_size * zoom);
        if f32::from(font_sz) >= 1.5 {
            let line_h = px(line_h_scene * zoom);
            let font = Font { family: crate::theme::DOC_UI_FONT.into(), ..Default::default() };
            let run = TextRun { len: ic.len(), font, color: design::alpha(text_color, fade), background_color: None, underline: None, strikethrough: None };
            let shaped = cached_shape_line(window, ic, font_sz, &[run]);
            let ix = rect.origin.x + px((n.icon_x() - n.x) * zoom);
            let iy = rect.origin.y + px(row_top_offset * zoom);
            let _ = shaped.paint(point(ix, iy), line_h, TextAlign::Left, None, window, cx);
        }
    }

    // Optional compact image badge when global image display is set to Hidden
    if let Some([ix, iy, iw, ih]) = n.image_badge_rect() && !is_editing {
        let ir = Bounds::new(
            point(rect.origin.x + px((ix - n.x) * zoom), rect.origin.y + px((iy - n.y) * zoom)),
            size(px(iw * zoom), px(ih * zoom)),
        );
        let i_fg = if n.depth == 0 { design::alpha(text_color, fade) } else { design::alpha(accent, fade) };
        let i_bg = if n.depth == 0 { design::alpha(text_color, 0.18 * fade) } else { design::alpha(accent, (if dark() { 0.24 } else { 0.14 }) * fade) };
        window.paint_quad(PaintQuad {
            bounds: ir,
            corner_radii: Corners::all(px(4. * zoom)),
            background: i_bg.into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        let font_sz = px((10. * zoom).clamp(6.5, 14.));
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::BOLD, ..Default::default() };
        let glyph = "▣";
        let run = TextRun { len: glyph.len(), font, color: i_fg, background_color: None, underline: None, strikethrough: None };
        let shaped = cached_shape_line(window, glyph, font_sz, &[run]);
        let _ = shaped.paint(
            point(ir.origin.x + (ir.size.width - shaped.width) * 0.5, ir.origin.y + (ir.size.height - font_sz * 1.2) * 0.5),
            font_sz * 1.2, TextAlign::Left, None, window, cx,
        );
    }

    // Optional hyperlink badge on right side
    if let Some([lx, ly, lw, lh]) = n.link_rect() && !is_editing {
        let lr = Bounds::new(
            point(rect.origin.x + px((lx - n.x) * zoom), rect.origin.y + px((ly - n.y) * zoom)),
            size(px(lw * zoom), px(lh * zoom)),
        );
        let l_fg = if n.depth == 0 { design::alpha(text_color, fade) } else { design::alpha(accent, fade) };
        let l_bg = if n.depth == 0 { design::alpha(text_color, 0.18 * fade) } else { design::alpha(accent, (if dark() { 0.24 } else { 0.14 }) * fade) };
        window.paint_quad(PaintQuad {
            bounds: lr,
            corner_radii: Corners::all(lr.size.height * 0.5),
            background: l_bg.into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        let font_sz = px((10. * zoom).clamp(6.5, 14.));
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::BOLD, ..Default::default() };
        let arrow = if n.link.as_deref().is_some_and(|u| u.starts_with("#node:")) { "↪" } else { "↗" };
        let run = TextRun { len: arrow.len(), font, color: l_fg, background_color: None, underline: None, strikethrough: None };
        let shaped = cached_shape_line(window, arrow, font_sz, &[run]);
        let _ = shaped.paint(
            point(lr.origin.x + (lr.size.width - shaped.width) * 0.5, lr.origin.y + (lr.size.height - font_sz * 1.2) * 0.5),
            font_sz * 1.2, TextAlign::Left, None, window, cx,
        );
    }

    // Optional child todo progress rollup pill (e.g. `2/4`)
    if let Some((done, total)) = n.todo_progress && !is_editing && zoom >= 0.4 {
        let right_note = if n.has_note && n.note_preview.is_none() { NOTE_INDICATOR_W } else { 0. };
        let pw = (PROGRESS_W - 4.) * zoom;
        let ph = 16. * zoom;
        let px_left = rect.origin.x + rect.size.width - px((met.pad_x + right_note) * zoom) - px(pw);
        let py_top = rect.origin.y + px((row_top_offset + (line_h_scene - 16.) * 0.5) * zoom);
        let all_done = done == total;
        let p_col: Hsla = if all_done {
            rgb(if dark() { 0x34d399 } else { 0x059669 }).into()
        } else if n.depth == 0 {
            text_color
        } else {
            accent
        };
        let pill = Bounds::new(point(px_left, py_top), size(px(pw), px(ph)));
        window.paint_quad(PaintQuad {
            bounds: pill,
            corner_radii: Corners::all(px(ph * 0.5)),
            background: design::alpha(p_col, (if dark() { 0.22 } else { 0.13 }) * fade).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
        let label = format!("{done}/{total}");
        let font_sz = px((9.5 * zoom).clamp(6.5, 13.));
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::SEMIBOLD, ..Default::default() };
        let run = TextRun { len: label.len(), font, color: design::alpha(p_col, fade), background_color: None, underline: None, strikethrough: None };
        let shaped = cached_shape_line(window, &label, font_sz, &[run]);
        let _ = shaped.paint(
            point(pill.origin.x + (pill.size.width - shaped.width) * 0.5, pill.origin.y + (pill.size.height - font_sz * 1.25) * 0.5),
            font_sz * 1.25, TextAlign::Left, None, window, cx,
        );
    }

    // Optional note indicator dot on right side (hidden when note is shown inline or inside Card body)
    if !is_card && n.has_note && n.note_preview.is_none() && !is_editing {
        let dot_s = (6. * zoom).max(4.);
        let dot_rect = Bounds::new(
            point(rect.origin.x + rect.size.width - px(met.pad_x * 0.65 * zoom + dot_s), rect.origin.y + px((row_top_offset + line_h_scene * 0.5) * zoom - dot_s * 0.5)),
            size(px(dot_s), px(dot_s)),
        );
        window.paint_quad(PaintQuad {
            bounds: dot_rect,
            corner_radii: Corners::all(px(dot_s * 0.5)),
            background: design::alpha(accent, fade * 0.8).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
    }

    if !is_editing {
        let font_sz = px(n.font_size * zoom);
        if f32::from(font_sz) >= 1.5 {
            let line_h = px(line_h_scene * zoom);
            let done = n.todo == Some(true);
            let parsed = parse_inline_rich(&n.text);
            let is_placeholder = parsed.plain.is_empty();
            let (label, base_color) = if is_placeholder {
                (if is_card { "卡片标题" } else { "主题" }.to_string(), design::alpha(text_color, 0.45))
            } else if done {
                (parsed.plain.clone(), design::alpha(text_color, 0.52))
            } else {
                (parsed.plain.clone(), text_color)
            };

            let text_left = rect.origin.x + px((n.text_x() - n.x) * zoom);
            let max_w = px((n.text_max_w() + 0.5) * zoom).max(px(8.));
            let cloze_col: Hsla = if n.depth == 0 && !dark() {
                rgb(0x818cf8).into()
            } else {
                cloze_line_color()
            };
            let revealed_fg: Hsla = design::alpha(cloze_col, fade);
            let tag_pill_fg = if n.depth == 0 { design::alpha(text_color, fade) } else { design::alpha(accent, fade) };
            let tag_pill_bg = if n.depth == 0 { design::alpha(text_color, 0.16 * fade) } else { design::alpha(accent, (if dark() { 0.24 } else { 0.12 }) * fade) };

            struct LocalRichSpan {
                start: usize,
                end: usize,
                style: fdl_core::mindmap::InlineStyle,
                tag: Option<String>,
            }
            struct ShapedPara {
                line: Rc<WrappedLine>,
                rich_spans: Vec<LocalRichSpan>,
                cloze_spans: Vec<(usize, usize, usize)>,
            }
            let mut paras: Vec<ShapedPara> = vec![];
            let mut byte_off = 0usize;
            for raw in label.split('\n') {
                let para_start = byte_off;
                let para_end = para_start + raw.len();
                byte_off = para_end + 1;
                let s = if raw.is_empty() { " " } else { raw };

                let mut local_clozes: Vec<(usize, usize, usize)> = vec![];
                if !is_placeholder {
                    for sp in &parsed.clozes {
                        let cs = sp.start.max(para_start);
                        let ce = sp.end.min(para_end);
                        if cs < ce {
                            local_clozes.push((sp.index, cs - para_start, ce - para_start));
                        }
                    }
                }

                let mut local_rich: Vec<LocalRichSpan> = vec![];
                let mut runs: Vec<TextRun> = vec![];
                if is_placeholder || raw.is_empty() || parsed.spans.is_empty() {
                    let font = Font {
                        family: crate::theme::DOC_UI_FONT.into(),
                        weight: if n.bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL },
                        style: if n.italic { FontStyle::Italic } else { FontStyle::Normal },
                        ..Default::default()
                    };
                    let strike = (done || n.strikethrough).then(|| StrikethroughStyle { thickness: px((1.1 * zoom).max(1.)), color: Some(base_color) });
                    runs.push(TextRun { len: s.len(), font, color: base_color, background_color: None, underline: None, strikethrough: strike });
                } else {
                    let mut pos = 0usize;
                    for sp in &parsed.spans {
                        let cs = sp.start.max(para_start);
                        let ce = sp.end.min(para_end);
                        if cs >= ce { continue; }
                        let ls = cs - para_start;
                        let le = ce - para_start;
                        if ls > pos {
                            let font = Font {
                                family: crate::theme::DOC_UI_FONT.into(),
                                weight: if n.bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL },
                                style: if n.italic { FontStyle::Italic } else { FontStyle::Normal },
                                ..Default::default()
                            };
                            let strike = (done || n.strikethrough).then(|| StrikethroughStyle { thickness: px((1.1 * zoom).max(1.)), color: Some(base_color) });
                            runs.push(TextRun { len: ls - pos, font, color: base_color, background_color: None, underline: None, strikethrough: strike });
                        }
                        let hidden_cloze = cloze_mode && sp.style.cloze_index.is_some_and(|ci| !cloze_revealed.is_some_and(|set| set.contains(&(n.id.clone(), ci))));
                        let revealed_cloze = cloze_mode && sp.style.cloze_index.is_some_and(|ci| cloze_revealed.is_some_and(|set| set.contains(&(n.id.clone(), ci))));
                        let run_color = if hidden_cloze {
                            transparent_black()
                        } else if revealed_cloze {
                            revealed_fg
                        } else if let Some(col) = sp.style.color {
                            let c: Hsla = rgb(col.hex(dark())).into();
                            design::alpha(c, if done { 0.52 * fade } else { fade })
                        } else if sp.style.is_tag {
                            design::alpha(tag_pill_fg, if done { 0.60 } else { 1.0 })
                        } else {
                            base_color
                        };
                        let weight = if sp.style.bold {
                            FontWeight::BOLD
                        } else if n.bold || sp.style.is_tag {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        };
                        let font = Font {
                            family: crate::theme::DOC_UI_FONT.into(),
                            weight,
                            style: if n.italic || sp.style.italic { FontStyle::Italic } else { FontStyle::Normal },
                            ..Default::default()
                        };
                        let underline = (sp.style.underline && !hidden_cloze).then(|| UnderlineStyle {
                            thickness: px((1.1 * zoom).max(1.)),
                            color: Some(run_color),
                            wavy: false,
                        });
                        let strike = ((done || n.strikethrough || sp.style.strikethrough) && !hidden_cloze)
                            .then(|| StrikethroughStyle { thickness: px((1.1 * zoom).max(1.)), color: Some(run_color) });
                        runs.push(TextRun { len: le - ls, font, color: run_color, background_color: None, underline, strikethrough: strike });
                        if sp.style.highlight.is_some() || sp.style.is_tag {
                            local_rich.push(LocalRichSpan { start: ls, end: le, style: sp.style, tag: sp.tag.clone() });
                        }
                        pos = le;
                    }
                    if pos < s.len() {
                        let font = Font {
                            family: crate::theme::DOC_UI_FONT.into(),
                            weight: if n.bold { FontWeight::SEMIBOLD } else { FontWeight::NORMAL },
                            style: if n.italic { FontStyle::Italic } else { FontStyle::Normal },
                            ..Default::default()
                        };
                        let strike = (done || n.strikethrough).then(|| StrikethroughStyle { thickness: px((1.1 * zoom).max(1.)), color: Some(base_color) });
                        runs.push(TextRun { len: s.len() - pos, font, color: base_color, background_color: None, underline: None, strikethrough: strike });
                    }
                }

                if let Some(wl) = cached_shape_text(window, s, font_sz, &runs, max_w) {
                    paras.push(ShapedPara { line: wl, rich_spans: local_rich, cloze_spans: local_clozes });
                }
            }

            let total_rows: usize = paras.iter().map(|p| 1 + p.line.wrap_boundaries.len()).sum();
            let total_h = line_h * (total_rows as f32);
            let text_top_px = px(row_top_offset * zoom);
            let mut cur_y = if is_card {
                let hdr_h_px = px(n.card_header_h * zoom);
                let pad_bot_px = px((row_top_offset) * zoom);
                let avail_h = (hdr_h_px - text_top_px - pad_bot_px).max(px(0.));
                rect.origin.y + text_top_px + ((avail_h - total_h) * 0.5).max(px(0.))
            } else {
                let attach_space = px(n.attach_space() * zoom);
                let tags_space = if n.tags.is_empty() { px(0.) } else { px((TAG_ROW_H + TAG_ROW_GAP) * zoom) };
                let note_space = if n.note_preview.is_some() && n.note_h > 0. { px((n.note_h + NOTE_GAP) * zoom) } else { px(0.) };
                let table_space = n.table.as_ref().map_or(px(0.), |t| px((t.h + TABLE_GAP) * zoom));
                let pad_bot_px = px(met.pad_y * zoom);
                let avail_h = (rect.size.height - text_top_px - pad_bot_px - attach_space - tags_space - note_space - table_space).max(px(0.));
                rect.origin.y + text_top_px + ((avail_h - total_h) * 0.5).max(px(0.))
            };

            for para in &paras {
                let rows = 1 + para.line.wrap_boundaries.len();
                let mut row_starts: Vec<usize> = Vec::with_capacity(rows + 1);
                row_starts.push(0);
                for wb in &para.line.wrap_boundaries {
                    let run = &para.line.unwrapped_layout.runs[wb.run_ix];
                    row_starts.push(run.glyphs[wb.glyph_ix].index);
                }
                row_starts.push(para.line.len());

                let span_rects = |ls: usize, le: usize| -> Vec<Bounds<Pixels>> {
                    let mut out = vec![];
                    for r_idx in 0..rows {
                        let (rs, re) = (row_starts[r_idx], row_starts[r_idx + 1]);
                        let cs = ls.max(rs);
                        let ce = le.min(re);
                        if cs < ce {
                            let rx0 = para.line.unwrapped_layout.x_for_index(rs);
                            let x1 = para.line.unwrapped_layout.x_for_index(cs) - rx0;
                            let x2 = para.line.unwrapped_layout.x_for_index(ce) - rx0;
                            let pad_x = px(2. * zoom);
                            let pad_y = px(1. * zoom);
                            let bx = text_left + x1 - pad_x;
                            let by = cur_y + line_h * (r_idx as f32) + pad_y;
                            let bw = (x2 - x1 + pad_x * 2.).max(px(14. * zoom));
                            let bh = (line_h - pad_y * 2.).max(px(10. * zoom));
                            out.push(Bounds::new(point(bx, by), size(bw, bh)));
                        }
                    }
                    out
                };

                // 1a. Paint inline highlights (`==...==`) and clickable `#tag` capsules behind text
                for rs in &para.rich_spans {
                    let hidden_cloze = cloze_mode && rs.style.cloze_index.is_some_and(|ci| !cloze_revealed.is_some_and(|set| set.contains(&(n.id.clone(), ci))));
                    if hidden_cloze { continue; }
                    for sr in span_rects(rs.start, rs.end) {
                        if let Some(hc) = rs.style.highlight {
                            let (hex, a) = hc.canvas_bg(dark());
                            let hl_col: Hsla = design::alpha(rgb(hex).into(), a * fade);
                            window.paint_quad(PaintQuad {
                                bounds: sr,
                                corner_radii: Corners::all(px(3.5 * zoom)),
                                background: hl_col.into(),
                                border_widths: Edges::default(),
                                border_color: transparent_black(),
                                border_style: BorderStyle::Solid,
                            });
                        }
                        if rs.style.is_tag {
                            window.paint_quad(PaintQuad {
                                bounds: sr,
                                corner_radii: Corners::all(sr.size.height * 0.45),
                                background: tag_pill_bg.into(),
                                border_widths: Edges::default(),
                                border_color: transparent_black(),
                                border_style: BorderStyle::Solid,
                            });
                            if let (Some(thits), Some(tname)) = (tag_hits, &rs.tag) {
                                thits.borrow_mut().push((tname.clone(), sr));
                            }
                        }
                    }
                }

                // 1b. Paint clean indigo/rose underlines for inline clozes (normal mode marker, active cursor glow & revealed answer)
                let pad_x = px(2. * zoom);
                for &(cidx, ls, le) in &para.cloze_spans {
                    let is_rev = cloze_is_revealed(cloze_revealed, &n.id, cidx);
                    let is_weak = cloze_is_weak(cloze_weak, &n.id, cidx);
                    let is_cur = cloze_mode && cloze_is_cursor(cloze_cursor, &n.id, cidx);
                    let base_c = if is_weak { cloze_weak_color() } else { cloze_col };
                    if !cloze_mode {
                        for sr in span_rects(ls, le) {
                            paint_cloze_underline(sr, pad_x, zoom, design::alpha(base_c, 0.72 * fade), false, window);
                        }
                    } else if is_rev {
                        for sr in span_rects(ls, le) {
                            if is_cur { paint_cloze_active_glow(sr, base_c, zoom, window); }
                            paint_cloze_underline(sr, pad_x, zoom, design::alpha(base_c, (if is_cur { 0.95 } else { 0.55 }) * fade), is_cur, window);
                            if let Some(hits) = cloze_hits {
                                hits.borrow_mut().push((n.id.clone(), cidx, sr));
                            }
                        }
                    } else if is_cur {
                        for sr in span_rects(ls, le) {
                            paint_cloze_active_glow(sr, base_c, zoom, window);
                        }
                    }
                }

                // 2. Paint the paragraph text itself
                let _ = para.line.paint(point(text_left, cur_y), line_h, TextAlign::Left, None, window, cx);

                // 3. In cloze mode, paint clean solid indigo/rose blank lines under hidden inline clozes
                if cloze_mode {
                    for &(cidx, ls, le) in &para.cloze_spans {
                        let is_rev = cloze_is_revealed(cloze_revealed, &n.id, cidx);
                        if !is_rev {
                            let is_weak = cloze_is_weak(cloze_weak, &n.id, cidx);
                            let is_cur = cloze_is_cursor(cloze_cursor, &n.id, cidx);
                            let base_c = if is_weak { cloze_weak_color() } else { cloze_col };
                            let line_c = design::alpha(base_c, (if is_cur || is_hovered { 1.0 } else { 0.92 }) * fade);
                            for sr in span_rects(ls, le) {
                                paint_cloze_underline(sr, pad_x, zoom, line_c, true, window);
                                if let Some(hits) = cloze_hits {
                                    hits.borrow_mut().push((n.id.clone(), cidx, sr));
                                }
                            }
                        }
                    }
                }

                cur_y += line_h * (rows as f32);
            }
        }
    }

    // MarginNote-style Card body section (pre-parsed Markdown blocks via fdl_core::paste::markdown_to_blocks:
    // headings, nested bullets/diamonds/ordered lists, todo checkboxes, quotes, code blocks, dividers, inline rich text)
    if is_card
        && !is_editing_body
        && let Some([bx, by, bw, _bh]) = n.card_body_text_rect()
    {
        let base_font_sz = px(CARD_BODY_FONT_SIZE * zoom);
        if f32::from(base_font_sz) >= 1.5 {
            let base_lh = px((CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil() * zoom);
            let b_left = rect.origin.x + px((bx - n.x) * zoom);
            let mut b_y = rect.origin.y + px((by - n.y) * zoom);
            let body_fg = design::alpha(design::color::foreground(), fade);
            let muted_fg = design::alpha(design::color::muted_foreground(), 0.72 * fade);
            let code_pill_bg = design::alpha(design::color::muted(), fade);
            let quote_bar_col = design::alpha(design::color::ring(), 0.65 * fade);

            if n.card_body_lines.is_empty() {
                if n.image.is_none() && n.table.is_none() {
                    let ph = "双击输入 Markdown 正文，或点右上角 ✎ 精编…";
                    let font = Font { family: crate::theme::DOC_UI_FONT.into(), ..Default::default() };
                    let run = TextRun { len: ph.len(), font, color: design::alpha(muted_fg, 0.8), background_color: None, underline: None, strikethrough: None };
                    let shaped = cached_shape_line(window, ph, base_font_sz, &[run]);
                    let _ = shaped.paint(point(b_left, b_y), base_lh, TextAlign::Left, None, window, cx);
                }
            } else {
                let mut todo_ord = 0usize;
                for (li, bl) in n.card_body_lines.iter().enumerate() {
                    if li > 0 {
                        let gap_scene = if matches!(bl.bullet, CardBulletKind::Heading(_)) {
                            CARD_LINE_GAP + 4.
                        } else if matches!(bl.bullet, CardBulletKind::Code)
                            && matches!(n.card_body_lines[li - 1].bullet, CardBulletKind::Code)
                        {
                            0.
                        } else {
                            CARD_LINE_GAP
                        };
                        b_y += px(gap_scene * zoom);
                    }
                    let nest_scene = (bl.indent_level as f32) * CARD_INDENT_W;
                    let nest_left = b_left + px(nest_scene * zoom);

                    if bl.bullet == CardBulletKind::Divider {
                        let div_y = b_y + px(5. * zoom);
                        let div_w = px((bw - nest_scene).max(20.) * zoom);
                        window.paint_quad(fill(
                            Bounds::new(point(nest_left, div_y), size(div_w, px((1. * zoom).max(1.)))),
                            design::alpha(design::color::border(), fade),
                        ));
                        b_y += px(10. * zoom);
                        continue;
                    }

                    let (fs_scene, is_heading_bold, lh_scene) = match bl.bullet {
                        CardBulletKind::Heading(1) => (15.0, true, (15.0 * 1.42_f32).ceil()),
                        CardBulletKind::Heading(2) => (14.0, true, (14.0 * 1.42_f32).ceil()),
                        CardBulletKind::Heading(_) => (13.2, true, (13.2 * 1.42_f32).ceil()),
                        CardBulletKind::Code => (11.5, false, (11.5 * 1.48_f32).ceil()),
                        _ => (CARD_BODY_FONT_SIZE, false, (CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil()),
                    };
                    let b_font_sz = px(fs_scene * zoom);
                    let b_lh = px(lh_scene * zoom);
                    let marker_scene = match bl.bullet {
                        CardBulletKind::None | CardBulletKind::Heading(_) | CardBulletKind::Divider => 0.,
                        CardBulletKind::Dot | CardBulletKind::Diamond => CARD_BULLET_W,
                        CardBulletKind::Ordered(_) => 20.,
                        CardBulletKind::Todo(_) => 18.,
                        CardBulletKind::Quote => 12.,
                        CardBulletKind::Code => 8.,
                    };
                    let indent_scene = nest_scene + marker_scene;
                    let line_x = b_left + px(indent_scene * zoom);
                    let avail_w = px(((bw - indent_scene - if bl.bullet == CardBulletKind::Code { 6. } else { 0. }) + 1.0) * zoom).max(px(12.));

                    let is_done_todo = bl.bullet == CardBulletKind::Todo(true);
                    let line_base_fg = match bl.bullet {
                        CardBulletKind::Quote => muted_fg,
                        CardBulletKind::Todo(true) => design::alpha(body_fg, 0.50),
                        _ => body_fg,
                    };
                    let s = if bl.parsed.plain.is_empty() { " " } else { bl.parsed.plain.as_str() };
                    let mut runs: Vec<TextRun> = vec![];
                    let mut hi_ranges: Vec<(usize, usize, HighlightColor)> = vec![];
                    let mut code_ranges: Vec<(usize, usize)> = vec![];
                    let cloze_spans: Vec<(usize, usize, usize)> = bl.parsed.clozes.iter()
                        .map(|cl| (n.note_cloze_base + cl.index, cl.start, cl.end))
                        .collect();
                    let code_family: SharedString = "Menlo".into();
                    let ui_family: SharedString = crate::theme::DOC_UI_FONT.into();
                    let body_cloze_ctx = ClozePaintCtx {
                        owner_id: &n.id,
                        zoom,
                        fade,
                        pill_col: accent,
                        is_hovered,
                        cloze_mode,
                        revealed: cloze_revealed,
                        cursor: cloze_cursor,
                        weak: cloze_weak,
                        hits: cloze_hits,
                    };

                    if bl.parsed.spans.is_empty() {
                        let font = Font {
                            family: if bl.bullet == CardBulletKind::Code { code_family.clone() } else { ui_family.clone() },
                            weight: if is_heading_bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                            ..Default::default()
                        };
                        let strike = is_done_todo.then(|| StrikethroughStyle { thickness: px((1. * zoom).max(1.)), color: Some(line_base_fg) });
                        runs.push(TextRun { len: s.len(), font, color: line_base_fg, background_color: None, underline: None, strikethrough: strike });
                    } else {
                        let mut pos = 0usize;
                        for sp in &bl.parsed.spans {
                            if sp.start > pos {
                                let font = Font {
                                    family: if bl.bullet == CardBulletKind::Code { code_family.clone() } else { ui_family.clone() },
                                    weight: if is_heading_bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                                    ..Default::default()
                                };
                                let strike = is_done_todo.then(|| StrikethroughStyle { thickness: px((1. * zoom).max(1.)), color: Some(line_base_fg) });
                                runs.push(TextRun { len: sp.start - pos, font, color: line_base_fg, background_color: None, underline: None, strikethrough: strike });
                            }
                            let is_code_span = sp.style.code || bl.bullet == CardBulletKind::Code;
                            let global_ci = sp.style.cloze_index.map(|ci| n.note_cloze_base + ci);
                            let is_rev = global_ci.is_some_and(|ci| cloze_is_revealed(cloze_revealed, &n.id, ci));
                            let hidden_cloze = cloze_mode && global_ci.is_some() && !is_rev;
                            let revealed_cloze = cloze_mode && global_ci.is_some() && is_rev;
                            let run_col = if hidden_cloze {
                                transparent_black()
                            } else if revealed_cloze {
                                cloze_revealed_color(fade)
                            } else if let Some(col) = sp.style.color {
                                design::alpha(rgb(col.hex(dark())).into(), if is_done_todo { 0.50 * fade } else { fade })
                            } else if sp.style.is_tag {
                                design::alpha(accent, fade)
                            } else {
                                line_base_fg
                            };
                            let font = Font {
                                family: if is_code_span { code_family.clone() } else { ui_family.clone() },
                                weight: if sp.style.bold || is_heading_bold || revealed_cloze { FontWeight::BOLD } else if sp.style.is_tag { FontWeight::SEMIBOLD } else { FontWeight::NORMAL },
                                style: if sp.style.italic { FontStyle::Italic } else { FontStyle::Normal },
                                ..Default::default()
                            };
                            let underline = (sp.style.underline && !hidden_cloze).then(|| UnderlineStyle { thickness: px((1. * zoom).max(1.)), color: Some(run_col), wavy: false });
                            let strike = ((sp.style.strikethrough || is_done_todo) && !hidden_cloze).then(|| StrikethroughStyle { thickness: px((1. * zoom).max(1.)), color: Some(run_col) });
                            if !hidden_cloze {
                                if let Some(hc) = sp.style.highlight {
                                    hi_ranges.push((sp.start, sp.end, hc));
                                } else if sp.style.code && bl.bullet != CardBulletKind::Code {
                                    code_ranges.push((sp.start, sp.end));
                                }
                            }
                            runs.push(TextRun { len: sp.end - sp.start, font, color: run_col, background_color: None, underline, strikethrough: strike });
                            pos = sp.end;
                        }
                        if pos < s.len() {
                            let font = Font {
                                family: if bl.bullet == CardBulletKind::Code { code_family.clone() } else { ui_family.clone() },
                                weight: if is_heading_bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                                ..Default::default()
                            };
                            let strike = is_done_todo.then(|| StrikethroughStyle { thickness: px((1. * zoom).max(1.)), color: Some(line_base_fg) });
                            runs.push(TextRun { len: s.len() - pos, font, color: line_base_fg, background_color: None, underline: None, strikethrough: strike });
                        }
                    }

                    if let Some(wl) = cached_shape_text(window, s, b_font_sz, &runs, avail_w) {
                        let rows_n = 1 + wl.wrap_boundaries.len();
                        let block_h = b_lh * (rows_n as f32);

                        // Paint block-level backdrop / left marker
                        match bl.bullet {
                            CardBulletKind::Code => {
                                let code_w = px((bw - nest_scene).max(40.) * zoom);
                                window.paint_quad(PaintQuad {
                                    bounds: Bounds::new(point(nest_left, b_y), size(code_w, block_h + px(2. * zoom))),
                                    corner_radii: Corners::all(px(3. * zoom)),
                                    background: code_pill_bg.into(),
                                    border_widths: Edges::default(),
                                    border_color: transparent_black(),
                                    border_style: BorderStyle::Solid,
                                });
                            }
                            CardBulletKind::Quote => {
                                window.paint_quad(PaintQuad {
                                    bounds: Bounds::new(point(nest_left, b_y + px(1.5 * zoom)), size(px((2.5 * zoom).max(1.5)), (block_h - px(3. * zoom)).max(px(8.)))),
                                    corner_radii: Corners::all(px(1.2 * zoom)),
                                    background: quote_bar_col.into(),
                                    border_widths: Edges::default(),
                                    border_color: transparent_black(),
                                    border_style: BorderStyle::Solid,
                                });
                            }
                            CardBulletKind::Dot => {
                                let dot_r = (3.2 * zoom).max(1.5);
                                let dot_col: Hsla = bl.bullet_color
                                    .map(|c| design::alpha(rgb(c.hex(dark())).into(), fade))
                                    .unwrap_or(body_fg);
                                let dcx = nest_left + px(5. * zoom);
                                let dcy = b_y + b_lh * 0.48;
                                window.paint_quad(PaintQuad {
                                    bounds: Bounds::new(point(dcx - px(dot_r), dcy - px(dot_r)), size(px(dot_r * 2.), px(dot_r * 2.))),
                                    corner_radii: Corners::all(px(dot_r)),
                                    background: dot_col.into(),
                                    border_widths: Edges::default(),
                                    border_color: transparent_black(),
                                    border_style: BorderStyle::Solid,
                                });
                            }
                            CardBulletKind::Diamond => {
                                let dcx = nest_left + px(5. * zoom);
                                let dcy = b_y + b_lh * 0.48;
                                let dr = px((3.6 * zoom).max(1.8));
                                let mut pb = PathBuilder::fill();
                                pb.move_to(point(dcx, dcy - dr));
                                pb.line_to(point(dcx + dr, dcy));
                                pb.line_to(point(dcx, dcy + dr));
                                pb.line_to(point(dcx - dr, dcy));
                                pb.close();
                                if let Ok(path) = pb.build() {
                                    window.paint_path(path, body_fg);
                                }
                            }
                            CardBulletKind::Ordered(num) => {
                                let lbl = format!("{num}.");
                                let ofont = Font { family: ui_family.clone(), weight: FontWeight::SEMIBOLD, ..Default::default() };
                                let orun = TextRun { len: lbl.len(), font: ofont, color: muted_fg, background_color: None, underline: None, strikethrough: None };
                                let shaped_num = cached_shape_line(window, &lbl, b_font_sz, &[orun]);
                                let _ = shaped_num.paint(point(nest_left, b_y), b_lh, TextAlign::Left, None, window, cx);
                            }
                            CardBulletKind::Todo(done) => {
                                let cbs = (11.5 * zoom).max(5.);
                                let cb_r = Bounds::new(
                                    point(nest_left, b_y + (b_lh - px(cbs)) * 0.5),
                                    size(px(cbs), px(cbs)),
                                );
                                if let Some(cthits) = card_todo_hits {
                                    let pad = px((3. * zoom).max(2.));
                                    let hit_r = Bounds::new(
                                        point(cb_r.origin.x - pad, cb_r.origin.y - pad),
                                        size(cb_r.size.width + pad * 2., cb_r.size.height + pad * 2.),
                                    );
                                    cthits.borrow_mut().push((n.id.clone(), todo_ord, hit_r));
                                }
                                todo_ord += 1;
                                let done_col: Hsla = design::alpha(rgb(if dark() { 0x34d399 } else { 0x059669 }).into(), fade);
                                window.paint_quad(PaintQuad {
                                    bounds: cb_r,
                                    corner_radii: Corners::all(px((2.8 * zoom).max(1.5))),
                                    background: if done { done_col.into() } else { transparent_black().into() },
                                    border_widths: Edges::all(px((1.2 * zoom).max(1.))),
                                    border_color: if done { done_col } else { muted_fg },
                                    border_style: BorderStyle::Solid,
                                });
                                if done {
                                    let mut pb = PathBuilder::stroke(px((1.4 * zoom).max(1.)));
                                    pb.move_to(point(cb_r.origin.x + px(cbs * 0.22), cb_r.origin.y + px(cbs * 0.52)));
                                    pb.line_to(point(cb_r.origin.x + px(cbs * 0.44), cb_r.origin.y + px(cbs * 0.74)));
                                    pb.line_to(point(cb_r.origin.x + px(cbs * 0.80), cb_r.origin.y + px(cbs * 0.30)));
                                    if let Ok(path) = pb.build() {
                                        window.paint_path(path, design::alpha(rgb(0xffffff).into(), fade));
                                    }
                                }
                            }
                            CardBulletKind::None | CardBulletKind::Heading(_) | CardBulletKind::Divider => {}
                        }

                        if !hi_ranges.is_empty() || !code_ranges.is_empty() {
                            let mut row_starts: Vec<usize> = Vec::with_capacity(rows_n + 1);
                            row_starts.push(0);
                            for wb in &wl.wrap_boundaries {
                                let run = &wl.unwrapped_layout.runs[wb.run_ix];
                                row_starts.push(run.glyphs[wb.glyph_ix].index);
                            }
                            row_starts.push(wl.len());
                            for (hs, he, hc) in hi_ranges {
                                let (hex, a) = hc.canvas_bg(dark());
                                let hl_col: Hsla = design::alpha(rgb(hex).into(), a * fade);
                                for r_idx in 0..rows_n {
                                    let (rs, re) = (row_starts[r_idx], row_starts[r_idx + 1]);
                                    let cs = hs.max(rs);
                                    let ce = he.min(re);
                                    if cs < ce {
                                        let rx0 = wl.unwrapped_layout.x_for_index(rs);
                                        let x1 = wl.unwrapped_layout.x_for_index(cs) - rx0;
                                        let x2 = wl.unwrapped_layout.x_for_index(ce) - rx0;
                                        let hr = Bounds::new(
                                            point(line_x + x1 - px(2. * zoom), b_y + b_lh * (r_idx as f32) + px(1.5 * zoom)),
                                            size((x2 - x1 + px(4. * zoom)).max(px(6. * zoom)), (b_lh - px(3. * zoom)).max(px(6. * zoom))),
                                        );
                                        window.paint_quad(PaintQuad {
                                            bounds: hr,
                                            corner_radii: Corners::all(px(3.5 * zoom)),
                                            background: hl_col.into(),
                                            border_widths: Edges::default(),
                                            border_color: transparent_black(),
                                            border_style: BorderStyle::Solid,
                                        });
                                    }
                                }
                            }
                            for (cs_in, ce_in) in code_ranges {
                                for r_idx in 0..rows_n {
                                    let (rs, re) = (row_starts[r_idx], row_starts[r_idx + 1]);
                                    let cs = cs_in.max(rs);
                                    let ce = ce_in.min(re);
                                    if cs < ce {
                                        let rx0 = wl.unwrapped_layout.x_for_index(rs);
                                        let x1 = wl.unwrapped_layout.x_for_index(cs) - rx0;
                                        let x2 = wl.unwrapped_layout.x_for_index(ce) - rx0;
                                        let cr = Bounds::new(
                                            point(line_x + x1 - px(2. * zoom), b_y + b_lh * (r_idx as f32) + px(2. * zoom)),
                                            size((x2 - x1 + px(4. * zoom)).max(px(6. * zoom)), (b_lh - px(4. * zoom)).max(px(6. * zoom))),
                                        );
                                        window.paint_quad(PaintQuad {
                                            bounds: cr,
                                            corner_radii: Corners::all(px(3. * zoom)),
                                            background: code_pill_bg.into(),
                                            border_widths: Edges::default(),
                                            border_color: transparent_black(),
                                            border_style: BorderStyle::Solid,
                                        });
                                    }
                                }
                            }
                        }
                        let paint_y = b_y + if bl.bullet == CardBulletKind::Code { px(1. * zoom) } else { px(0.) };
                        if !cloze_spans.is_empty() {
                            paint_wrapped_cloze_backdrops(&wl, &cloze_spans, point(line_x, paint_y), b_lh, TextAlign::Left, avail_w, body_cloze_ctx, window);
                        }
                        let _ = wl.paint(point(line_x, paint_y), b_lh, TextAlign::Left, None, window, cx);
                        if !cloze_spans.is_empty() {
                            paint_wrapped_cloze_masks(&wl, &cloze_spans, point(line_x, paint_y), b_lh, b_font_sz, TextAlign::Left, avail_w, body_cloze_ctx, window, cx);
                        }
                        if let Some(clhits) = card_line_hits {
                            let row_bounds = Bounds::new(point(b_left, b_y), size(px(bw * zoom), block_h));
                            clhits.borrow_mut().push((n.id.clone(), li, row_bounds));
                        }
                        b_y += block_h + if bl.bullet == CardBulletKind::Code { px(2. * zoom) } else { px(0.) };
                    }
                }
            }
        }
    }

    // Optional inline note subtitle below title (when `map.show_notes` is enabled)
    if !is_editing
        && let Some([nx, ny, nw, _]) = n.note_rect()
        && let Some(preview) = &n.note_preview
    {
        let n_font_sz = px(NOTE_FONT_SIZE * zoom);
        if f32::from(n_font_sz) >= 1.5 {
            let n_lh = px((NOTE_FONT_SIZE * NOTE_LINE_HEIGHT_RATIO).ceil() * zoom);
            let n_col = if n.depth == 0 {
                design::alpha(text_color, 0.72 * fade)
            } else {
                design::alpha(design::color::muted_foreground(), 0.88 * fade)
            };
            let n_left = rect.origin.x + px((nx - n.x) * zoom);
            let mut n_y = rect.origin.y + px((ny - n.y) * zoom);
            let n_max_w = px((nw + 4.) * zoom).max(px(8.));
            let parsed_note = parse_inline_rich(preview);
            let note_plain = if parsed_note.plain.is_empty() { preview.as_str() } else { parsed_note.plain.as_str() };
            let note_cloze_ctx = ClozePaintCtx {
                owner_id: &n.id,
                zoom,
                fade,
                pill_col: if n.depth == 0 { text_color } else { accent },
                is_hovered,
                cloze_mode,
                revealed: cloze_revealed,
                cursor: cloze_cursor,
                weak: cloze_weak,
                hits: cloze_hits,
            };
            let mut rows_drawn = 0usize;
            let mut byte_off = 0usize;
            for raw in note_plain.split('\n') {
                if rows_drawn >= NOTE_MAX_LINES { break; }
                let p_start = byte_off;
                let p_end = p_start + raw.len();
                byte_off = p_end + 1;
                let s = if raw.is_empty() { " " } else { raw };
                let mut local_clozes: Vec<(usize, usize, usize)> = vec![];
                for cl in &parsed_note.clozes {
                    let cs = cl.start.max(p_start);
                    let ce = cl.end.min(p_end);
                    if cs < ce {
                        local_clozes.push((n.note_cloze_base + cl.index, cs - p_start, ce - p_start));
                    }
                }
                let mut runs: Vec<TextRun> = vec![];
                let mut hi_ranges: Vec<(usize, usize, HighlightColor)> = vec![];
                if raw.is_empty() || parsed_note.spans.is_empty() {
                    let n_font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::NORMAL, ..Default::default() };
                    runs.push(TextRun { len: s.len(), font: n_font, color: n_col, background_color: None, underline: None, strikethrough: None });
                } else {
                    let mut pos = 0usize;
                    for sp in &parsed_note.spans {
                        let cs = sp.start.max(p_start);
                        let ce = sp.end.min(p_end);
                        if cs >= ce { continue; }
                        let ls = cs - p_start;
                        let le = ce - p_start;
                        if ls > pos {
                            let f = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::NORMAL, ..Default::default() };
                            runs.push(TextRun { len: ls - pos, font: f, color: n_col, background_color: None, underline: None, strikethrough: None });
                        }
                        let global_ci = sp.style.cloze_index.map(|ci| n.note_cloze_base + ci);
                        let is_rev = global_ci.is_some_and(|ci| cloze_is_revealed(cloze_revealed, &n.id, ci));
                        let hidden_cloze = cloze_mode && global_ci.is_some() && !is_rev;
                        let revealed_cloze = cloze_mode && global_ci.is_some() && is_rev;
                        let run_col = if hidden_cloze {
                            transparent_black()
                        } else if revealed_cloze {
                            cloze_revealed_color(fade)
                        } else if let Some(col) = sp.style.color {
                            design::alpha(rgb(col.hex(dark())).into(), fade)
                        } else {
                            n_col
                        };
                        let f = Font {
                            family: crate::theme::DOC_UI_FONT.into(),
                            weight: if sp.style.bold || revealed_cloze { FontWeight::BOLD } else { FontWeight::NORMAL },
                            style: if sp.style.italic { FontStyle::Italic } else { FontStyle::Normal },
                            ..Default::default()
                        };
                        let underline = (sp.style.underline && !hidden_cloze).then(|| UnderlineStyle { thickness: px((1. * zoom).max(1.)), color: Some(run_col), wavy: false });
                        let strike = (sp.style.strikethrough && !hidden_cloze).then(|| StrikethroughStyle { thickness: px((1. * zoom).max(1.)), color: Some(run_col) });
                        if !hidden_cloze && let Some(hc) = sp.style.highlight {
                            hi_ranges.push((ls, le, hc));
                        }
                        runs.push(TextRun { len: le - ls, font: f, color: run_col, background_color: None, underline, strikethrough: strike });
                        pos = le;
                    }
                    if pos < s.len() {
                        let f = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::NORMAL, ..Default::default() };
                        runs.push(TextRun { len: s.len() - pos, font: f, color: n_col, background_color: None, underline: None, strikethrough: None });
                    }
                }
                if let Some(wl) = cached_shape_text(window, s, n_font_sz, &runs, n_max_w) {
                    let rows = 1 + wl.wrap_boundaries.len();
                    for (hs, he, hc) in hi_ranges {
                        let (hex, a) = hc.canvas_bg(dark());
                        let hl_col: Hsla = design::alpha(rgb(hex).into(), a * fade);
                        for sr in wrapped_span_rects(&wl, hs, he, point(n_left, n_y), n_lh, TextAlign::Left, n_max_w, zoom) {
                            window.paint_quad(PaintQuad {
                                bounds: sr,
                                corner_radii: Corners::all(px(3. * zoom)),
                                background: hl_col.into(),
                                border_widths: Edges::default(),
                                border_color: transparent_black(),
                                border_style: BorderStyle::Solid,
                            });
                        }
                    }
                    if !local_clozes.is_empty() {
                        paint_wrapped_cloze_backdrops(&wl, &local_clozes, point(n_left, n_y), n_lh, TextAlign::Left, n_max_w, note_cloze_ctx, window);
                    }
                    let _ = wl.paint(point(n_left, n_y), n_lh, TextAlign::Left, None, window, cx);
                    if !local_clozes.is_empty() {
                        paint_wrapped_cloze_masks(&wl, &local_clozes, point(n_left, n_y), n_lh, n_font_sz, TextAlign::Left, n_max_w, note_cloze_ctx, window, cx);
                    }
                    n_y += n_lh * (rows as f32);
                    rows_drawn += rows;
                }
            }
        }
    }

    // Optional embedded table inside the node card (supports merged cells, header row & col,
    // semantic cell bg, inline rich text, horizontal & vertical alignment, and multi-cell selection).
    if let Some([tx, ty, tw, th]) = n.table_rect()
        && let Some(tbl) = &n.table
    {
        let t_origin = point(rect.origin.x + px((tx - n.x) * zoom), rect.origin.y + px((ty - n.y) * zoom));
        let t_rect = Bounds::new(t_origin, size(px(tw * zoom), px(th * zoom)));
        let t_radius = px((5. * zoom).clamp(2., 8.));
        let t_bg = if n.depth == 0 {
            design::alpha(design::color::popover(), if dark() { 0.16 * fade } else { 0.12 * fade })
        } else {
            design::alpha(design::color::background(), fade)
        };
        let head_bg = if n.depth == 0 {
            design::alpha(design::color::primary_foreground(), 0.12 * fade)
        } else {
            design::alpha(design::color::muted(), fade)
        };
        let grid_col = if n.depth == 0 {
            design::alpha(design::color::primary_foreground(), 0.24 * fade)
        } else {
            design::alpha(design::color::border(), fade)
        };
        let cell_fg = if n.depth == 0 && !is_card {
            design::alpha(text_color, fade)
        } else {
            design::alpha(design::color::foreground(), fade)
        };
        let line_w = px((1. * zoom).max(1.));

        // Outer table container
        window.paint_quad(PaintQuad {
            bounds: t_rect,
            corner_radii: Corners::all(t_radius),
            background: t_bg.into(),
            border_widths: Edges::all(line_w),
            border_color: grid_col,
            border_style: BorderStyle::Solid,
        });

        let c_font_sz = px(TABLE_FONT_SIZE * zoom);
        let c_lh = px((TABLE_FONT_SIZE * LINE_HEIGHT_RATIO).ceil() * zoom);

        // Paint each visible cell (automatically hides internal grid lines inside merged cells)
        let mut cell_cloze_base = n.table_cloze_base;
        for (ri, row) in tbl.rows.iter().enumerate() {
            for (ci, cell) in row.iter().enumerate() {
                if cell.is_covered() { continue; }
                let this_cell_base = cell_cloze_base;
                if cell.text.contains("{{") {
                    cell_cloze_base += inline_cloze_count(&cell.text);
                }
                let Some([rx, ry, rw, rh]) = tbl.cell_rect(ri, ci) else { continue };
                let cr = Bounds::new(
                    point(t_origin.x + px(rx * zoom), t_origin.y + px(ry * zoom)),
                    size(px(rw * zoom), px(rh * zoom)),
                );
                let is_head = (tbl.header_row && ri == 0) || (tbl.header_col && ci == 0);
                let fill_col = cell.bg.as_deref()
                    .and_then(crate::editor_theme::block_bg)
                    .map(|c| design::alpha(c, fade))
                    .unwrap_or(if is_head { head_bg } else { t_bg });
                let is_top = ri == 0;
                let is_left = ci == 0;
                let is_bottom = ri + cell.rowspan.max(1) as usize >= tbl.nrows();
                let is_right = ci + cell.colspan.max(1) as usize >= tbl.ncols();
                let cr_radii = Corners {
                    top_left: if is_top && is_left { t_radius } else { px(0.) },
                    top_right: if is_top && is_right { t_radius } else { px(0.) },
                    bottom_right: if is_bottom && is_right { t_radius } else { px(0.) },
                    bottom_left: if is_bottom && is_left { t_radius } else { px(0.) },
                };
                window.paint_quad(PaintQuad {
                    bounds: cr,
                    corner_radii: cr_radii,
                    background: fill_col.into(),
                    border_widths: Edges {
                        top: if is_top { px(0.) } else { line_w },
                        right: px(0.),
                        bottom: px(0.),
                        left: if is_left { px(0.) } else { line_w },
                    },
                    border_color: grid_col,
                    border_style: BorderStyle::Solid,
                });

                if editing_cell == Some((ri, ci)) || cell.text.is_empty() || f32::from(c_font_sz) < 1.5 {
                    continue;
                }
                let inner_w = px(((rw - TABLE_CELL_PX * 2.) * zoom).max(8.));
                let align = match tbl.align_of(ci) {
                    TableAlign::Left => TextAlign::Left,
                    TableAlign::Center => TextAlign::Center,
                    TableAlign::Right => TextAlign::Right,
                };
                // On a root node (inverted dark fill in light mode), semantic cell fills like
                // `light-blue` are pastel, so switch cell text to standard foreground for contrast.
                let this_cell_fg = if n.depth == 0 && cell.bg.is_some() {
                    design::alpha(design::color::foreground(), fade)
                } else {
                    cell_fg
                };
                let cell_cloze_ctx = ClozePaintCtx {
                    owner_id: &n.id,
                    zoom,
                    fade,
                    pill_col: if n.depth == 0 && !is_card && cell.bg.is_none() { text_color } else { accent },
                    is_hovered,
                    cloze_mode,
                    revealed: cloze_revealed,
                    cursor: cloze_cursor,
                    weak: cloze_weak,
                    hits: cloze_hits,
                };
                let base_weight = if is_head { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
                let parsed = parse_inline_rich(&cell.text);
                let plain = if parsed.plain.is_empty() { cell.text.as_str() } else { parsed.plain.as_str() };

                let mut shaped_paras: Vec<(Rc<WrappedLine>, Vec<(usize, usize, HighlightColor)>, Vec<(usize, usize, usize)>)> = vec![];
                let mut total_rows = 0usize;
                let mut byte_off = 0usize;
                for raw in plain.split('\n') {
                    let p_start = byte_off;
                    let p_end = p_start + raw.len();
                    byte_off = p_end + 1;
                    let s = if raw.is_empty() { " " } else { raw };
                    let mut local_clozes: Vec<(usize, usize, usize)> = vec![];
                    for cl in &parsed.clozes {
                        let cs = cl.start.max(p_start);
                        let ce = cl.end.min(p_end);
                        if cs < ce {
                            local_clozes.push((this_cell_base + cl.index, cs - p_start, ce - p_start));
                        }
                    }
                    let mut runs: Vec<TextRun> = vec![];
                    let mut hi_ranges: Vec<(usize, usize, HighlightColor)> = vec![];
                    if raw.is_empty() || parsed.spans.is_empty() {
                        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: base_weight, ..Default::default() };
                        runs.push(TextRun { len: s.len(), font, color: this_cell_fg, background_color: None, underline: None, strikethrough: None });
                    } else {
                        let mut pos = 0usize;
                        for sp in &parsed.spans {
                            let cs = sp.start.max(p_start);
                            let ce = sp.end.min(p_end);
                            if cs >= ce { continue; }
                            let ls = cs - p_start;
                            let le = ce - p_start;
                            if ls > pos {
                                let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: base_weight, ..Default::default() };
                                runs.push(TextRun { len: ls - pos, font, color: this_cell_fg, background_color: None, underline: None, strikethrough: None });
                            }
                            let global_ci = sp.style.cloze_index.map(|ci| this_cell_base + ci);
                            let is_rev = global_ci.is_some_and(|ci| cloze_is_revealed(cloze_revealed, &n.id, ci));
                            let hidden_cloze = cloze_mode && global_ci.is_some() && !is_rev;
                            let revealed_cloze = cloze_mode && global_ci.is_some() && is_rev;
                            let fg_c = if hidden_cloze {
                                transparent_black()
                            } else if revealed_cloze {
                                cloze_revealed_color(fade)
                            } else {
                                sp.style.color.map(|c| design::alpha(rgb(c.hex(dark())).into(), fade)).unwrap_or(this_cell_fg)
                            };
                            let font = Font {
                                family: crate::theme::DOC_UI_FONT.into(),
                                weight: if sp.style.bold || revealed_cloze { FontWeight::BOLD } else { base_weight },
                                style: if sp.style.italic { FontStyle::Italic } else { FontStyle::Normal },
                                ..Default::default()
                            };
                            let underline = (sp.style.underline && !hidden_cloze).then(|| UnderlineStyle { thickness: px((1. * zoom).max(1.)), color: Some(fg_c), wavy: false });
                            let strike = (sp.style.strikethrough && !hidden_cloze).then(|| StrikethroughStyle { thickness: px((1. * zoom).max(1.)), color: Some(fg_c) });
                            if !hidden_cloze && let Some(hc) = sp.style.highlight { hi_ranges.push((ls, le, hc)); }
                            runs.push(TextRun { len: le - ls, font, color: fg_c, background_color: None, underline, strikethrough: strike });
                            pos = le;
                        }
                        if pos < s.len() {
                            let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: base_weight, ..Default::default() };
                            runs.push(TextRun { len: s.len() - pos, font, color: this_cell_fg, background_color: None, underline: None, strikethrough: None });
                        }
                    }
                    if let Some(wl) = cached_shape_text(window, s, c_font_sz, &runs, inner_w + px(2.)) {
                        total_rows += 1 + wl.wrap_boundaries.len();
                        shaped_paras.push((wl, hi_ranges, local_clozes));
                    }
                }
                let block_h = c_lh * (total_rows.max(1) as f32);
                let pad_y_px = px(TABLE_CELL_PY * zoom);
                let mut text_y = match cell.valign.unwrap_or_default() {
                    TableVAlign::Top => cr.origin.y + pad_y_px,
                    TableVAlign::Middle => cr.origin.y + ((cr.size.height - block_h) * 0.5).max(pad_y_px),
                    TableVAlign::Bottom => cr.origin.y + (cr.size.height - block_h - pad_y_px).max(pad_y_px),
                };
                let cell_left = cr.origin.x + px(TABLE_CELL_PX * zoom);
                for (wl, hi_ranges, local_clozes) in shaped_paras {
                    let rows_n = 1 + wl.wrap_boundaries.len();
                    let draw_x = if rows_n > 1 {
                        cell_left
                    } else {
                        match align {
                            TextAlign::Left => cell_left,
                            TextAlign::Center => cell_left + ((inner_w - wl.width()).max(px(0.))) * 0.5,
                            TextAlign::Right => cell_left + (inner_w - wl.width()).max(px(0.)),
                        }
                    };
                    if !hi_ranges.is_empty() {
                        for (hs, he, hc) in hi_ranges {
                            let (hex, a) = hc.canvas_bg(dark());
                            let cell_hl_bg: Hsla = design::alpha(rgb(hex).into(), a * fade);
                            for hr in wrapped_span_rects(&wl, hs, he, point(draw_x, text_y), c_lh, align, inner_w, zoom) {
                                window.paint_quad(PaintQuad {
                                    bounds: hr,
                                    corner_radii: Corners::all(px(2.)),
                                    background: cell_hl_bg.into(),
                                    border_widths: Edges::default(),
                                    border_color: transparent_black(),
                                    border_style: BorderStyle::Solid,
                                });
                            }
                        }
                    }
                    if !local_clozes.is_empty() {
                        paint_wrapped_cloze_backdrops(&wl, &local_clozes, point(draw_x, text_y), c_lh, align, inner_w, cell_cloze_ctx, window);
                    }
                    let _ = wl.paint(point(draw_x, text_y), c_lh, align, None, window, cx);
                    if !local_clozes.is_empty() {
                        paint_wrapped_cloze_masks(&wl, &local_clozes, point(draw_x, text_y), c_lh, c_font_sz, align, inner_w, cell_cloze_ctx, window, cx);
                    }
                    text_y += c_lh * (rows_n as f32);
                }
            }
        }

        // Re-stroke crisp outer border over cells
        window.paint_quad(PaintQuad {
            bounds: t_rect,
            corner_radii: Corners::all(t_radius),
            background: transparent_black().into(),
            border_widths: Edges::all(line_w),
            border_color: grid_col,
            border_style: BorderStyle::Solid,
        });

        // Multi-cell selection range overlay
        if let Some((r0, c0, r1, c1)) = table_sel
            && let Some([rx, ry, rw, rh]) = tbl.range_rect(r0, c0, r1, c1)
        {
            let sr = Bounds::new(
                point(t_origin.x + px(rx * zoom), t_origin.y + px(ry * zoom)),
                size(px(rw * zoom), px(rh * zoom)),
            );
            window.paint_quad(PaintQuad {
                bounds: sr,
                corner_radii: Corners::all(px((2. * zoom).max(1.))),
                background: design::alpha(selection_ring_color(), if dark() { 0.22 } else { 0.13 }).into(),
                border_widths: Edges::all(px((1.6 * zoom).max(1.2))),
                border_color: selection_ring_color(),
                border_style: BorderStyle::Solid,
            });
        }

        // Active cell focus outline
        if let Some((er, ec)) = editing_cell
            && let Some([rx, ry, rw, rh]) = tbl.cell_rect(er, ec)
        {
            let cr = Bounds::new(
                point(t_origin.x + px(rx * zoom), t_origin.y + px(ry * zoom)),
                size(px(rw * zoom), px(rh * zoom)),
            );
            window.paint_quad(PaintQuad {
                bounds: cr,
                corner_radii: Corners::all(px((2. * zoom).max(1.))),
                background: design::alpha(selection_ring_color(), if dark() { 0.12 } else { 0.06 }).into(),
                border_widths: Edges::all(px((1.6 * zoom).max(1.2))),
                border_color: selection_ring_color(),
                border_style: BorderStyle::Solid,
            });
        }
    }

    // Optional pill tags row at bottom of node (sits directly above attachment pills if present)
    if !n.tags.is_empty() && !(is_card && n.card_collapsed) && zoom >= 0.2 {
        let (tag_pad_x, tag_pad_y) = if is_card { (CARD_BODY_PAD_X, CARD_BODY_PAD_Y) } else { (met.pad_x, met.pad_y) };
        let attach_space = px(n.attach_space() * zoom);
        let pill_h = px((TAG_ROW_H - 2.) * zoom);
        let pill_y = rect.origin.y + rect.size.height - px(tag_pad_y * zoom) - attach_space - pill_h;
        let mut tag_x = rect.origin.x + px(tag_pad_x * zoom);
        let font_sz = px((10.5 * zoom).clamp(2., 14.));
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::SEMIBOLD, ..Default::default() };
        for tag in &n.tags {
            let tag_fg = if n.depth == 0 { design::alpha(text_color, fade) } else { design::alpha(accent, fade) };
            let tag_bg = if n.depth == 0 { design::alpha(text_color, 0.16 * fade) } else { design::alpha(accent, (if dark() { 0.22 } else { 0.12 }) * fade) };
            let run = TextRun { len: tag.len(), font: font.clone(), color: tag_fg, background_color: None, underline: None, strikethrough: None };
            let shaped = cached_shape_line(window, tag, font_sz, &[run]);
            let pw = shaped.width + px(10. * zoom);
            let pill_rect = Bounds::new(point(tag_x, pill_y), size(pw, pill_h));
            window.paint_quad(PaintQuad {
                bounds: pill_rect,
                corner_radii: Corners::all(pill_h * 0.5),
                background: tag_bg.into(),
                border_widths: Edges::default(),
                border_color: transparent_black(),
                border_style: BorderStyle::Solid,
            });
            let _ = shaped.paint(point(tag_x + px(5. * zoom), pill_y + (pill_h - font_sz * 1.25) * 0.5), font_sz * 1.25, TextAlign::Left, None, window, cx);
            if let Some(thits) = tag_hits {
                thits.borrow_mut().push((tag.clone(), pill_rect));
            }
            tag_x += pw + px(4. * zoom);
        }
    }

    // Optional clickable attachment reference pills (`📎 file.pdf · P.12` / `📄 note.md`)
    if !n.attachments.is_empty() && !(is_card && n.card_collapsed) && zoom >= 0.2 {
        let font_sz = px((10.5 * zoom).clamp(2., 14.));
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::MEDIUM, ..Default::default() };
        let icon_sz = px((11. * zoom).clamp(4., 15.));
        for (pill, [sx, sy, sw, sh]) in n.attachment_rects() {
            let pr = Bounds::new(
                point(rect.origin.x + px((sx - n.x) * zoom), rect.origin.y + px((sy - n.y) * zoom)),
                size(px(sw * zoom), px((sh - 1.5) * zoom)),
            );
            let is_active = active_attachment_id == Some(pill.attachment_id.as_str());
            let (bg, border, fg) = if is_active {
                let p = design::color::primary();
                (
                    design::alpha(p, (if dark() { 0.26 } else { 0.12 }) * fade),
                    design::alpha(p, 0.55 * fade),
                    design::alpha(p, fade),
                )
            } else if n.depth == 0 {
                (
                    design::alpha(text_color, 0.14 * fade),
                    design::alpha(text_color, 0.26 * fade),
                    design::alpha(text_color, 0.92 * fade),
                )
            } else {
                (
                    design::alpha(design::color::secondary(), (if dark() { 0.85 } else { 0.95 }) * fade),
                    design::alpha(design::color::border(), fade),
                    design::alpha(design::color::muted_foreground(), fade),
                )
            };
            window.paint_quad(PaintQuad {
                bounds: pr,
                corner_radii: Corners::all(px((5. * zoom).max(2.))),
                background: bg.into(),
                border_widths: Edges::all(px(1.)),
                border_color: border,
                border_style: BorderStyle::Solid,
            });
            let icon_path = if pill.is_library_note { "icons/file-text.svg" } else { "icons/ft-attach.svg" };
            let ib = Bounds::new(
                point(pr.origin.x + px(5. * zoom), pr.origin.y + (pr.size.height - icon_sz) * 0.5),
                size(icon_sz, icon_sz),
            );
            let _ = window.paint_svg(ib, icon_path.into(), None, TransformationMatrix::unit(), fg, cx);
            let run = TextRun { len: pill.label.len(), font: font.clone(), color: fg, background_color: None, underline: None, strikethrough: None };
            let shaped = cached_shape_line(window, &pill.label, font_sz, &[run]);
            let tx = ib.origin.x + icon_sz + px(3.5 * zoom);
            let _ = shaped.paint(point(tx, pr.origin.y + (pr.size.height - font_sz * 1.25) * 0.5), font_sz * 1.25, TextAlign::Left, None, window, cx);
        }
    }
}

/// Static fit-to-bounds preview for folder cards and thumbnails.
pub fn paint_fit(bounds: Bounds<Pixels>, map: &MindMap, pad: f32, window: &mut Window, cx: &mut App) {
    let layout = compute(map, &ApproxMeasure);
    let [min_x, min_y, max_x, max_y] = layout.bounds;
    let sw = (max_x - min_x).max(1.);
    let sh = (max_y - min_y).max(1.);
    let avail_w = (f32::from(bounds.size.width) - pad * 2.).max(1.);
    let avail_h = (f32::from(bounds.size.height) - pad * 2.).max(1.);
    let zoom = (avail_w / sw).min(avail_h / sh).clamp(0.08, 1.0);
    let cx_scene = (min_x + max_x) * 0.5;
    let cy_scene = (min_y + max_y) * 0.5;
    let origin = point(
        bounds.origin.x + bounds.size.width * 0.5 - px(cx_scene * zoom),
        bounds.origin.y + bounds.size.height * 0.5 - px(cy_scene * zoom),
    );
    let empty_sel = HashSet::new();
    let state = PaintState {
        theme: map.theme,
        edge_style: map.edge_style,
        grid_style: map.grid_style,
        relationships: &map.relationships,
        selected: "",
        multi_selected: &empty_sel,
        editing: None,
        editing_card_body: None,
        editing_cell: None,
        table_sel: None,
        hover: None,
        hovered_summary_handle: None,
        focus_set: None,
        search_hits: None,
        drag: None,
        marquee: None,
        linking: None,
        images: None,
        cloze_mode: false,
        cloze_revealed: None,
        cloze_cursor: None,
        cloze_weak: None,
        cloze_hits: None,
        tag_hits: None,
        card_todo_hits: None,
        card_line_hits: None,
        visible_set: None,
        present_spotlight: None,
        active_attachment_id: None,
    };
    window.paint_quad(fill(bounds, canvas_bg_color(map.canvas_bg)));
    paint_mindmap(bounds, &layout, &state, View { zoom, origin }, window, cx);
}

#[derive(Clone, Copy)]
struct ClozePaintCtx<'a> {
    owner_id: &'a str,
    zoom: f32,
    fade: f32,
    pill_col: Hsla,
    is_hovered: bool,
    cloze_mode: bool,
    revealed: Option<&'a HashSet<(NodeId, usize)>>,
    cursor: Option<&'a (NodeId, usize)>,
    weak: Option<&'a HashSet<(NodeId, usize)>>,
    hits: Option<&'a ClozeHitMap>,
}

/// Indigo blank-line color measured from user reference screenshot (`#5856d5` light / `#7d7aff` dark).
fn cloze_line_color() -> Hsla {
    rgb(if dark() { 0x7d7aff } else { 0x5856d5 }).into()
}

/// Warm rose accent for weak / unmastered clozes.
fn cloze_weak_color() -> Hsla {
    rgb(if dark() { 0xfb7185 } else { 0xe11d48 }).into()
}

fn cloze_revealed_color(fade: f32) -> Hsla {
    design::alpha(cloze_line_color(), fade)
}

fn paint_cloze_active_glow(sr: Bounds<Pixels>, col: Hsla, zoom: f32, window: &mut Window) {
    window.paint_quad(PaintQuad {
        bounds: sr,
        corner_radii: Corners::all(px(3.5 * zoom)),
        background: design::alpha(col, 0.14).into(),
        border_widths: Edges::default(),
        border_color: transparent_black(),
        border_style: BorderStyle::Solid,
    });
}

/// Crisp solid bottom underline matching exam fill-in-the-blank style across wrapped lines.
fn paint_cloze_underline(
    sr: Bounds<Pixels>,
    pad_x: Pixels,
    zoom: f32,
    col: Hsla,
    strong: bool,
    window: &mut Window,
) {
    let x = sr.origin.x + pad_x;
    let w = (sr.size.width - pad_x * 2.).max(px(14. * zoom));
    let h = px(((if strong { 1.9 } else { 1.4 }) * zoom).max(if strong { 1.5 } else { 1.1 }));
    let y = sr.origin.y + sr.size.height - h;
    window.paint_quad(PaintQuad {
        bounds: Bounds::new(point(x, y), size(w, h)),
        corner_radii: Corners::all(h * 0.45),
        background: col.into(),
        border_widths: Edges::default(),
        border_color: transparent_black(),
        border_style: BorderStyle::Solid,
    });
}

fn cloze_is_revealed(revealed: Option<&HashSet<(NodeId, usize)>>, owner: &str, idx: usize) -> bool {
    revealed.is_some_and(|set| set.iter().any(|(id, i)| *i == idx && id == owner))
}

fn cloze_is_weak(weak: Option<&HashSet<(NodeId, usize)>>, owner: &str, idx: usize) -> bool {
    weak.is_some_and(|set| set.iter().any(|(id, i)| *i == idx && id == owner))
}

fn cloze_is_cursor(cursor: Option<&(NodeId, usize)>, owner: &str, idx: usize) -> bool {
    cursor.is_some_and(|(id, i)| *i == idx && id == owner)
}

#[allow(clippy::too_many_arguments)]
fn wrapped_span_rects(
    wl: &WrappedLine,
    ls: usize,
    le: usize,
    origin: Point<Pixels>,
    line_h: Pixels,
    align: TextAlign,
    inner_w: Pixels,
    zoom: f32,
) -> Vec<Bounds<Pixels>> {
    let rows_n = 1 + wl.wrap_boundaries.len();
    let mut row_starts: Vec<usize> = Vec::with_capacity(rows_n + 1);
    row_starts.push(0);
    for wb in &wl.wrap_boundaries {
        let run = &wl.unwrapped_layout.runs[wb.run_ix];
        row_starts.push(run.glyphs[wb.glyph_ix].index);
    }
    row_starts.push(wl.len());
    let mut out = vec![];
    for r_idx in 0..rows_n {
        let (rs, re) = (row_starts[r_idx], row_starts[r_idx + 1]);
        let cs = ls.max(rs);
        let ce = le.min(re);
        if cs < ce {
            let rx0 = wl.unwrapped_layout.x_for_index(rs);
            let x1 = wl.unwrapped_layout.x_for_index(cs) - rx0;
            let x2 = wl.unwrapped_layout.x_for_index(ce) - rx0;
            let row_off_x = if rows_n > 1 {
                let row_w = wl.unwrapped_layout.x_for_index(re) - rx0;
                match align {
                    TextAlign::Left => px(0.),
                    TextAlign::Center => ((inner_w - row_w).max(px(0.))) * 0.5,
                    TextAlign::Right => (inner_w - row_w).max(px(0.)),
                }
            } else {
                px(0.)
            };
            let pad_x = px(2. * zoom);
            let pad_y = px(1. * zoom);
            let bx = origin.x + row_off_x + x1 - pad_x;
            let by = origin.y + line_h * (r_idx as f32) + pad_y;
            let bw = (x2 - x1 + pad_x * 2.).max(px(14. * zoom));
            let bh = (line_h - pad_y * 2.).max(px(10. * zoom));
            out.push(Bounds::new(point(bx, by), size(bw, bh)));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint_wrapped_cloze_backdrops(
    wl: &WrappedLine,
    cloze_spans: &[(usize, usize, usize)],
    origin: Point<Pixels>,
    line_h: Pixels,
    align: TextAlign,
    inner_w: Pixels,
    ctx: ClozePaintCtx<'_>,
    window: &mut Window,
) {
    let default_col = cloze_line_color();
    let pad_x = px(2. * ctx.zoom);
    for &(cidx, ls, le) in cloze_spans {
        let is_rev = cloze_is_revealed(ctx.revealed, ctx.owner_id, cidx);
        let is_weak = cloze_is_weak(ctx.weak, ctx.owner_id, cidx);
        let is_cur = ctx.cloze_mode && cloze_is_cursor(ctx.cursor, ctx.owner_id, cidx);
        let line_col = if is_weak { cloze_weak_color() } else { default_col };
        if !ctx.cloze_mode {
            for sr in wrapped_span_rects(wl, ls, le, origin, line_h, align, inner_w, ctx.zoom) {
                paint_cloze_underline(sr, pad_x, ctx.zoom, design::alpha(line_col, 0.72 * ctx.fade), false, window);
            }
        } else if is_rev {
            for sr in wrapped_span_rects(wl, ls, le, origin, line_h, align, inner_w, ctx.zoom) {
                if is_cur { paint_cloze_active_glow(sr, line_col, ctx.zoom, window); }
                paint_cloze_underline(sr, pad_x, ctx.zoom, design::alpha(line_col, (if is_cur { 0.95 } else { 0.55 }) * ctx.fade), is_cur, window);
                if let Some(hits) = ctx.hits {
                    hits.borrow_mut().push((ctx.owner_id.to_string(), cidx, sr));
                }
            }
        } else if is_cur {
            for sr in wrapped_span_rects(wl, ls, le, origin, line_h, align, inner_w, ctx.zoom) {
                paint_cloze_active_glow(sr, line_col, ctx.zoom, window);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_wrapped_cloze_masks(
    wl: &WrappedLine,
    cloze_spans: &[(usize, usize, usize)],
    origin: Point<Pixels>,
    line_h: Pixels,
    _font_sz: Pixels,
    align: TextAlign,
    inner_w: Pixels,
    ctx: ClozePaintCtx<'_>,
    window: &mut Window,
    _cx: &mut App,
) {
    if !ctx.cloze_mode { return; }
    let _ = ctx.pill_col;
    let default_col = cloze_line_color();
    let pad_x = px(2. * ctx.zoom);
    for &(cidx, ls, le) in cloze_spans {
        if cloze_is_revealed(ctx.revealed, ctx.owner_id, cidx) { continue; }
        let is_weak = cloze_is_weak(ctx.weak, ctx.owner_id, cidx);
        let is_cur = cloze_is_cursor(ctx.cursor, ctx.owner_id, cidx);
        let base_c = if is_weak { cloze_weak_color() } else { default_col };
        let line_col = design::alpha(base_c, (if is_cur || ctx.is_hovered { 1.0 } else { 0.92 }) * ctx.fade);
        for sr in wrapped_span_rects(wl, ls, le, origin, line_h, align, inner_w, ctx.zoom) {
            paint_cloze_underline(sr, pad_x, ctx.zoom, line_col, true, window);
            if let Some(hits) = ctx.hits {
                hits.borrow_mut().push((ctx.owner_id.to_string(), cidx, sr));
            }
        }
    }
}

fn shape_rich_single_line(
    raw: &str,
    font_sz: Pixels,
    weight: FontWeight,
    base_fg: Hsla,
    cloze_base: usize,
    ctx: ClozePaintCtx<'_>,
    window: &mut Window,
) -> (ShapedLine, Vec<(usize, usize, HighlightColor)>, Vec<(usize, usize, usize)>) {
    let parsed = parse_inline_rich(raw);
    let plain = if parsed.plain.is_empty() { raw } else { parsed.plain.as_str() };
    let cloze_spans: Vec<(usize, usize, usize)> = parsed.clozes.iter()
        .map(|cl| (cloze_base + cl.index, cl.start, cl.end))
        .collect();
    let mut hi_ranges: Vec<(usize, usize, HighlightColor)> = vec![];
    let mut runs: Vec<TextRun> = vec![];
    if parsed.spans.is_empty() {
        let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight, ..Default::default() };
        runs.push(TextRun { len: plain.len(), font, color: base_fg, background_color: None, underline: None, strikethrough: None });
    } else {
        let mut pos = 0usize;
        for sp in &parsed.spans {
            if sp.start > pos {
                let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight, ..Default::default() };
                runs.push(TextRun { len: sp.start - pos, font, color: base_fg, background_color: None, underline: None, strikethrough: None });
            }
            let global_ci = sp.style.cloze_index.map(|ci| cloze_base + ci);
            let is_rev = global_ci.is_some_and(|ci| cloze_is_revealed(ctx.revealed, ctx.owner_id, ci));
            let hidden = ctx.cloze_mode && global_ci.is_some() && !is_rev;
            let revealed = ctx.cloze_mode && global_ci.is_some() && is_rev;
            let fg_c = if hidden {
                transparent_black()
            } else if revealed {
                cloze_revealed_color(ctx.fade)
            } else if let Some(col) = sp.style.color {
                design::alpha(rgb(col.hex(dark())).into(), ctx.fade)
            } else {
                base_fg
            };
            let font = Font {
                family: crate::theme::DOC_UI_FONT.into(),
                weight: if sp.style.bold || revealed { FontWeight::BOLD } else { weight },
                style: if sp.style.italic { FontStyle::Italic } else { FontStyle::Normal },
                ..Default::default()
            };
            let underline = (sp.style.underline && !hidden).then(|| UnderlineStyle { thickness: px((1. * ctx.zoom).max(1.)), color: Some(fg_c), wavy: false });
            let strike = (sp.style.strikethrough && !hidden).then(|| StrikethroughStyle { thickness: px((1. * ctx.zoom).max(1.)), color: Some(fg_c) });
            if !hidden && let Some(hc) = sp.style.highlight {
                hi_ranges.push((sp.start, sp.end, hc));
            }
            runs.push(TextRun { len: sp.end - sp.start, font, color: fg_c, background_color: None, underline, strikethrough: strike });
            pos = sp.end;
        }
        if pos < plain.len() {
            let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight, ..Default::default() };
            runs.push(TextRun { len: plain.len() - pos, font, color: base_fg, background_color: None, underline: None, strikethrough: None });
        }
    }
    let shaped = cached_shape_line(window, plain, font_sz, &runs);
    ((*shaped).clone(), hi_ranges, cloze_spans)
}

#[allow(clippy::too_many_arguments)]
fn paint_shaped_single_line_with_cloze(
    shaped: &ShapedLine,
    hi_ranges: &[(usize, usize, HighlightColor)],
    cloze_spans: &[(usize, usize, usize)],
    origin: Point<Pixels>,
    line_h: Pixels,
    _font_sz: Pixels,
    ctx: ClozePaintCtx<'_>,
    window: &mut Window,
    cx: &mut App,
) {
    let span_rect = |ls: usize, le: usize| -> Bounds<Pixels> {
        let x1 = shaped.x_for_index(ls);
        let x2 = shaped.x_for_index(le);
        let pad_x = px(2. * ctx.zoom);
        let pad_y = px(0.5 * ctx.zoom);
        Bounds::new(
            point(origin.x + x1 - pad_x, origin.y + pad_y),
            size((x2 - x1 + pad_x * 2.).max(px(12. * ctx.zoom)), (line_h - pad_y * 2.).max(px(9. * ctx.zoom))),
        )
    };
    for &(hs, he, hc) in hi_ranges {
        let (hex, a) = hc.canvas_bg(dark());
        window.paint_quad(PaintQuad {
            bounds: span_rect(hs, he),
            corner_radii: Corners::all(px(3. * ctx.zoom)),
            background: design::alpha(rgb(hex).into(), a * ctx.fade).into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
    }
    let default_col = cloze_line_color();
    let pad_x = px(2. * ctx.zoom);
    for &(cidx, ls, le) in cloze_spans {
        let is_rev = cloze_is_revealed(ctx.revealed, ctx.owner_id, cidx);
        let is_weak = cloze_is_weak(ctx.weak, ctx.owner_id, cidx);
        let is_cur = ctx.cloze_mode && cloze_is_cursor(ctx.cursor, ctx.owner_id, cidx);
        let line_col = if is_weak { cloze_weak_color() } else { default_col };
        let sr = span_rect(ls, le);
        if !ctx.cloze_mode {
            paint_cloze_underline(sr, pad_x, ctx.zoom, design::alpha(line_col, 0.72 * ctx.fade), false, window);
        } else if is_rev {
            if is_cur { paint_cloze_active_glow(sr, line_col, ctx.zoom, window); }
            paint_cloze_underline(sr, pad_x, ctx.zoom, design::alpha(line_col, (if is_cur { 0.95 } else { 0.55 }) * ctx.fade), is_cur, window);
            if let Some(hits) = ctx.hits {
                hits.borrow_mut().push((ctx.owner_id.to_string(), cidx, sr));
            }
        } else if is_cur {
            paint_cloze_active_glow(sr, line_col, ctx.zoom, window);
        }
    }
    let _ = shaped.paint(origin, line_h, TextAlign::Left, None, window, cx);
    if ctx.cloze_mode {
        for &(cidx, ls, le) in cloze_spans {
            if cloze_is_revealed(ctx.revealed, ctx.owner_id, cidx) { continue; }
            let is_weak = cloze_is_weak(ctx.weak, ctx.owner_id, cidx);
            let is_cur = cloze_is_cursor(ctx.cursor, ctx.owner_id, cidx);
            let base_c = if is_weak { cloze_weak_color() } else { default_col };
            let mask_col = design::alpha(base_c, (if is_cur || ctx.is_hovered { 1.0 } else { 0.92 }) * ctx.fade);
            let sr = span_rect(ls, le);
            paint_cloze_underline(sr, pad_x, ctx.zoom, mask_col, true, window);
            if let Some(hits) = ctx.hits {
                hits.borrow_mut().push((ctx.owner_id.to_string(), cidx, sr));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_centered_rich_line(
    raw: &str,
    bounds: Bounds<Pixels>,
    font_sz: Pixels,
    weight: FontWeight,
    base_fg: Hsla,
    cloze_base: usize,
    ctx: ClozePaintCtx<'_>,
    window: &mut Window,
    cx: &mut App,
) {
    let (shaped, hi_ranges, cloze_spans) = shape_rich_single_line(raw, font_sz, weight, base_fg, cloze_base, ctx, window);
    let line_h = font_sz * 1.3;
    let tx = bounds.origin.x + (bounds.size.width - shaped.width) * 0.5;
    let ty = bounds.origin.y + (bounds.size.height - line_h) * 0.5;
    paint_shaped_single_line_with_cloze(&shaped, &hi_ranges, &cloze_spans, point(tx, ty), line_h, font_sz, ctx, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn paint_relationship_curve(
    a: [f32; 2],
    b: [f32; 2],
    ctrl: [f32; 2],
    dashed: bool,
    bidirectional: bool,
    label: Option<&str>,
    color: Hsla,
    cloze_ctx: Option<ClozePaintCtx<'_>>,
    view: View,
    window: &mut Window,
    cx: &mut App,
) {
    let stroke_w = px((1.7 * view.zoom).max(1.1));
    if dashed {
        // Sample clean dashes along the quadratic Bezier curve
        let steps = 28usize;
        let eval = |t: f32| -> [f32; 2] {
            let u = 1. - t;
            [
                u * u * a[0] + 2. * u * t * ctrl[0] + t * t * b[0],
                u * u * a[1] + 2. * u * t * ctrl[1] + t * t * b[1],
            ]
        };
        let mut i = 0;
        while i < steps {
            let t0 = i as f32 / steps as f32;
            let t1 = ((i + 1) as f32 / steps as f32).min(1.);
            let mut pb = PathBuilder::stroke(stroke_w);
            pb.move_to(view.to_screen(eval(t0)));
            pb.line_to(view.to_screen(eval(t1)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
            i += 2;
        }
    } else {
        let mut pb = PathBuilder::stroke(stroke_w);
        pb.move_to(view.to_screen(a));
        pb.curve_to(view.to_screen(b), view.to_screen(ctrl));
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }

    let paint_arrow = |tip: [f32; 2], from_ctrl: [f32; 2], window: &mut Window| {
        let tx = tip[0] - from_ctrl[0];
        let ty = tip[1] - from_ctrl[1];
        let tlen = (tx * tx + ty * ty).sqrt().max(1.);
        let ux = tx / tlen;
        let uy = ty / tlen;
        let alen = 9.;
        let aw = 4.5;
        let p1 = [tip[0] - ux * alen + uy * aw, tip[1] - uy * alen - ux * aw];
        let p2 = [tip[0] - ux * alen - uy * aw, tip[1] - uy * alen + ux * aw];
        let mut ab = PathBuilder::stroke(stroke_w);
        ab.move_to(view.to_screen(p1));
        ab.line_to(view.to_screen(tip));
        ab.line_to(view.to_screen(p2));
        if let Ok(path) = ab.build() {
            window.paint_path(path, color);
        }
    };
    paint_arrow(b, ctrl, window);
    if bidirectional {
        paint_arrow(a, ctrl, window);
    }

    let mid = [0.25 * a[0] + 0.5 * ctrl[0] + 0.25 * b[0], 0.25 * a[1] + 0.5 * ctrl[1] + 0.25 * b[1]];
    let center = view.to_screen(mid);

    // Optional label pill at curve midpoint, or subtle draggable handle dot when unlabeled
    if let Some(text) = label.filter(|s| !s.is_empty()) {
        let font_sz = px((11. * view.zoom).clamp(7., 14.));
        if let Some(cctx) = cloze_ctx {
            let (shaped, hi_ranges, cloze_spans) = shape_rich_single_line(text, font_sz, FontWeight::MEDIUM, color, 0, cctx, window);
            let pw = shaped.width + px(12. * view.zoom);
            let ph = font_sz * 1.6;
            let pill = Bounds::new(point(center.x - pw * 0.5, center.y - ph * 0.5), size(pw, ph));
            window.paint_quad(PaintQuad {
                bounds: pill,
                corner_radii: Corners::all(ph * 0.5),
                background: design::color::popover().into(),
                border_widths: Edges::all(px(1.)),
                border_color: color,
                border_style: BorderStyle::Solid,
            });
            let line_h = font_sz * 1.25;
            paint_shaped_single_line_with_cloze(
                &shaped,
                &hi_ranges,
                &cloze_spans,
                point(pill.origin.x + px(6. * view.zoom), pill.origin.y + (ph - line_h) * 0.5),
                line_h,
                font_sz,
                cctx,
                window,
                cx,
            );
        } else {
            let font = Font { family: crate::theme::DOC_UI_FONT.into(), weight: FontWeight::MEDIUM, ..Default::default() };
            let run = TextRun { len: text.len(), font, color, background_color: None, underline: None, strikethrough: None };
            let shaped = cached_shape_line(window, text, font_sz, &[run]);
            let pw = shaped.width + px(12. * view.zoom);
            let ph = font_sz * 1.6;
            let pill = Bounds::new(point(center.x - pw * 0.5, center.y - ph * 0.5), size(pw, ph));
            window.paint_quad(PaintQuad {
                bounds: pill,
                corner_radii: Corners::all(ph * 0.5),
                background: design::color::popover().into(),
                border_widths: Edges::all(px(1.)),
                border_color: color,
                border_style: BorderStyle::Solid,
            });
            let _ = shaped.paint(point(pill.origin.x + px(6. * view.zoom), pill.origin.y + (ph - font_sz * 1.25) * 0.5), font_sz * 1.25, TextAlign::Left, None, window, cx);
        }
    } else if view.zoom >= 0.45 {
        let r = px((3.5 * view.zoom).clamp(2.5, 5.));
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(point(center.x - r, center.y - r), size(r * 2., r * 2.)),
            corner_radii: Corners::all(r),
            background: design::color::popover().into(),
            border_widths: Edges::all(px(1.2)),
            border_color: color,
            border_style: BorderStyle::Solid,
        });
    }
}

/// Transform parameters for the interactive minimap (maps scene <-> minimap pixels).
#[derive(Clone, Copy, Debug)]
pub struct MinimapTransform {
    pub scale: f32,
    pub ox: f32,
    pub oy: f32,
    /// Fixed world bounds `[min_x, min_y, max_x, max_y]` in scene coordinates, anchored to the map.
    pub world: [f32; 4],
}

pub fn minimap_transform(
    bounds: Bounds<Pixels>,
    layout: &Layout,
    main_bounds: Bounds<Pixels>,
    main_view: View,
) -> MinimapTransform {
    let pad = 8.;
    let [map_min_x, map_min_y, map_max_x, map_max_y] = layout.bounds;
    let map_cx = (map_min_x + map_max_x) * 0.5;
    let map_cy = (map_min_y + map_max_y) * 0.5;
    let map_w = (map_max_x - map_min_x).max(1.);
    let map_h = (map_max_y - map_min_y).max(1.);
    let vp_w = if f32::from(main_bounds.size.width) > 1. {
        f32::from(main_bounds.size.width) / main_view.zoom.max(0.05)
    } else {
        0.
    };
    let vp_h = if f32::from(main_bounds.size.height) > 1. {
        f32::from(main_bounds.size.height) / main_view.zoom.max(0.05)
    } else {
        0.
    };
    // Anchor the minimap world strictly to the map center (independent of pan), sized generously
    // enough to fit both the full map and a full viewport with clean breathing room.
    let world_w = (map_w + 160.).max(vp_w * 1.25).max(1.);
    let world_h = (map_h + 160.).max(vp_h * 1.25).max(1.);
    let min_x = map_cx - world_w * 0.5;
    let max_x = map_cx + world_w * 0.5;
    let min_y = map_cy - world_h * 0.5;
    let max_y = map_cy + world_h * 0.5;

    let bw = (f32::from(bounds.size.width) - pad * 2.).max(1.);
    let bh = (f32::from(bounds.size.height) - pad * 2.).max(1.);
    let scale = (bw / world_w).min(bh / world_h).clamp(0.005, 0.5);
    let ox = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5 - map_cx * scale;
    let oy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5 - map_cy * scale;
    MinimapTransform { scale, ox, oy, world: [min_x, min_y, max_x, max_y] }
}

/// Viewport rectangle `[x1, y1, x2, y2]` projected into minimap pixel coordinates.
pub fn minimap_viewport_rect(tf: MinimapTransform, main_bounds: Bounds<Pixels>, main_view: View) -> Option<[f32; 4]> {
    if f32::from(main_bounds.size.width) <= 1. || f32::from(main_bounds.size.height) <= 1. {
        return None;
    }
    let tl = main_view.to_scene(main_bounds.origin);
    let br = main_view.to_scene(point(
        main_bounds.origin.x + main_bounds.size.width,
        main_bounds.origin.y + main_bounds.size.height,
    ));
    Some([
        tf.ox + tl[0] * tf.scale,
        tf.oy + tl[1] * tf.scale,
        tf.ox + br[0] * tf.scale,
        tf.oy + br[1] * tf.scale,
    ])
}

/// Paint a miniature overview of the mind map with a live viewport frame.
pub fn paint_minimap(
    bounds: Bounds<Pixels>,
    layout: &Layout,
    theme: ThemeKind,
    main_bounds: Bounds<Pixels>,
    main_view: View,
    override_tf: Option<MinimapTransform>,
    window: &mut Window,
) {
    let tf = override_tf.unwrap_or_else(|| minimap_transform(bounds, layout, main_bounds, main_view));

    if let Some(mf) = &layout.matrix_frame {
        let [fx, fy, fw, fh] = mf.rect;
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(point(px(tf.ox + fx * tf.scale), px(tf.oy + fy * tf.scale)), size(px((fw * tf.scale).max(4.)), px((fh * tf.scale).max(4.)))),
            corner_radii: Corners::all(px(2.)),
            background: design::alpha(design::color::background(), if dark() { 0.5 } else { 0.7 }).into(),
            border_widths: Edges::all(px(0.8)),
            border_color: design::alpha(design::color::border(), 0.9),
            border_style: BorderStyle::Solid,
        });
    }

    for n in &layout.nodes {
        let rx = tf.ox + n.x * tf.scale;
        let ry = tf.oy + n.y * tf.scale;
        let rw = (n.w * tf.scale).max(4.);
        let rh = (n.h * tf.scale).max(2.5);
        let col = if n.depth == 0 {
            design::color::primary()
        } else {
            design::alpha(branch_color(theme, n.branch_index), if n.depth == 1 { 0.85 } else { 0.55 })
        };
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(point(px(rx), px(ry)), size(px(rw), px(rh))),
            corner_radii: Corners::all(px(1.5)),
            background: col.into(),
            border_widths: Edges::default(),
            border_color: transparent_black(),
            border_style: BorderStyle::Solid,
        });
    }

    if let Some([raw_x1, raw_y1, raw_x2, raw_y2]) = minimap_viewport_rect(tf, main_bounds, main_view) {
        let inset = 1.5;
        let min_x = f32::from(bounds.origin.x) + inset;
        let min_y = f32::from(bounds.origin.y) + inset;
        let max_x = f32::from(bounds.origin.x + bounds.size.width) - inset;
        let max_y = f32::from(bounds.origin.y + bounds.size.height) - inset;
        let x1 = raw_x1.clamp(min_x, (max_x - 8.).max(min_x));
        let y1 = raw_y1.clamp(min_y, (max_y - 6.).max(min_y));
        let x2 = raw_x2.clamp((x1 + 8.).min(max_x), max_x);
        let y2 = raw_y2.clamp((y1 + 6.).min(max_y), max_y);
        let fg = design::color::foreground();
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(point(px(x1), px(y1)), size(px((x2 - x1).max(2.)), px((y2 - y1).max(2.)))),
            corner_radii: Corners::all(px(3.5)),
            background: design::alpha(fg, if dark() { 0.11 } else { 0.05 }).into(),
            border_widths: Edges::all(px(1.2)),
            border_color: design::alpha(fg, if dark() { 0.55 } else { 0.40 }),
            border_style: BorderStyle::Solid,
        });
    }
}
