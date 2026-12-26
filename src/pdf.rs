//! The pages of a PDF, drawn to PNGs for the page it opens as (`editor/pdf_view.rs`).
//!
//! The drawing (hayro, pure Rust) happens in a helper, this binary started again as
//! `quiet_md --pdf-pages`, as printing on Linux does (`printing/webkit.rs`): a PDF comes from anywhere,
//! and one that panics the renderer, overflows its stack, loops or asks for all the memory there is
//! takes only the helper down, never a page being written. The helper leaves by itself after `LIMIT`,
//! and on Unix once its big blocks pass `ROOM` (`big_alloc::limit`), so none is left behind either.
//!
//! What it draws is kept in the system's cache folder, not in the library (nothing to sync or back up),
//! by the file's path, size and time: `sizes` lists the pages, `<n>.png` is one of them.

use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The flag that starts the helper (`main.rs`).
pub const FLAG: &str = "--pdf-pages";
/// A helper still at it after this is stuck.
const LIMIT: Duration = Duration::from_secs(20);
/// The most the helper may hold in blocks of 1 MiB and up (`main.rs` sets it).
#[cfg(unix)]
pub const ROOM: usize = 1 << 30;
/// Larger files open as an attachment does: the helper reads the file whole.
const MAX_FILE: u64 = 256 << 20;
/// A page is drawn this many pixels wide: the widest one shows, 818pt, on a 2x screen.
const WIDTH: f32 = 1636.;
/// …and no taller than this, nor of more pixels: a very long page is drawn smaller.
const MAX_HEIGHT: f32 = 16_000.;
const MAX_PIXELS: f32 = 16e6;
/// Pages not looked at for this long leave the cache.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);

/// A page's width and height in points, turned as it is shown.
pub type Size = (f32, f32);

// ---- The app's side (blocking: run it off the UI thread).

/// Where the pages of the file stamped `stamp` (`file::stamp`) are kept.
pub fn folder(stamp: &str) -> PathBuf { base().join(stamp) }

fn base() -> PathBuf {
    // A scripted run leaves nothing in the user's cache.
    let cache = if cfg!(test) || crate::devtools::scripted() { None } else { fdl_core::app_dirs::cache() };
    cache.unwrap_or_else(fdl_core::vfs::temp_dir).join("quiet.md").join("pdf")
}

/// The pages' sizes, if the file was opened before.
pub fn known_sizes(dir: &Path) -> Option<Vec<Size>> { read_sizes(&std::fs::read_to_string(dir.join("sizes")).ok()?) }

/// The pages' sizes; None for a file that can't be read here (damaged, behind a password, too large).
pub fn sizes(file: &Path, dir: &Path) -> Option<Vec<Size>> {
    if let Some(s) = known_sizes(dir) { return Some(s) }
    if std::fs::metadata(file).ok()?.len() > MAX_FILE { return None }
    prune();
    helper(file, dir, None);
    known_sizes(dir)
}

/// Draws `pages`: those drawn, with the file each is in, and the one that can't be, if any (None). One the helper
/// died on ends the batch: the pages after it are in no answer, and are asked for again.
pub fn draw(file: &Path, dir: &Path, pages: Range<usize>) -> Vec<(usize, Option<PathBuf>)> {
    if pages.clone().any(|n| page_file(dir, n).is_none()) { helper(file, dir, Some(pages.clone())); }
    outcome(pages, |n| page_file(dir, n))
}

fn outcome(pages: Range<usize>, drawn: impl Fn(usize) -> Option<PathBuf>) -> Vec<(usize, Option<PathBuf>)> {
    let mut out = vec![];
    for n in pages {
        let p = drawn(n);
        let stop = p.is_none();
        out.push((n, p));
        if stop { break }
    }
    out
}

/// Page `n`'s picture, if it is drawn.
pub fn page_file(dir: &Path, n: usize) -> Option<PathBuf> { Some(dir.join(format!("{n}.png"))).filter(|p| p.is_file()) }

fn helper(file: &Path, dir: &Path, pages: Option<Range<usize>>) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = Command::new(exe);
    cmd.arg(FLAG).arg(file).arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(r) = pages { cmd.arg(r.start.to_string()).arg(r.end.to_string()); }
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => crate::logging::write(&format!("pdf: the helper ended with {s}")),
        Err(e) => crate::logging::write(&format!("pdf: the helper didn't start: {e}")),
    }
}

/// Takes out the folders of files not opened for `KEEP`, once a run.
fn prune() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| for d in std::fs::read_dir(base()).into_iter().flatten().flatten() {
        let old = d.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > KEEP);
        if old { let _ = std::fs::remove_dir_all(d.path()); }
    });
}

fn read_sizes(s: &str) -> Option<Vec<Size>> {
    let all: Option<Vec<Size>> = s.lines().map(|l| {
        let (w, h) = l.split_once(' ')?;
        let (w, h) = (w.parse::<f32>().ok()?, h.parse::<f32>().ok()?);
        (w.is_finite() && h.is_finite() && w > 0. && h > 0.).then_some((w, h))
    }).collect();
    all.filter(|v| !v.is_empty())
}

// ---- The helper's side.

/// `<file> <dir>`: writes the pages' sizes. `<file> <dir> <from> <to>`: draws those pages.
pub fn helper_main(args: Vec<OsString>) -> i32 {
    std::thread::spawn(|| { std::thread::sleep(LIMIT); std::process::exit(4) });
    quiet_crashes();
    // Deeply nested content recurses: more stack than the main thread's.
    let work = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
        let (file, dir) = (Path::new(args.first()?), Path::new(args.get(1)?));
        let num = |i: usize| args.get(i).and_then(|a| a.to_str()).and_then(|a| a.parse::<usize>().ok());
        let pages = match args.len() { 2 => None, _ => Some(num(2)?..num(3)?) };
        run(file, dir, pages)
    });
    match work.map(|w| w.join()) { Ok(Ok(Some(()))) => 0, Ok(Ok(None)) => 2, _ => 3 }
}

/// A crash here is expected and handled: no crash report over the user's page for it.
fn quiet_crashes() {
    #[cfg(unix)]
    {
        // Rust ends an overflowed stack with SIGABRT.
        extern "C" fn leave(_: i32) { unsafe { _exit(3) } }
        unsafe extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
            fn _exit(code: i32) -> !;
        }
        const SIGABRT: i32 = 6;
        unsafe { signal(SIGABRT, leave); }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" { fn SetErrorMode(mode: u32) -> u32; }
        // SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX
        unsafe { SetErrorMode(0x1 | 0x2); }
    }
}

fn run(file: &Path, dir: &Path, pages: Option<Range<usize>>) -> Option<()> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::hayro_syntax::Pdf;
    use hayro::vello_cpu::color::palette::css::WHITE;
    std::fs::create_dir_all(dir).ok()?;
    let pdf = Pdf::new(std::fs::read(file).ok()?).ok()?;
    let all = pdf.pages();
    let Some(range) = pages else {
        let list: String = all.iter().map(|p| { let (w, h) = p.render_dimensions(); format!("{} {}\n", w.max(1.), h.max(1.)) }).collect();
        return write(dir, "sizes", |out| std::fs::write(out, &list).ok())
    };
    let settings = InterpreterSettings { font_resolver: std::sync::Arc::new(font), ..Default::default() };
    let cache = hayro::RenderCache::new();
    for n in range {
        let name = format!("{n}.png");
        if dir.join(&name).is_file() { continue }
        let page = all.get(n)?;
        let scale = scale_of(page.render_dimensions());
        let map = hayro::render(page, &cache, &settings, &hayro::RenderSettings::default(), &hayro::PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE });
        let rgb: Vec<u8> = map.data_as_u8_slice().as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        write(dir, &name, |out| {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            let to = std::io::BufWriter::new(std::fs::File::create(out).ok()?);
            let png = PngEncoder::new_with_quality(to, CompressionType::Fast, FilterType::Adaptive);
            image::ImageEncoder::write_image(png, &rgb, map.width() as u32, map.height() as u32, image::ExtendedColorType::Rgb8).ok()
        })?;
    }
    Some(())
}

/// Written whole or not at all: another window may be reading, and the helper may be ended half way.
fn write(dir: &Path, name: &str, f: impl FnOnce(&Path) -> Option<()>) -> Option<()> {
    let part = dir.join(format!("{name}.{}.part", std::process::id()));
    let done = f(&part).and_then(|_| std::fs::rename(&part, dir.join(name)).ok());
    if done.is_none() { let _ = std::fs::remove_file(&part); }
    done
}

/// Pixels per point for a page of this size.
fn scale_of((w, h): Size) -> f32 {
    let (w, h) = (w.max(1.), h.max(1.));
    (WIDTH / w).min(MAX_HEIGHT / h).min((MAX_PIXELS / (w * h)).sqrt())
}

/// The system's fonts for Chinese, Japanese and Korean text whose font the PDF only names; the stand-ins hayro
/// carries for everything else have no such glyphs.
fn font(q: &hayro::hayro_interpret::font::FontQuery) -> Option<(hayro::hayro_interpret::font::FontData, u32)> {
    use hayro::hayro_interpret::{font::FontQuery, hayro_cmap::CidFamily};
    let f = match q { FontQuery::Standard(s) => return Some(s.get_font_data()), FontQuery::Fallback(f) => f };
    let families: &[&str] = match f.character_collection.as_ref().map(|c| &c.family) {
        Some(CidFamily::AdobeGB1) => &["PingFang SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "Source Han Sans SC", "WenQuanYi Micro Hei"],
        Some(CidFamily::AdobeCNS1) => &["PingFang TC", "Heiti TC", "Microsoft JhengHei", "Noto Sans CJK TC", "Source Han Sans TC"],
        Some(CidFamily::AdobeJapan1) => &["Hiragino Sans", "Yu Gothic", "Meiryo", "Noto Sans CJK JP", "Source Han Sans"],
        Some(CidFamily::AdobeKorea1) => &["Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK KR", "Source Han Sans K"],
        _ => &[],
    };
    system_font(families, f.is_bold).or_else(|| Some(f.pick_standard_font().get_font_data()))
}

fn system_font(families: &[&str], bold: bool) -> Option<(hayro::hayro_interpret::font::FontData, u32)> {
    use resvg::usvg::fontdb;
    static DB: std::sync::LazyLock<fontdb::Database> = std::sync::LazyLock::new(|| { let mut db = fontdb::Database::new(); db.load_system_fonts(); db });
    if families.is_empty() { return None }
    let names: Vec<fontdb::Family> = families.iter().map(|n| fontdb::Family::Name(n)).collect();
    let weight = if bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL };
    let id = DB.query(&fontdb::Query { families: &names, weight, ..Default::default() })?;
    DB.with_face_data(id, |data, index| (std::sync::Arc::new(data.to_vec()) as hayro::hayro_interpret::font::FontData, index))
}

// ---- Where the pages lie.

/// The strip between two pages.
pub const GAP: f32 = 8.;

/// The pages one under another, each `w` wide: every page's top and height, and the height of them all.
pub struct Layout { pub pages: Vec<(f32, f32)>, pub height: f32 }

impl Layout {
    pub fn new(sizes: &[Size], w: f32) -> Self {
        let mut y = 0.;
        let pages = sizes.iter().map(|(pw, ph)| { let at = (y, w * ph / pw); y += at.1 + GAP; at }).collect();
        Layout { pages, height: (y - GAP).max(0.) }
    }

    /// The pages any of which shows between `top` and `bottom`.
    pub fn within(&self, top: f32, bottom: f32) -> Range<usize> {
        let from = self.pages.partition_point(|(y, h)| y + h <= top);
        from..self.pages.partition_point(|(y, _)| *y < bottom).max(from)
    }

    /// The page being read: the one across the middle of what shows.
    pub fn at(&self, middle: f32) -> usize { self.pages.partition_point(|(y, _)| *y <= middle).saturating_sub(1) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PDF of one page per `(width, height, /Rotate)`, a black square in each one's lower left corner.
    fn pdf(pages: &[(u32, u32, u32)]) -> Vec<u8> {
        let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 4 + i)).collect();
        let mut objs = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), format!("<</Type/Pages/Count {}/Kids[{kids}]>>", pages.len()), "<</Length 19>>stream\n0 g 0 0 50 50 re f \nendstream".to_string()];
        objs.extend(pages.iter().map(|(w, h, r)| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]/Rotate {r}/Resources<<>>/Contents 3 0 R>>")));
        let mut out = String::from("%PDF-1.4\n");
        let mut at = vec![];
        for (i, o) in objs.iter().enumerate() { at.push(out.len()); out += &format!("{} 0 obj{o}endobj\n", i + 1); }
        let xref = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
        for a in at { out += &format!("{a:010} 00000 n \n"); }
        out += &format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1);
        out.into_bytes()
    }

    #[test]
    fn pages_are_measured_and_drawn() {
        let dir = fdl_core::vfs::TestDir::new("qmd-pdf");
        std::fs::create_dir_all(&dir).unwrap();
        let (file, out) = (dir.join("a.pdf"), dir.join("out"));
        std::fs::write(&file, pdf(&[(200, 100, 0), (200, 100, 90), (100, 20_000, 0)])).unwrap();
        run(&file, &out, None).unwrap();
        // a turned page is measured as it is shown
        assert_eq!(known_sizes(&out).unwrap(), [(200., 100.), (100., 200.), (100., 20_000.)]);
        assert_eq!(page_file(&out, 0), None);
        run(&file, &out, Some(0..3)).unwrap();
        let im = image::open(page_file(&out, 0).unwrap()).unwrap().into_rgb8();
        assert_eq!(im.dimensions(), (1636, 818));
        assert_eq!((im.get_pixel(20, 800).0, im.get_pixel(1600, 20).0), ([0; 3], [255; 3]));
        // turned a quarter clockwise, the lower left corner is the upper left one
        let im = image::open(page_file(&out, 1).unwrap()).unwrap().into_rgb8();
        assert_eq!((im.get_pixel(20, 20).0, im.get_pixel(20, 3200).0), ([0; 3], [255; 3]));
        // a very long page keeps to the most pixels
        let im = image::open(page_file(&out, 2).unwrap()).unwrap();
        assert!(im.height() as f32 <= MAX_HEIGHT && im.width() >= 79, "{}x{}", im.width(), im.height());
        // past the last page: no picture, nothing half written
        assert_eq!(run(&file, &out, Some(3..4)), None);
        assert!(std::fs::read_dir(&out).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_that_are_no_pdf_have_no_pages() {
        let dir = fdl_core::vfs::TestDir::new("qmd-nopdf");
        std::fs::create_dir_all(&dir).unwrap();
        let whole = pdf(&[(200, 100, 0)]);
        for (name, bytes) in [("empty.pdf", &b""[..]), ("text.pdf", b"not a PDF"), ("head.pdf", b"%PDF-1.7\n"), ("cut.pdf", &whole[..60])] {
            std::fs::write(dir.join(name), bytes).unwrap();
            let out = dir.join(format!("{name}-out"));
            let _ = run(&dir.join(name), &out, None);
            assert_eq!(known_sizes(&out), None, "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A page the helper died on is the only one given up: those after it are asked for again.
    #[test]
    fn a_bad_page_ends_its_batch_alone() {
        let got = outcome(4..8, |n| (n != 6).then(|| PathBuf::from(n.to_string())));
        assert_eq!(got.iter().map(|(n, p)| (*n, p.is_some())).collect::<Vec<_>>(), [(4, true), (5, true), (6, false)]);
    }

    #[test]
    fn sizes_read_back_or_not_at_all() {
        assert_eq!(read_sizes("612 792\n595.28 841.89\n"), Some(vec![(612., 792.), (595.28, 841.89)]));
        for bad in ["", "612\n", "612 x\n", "0 10\n", "NaN 10\n", "612 792\n1 -1\n"] { assert_eq!(read_sizes(bad), None, "{bad:?}"); }
    }

    #[test]
    fn pages_lie_one_under_another() {
        let l = Layout::new(&[(100., 200.), (200., 100.), (100., 100.)], 100.);
        assert_eq!((l.pages.clone(), l.height), (vec![(0., 200.), (208., 50.), (266., 100.)], 366.));
        assert_eq!(l.within(0., 100.), 0..1);
        assert_eq!(l.within(150., 210.), 0..2);
        // between two pages only the strip shows
        assert_eq!(l.within(201., 207.), 1..1);
        assert_eq!(l.within(260., 900.), 2..3);
        assert_eq!((l.at(0.), l.at(204.), l.at(230.), l.at(900.)), (0, 0, 1, 2));
    }
}
