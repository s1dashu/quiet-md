//! A file as the page Quick Look shows: a note (Markdown, or Quiet's own `.xml`), a board (`.excalidraw`), code in
//! colour. Only reads: nothing is written, no library is opened.

use fdl_core::{board::text_measure::set_font_source, board_model::consts::font_family as ff, clip_html, doc_kind, docxml, highlight, lang, markdown};
use fdl_core::{model::{Block, BlockKind}, shown, text_file, vfs, whiteboard::{ApproxMeasure, Board, ImageExport}};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

/// As much of a long text as is shown: a preview has to be there at once.
const MOST: usize = 1024 * 1024;
/// The largest board read (its pictures are inside it).
const BOARD: u64 = 64 * 1024 * 1024;
/// As many bytes of pictures as one page carries; a picture past them shows as its name.
const PICTURES: u64 = 32 * 1024 * 1024;
const CSS: &str = include_str!("page.css");

/// The page, without its pictures when they take longer than `wait`: in 文稿, 桌面 and 下载 the first read of a file
/// beside this one has macOS ask the person, and the read stands still until they answer. The next preview has them.
pub fn page_within(path: &Path, wait: Duration) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = path.to_path_buf();
    std::thread::spawn(move || { let _ = tx.send(page(&p, true)); });
    rx.recv_timeout(wait).unwrap_or_else(|_| page(path, false))
}

/// The file as one HTML page, with `pictures` inside it (an extension's page can't read them itself).
/// None: it can't be read as what its name says.
pub fn page(path: &Path, pictures: bool) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let kind = doc_kind::kind_of_name(&name);
    if kind.is_some_and(|k| k.0 == doc_kind::DocKind::Board) { return board(path, pictures) }
    let mut text = text_file::head(path, MOST).ok()?;
    let cut = std::fs::metadata(path).is_ok_and(|m| m.len() > MOST as u64);
    if cut { text.truncate(text.rfind('\n').unwrap_or(text.len())); }
    let mut left = if pictures { PICTURES } else { 0 };
    let (class, body) = if kind.is_some_and(|k| k.1) {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut doc = markdown::parse_file(&text, &stem, path.parent().filter(|_| pictures));
        // Sources are absolute once read from the file's folder, so any folder's picture is found (`../img/a.png`).
        fit(&mut doc.blocks, Path::new("/"), &mut left);
        ("note", clip_html::blocks_to_html(&doc.blocks, Path::new("/")))
    } else if !cut && name.to_ascii_lowercase().ends_with(".xml") && shown::docxml_head(text.as_bytes()) && let Ok(mut doc) = docxml::parse(&text) {
        // A note's pictures are named from its library's folder, the one with `.assets`.
        let here = path.parent()?;
        let root = here.ancestors().find(|d| pictures && d.join(".assets").is_dir()).unwrap_or(here);
        fit(&mut doc.blocks, root, &mut left);
        ("note", format!("<h1>{}</h1>{}", esc(&doc.title.plain_text()), clip_html::blocks_to_html(&doc.blocks, root)))
    } else {
        ("source", format!("<pre>{}</pre>", colored(language(&name), &text)))
    };
    let more = if cut { "<p class=\"more\">…</p>" } else { "" };
    Some(html(class, &(body + more)))
}

fn html(class: &str, body: &str) -> String {
    format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>{CSS}</style></head><body class=\"{class}\">{body}</body></html>")
}

fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

/// The language a file name's code is coloured as; "" stays plain.
fn language(name: &str) -> &'static str {
    let name = name.to_lowercase();
    match name.rsplit('.').next().unwrap_or_default() {
        "vue" | "svelte" => "HTML",
        "jsonc" | "jsonl" | "json5" => "JSON",
        "mjs" | "cjs" => "JavaScript",
        "h" => "C",
        "cc" | "cxx" | "hpp" | "hh" => "C++",
        "kts" | "gradle" => "Kotlin",
        "zsh" | "bash" | "sh" => "Bash",
        "sass" | "less" => "SCSS",
        "conf" | "cfg" | "lock" => "TOML",
        e => lang::exact(e).unwrap_or_default(),
    }
}

/// Code as HTML, its words in the classes page.css colours.
fn colored(lang: &str, text: &str) -> String {
    let (mut out, mut at) = (String::with_capacity(text.len() * 2), 0);
    for (r, t) in highlight::spans(lang, text) {
        if r.start < at { continue }
        let _ = write!(out, "{}<i class=\"{}\">{}</i>", esc(&text[at..r.start]), t.class(), esc(&text[r.clone()]));
        at = r.end;
    }
    out + &esc(&text[at..])
}

/// A board as its picture, a light one and a dark one.
fn board(path: &Path, pictures: bool) -> Option<String> {
    let text = String::from_utf8(vfs::read_bounded(path, BOARD).ok()?).ok()?;
    let mut b = if text.trim().is_empty() { Board::default() } else { Board::from_file(&text).ok()? };
    let here = path.parent()?;
    if pictures && let Some(root) = here.ancestors().find(|d| d.join(".assets").is_dir()) { b = b.with_inline_files(root, false); }
    Some(html("board", &format!("<picture><source media=\"(prefers-color-scheme: dark)\" srcset=\"{}\"><img src=\"{}\"></picture>", drawing(&b, true), drawing(&b, false))))
}

/// A board's picture as a data URL. Excalidraw's fonts go with it, but for Xiaolai (14 MB): Chinese is in the system's font.
fn drawing(b: &Board, dark: bool) -> String {
    set_font_source(|f| Some(match f {
        ff::EXCALIFONT => include_bytes!("../../../assets/fonts/excalidraw/Excalifont-Regular.ttf"),
        ff::VIRGIL => include_bytes!("../../../assets/fonts/excalidraw/Virgil-Regular.ttf"),
        ff::NUNITO => include_bytes!("../../../assets/fonts/excalidraw/Nunito-Medium.ttf"),
        ff::LILITA_ONE => include_bytes!("../../../assets/fonts/excalidraw/LilitaOne-Regular.ttf"),
        ff::COMIC_SHANNS => include_bytes!("../../../assets/fonts/excalidraw/ComicShanns-Regular.ttf"),
        ff::CASCADIA => include_bytes!("../../../assets/fonts/excalidraw/CascadiaCode-Regular.ttf"),
        ff::ASSISTANT => include_bytes!("../../../assets/fonts/excalidraw/Assistant-Regular.ttf"),
        _ => return None,
    }));
    let svg = b.export_svg(&ApproxMeasure, &ImageExport { dark, ..Default::default() });
    format!("data:image/svg+xml;base64,{}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, svg))
}

/// Tables without the widths they are read with, so the page fits each column to its text; a board as its picture;
/// pictures, named from `root`, while `left` lasts.
fn fit(blocks: &mut [Block], root: &Path, left: &mut u64) {
    for b in blocks {
        match &mut b.kind {
            BlockKind::Table(t) => {
                t.col_widths.clear();
                for c in t.rows.iter_mut().flatten() { fit(&mut c.blocks, root, left); }
            }
            BlockKind::Image { src, .. } if !src.contains("://") && !src.starts_with("data:") => {
                let size = if *left == 0 { None } else { std::fs::metadata(root.join(&*src)).ok().map(|m| m.len()) };
                match size.and_then(|n| left.checked_sub(n)) {
                    Some(l) => *left = l,
                    None => {
                        let name = Path::new(&*src).file_name().unwrap_or_default().to_string_lossy().into_owned();
                        b.kind = BlockKind::Text;
                        b.text = fdl_core::model::RichText::plain(&name);
                    }
                }
            }
            BlockKind::Board(bd) => {
                let src = drawing(&bd.with_inline_files(root, false), false);
                b.kind = docxml::parse(&format!("<img src=\"{src}\"/>")).ok().and_then(|d| d.blocks.into_iter().next()).map_or(BlockKind::Text, |i| i.kind);
            }
            _ => {}
        }
        fit(&mut b.children, root, left);
    }
}

/// `page_within` for the extension (`Preview.m`): the bytes, freed with `quiet_preview_free`; null when there is none.
/// # Safety
/// `path` is a NUL-terminated string and `len` can be written.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn quiet_preview(path: *const std::ffi::c_char, len: *mut usize) -> *mut u8 {
    use std::os::unix::ffi::OsStrExt as _;
    let path = unsafe { std::ffi::CStr::from_ptr(path) }.to_bytes().to_vec();
    let html = std::panic::catch_unwind(|| page_within(Path::new(std::ffi::OsStr::from_bytes(&path)), Duration::from_secs(2))).ok().flatten();
    let Some(html) = html else { return std::ptr::null_mut() };
    let b = html.into_bytes().into_boxed_slice();
    unsafe { *len = b.len() };
    Box::into_raw(b).cast()
}

/// # Safety
/// `p` and `len` are what `quiet_preview` gave.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn quiet_preview_free(p: *mut u8, len: usize) {
    if !p.is_null() { drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, len)) }) }
}

#[cfg(test)]
mod tests {
    /// Not on Windows, whose paths the extension (macOS only) never meets.
    #[cfg(not(windows))]
    #[test]
    fn a_page_has_the_text_and_the_pictures_beside_the_file() {
        let d = std::env::temp_dir().join(format!("quiet-ql-{}", std::process::id()));
        std::fs::create_dir_all(d.join("notes")).unwrap();
        std::fs::create_dir_all(d.join("img")).unwrap();
        std::fs::write(d.join("img/a.png"), b"\x89PNG\r\n\x1a\n0000").unwrap();
        let md = "# 标题\n\n- [x] done\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n![](../img/a.png)\n\n<script>alert(1)</script>\n";
        std::fs::write(d.join("notes/n.md"), md).unwrap();
        let h = super::page(&d.join("notes/n.md"), true).unwrap();
        let bare = super::page(&d.join("notes/n.md"), false).unwrap();
        assert!(bare.contains("标题</h1>") && !bare.contains("data:image"), "{bare}");
        std::fs::remove_dir_all(&d).unwrap();
        for s in ["标题</h1>", "type=\"checkbox\" disabled checked", "<th>", "data:image/png;base64,"] { assert!(h.contains(s), "{s}\n{h}") }
        assert!(!h.contains("<script>"), "{h}");
    }

    #[test]
    fn boards_notes_and_code_by_their_names() {
        let d = std::env::temp_dir().join(format!("quiet-ql-kinds-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let at = |name: &str, text: &str| { std::fs::write(d.join(name), text).unwrap(); super::page(&d.join(name), true) };
        let board = include_str!("../../../shared-mock/guides/src/06a-trip.excalidraw");
        let b = at("a.excalidraw", board).unwrap();
        let broken = at("b.excalidraw", "{");
        let note = at("n.xml", "<title>T</title><p>one &lt; two</p>").unwrap();
        let pom = at("pom.xml", "<project><a b=\"c\"/></project>").unwrap();
        let rs = at("m.rs", "// a < b\nfn main() {}\n").unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        assert!(b.matches("data:image/svg+xml;base64,").count() == 2 && broken.is_none());
        assert!(note.contains("<h1>T</h1>") && note.contains("one &lt; two"), "{note}");
        assert!(pom.contains("class=\"source\"") && pom.contains("&lt;"), "{pom}");
        assert!(rs.contains("<i class=\"comment\">// a &lt; b</i>") && rs.contains("<i class=\"keyword\">fn</i>"), "{rs}");
        for (n, l) in [("a.py", "Python"), ("a.tsx", "TypeScript"), ("a.go", "Go"), ("a.kt", "Kotlin"), ("a.cs", "C#"), ("a.cpp", "C++"), ("a.yml", "YAML"), ("a.vue", "HTML")] { assert_eq!(super::language(n), l) }
    }
}
