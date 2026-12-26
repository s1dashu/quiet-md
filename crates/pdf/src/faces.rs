//! The system's fonts, for words written into a file (a text box, a form field, text changed on a
//! page): `pdfcraft_fonts` carries none of its own. Read the first time words are written, once.

use pdfcraft_fonts::EmbeddedFace;
use std::path::Path;
use std::sync::Once;

/// Chinese faces are tagged Japanese too: PdfCraft looks there for every ideograph.
const HAN: &[&str] = &["Hans", "Hant", "Jpan"];
const LATIN: &[&str] = &["Latn", "Cyrl", "Grek"];

type Candidate = (&'static str, u32, &'static str, &'static str);

/// For each set of scripts the first file there is wins: path, face in it, family, style.
const FACES: &[(&[&str], Option<&str>, &[Candidate])] = &[
    (LATIN, None, &[("/System/Library/Fonts/Supplemental/Arial.ttf", 0, "Arial", "Regular"), ("C:\\Windows\\Fonts\\arial.ttf", 0, "Arial", "Regular"),
        ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0, "DejaVu Sans", "Regular"), ("/usr/share/fonts/TTF/DejaVuSans.ttf", 0, "DejaVu Sans", "Regular")]),
    (LATIN, None, &[("/System/Library/Fonts/Supplemental/Arial Bold.ttf", 0, "Arial", "Bold"), ("C:\\Windows\\Fonts\\arialbd.ttf", 0, "Arial", "Bold"),
        ("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 0, "DejaVu Sans", "Bold"), ("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", 0, "DejaVu Sans", "Bold")]),
    (HAN, None, &[("/System/Library/Fonts/STHeiti Light.ttc", 1, "Heiti SC", "Regular"), ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0, "Hiragino Sans GB", "Regular"),
        ("C:\\Windows\\Fonts\\msyh.ttc", 0, "Microsoft YaHei", "Regular"), ("C:\\Windows\\Fonts\\simsun.ttc", 0, "SimSun", "Regular"),
        ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2, "Noto Sans CJK SC", "Regular"), ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2, "Noto Sans CJK SC", "Regular"),
        ("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 2, "Noto Sans CJK SC", "Regular"), ("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", 0, "WenQuanYi Micro Hei", "Regular")]),
    (&["Thai"], None, &[("/System/Library/Fonts/Supplemental/Ayuthaya.ttf", 0, "Ayuthaya", "Regular"), ("C:\\Windows\\Fonts\\LeelawUI.ttf", 0, "Leelawadee UI", "Regular")]),
    (&["Kore"], None, &[("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0, "Apple SD Gothic Neo", "Regular"), ("C:\\Windows\\Fonts\\malgun.ttf", 0, "Malgun Gothic", "Regular")]),
];

/// The most a font file may be.
const MOST: u64 = 128 << 20;

pub(crate) fn provide() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let found = FACES.iter().filter_map(|(scripts, role, files)| files.iter().find_map(|(path, index, family, style)| {
            let p = Path::new(path);
            if std::fs::metadata(p).ok()?.len() > MOST { return None }
            let bytes = alone(std::fs::read(p).ok()?, *index)?;
            // They are kept for the life of the process, which is the worker's.
            Some(EmbeddedFace { family, style, scripts, index: 0, bytes: Box::leak(bytes.into_boxed_slice()), role: *role })
        })).collect();
        pdfcraft_fonts::provide(found);
    });
}

/// Face `index` of a collection as a file of its own; a single font as it is.
fn alone(file: Vec<u8>, index: u32) -> Option<Vec<u8>> {
    let u32_at = |i: usize| Some(u32::from_be_bytes(file.get(i..i + 4)?.try_into().ok()?));
    if file.get(..4)? != b"ttcf" { return Some(file) }
    let count = u32_at(8)?;
    let start = u32_at(12 + 4 * index.min(count.checked_sub(1)?) as usize)? as usize;
    let tables = u16::from_be_bytes(file.get(start + 4..start + 6)?.try_into().ok()?) as usize;
    let head = 12 + 16 * tables;
    let mut out = file.get(start..start + head)?.to_vec();
    for t in 0..tables {
        let r = start + 12 + 16 * t;
        let (at, len) = (u32_at(r + 8)? as usize, u32_at(r + 12)? as usize);
        let put = out.len() as u32;
        out.extend_from_slice(file.get(at..at.checked_add(len)?)?);
        while out.len() % 4 != 0 { out.push(0) }
        out[12 + 16 * t + 8..12 + 16 * t + 12].copy_from_slice(&put.to_be_bytes());
    }
    Some(out)
}
