//! Pictures decoded for showing (a note's images, a folder page's cards, a 画板's): at the size they
//! are shown, a few at a time off the main thread in the order they are wanted, and let go when
//! unused (`DocImages`), as gpui's own cache never does.

use gpui::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;
use crate::store::Store;
use fdl_core::vfs::PathExt as _;
use std::path::PathBuf;

pub(crate) type Decoded = Result<Arc<RenderImage>, ImageCacheError>;

/// One decode of `path` (a file may be decoded at several sizes). `ready`:
/// when the pixels arrived; `whole`: shown in a window that doesn't report
/// its frames, so its pixels are kept.
pub(crate) struct Slot { path: Option<Arc<Path>>, image: Option<Decoded>, used: Instant, windows: HashMap<WindowId, Instant>, generation: Arc<()>, waiters: Vec<EntityId>, ready: Option<Instant>, whole: bool, wanted: Arc<AtomicU64> }

/// Decoded document pictures (editor and folder page cards). gpui's global asset
/// cache keeps every image it has decoded until the app quits; this one lets go
/// of pictures unused for 30 seconds, or sooner when the offscreen cache
/// exceeds 64 MiB, freeing their pixels and atlas textures. Pictures are
/// decoded at the size they are shown (`picture`), not at the file's, and
/// once on screen keep only their atlas texture (`RenderImage::hollow`).
/// The decodes, sweeps left to release freed memory, and whether the sweep runs: every 2 s while
/// anything is decoded, not at all while nothing is (#497).
pub struct DocImages(Rc<RefCell<HashMap<Resource, Slot>>>, u8, bool);

impl DocImages {
    /// Starts the sweep (from inside an update of the cache: `self.2` is set here).
    fn keep_sweeping(&mut self, cx: &mut App) {
        if std::mem::replace(&mut self.2, true) { return }
        let Some(e) = PICTURES.with(|p| p.get().cloned()) else { return };
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let go_on = e.update(cx, |c, cx| {
                let _s = crate::devtools::span("image-sweep");
                c.sweep(cx);
                c.2 = !c.0.borrow().is_empty() || c.1 > 0 || DECODED.load(std::sync::atomic::Ordering::Relaxed);
                c.2
            });
            if !go_on { break }
        }).detach();
    }
}

#[cfg(not(feature = "hotpatch"))]
thread_local! {
    static PICTURES: std::cell::OnceCell<Entity<DocImages>> = const { std::cell::OnceCell::new() };
    /// When each window last drew a frame.
    static FRAMES: RefCell<HashMap<WindowId, Instant>> = RefCell::default();
    /// The scale factor of the window being drawn.
    static SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(2.) };
    /// File and size behind each `picture` key.
    static KEYS: RefCell<HashMap<SharedUri, (Arc<Path>, u32)>> = RefCell::default();
}
/// The same, kept through a patch: a patched thread local starts empty, and with no cache behind
/// it every picture went blank until a restart.
#[cfg(feature = "hotpatch")]
use kept::{FRAMES, KEYS, PICTURES, SCALE};
#[cfg(feature = "hotpatch")]
mod kept {
    use super::*;
    use crate::hotpatch::Kept;
    pub(super) static PICTURES: Kept<std::cell::OnceCell<Entity<DocImages>>> = Kept::new(std::cell::OnceCell::new);
    pub(super) static FRAMES: Kept<RefCell<HashMap<WindowId, Instant>>> = Kept::new(RefCell::default);
    pub(super) static SCALE: Kept<std::cell::Cell<f32>> = Kept::new(|| std::cell::Cell::new(2.));
    pub(super) static KEYS: Kept<RefCell<HashMap<SharedUri, (Arc<Path>, u32)>>> = Kept::new(RefCell::default);
}

/// Decodes at a time: half the cores, 2 to 4. Each holds a row of the file
/// and the shrunken picture (a JPEG its IDCT output), so the transient stays
/// small while a page of cards still fills about as fast as before.
pub(crate) static DECODERS: std::sync::LazyLock<async_lock::Semaphore> = std::sync::LazyLock::new(|| {
    async_lock::Semaphore::new(std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 4))
});
/// More decoders while a 瀑布流 is on screen (`boost_decoders`): the cores but two, 10 at
/// most in all. A PNG shrinks row by row as it decodes, so each holds little.
pub(crate) static EXTRA: std::sync::LazyLock<async_lock::Semaphore> = std::sync::LazyLock::new(|| {
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    let base = (n / 2).clamp(2, 4);
    async_lock::Semaphore::new(n.saturating_sub(2).clamp(base, 10) - base)
});
/// Until when (`ms`) the extra decoders may run.
pub(crate) static BOOST: AtomicU64 = AtomicU64::new(0);
/// Decodes waiting for a decoder, taken in the order they were asked for (the
/// order pictures paint in, top to bottom), save those a view ranked (`rank_pictures`).
pub(crate) static QUEUE: std::sync::Mutex<Vec<Job>> = std::sync::Mutex::new(Vec::new());
pub(crate) static SEQ: AtomicU64 = AtomicU64::new(0);
/// How soon each file is wanted, as the last view to rank them said: lower first, all before
/// the unranked.
pub(crate) static RANKS: std::sync::Mutex<Option<HashMap<Arc<Path>, u32>>> = std::sync::Mutex::new(None);
/// Each file's last decode shrunk to a few pixels a side, with its mean colour: drawn blurred
/// in its place while it decodes again. Kept past the decodes (a few KiB each), up to `TINY_MAX`.
/// The last field: drawn since its atlas tile last went (`DocImages::sweep`).
pub(crate) static TINY: std::sync::Mutex<Option<HashMap<Arc<Path>, (Arc<RenderImage>, Hsla, Instant, bool)>>> = std::sync::Mutex::new(None);
pub(crate) const TINY_MAX: usize = 4000;
pub(crate) const TINY_SIDE: u32 = 24;
/// A tiny picture not drawn for this long leaves the atlases (its pixels stay here). Tiles a few
/// pixels a side, one per picture a 瀑布流 showed, sat beside the big ones in every texture and
/// kept each from being freed when its big picture went: 2 GB of textures after scrolling
/// through 3,000 pictures, against under 300 MB without them.
pub(crate) const TINY_IN_ATLAS: Duration = Duration::from_secs(2);
/// When each window last drew a frame (`ms`), for the decoders.
pub(crate) static FRAME_MS: std::sync::Mutex<Vec<(WindowId, u64)>> = std::sync::Mutex::new(Vec::new());
pub(crate) static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
pub(crate) fn ms() -> u64 { START.elapsed().as_millis() as u64 }

pub(crate) type Work = Result<(Arc<Path>, u32), std::pin::Pin<Box<dyn std::future::Future<Output = Decoded> + Send>>>;
pub(crate) struct Job { seq: u64, work: Work, slot: std::sync::Weak<()>, wanted: Arc<AtomicU64>, window: WindowId, out: Arc<async_lock::OnceCell<Option<Decoded>>> }

/// Runs the earliest waiting decode, or skips it (None) when its slot is gone
/// or the last frame of its window no longer drew it (scrolled past).
pub(crate) async fn run_next() {
    let extra = if BOOST.load(Ordering::Relaxed) > ms() { EXTRA.try_acquire() } else { None };
    let _permit = match extra { Some(p) => p, None => DECODERS.acquire().await };
    let job = {
        let mut q = QUEUE.lock().unwrap();
        let ranks = RANKS.lock().unwrap();
        let rank = |j: &Job| match (&j.work, ranks.as_ref()) { (Ok((p, _)), Some(r)) => r.get(p).copied().unwrap_or(u32::MAX), _ => u32::MAX };
        q.iter().enumerate().min_by_key(|(_, j)| (rank(j), j.seq)).map(|(i, _)| i).map(|i| q.swap_remove(i))
    };
    let Some(job) = job else { return };
    let frame = FRAME_MS.lock().unwrap().iter().find(|(w, _)| *w == job.window).map_or(0, |f| f.1);
    let skip = job.slot.strong_count() == 0 || job.wanted.load(Ordering::Relaxed) < frame;
    let d = if skip { None } else { Some(match job.work { Ok((p, c)) => decode_kept(&p, c), Err(fut) => fut.await }) };
    if d.is_some() { DECODED.store(true, Ordering::Relaxed); }
    let _ = job.out.set(d).await;
}
/// A decode finished since the last sweep (its buffers are freed by now).
pub(crate) static DECODED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) const UNUSED: Duration = Duration::from_secs(30);

pub fn init_pictures(cx: &mut App) {
    let e = cx.new(|_| DocImages(Rc::default(), 0, false));
    PICTURES.with(|p| { let _ = p.set(e); });
}

/// Called once per frame from the window root.
pub fn frame_drawn(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    FRAMES.with(|f| f.borrow_mut().insert(id, Instant::now()));
    { let mut f = FRAME_MS.lock().unwrap(); let t = ms(); match f.iter_mut().find(|(w, _)| *w == id) { Some(e) => e.1 = t, None => f.push((id, t)) } }
    SCALE.with(|s| s.set(window.scale_factor()));
    // Hollow pictures this window couldn't draw (a new window, or its atlas
    // was rebuilt): decode them again.
    let missing = window.take_missing_images();
    if missing.is_empty() { return }
    let Some(e) = PICTURES.with(|p| p.get().cloned()) else { return };
    let map = e.read(cx).0.clone();
    let mut map = map.borrow_mut();
    let keys: Vec<Resource> = map.iter().filter(|(_, s)| matches!(&s.image, Some(Ok(im)) if im.is_hollow() && missing.contains(&im.id))).map(|(r, _)| r.clone()).collect();
    for r in keys {
        if let Some(Slot { image: Some(Ok(im)), .. }) = map.remove(&r) { cx.defer(move |cx| cx.drop_image(im, None)); }
    }
}

/// devtools: take every hollow picture out of this window's atlas and draw a
/// frame, as a rebuilt atlas (Windows device loss) would. Returns how many.
#[cfg(feature = "devtools")]
pub fn forget_uploads(window: &mut Window, cx: &mut App) -> usize {
    let Some(e) = PICTURES.with(|p| p.get().cloned()) else { return 0 };
    let map = e.read(cx).0.clone();
    let ims: Vec<_> = map.borrow().values().filter_map(|s| match &s.image { Some(Ok(im)) if im.is_hollow() => Some(im.clone()), _ => None }).collect();
    for im in &ims { let _ = window.drop_image(im.clone()); }
    window.refresh();
    ims.len()
}

/// Device pixels to decode for a long edge of `px`: rounded up to a step, so
/// resizing an image re-decodes it now and then, not every frame. 0 is the
/// file's own size.
pub(crate) fn cap(px: f32) -> u32 {
    if px.is_nan() || px <= 0. || px >= 8192. { return 0 }
    let step = if px <= 1024. { 128. } else { 512. };
    ((px / step).ceil() * step) as u32
}

/// A document picture, decoded for a long edge of `long` logical pixels in the
/// window being drawn (0: the file's full size, for the viewer). Layout still
/// sees the file's own pixel size.
pub fn picture(path: &Path, long: f32) -> Img {
    let cap = cap(long * SCALE.with(|s| s.get()));
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    KEYS.with(|k| { k.borrow_mut().entry(uri.clone()).or_insert_with(|| (Arc::from(path), cap)); });
    let im = img(uri);
    match PICTURES.with(|p| p.get().cloned()) { Some(e) => im.image_cache(&e).load_visible_only(), None => im }
}

/// `picture`, loaded whenever it is laid out, on screen or not: a 瀑布流's cards just past the
/// view decode before they come into it.
pub fn picture_eager(path: &Path, long: f32) -> Img {
    let cap = cap(long * SCALE.with(|s| s.get()));
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    KEYS.with(|k| { k.borrow_mut().entry(uri.clone()).or_insert_with(|| (Arc::from(path), cap)); });
    let im = img(uri);
    match PICTURES.with(|p| p.get().cloned()) { Some(e) => im.image_cache(&e), None => im }
}

/// A board's image file (`board::render`), painted by hand: the pixels
/// straight from the picture cache, decoded for a long edge of `long`
/// logical pixels; None until they arrive (the view being painted is
/// notified then).
pub fn board_picture(path: &Path, long: f32, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let cap = cap(long * window.scale_factor());
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    KEYS.with(|k| { k.borrow_mut().entry(uri.clone()).or_insert_with(|| (Arc::from(path), cap)); });
    let e = PICTURES.with(|p| p.get().cloned())?;
    e.update(cx, |c, cx| c.load(&Resource::Uri(uri), window, cx))?.ok()
}

/// The extra decoders run for the next second: a 瀑布流 asks each frame it is drawn.
pub fn boost_decoders() { BOOST.store(ms() + 1000, Ordering::Relaxed); }

/// Which pictures a view wants first, lowest first (a 瀑布流: those on screen, nearest the
/// middle, then those coming). Replaces the last ranking.
pub fn rank_pictures(ranks: HashMap<Arc<Path>, u32>) { *RANKS.lock().unwrap() = Some(ranks); }

/// `path`'s last decode a few pixels a side, to draw stretched (soft as a blur) while it
/// decodes, and its mean colour.
pub fn tiny(path: &Path) -> Option<(Arc<RenderImage>, Hsla)> {
    let mut t = TINY.lock().unwrap();
    let e = t.as_mut()?.get_mut(path)?;
    e.2 = Instant::now();
    e.3 = true;
    Some((e.0.clone(), e.1))
}

/// When the picture `picture(path, long)` draws arrived: None while nothing of it is decoded,
/// long ago when another size of it stands in.
pub fn picture_ready(path: &Path, long: f32, cx: &App) -> Option<Instant> {
    let cap = cap(long * SCALE.with(|s| s.get()));
    let uri = SharedUri::from(format!("docpic:{cap}:{}", path.display()));
    let e = PICTURES.with(|p| p.get().cloned())?;
    let map = e.read(cx).0.clone();
    let map = map.borrow();
    if let Some(s) = map.get(&Resource::Uri(uri)) && s.image.is_some() { return Some(s.ready.unwrap_or(*START)) }
    map.values().any(|s| s.path.as_deref() == Some(path) && matches!(s.image, Some(Ok(_)))).then_some(*START)
}

/// Decodes `path` with its long edge at most `cap` pixels (0: as is), keeping a few pixels of
/// it for `tiny`.
pub(crate) fn decode_kept(path: &Path, cap: u32) -> Decoded {
    if let Some(moving) = animation(path, cap) { return Ok(moving) }
    let (im, w, _) = shrunk(path, cap)?;
    if cap > 0 {
        let mut t = im.thumbnail(TINY_SIDE, TINY_SIDE).into_rgba8();
        let n = (t.width() * t.height()).max(1) as u64;
        let sum = t.pixels().fold([0u64; 3], |s, p| [s[0] + p[0] as u64, s[1] + p[1] as u64, s[2] + p[2] as u64]);
        let mean: Hsla = gpui::Rgba { r: (sum[0] / n) as f32 / 255., g: (sum[1] / n) as f32 / 255., b: (sum[2] / n) as f32 / 255., a: 1. }.into();
        for px in t.as_chunks_mut::<4>().0 { px.swap(0, 2); }
        let small = Arc::new(RenderImage::new(vec![image::Frame::new(t)]));
        TINY.lock().unwrap().get_or_insert_with(HashMap::new).insert(Arc::from(path), (small, mean, Instant::now(), false));
    }
    finish(im, w)
}

/// A GIF or animated WebP with its frames (#674: only its first showed), each with its long edge at most `cap`,
/// as a still one is. None for any other file, told by its first bytes, and for one whose frames don't
/// all read: its first is shown then, as a still.
fn animation(path: &Path, cap: u32) -> Option<Arc<RenderImage>> {
    let mut head = [0u8; 21];
    std::io::Read::read_exact(&mut fdl_core::vfs::File::open(path).ok()?, &mut head).ok()?;
    // Remote cache names are hashes with no extension (#798).
    if head.starts_with(b"GIF89a") || head.starts_with(b"GIF87a") {
        let bytes = fdl_core::vfs::read(path).ok()?;
        return animation_frames(image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?, cap);
    }
    // The extended header's flags: 0x02 is the animation's.
    if !(head.starts_with(b"RIFF") && &head[8..16] == b"WEBPVP8X" && head[20] & 0x02 != 0) { return None }
    let bytes = fdl_core::vfs::read(path).ok()?;
    let mut d = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(&bytes)).ok()?;
    if !d.has_animation() { return None }
    let _ = d.set_background_color(image::Rgba([0, 0, 0, 0]));
    animation_frames(d, cap)
}

fn animation_frames<'a>(d: impl image::ImageDecoder + image::AnimationDecoder<'a>, cap: u32) -> Option<Arc<RenderImage>> {
    let (w, h) = d.dimensions();
    let k = if cap > 0 { (cap as f64 / w.max(h).max(1) as f64).min(1.) } else { 1. };
    let (sw, sh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let mut frames = vec![];
    for f in d.into_frames() {
        let f = f.ok()?;
        let delay = f.delay();
        let mut im = f.into_buffer();
        if k < 1. { im = image::imageops::thumbnail(&im, sw, sh); }
        for px in im.as_chunks_mut::<4>().0 { px.swap(0, 2); }
        frames.push(image::Frame::from_parts(im, 0, 0, delay));
    }
    if frames.is_empty() { return None }
    Some(Arc::new(RenderImage::new(frames).with_scale_factor(sw as f32 / w.max(1) as f32)))
}

/// The shrunken image keeps the file's size for layout through its scale factor.
pub(crate) fn finish(im: image::DynamicImage, w: u32) -> Decoded {
    let mut rgba = im.into_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 { px.swap(0, 2); }
    let scale = rgba.width() as f32 / w.max(1) as f32;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]).with_scale_factor(scale)))
}

/// `path`'s pixels as straight RGBA, the long edge at most `cap` (0: as
/// is), shrunk while decoding as `decode` does (board image sources).
pub fn decode_rgba(path: &Path, cap: u32) -> Option<image::RgbaImage> { shrunk(path, cap).ok().map(|(im, _, _)| im.into_rgba8()) }

/// A photo's EXIF orientation (#515): a phone stores a portrait shot landscape and says how to turn
/// it. A JPEG's comes from its APP1 `Exif` segment (the `image` crate here has no JPEG decoder of its
/// own), a TIFF's from its decoder. A PNG's `eXIf` is left alone: PNGs decode row by row
/// (`decode_png`), never turned, and their size must say the same.
pub(crate) fn orientation_of(bytes: &[u8]) -> image::metadata::Orientation {
    use image::{ImageDecoder as _, metadata::Orientation};
    let o = if bytes.starts_with(&[0xFF, 0xD8]) { jpeg_exif(bytes).and_then(Orientation::from_exif_chunk) }
        else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") { image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok().and_then(|r| r.into_decoder().ok()).and_then(|mut d| d.orientation().ok()) }
        else { None };
    o.unwrap_or(Orientation::NoTransforms)
}

/// A JPEG's Exif data (from its TIFF header on), walking the segments before the scan.
pub(crate) fn jpeg_exif(b: &[u8]) -> Option<&[u8]> {
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let (marker, len) = (b[i + 1], u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize);
        if marker == 0xDA || len < 2 { return None }
        let seg = b.get(i + 4..i + 2 + len)?;
        if marker == 0xE1 && let Some(tiff) = seg.strip_prefix(b"Exif\0\0") { return Some(tiff) }
        i += 2 + len;
    }
    None
}

/// The small copy a camera keeps in a JPEG's Exif data (`tiff`, from its TIFF header on): where the
/// second directory's JPEGInterchangeFormat (0x0201) and its length (0x0202) point.
pub(crate) fn exif_thumb(tiff: &[u8]) -> Option<&[u8]> {
    let le = match tiff.get(..4)? { b"II*\0" => true, b"MM\0*" => false, _ => return None };
    let u16_at = |i: usize| tiff.get(i..i + 2).map(|b| { let b = [b[0], b[1]]; (if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }) as usize });
    let u32_at = |i: usize| tiff.get(i..i + 4).map(|b| { let b = [b[0], b[1], b[2], b[3]]; (if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }) as usize });
    let first = u32_at(4)?;
    let second = u32_at(first.checked_add(2 + u16_at(first)? * 12)?)?;
    if second == 0 { return None }
    let tag = |t: usize| (0..u16_at(second)?).map(|i| second + 2 + i * 12).find(|&e| u16_at(e) == Some(t)).and_then(|e| u32_at(e + 8));
    let (at, len) = (tag(0x0201)?, tag(0x0202)?);
    tiff.get(at..at.checked_add(len)?).filter(|b| b.starts_with(&[0xFF, 0xD8]))
}

/// A photo's own small copy, turned as the photo is: read from the file's head in a millisecond or
/// two, to stand in while a twelve-megapixel one decodes. None for a file without one, and for one
/// of another shape (some cameras pad theirs to 4:3).
pub(crate) fn camera_thumb(path: &Path) -> Option<image::DynamicImage> {
    let (pw, ph) = shown_dims(path)?;
    let mut head = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(fdl_core::vfs::File::open(path).ok()?, 128 * 1024), &mut head).ok()?;
    if !head.starts_with(&[0xFF, 0xD8]) { return None }
    let thumb = exif_thumb(jpeg_exif(&head)?)?;
    let (mut im, _, _) = std::panic::catch_unwind(|| decode_jpeg(thumb, 512)).ok().flatten()?;
    im.apply_orientation(orientation_of(&head));
    let (a, b) = (im.width() as f32 / im.height().max(1) as f32, pw as f32 / ph.max(1) as f32);
    ((a / b - 1.).abs() < 0.04).then_some(im)
}

/// An orientation that turns the picture a quarter: its width and height swap.
pub(crate) fn turns(o: image::metadata::Orientation) -> bool {
    use image::metadata::Orientation::*;
    matches!(o, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH)
}

/// `path`'s size as shown, its EXIF orientation applied (a header and the Exif segment read, not
/// the pixels).
pub(crate) fn shown_dims(path: &Path) -> Option<(u32, u32)> {
    let f = fdl_core::vfs::File::open(path).ok()?;
    let (w, h) = image::ImageReader::new(std::io::BufReader::new(f)).with_guessed_format().ok()?.into_dimensions().ok()?;
    let mut head = vec![];
    if let Ok(f) = fdl_core::vfs::File::open(path) { let _ = std::io::Read::read_to_end(&mut std::io::Read::take(f, 256 * 1024), &mut head); }
    Some(if turns(orientation_of(&head)) { (h, w) } else { (w, h) })
}

/// `path` decoded whole and turned as its EXIF says.
pub(crate) fn decode_shown(path: &Path) -> Option<image::DynamicImage> {
    let bytes = fdl_core::vfs::read(path).ok()?;
    let mut im = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?.decode().ok()?;
    im.apply_orientation(orientation_of(&bytes));
    Some(im)
}

/// `path` decoded with its long edge at most `cap` (0: as is), with the
/// file's own size (as shown: a photo's EXIF orientation applied, #515).
pub(crate) fn shrunk(path: &Path, cap: u32) -> Result<(image::DynamicImage, u32, u32), ImageCacheError> {
    // A PNG streams from the file, never read whole.
    let (im, w, h) = match if cap > 0 { decode_png(path, cap) } else { None } {
        Some(p) => p,
        None => {
            let bytes = fdl_core::vfs::read(path)?;
            // a board's SVG picture (from excalidraw.com): drawn at its own size, or shrunk to `cap`
            if is_svg(&bytes) { return svg_pixels(&bytes, cap).ok_or(ImageCacheError::Other(Arc::new(anyhow::anyhow!("svg")))); }
            let format = image::guess_format(&bytes)?;
            let jpeg = if format == image::ImageFormat::Jpeg && cap > 0 {
                std::panic::catch_unwind(|| decode_jpeg(&bytes, cap)).ok().flatten()
            } else { None };
            let (mut im, w, h) = match jpeg {
                Some(j) => j,
                None => { let im = image::load_from_memory_with_format(&bytes, format)?; let (w, h) = (im.width(), im.height()); (im, w, h) }
            };
            let o = orientation_of(&bytes);
            im.apply_orientation(o);
            if turns(o) { (im, h, w) } else { (im, w, h) }
        }
    };
    let long = w.max(h);
    // Shrink before adding alpha: a JPEG decodes to 3 bytes a pixel.
    let im = if cap > 0 && im.width().max(im.height()) > cap {
        let k = cap as f64 / long as f64;
        let small = im.thumbnail_exact(((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
        drop(im);
        small
    } else { im };
    Ok((im, w, h))
}

/// SVG source (a board picture's `image/svg+xml`): it opens with `<svg` or
/// an XML prolog / comment / doctype before one.
pub(crate) fn is_svg(bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let t = head.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("<svg") || ((t.starts_with("<?xml") || t.starts_with("<!--") || t.starts_with("<!DOCTYPE")) && head.contains("<svg"))
}

/// An SVG drawn into pixels: at its own size, the long edge at most `cap`
/// (0: as is, but never past 4096); with its own size, as `shrunk` returns.
/// Text in it uses the system fonts (loaded once).
pub(crate) fn svg_pixels(bytes: &[u8], cap: u32) -> Option<(image::DynamicImage, u32, u32)> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let mut o = usvg::Options { fontdb: FONTS.get_or_init(|| { let mut db = usvg::fontdb::Database::new(); db.load_system_fonts(); Arc::new(db) }).clone(), ..Default::default() };
    o.resources_dir = None;
    let tree = usvg::Tree::from_data(bytes, &o).ok()?;
    let size = tree.size();
    let (w, h) = (size.width().ceil().max(1.) as u32, size.height().ceil().max(1.) as u32);
    let limit = if cap > 0 { cap } else { 4096 };
    let k = (limit as f32 / w.max(h) as f32).min(1.);
    let mut pm = tiny_skia::Pixmap::new(((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(pm.width() as f32 / size.width(), pm.height() as f32 / size.height()), &mut pm.as_mut());
    let px: Vec<u8> = pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    Some((image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(pm.width(), pm.height(), px)?), w, h))
}

/// A PNG shrunk row by row as it decodes (box filter, alpha-weighted), so only
/// a row of the file and a row of sums are ever held, never the full image.
/// With the file's own size; None for what is left to `image` (interlaced,
/// or not larger than `cap`).
pub(crate) fn decode_png(path: &Path, cap: u32) -> Option<(image::DynamicImage, u32, u32)> {
    let mut d = png::Decoder::new(std::io::BufReader::new(fdl_core::vfs::File::open(path).ok()?));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().ok()?;
    let info = r.info();
    let (w, h) = (info.width, info.height);
    if info.interlaced || w.max(h) <= cap { return None }
    let k = cap as f64 / w.max(h) as f64;
    let (tw, th) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let n = match r.output_color_type() { (png::ColorType::Grayscale, _) => 1, (png::ColorType::GrayscaleAlpha, _) => 2, (png::ColorType::Rgb, _) => 3, (png::ColorType::Rgba, _) => 4, _ => return None };
    let col: Vec<u32> = (0..w).map(|x| (x as u64 * tw as u64 / w as u64) as u32).collect();
    // Per output pixel: alpha-weighted r, g, b, then alpha and pixel count.
    let mut sum = vec![[0u64; 5]; tw as usize];
    let mut out = vec![0u8; tw as usize * th as usize * 4];
    let flush = |sum: &mut [[u64; 5]], row: &mut [u8]| {
        for (s, px) in sum.iter_mut().zip(row.as_chunks_mut::<4>().0) {
            for c in 0..3 { if let Some(v) = (s[c] + s[3] / 2).checked_div(s[3]) { px[c] = v as u8; } }
            if let Some(a) = (s[3] + s[4] / 2).checked_div(s[4]) { px[3] = a as u8; }
            *s = [0; 5];
        }
    };
    let mut oy = 0;
    for y in 0..h {
        let ty = (y as u64 * th as u64 / h as u64) as u32;
        if ty != oy { flush(&mut sum, &mut out[(oy * tw * 4) as usize..((oy + 1) * tw * 4) as usize]); oy = ty; }
        let row = r.next_row().ok()??;
        for (x, p) in row.data().chunks_exact(n).enumerate() {
            let (v, a) = match n { 1 => ([p[0]; 3], 255), 2 => ([p[0]; 3], p[1]), 3 => ([p[0], p[1], p[2]], 255), _ => ([p[0], p[1], p[2]], p[3]) };
            let s = &mut sum[col[x] as usize];
            let a = a as u64;
            for c in 0..3 { s[c] += v[c] as u64 * a; }
            s[3] += a;
            s[4] += 1;
        }
    }
    flush(&mut sum, &mut out[(oy * tw * 4) as usize..((oy + 1) * tw * 4) as usize]);
    Some((image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(tw, th, out)?), w, h))
}

/// A JPEG shrunk while it decodes (the IDCT outputs 1/2, 1/4 or 1/8 of each
/// block), so a photo never sits in memory at full size. With the file's own
/// size; None for what is left to `image` (CMYK, 16-bit).
pub(crate) fn decode_jpeg(bytes: &[u8], cap: u32) -> Option<(image::DynamicImage, u32, u32)> {
    use jpeg_decoder::{Decoder, PixelFormat};
    let mut d = Decoder::new(bytes);
    d.read_info().ok()?;
    let info = d.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    if w.max(h) > cap {
        // The IDCT only halves; a step up to 15% under the cap is close enough
        // (a 4032 px photo at a 2048 cap decodes at 2016, not in full).
        let k = cap as f64 * 0.85 / w.max(h) as f64;
        d.scale(((w as f64 * k).ceil() as u16).max(1), ((h as f64 * k).ceil() as u16).max(1)).ok()?;
    }
    let pixels = d.decode().ok()?;
    let out = d.info()?;
    let (ow, oh) = (out.width as u32, out.height as u32);
    let im = match out.pixel_format {
        PixelFormat::RGB24 => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(ow, oh, pixels)?),
        PixelFormat::L8 => image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(ow, oh, pixels)?),
        _ => return None,
    };
    Some((im, w, h))
}

impl DocImages {
    /// Protects pictures used by any live window; ages out the rest in LRU
    /// order. A decode at another size of a picture on screen goes at once.
    fn sweep(&mut self, cx: &mut App) {
        let now = Instant::now();
        let live = cx.windows();
        let mut hollowed = 0;
        let gone: Vec<Arc<RenderImage>> = FRAMES.with(|f| {
            let mut f = f.borrow_mut();
            f.retain(|id, _| live.iter().any(|w| w.window_id() == *id));
            let mut map = self.0.borrow_mut();
            let mut cold = Vec::new();
            let mut on_screen = std::collections::HashSet::new();
            let mut bytes = 0usize;
            for (r, s) in map.iter_mut() {
                s.windows.retain(|id, _| f.contains_key(id));
                let shown = s.windows.iter().any(|(id, used)| f.get(id).is_some_and(|t| used >= t));
                if shown {
                    if let (Some(p), Some(Ok(_))) = (&s.path, &s.image) { on_screen.insert(p.clone()); }
                    // Drawn by every window since the pixels arrived: they are
                    // in the atlases, which never read them again.
                    if let (Some(Ok(im)), Some(ready)) = (&s.image, s.ready)
                        && !s.whole && !s.windows.is_empty() && s.windows.values().all(|used| *used > ready)
                        && let Some(h) = im.hollow() {
                        hollowed += 1;
                        s.image = Some(Ok(Arc::new(h)));
                    }
                    continue
                }
                // What it holds in the atlas, by its size: a hollowed picture has no pixels left
                // here, and counted as nothing it never pushed the cache past its cap (a 瀑布流
                // scrolled through 3,000 pictures kept 2 GB of textures).
                let size = match &s.image {
                    Some(Ok(im)) => (0..im.frame_count().max(1)).map(|i| { let z = im.size(i); z.width.0.max(0) as usize * z.height.0.max(0) as usize * 4 }).sum(),
                    _ => 0,
                };
                bytes += size;
                cold.push((r.clone(), s.used, size, s.path.clone()));
            }
            cold.sort_by_key(|(_, used, _, _)| *used);
            let mut out = Vec::new();
            for (r, used, size, path) in cold {
                let superseded = path.is_some_and(|p| on_screen.contains(&p));
                if !superseded && now - used < UNUSED && bytes <= 64 * 1024 * 1024 { continue }
                bytes = bytes.saturating_sub(size);
                if let Some(Slot { image: Some(Ok(im)), .. }) = map.remove(&r) { out.push(im); }
            }
            out
        });
        if !gone.is_empty() || hollowed > 0 || DECODED.swap(false, std::sync::atomic::Ordering::Relaxed) { self.1 = 3; }
        for im in gone { cx.drop_image(im, None); }
        // The fewest-used tiny pictures past their cap go, a tenth at a time.
        let old: Vec<Arc<RenderImage>> = {
            let mut t = TINY.lock().unwrap();
            let mut old = match t.as_mut().filter(|t| t.len() > TINY_MAX) {
                Some(t) => {
                    let mut by: Vec<(Arc<Path>, Instant)> = t.iter().map(|(p, e)| (p.clone(), e.2)).collect();
                    by.sort_by_key(|(_, u)| *u);
                    by.into_iter().take(TINY_MAX / 10).filter_map(|(p, _)| t.remove(&p).map(|e| e.0)).collect()
                }
                None => vec![],
            };
            // And those no longer drawn leave the atlases, kept here for the next time.
            for e in t.iter_mut().flat_map(|t| t.values_mut()).filter(|e| e.3 && now - e.2 > TINY_IN_ATLAS) { e.3 = false; old.push(e.0.clone()); }
            old
        };
        for im in old { cx.drop_image(im, None); }
        // Command buffers can release their last references after this sweep.
        if self.1 > 0 { self.1 -= 1; release_freed(); }
    }

    /// Forgets every decode of one file, so the next frame decodes it again.
    pub(crate) fn remove(path: &Path, cx: &mut App) {
        let Some(e) = PICTURES.with(|p| p.get().cloned()) else { return };
        let map = e.read(cx).0.clone();
        let mut map = map.borrow_mut();
        let keys: Vec<Resource> = map.iter().filter(|(_, s)| s.path.as_deref() == Some(path)).map(|(r, _)| r.clone()).collect();
        for r in keys {
            if let Some(Slot { image: Some(Ok(im)), .. }) = map.remove(&r) { cx.defer(move |cx| cx.drop_image(im, None)); }
        }
    }

    /// While a picture decodes at a new size, another size of it stands in.
    fn stand_in(map: &mut HashMap<Resource, Slot>, path: &Option<Arc<Path>>, window: Option<(WindowId, Instant)>) -> Option<Decoded> {
        let path = path.as_ref()?;
        let s = map.values_mut().filter(|s| s.path.as_ref() == Some(path) && matches!(s.image, Some(Ok(_))))
            .max_by_key(|s| s.image.as_ref().and_then(|i| i.as_ref().ok()).map_or(0, |i| i.size(0).width.0))?;
        if let Some((id, t)) = window { s.used = t; s.windows.insert(id, t); }
        s.image.clone()
    }
}

/// macOS keeps freed large blocks dirty for reuse, still counted in the
/// footprint; hands them back to the system.
pub(crate) fn release_freed() {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" { fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize; }
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

pub(crate) fn key_of(r: &Resource) -> Option<(Arc<Path>, u32)> {
    let Resource::Uri(u) = r else { return None };
    KEYS.with(|k| k.borrow().get(u).cloned())
}

impl ImageCache for DocImages {
    fn peek(&self, r: &Resource) -> Option<Decoded> {
        let mut map = self.0.borrow_mut();
        if let Some(Some(d)) = map.get(r).map(|s| s.image.clone()) { return Some(d) }
        let path = map.get(r).map_or_else(|| key_of(r).map(|k| k.0), |s| s.path.clone());
        Self::stand_in(&mut map, &path, None)
    }
    fn load(&mut self, r: &Resource, window: &mut Window, cx: &mut App) -> Option<Decoded> {
        let id = window.window_handle().window_id();
        let now = Instant::now();
        let untracked = FRAMES.with(|f| !f.borrow().contains_key(&id));
        if let Some(s) = self.0.borrow_mut().get_mut(r) {
            s.used = now;
            s.windows.insert(id, s.used);
            s.whole |= untracked;
            s.wanted.store(ms(), Ordering::Relaxed);
            if s.image.is_some() { return s.image.clone() }
            if !s.waiters.contains(&window.current_view()) { s.waiters.push(window.current_view()); }
        } else {
            let key = key_of(r);
            let generation = Arc::new(());
            let wanted = Arc::new(AtomicU64::new(if untracked { u64::MAX } else { ms() }));
            self.keep_sweeping(cx);
            self.0.borrow_mut().insert(r.clone(), Slot { path: key.as_ref().map(|k| k.0.clone()), image: None, used: now, windows: HashMap::from([(id, now)]), generation: generation.clone(), waiters: vec![window.current_view()], ready: None, whole: untracked, wanted: wanted.clone() });
            let generation = Arc::downgrade(&generation);
            // Animated GIFs keep all their frames at full size (gpui's loader); cached GIFs and WebPs in animation.
            let gif = key.as_ref().is_some_and(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")));
            let work: Work = match key {
                Some((p, c)) if !gif => Ok((p, c)),
                Some((p, _)) => Err(Box::pin(<ImgResourceLoader as Asset>::load(Resource::Path(p), cx))),
                None => Err(Box::pin(<ImgResourceLoader as Asset>::load(r.clone(), cx))),
            };
            let out = Arc::new(async_lock::OnceCell::new());
            QUEUE.lock().unwrap().push(Job { seq: SEQ.fetch_add(1, Ordering::Relaxed), work, slot: generation.clone(), wanted, window: id, out: out.clone() });
            cx.background_executor().spawn(run_next()).detach();
            let (map, r) = (self.0.clone(), r.clone());
            cx.spawn(async move |cx| {
                let d = out.wait().await.clone();
                let mut map = map.borrow_mut();
                // Still wanted (not removed for a retry meanwhile)?
                if let Some(s) = map.get_mut(&r) && generation.ptr_eq(&Arc::downgrade(&s.generation)) {
                    match d {
                        Some(d) => {
                            s.image = Some(d);
                            s.ready = Some(Instant::now());
                            cx.update(|cx| { for view in s.waiters.drain(..) { cx.notify(view); } });
                        }
                        // Skipped as off screen: asked for again when drawn. A view
                        // reused from the last frame may still show it (the frame
                        // that looked newer just didn't paint it), so its views
                        // draw again and ask once more if it is there.
                        None => {
                            let waiters = map.remove(&r).map(|s| s.waiters).unwrap_or_default();
                            cx.update(|cx| { for view in waiters { cx.notify(view); } });
                        }
                    }
                }
                drop(map);
                // Decoding leaves big freed buffers behind (the file, RGB rows).
                release_freed();
            }).detach();
        }
        let mut map = self.0.borrow_mut();
        let path = map.get(r).and_then(|s| s.path.clone());
        Self::stand_in(&mut map, &path, Some((id, now)))
    }
}

// ---- pictures taken in: pasted, picked or dropped, copied into the library's assets

pub(crate) const FORMATS: [&str; 6] = ["jpeg", "jpg", "png", "gif", "webp", "bmp"];

/// What a picture block can be made of: `FORMATS`, and SVG, kept as a PNG drawn from it (#648).
pub(crate) fn takes(ext: &str) -> bool { FORMATS.contains(&ext) || is_svg_ext(ext) }

pub(crate) fn is_svg_ext(ext: &str) -> bool { matches!(ext, "svg" | "svg+xml") }

pub(crate) const MAX_BYTES: u64 = 20 * 1024 * 1024;

pub(crate) const BAD_FORMAT: &str = "图片格式仅支持 jpeg、jpg、png、gif、webp、bmp";

pub(crate) const BAD_DIMS: &str = "识别图片宽高失败";

pub(crate) const TOO_BIG: &str = "上传图片大小不能超过 20 MB";

/// macOS screenshots may only offer TIFF. Store those as lossless PNG;
/// other clipboard formats keep their original bytes (including animation).
pub(crate) fn clipboard_image_data(img: &gpui::Image) -> Result<(std::borrow::Cow<'_, [u8]>, &'static str), &'static str> {
    if img.bytes.len() as u64 > MAX_BYTES { return Err(TOO_BIG); }
    let ext = match img.format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::Webp => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Svg => "svg",
        ImageFormat::Ico | ImageFormat::Pnm => return Err(BAD_FORMAT),
        ImageFormat::Tiff => {
            let im = image::ImageReader::with_format(std::io::Cursor::new(&img.bytes), image::ImageFormat::Tiff)
                .decode().map_err(|_| BAD_DIMS)?;
            let mut png = std::io::Cursor::new(Vec::new());
            im.write_to(&mut png, image::ImageFormat::Png).map_err(|_| BAD_DIMS)?;
            return Ok((std::borrow::Cow::Owned(png.into_inner()), "png"));
        }
    };
    Ok((std::borrow::Cow::Borrowed(&img.bytes), ext))
}

/// Checks picked or pasted image bytes and copies them into the top-level folder's `.assets/` (a
/// 画板's pictures; a page's go where `Editor::files_dir` says, `store_image_in`); an image with a `name` (a picked or dropped file) is kept
/// as `<8 hex>-<name>.<ext>`, so its name survives in the library and in the
/// copy beside a Markdown file. A pasted one is just `<uuid>.<ext>`.
pub(crate) fn store_image_named(bytes: &[u8], ext: &str, name: Option<&str>) -> Result<PathBuf, &'static str> { store_image_in(&Store::assets_dir(), bytes, ext, name) }

/// `store_image_named` into `assets`: an import names the library it writes to, never the one in front.
pub(crate) fn store_image_in(assets: &Path, bytes: &[u8], ext: &str, name: Option<&str>) -> Result<PathBuf, &'static str> {
    let mut ext = ext.to_ascii_lowercase();
    if !takes(&ext) {
        return Err(BAD_FORMAT);
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Err(TOO_BIG);
    }
    let drawn;
    let bytes = if is_svg_ext(&ext) {
        drawn = svg_to_png(bytes)?;
        ext = "png".into();
        &drawn[..]
    } else { bytes };
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .ok_or(BAD_DIMS)?;
    let id = uuid::Uuid::new_v4().to_string();
    let name: Option<String> = name.map(|n| n.chars().map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c }).take(80).collect::<String>())
        .map(|n| n.trim().trim_start_matches('.').to_string()).filter(|n| !n.is_empty());
    let file = match name { Some(n) => format!("{}-{n}.{ext}", &id[..8]), None => format!("{id}.{ext}") };
    let _ = fdl_core::vfs::create_dir_all(assets);
    let path = assets.join(file);
    fdl_core::vfs::write(&path, bytes).map_err(|_| BAD_DIMS)?;
    Ok(path)
}

pub(crate) fn is_local_image_file(p: &Path) -> bool {
    let ext = p.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
    p.fs_is_absolute() && takes(&ext) && p.fs_is_file()
}

/// An SVG drawn as a PNG (#648): twice its size, at least 512 and at most 4096 pixels on its longer
/// side, so it stays sharp shown at its own size on a Retina screen.
pub(crate) fn svg_to_png(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let tree = svg_tree(bytes).ok_or(BAD_DIMS)?;
    // Nothing drawn (a lazy page's placeholder): no picture.
    if !tree.root().has_children() { return Err(BAD_DIMS) }
    let size = tree.size();
    let long = size.width().max(size.height());
    if long < 1. { return Err(BAD_DIMS) }
    let scale = (2. * long).clamp(512., 4096.) / long;
    let (w, h) = (((size.width() * scale).round() as u32).max(1), ((size.height() * scale).round() as u32).max(1));
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or(BAD_DIMS)?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia keeps premultiplied alpha; a PNG wants it straight.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut px[..3] { *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8 }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_raw(w, h, rgba).ok_or(BAD_DIMS)?.write_to(&mut png, image::ImageFormat::Png).map_err(|_| BAD_DIMS)?;
    Ok(png.into_inner())
}

pub(crate) fn svg_tree(bytes: &[u8]) -> Option<resvg::usvg::Tree> {
    let opt = resvg::usvg::Options { fontdb: svg_fonts(), ..Default::default() };
    resvg::usvg::Tree::from_data(bytes, &opt).ok()
}

/// The fonts an SVG's text is drawn in: the system's, read once, on the first SVG.
pub(crate) fn svg_fonts() -> std::sync::Arc<resvg::usvg::fontdb::Database> {
    static DB: std::sync::OnceLock<std::sync::Arc<resvg::usvg::fontdb::Database>> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        std::sync::Arc::new(db)
    }).clone()
}

/// An SVG's own size, in points.
pub(crate) fn svg_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let opt = resvg::usvg::Options::default();
    let s = resvg::usvg::Tree::from_data(bytes, &opt).ok()?.size();
    (s.width() >= 1. && s.height() >= 1.).then(|| (s.width(), s.height()))
}
