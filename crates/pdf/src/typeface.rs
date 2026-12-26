//! The system's faces for words changed on a page: the one the page's own font is a cut-down copy of
//! when it is here, else one like it. Only the glyphs used are put in the file.

use crate::Error;
use fontdb::{Database, Query, Stretch, Style, Weight, ID};
use pdfcraft_cos::{Dict, Document, Object, Stream};
use skrifa::instance::{LocationRef, Size};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, MetadataProvider};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// What a face should be like.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Want { pub family: String, pub bold: bool, pub italic: bool, pub serif: bool, pub mono: bool }

const SANS: &[&str] = &["Arial", "Helvetica Neue", "Segoe UI", "Liberation Sans", "DejaVu Sans"];
const SERIF: &[&str] = &["Times New Roman", "Liberation Serif", "DejaVu Serif"];
const MONO: &[&str] = &["Courier New", "Menlo", "Liberation Mono", "DejaVu Sans Mono"];
const HEI: &[&str] = &["PingFang SC", "Heiti SC", "Hiragino Sans GB", "Microsoft YaHei", "Noto Sans CJK SC", "WenQuanYi Micro Hei"];
const SONG: &[&str] = &["Songti SC", "STSong", "SimSun", "Noto Serif CJK SC"];
const KAI: &[&str] = &["Kaiti SC", "STKaiti", "KaiTi", "AR PL UKai CN"];
const REST: &[&str] = &["Hiragino Sans", "Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK SC", "Thonburi", "Leelawadee UI", "Arial Unicode MS", "Segoe UI Symbol", "Apple Symbols", "DejaVu Sans"];

fn db() -> &'static Database {
    static DB: OnceLock<Database> = OnceLock::new();
    DB.get_or_init(|| { let mut d = Database::new(); d.load_system_fonts(); d })
}

fn plain(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }

/// The glyph for `c` and its advance (thousandths of an em), if the face may be put in a file and has it.
fn glyph(id: ID, c: char) -> Option<(u16, f64)> {
    db().with_face_data(id, |data, index| {
        let f = FontRef::from_index(data, index).ok()?;
        if f.glyf().is_err() && f.cff().is_err() { return None }
        // Its maker forbids putting it in documents.
        if f.os2().is_ok_and(|o| o.fs_type() & 0xF == 2) { return None }
        let g = f.charmap().map(c).filter(|g| g.to_u32() != 0)?;
        let units = f.metrics(Size::unscaled(), LocationRef::default()).units_per_em as f64;
        let w = f.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(g)? as f64;
        Some((u16::try_from(g.to_u32()).ok()?, w * 1000. / units.max(1.)))
    })?
}

fn named(family: &str, w: &Want) -> Option<ID> {
    db().query(&Query { families: &[fontdb::Family::Name(family)], weight: if w.bold { Weight::BOLD } else { Weight::NORMAL }, stretch: Stretch::Normal, style: if w.italic { Style::Italic } else { Style::Normal } })
}

/// The face the page's font was cut from, by its PostScript name or its family's.
fn same(w: &Want) -> Option<ID> {
    let name = plain(&w.family);
    if name.len() < 3 { return None }
    if let Some(f) = db().faces().find(|f| plain(&f.post_script_name) == name) { return Some(f.id) }
    let stem = ["regular", "bold", "italic", "oblique", "light", "medium", "semibold", "psmt", "mt", "ps"].iter().fold(name.clone(), |n, s| n.replace(s, ""));
    let family = db().faces().flat_map(|f| f.families.iter()).find(|(n, _)| { let n = plain(n); n == name || (stem.len() > 3 && n == stem) })?.0.clone();
    named(&family, w)
}

#[derive(Default)]
pub(crate) struct Kit { faces: Vec<Used>, looked: std::collections::HashMap<(String, bool, bool, char), Option<usize>> }

/// A face put in a file: the font, and each character's code and advance in it.
pub(crate) struct Face { pub font: Object, pub chars: BTreeMap<char, (u16, f64)> }

struct Used { id: ID, chars: BTreeMap<char, (u16, f64)> }

impl Kit {
    /// A face for `c`, and its advance there. A blank a face lacks is none.
    pub fn face(&mut self, w: &Want, c: char) -> Option<(usize, f64)> {
        let key = (w.family.clone(), w.bold, w.italic, c);
        if let Some(k) = self.looked.get(&key) { return k.map(|k| (k, self.faces[k].chars[&c].1)) }
        let low = plain(&w.family);
        let kai = low.contains("kai") || w.family.contains('楷');
        let han = crate::text::cjk(c);
        let lists: [&[&str]; 3] = match (han, w.mono, w.serif) {
            (true, ..) if kai => [KAI, SONG, REST],
            (true, _, true) => [SONG, HEI, REST],
            (true, ..) => [HEI, SONG, REST],
            (_, true, _) => [MONO, SANS, REST],
            (_, _, true) => [SERIF, SANS, REST],
            _ => [SANS, HEI, REST],
        };
        let found = same(w).and_then(|id| Some((id, glyph(id, c)?))).or_else(|| lists.iter().flat_map(|l| l.iter()).find_map(|n| { let id = named(n, w)?; Some((id, glyph(id, c)?)) }));
        let k = found.map(|(id, g)| {
            let k = self.faces.iter().position(|f| f.id == id).unwrap_or_else(|| { self.faces.push(Used { id, chars: BTreeMap::new() }); self.faces.len() - 1 });
            self.faces[k].chars.insert(c, g);
            k
        });
        self.looked.insert(key, k);
        k.map(|k| (k, self.faces[k].chars[&c].1))
    }

    /// The faces used, as fonts in `doc`.
    pub fn write(&self, doc: &mut Document) -> Result<Vec<Face>, Error> {
        self.faces.iter().map(|f| {
            let mut map = subsetter::GlyphRemapper::new();
            let codes: BTreeMap<char, u16> = f.chars.iter().map(|(c, (g, _))| (*c, map.remap(*g))).collect();
            let made = db().with_face_data(f.id, |data, index| {
                let font = subsetter::subset(data, index, &map).map_err(|e| Error::Refused(format!("a face can't be put in the file: {e}")))?;
                let r = FontRef::from_index(data, index).map_err(|e| Error::Refused(e.to_string()))?;
                let m = r.metrics(Size::unscaled(), LocationRef::default());
                Ok((font, m, r.glyf().is_err()))
            }).ok_or_else(|| Error::Refused("the face can't be read".into()))?;
            let (font, m, cff) = made?;
            let to = |v: f32| Object::Int((v as f64 * 1000. / m.units_per_em.max(1) as f64).round() as i64);
            let info = db().face(f.id).ok_or_else(|| Error::Refused("the face can't be read".into()))?;
            // Six letters mark a font that has only some of its glyphs; any will do.
            let mut h = codes.keys().fold(5381u64, |h, c| h.wrapping_mul(33) ^ *c as u64);
            let tag: String = (0..6).map(|_| { let l = (b'A' + (h % 26) as u8) as char; h /= 26; l }).collect();
            let name = format!("{tag}+{}", info.post_script_name.chars().filter(|c| c.is_ascii_graphic() && !"()<>[]{}/%#".contains(*c)).collect::<String>());
            let program = if cff { table(&font, b"CFF ").ok_or_else(|| Error::Refused("the face can't be read".into()))? } else { font };
            let mut head = Dict::new();
            if cff { head.set(b"Subtype".to_vec(), Object::name("CIDFontType0C")) } else { head.set(b"Length1".to_vec(), Object::Int(program.len() as i64)) }
            let program = doc.add(Object::Stream(Stream::flate(head, &program)));
            let b = m.bounds.unwrap_or_default();
            let mut d = Dict::new();
            d.set(b"Type".to_vec(), Object::name("FontDescriptor"));
            d.set(b"FontName".to_vec(), Object::name(&name));
            d.set(b"Flags".to_vec(), Object::Int(4 | if info.monospaced { 1 } else { 0 } | if info.style != Style::Normal { 64 } else { 0 }));
            d.set(b"FontBBox".to_vec(), Object::Array(vec![to(b.x_min), to(b.y_min), to(b.x_max), to(b.y_max)]));
            d.set(b"ItalicAngle".to_vec(), Object::Int(m.italic_angle as i64));
            d.set(b"Ascent".to_vec(), to(m.ascent));
            d.set(b"Descent".to_vec(), to(m.descent));
            d.set(b"CapHeight".to_vec(), to(m.cap_height.unwrap_or(m.ascent)));
            d.set(b"StemV".to_vec(), Object::Int(if info.weight.0 >= 600 { 140 } else { 80 }));
            d.set(if cff { b"FontFile3".to_vec() } else { b"FontFile2".to_vec() }, Object::Ref(program));
            let d = doc.add(Object::Dict(d));
            let mut w: Vec<(u16, f64)> = f.chars.iter().map(|(c, (_, w))| (codes[c], *w)).collect();
            w.sort_by_key(|x| x.0);
            w.dedup_by_key(|x| x.0);
            let mut cid = Dict::new();
            cid.set(b"Type".to_vec(), Object::name("Font"));
            cid.set(b"Subtype".to_vec(), Object::name(if cff { "CIDFontType0" } else { "CIDFontType2" }));
            cid.set(b"BaseFont".to_vec(), Object::name(&name));
            let mut sys = Dict::new();
            sys.set(b"Registry".to_vec(), Object::String(pdfcraft_cos::PdfString::literal(b"Adobe".to_vec())));
            sys.set(b"Ordering".to_vec(), Object::String(pdfcraft_cos::PdfString::literal(b"Identity".to_vec())));
            sys.set(b"Supplement".to_vec(), Object::Int(0));
            cid.set(b"CIDSystemInfo".to_vec(), Object::Dict(sys));
            cid.set(b"FontDescriptor".to_vec(), Object::Ref(d));
            cid.set(b"W".to_vec(), Object::Array(w.iter().flat_map(|(g, w)| [Object::Int(*g as i64), Object::Array(vec![Object::Real((w * 100.).round() / 100.)])]).collect()));
            if !cff { cid.set(b"CIDToGIDMap".to_vec(), Object::name("Identity")) }
            let cid = doc.add(Object::Dict(cid));
            let mut say = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
            for part in codes.iter().collect::<Vec<_>>().chunks(100) {
                say += &format!("{} beginbfchar\n", part.len());
                for (c, g) in part { say += &format!("<{g:04X}> <{}>\n", c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect::<String>()) }
                say += "endbfchar\n";
            }
            say += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
            let say = doc.add(Object::Stream(Stream::flate(Dict::new(), say.as_bytes())));
            let mut t = Dict::new();
            t.set(b"Type".to_vec(), Object::name("Font"));
            t.set(b"Subtype".to_vec(), Object::name("Type0"));
            t.set(b"BaseFont".to_vec(), Object::name(&name));
            t.set(b"Encoding".to_vec(), Object::name("Identity-H"));
            t.set(b"DescendantFonts".to_vec(), Object::Array(vec![Object::Ref(cid)]));
            t.set(b"ToUnicode".to_vec(), Object::Ref(say));
            Ok(Face { font: Object::Ref(doc.add(Object::Dict(t))), chars: f.chars.iter().map(|(c, (_, w))| (*c, (codes[c], *w))).collect() })
        }).collect()
    }
}

fn table(sfnt: &[u8], tag: &[u8; 4]) -> Option<Vec<u8>> {
    let n = u16::from_be_bytes(sfnt.get(4..6)?.try_into().ok()?) as usize;
    (0..n).find_map(|i| {
        let r = sfnt.get(12 + 16 * i..28 + 16 * i)?;
        if &r[..4] != tag { return None }
        let at = |i: usize| u32::from_be_bytes([r[i], r[i + 1], r[i + 2], r[i + 3]]) as usize;
        sfnt.get(at(8)..at(8).checked_add(at(12))?).map(<[u8]>::to_vec)
    })
}
