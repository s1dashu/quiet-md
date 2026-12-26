//! pdfcraft-model — typed views over the PDF object graph (L2). See the README.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Bounded parsing of time-picture values.
pub mod time_picture;

use pdfcraft_cos::{Dict, Document, ObjRef, Object};

mod mime;
pub use mime::mime_for_name;

/// Attributes a page inherits from its ancestors (ISO 32000-2 §7.7.3.4).
pub const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// The largest `/UserUnit` honoured, as in Acrobat (a larger value counts as this one).
pub const MAX_USER_UNIT: f64 = 75_000.0;

/// A leaf page and its effective (inherited) attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub obj: ObjRef,
    /// The page dictionary with inherited attributes filled in.
    pub dict: Dict,
}

/// The side, in points, at or below which a `/MediaBox` or clipped `/CropBox` has no area and
/// falls back (the renderer's `is_nearly_zero`, 1/4096).
const MIN_BOX_SIDE: f64 = 1.0 / 4096.0;

/// Normalized `[x0, y0, x1, y1]` of a page box when its first four entries form a finite, positive rectangle.
///
/// Origin and size are unscaled; overflowing widths are returned so [`Page::crop`] can clip them
/// to the media box.
fn box_coords(doc: &Document, o: Option<&Object>) -> Option<[f64; 4]> {
    let o = doc.resolve(o?);
    let [a, b, c, d, ..] = o.as_array()?.as_slice() else { return None };
    let coords = [doc.resolve(a).as_f64()?, doc.resolve(b).as_f64()?, doc.resolve(c).as_f64()?, doc.resolve(d).as_f64()?];
    if !coords.iter().all(|x| x.is_finite()) {
        return None;
    }
    let r = [coords[0].min(coords[2]), coords[1].min(coords[3]), coords[0].max(coords[2]), coords[1].max(coords[3])];
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    (w > 0.0 && h > 0.0).then_some(r)
}

/// Like [`box_coords`], also rejecting boxes whose span overflows when scaled by [`MAX_USER_UNIT`].
fn rect(doc: &Document, o: Option<&Object>) -> Option<[f64; 4]> {
    let r = box_coords(doc, o)?;
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    ((w * MAX_USER_UNIT).is_finite() && (h * MAX_USER_UNIT).is_finite()).then_some(r)
}

impl Page {
    /// The visible region (crop box clipped to the media box), in user space. A page with no
    /// `/MediaBox`, or one without area (a side of at most 1/4096 pt, as the renderer measures
    /// it), is US Letter, as the renderer and inspector size it.
    pub fn crop(&self, doc: &Document) -> [f64; 4] {
        let media = self.media(doc);
        self.clipped(doc, b"CropBox", media).unwrap_or(media)
    }

    /// The media box as the renderer reads it, normalized; US Letter when it is missing, not
    /// four finite numbers, without area (a side of at most 1/4096 pt) or too large to scale.
    pub fn media(&self, doc: &Document) -> [f64; 4] {
        rect(doc, self.dict.get(b"MediaBox")).filter(|m| m[2] - m[0] > MIN_BOX_SIDE && m[3] - m[1] > MIN_BOX_SIDE).unwrap_or([0.0, 0.0, 612.0, 792.0])
    }

    /// The page's bleed, trim or art box (`key`: `BleedBox`, `TrimBox` or `ArtBox`; not
    /// inherited) as a reader takes it (ISO 32000-2 §14.11.2.1): normalized and clipped to the
    /// media box, like [`Self::crop`]. The crop box when the page has none, or when it is
    /// malformed or keeps no area inside the media box.
    pub fn boundary_box(&self, doc: &Document, key: &[u8]) -> [f64; 4] {
        self.clipped(doc, key, self.media(doc)).unwrap_or_else(|| self.crop(doc))
    }

    /// Box `key` normalized and clipped to `media`, when that leaves it some area.
    fn clipped(&self, doc: &Document, key: &[u8], media: [f64; 4]) -> Option<[f64; 4]> {
        let c = box_coords(doc, self.dict.get(key))?;
        let r = [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])];
        (r[2] - r[0] > MIN_BOX_SIDE && r[3] - r[1] > MIN_BOX_SIDE).then_some(r)
    }

    /// Clockwise rotation when displayed: 0, 90, 180 or 270. A `/Rotate` that isn't a multiple
    /// of 90 (ISO 32000-2 §7.7.3.3 requires one) counts as 0, as the renderer draws that page.
    pub fn rotation(&self, doc: &Document) -> i64 {
        let r = self.dict.get(b"Rotate").and_then(|o| doc.resolve(o).as_int()).unwrap_or(0).rem_euclid(360);
        if r % 90 == 0 { r } else { 0 }
    }

    /// The size of the page's user-space unit in points (`/UserUnit`; it isn't inherited), read
    /// as Acrobat reads it: a number from 1 up, at most [`MAX_USER_UNIT`]; anything else is 1.
    pub fn user_unit(&self, doc: &Document) -> f64 {
        self.dict.get(b"UserUnit").and_then(|o| doc.resolve(o).as_f64()).filter(|u| *u >= 1.0).map_or(1.0, |u| u.min(MAX_USER_UNIT))
    }

    /// The displayed size (width, height) in points, after `/UserUnit` and `/Rotate`.
    pub fn display_size(&self, doc: &Document) -> (f64, f64) {
        let c = self.crop(doc);
        let u = self.user_unit(doc);
        let (w, h) = ((c[2] - c[0]) * u, (c[3] - c[1]) * u);
        if self.rotation(doc) % 180 == 0 { (w, h) } else { (h, w) }
    }

    /// The matrix `[a b c d e f]` from display space (points, origin at the bottom-left of the
    /// page as shown, y up, after `/UserUnit` and `/Rotate`) to user space.
    pub fn view_matrix(&self, doc: &Document) -> [f64; 6] {
        let m = view_matrix_for(self.rotation(doc), self.crop(doc));
        let u = self.user_unit(doc);
        if u == 1.0 { m } else { [m[0] / u, m[1] / u, m[2] / u, m[3] / u, m[4], m[5]] }
    }
}

/// [`Page::view_matrix`] for a region `crop` (`[x0, y0, x1, y1]`) shown turned clockwise by
/// `rotation` (0, 90, 180 or 270): the matrix from the turned region's own display space
/// (origin at its bottom-left, y up) to the region's space. For a rectangle in user space it
/// puts an upright picture into that rectangle as the page displays it.
pub fn view_matrix_for(rotation: i64, crop: [f64; 4]) -> [f64; 6] {
    let [x0, y0, x1, y1] = crop;
    match rotation {
        90 => [0.0, 1.0, -1.0, 0.0, x1, y0],
        180 => [-1.0, 0.0, 0.0, -1.0, x1, y1],
        270 => [0.0, -1.0, 1.0, 0.0, x0, y1],
        _ => [1.0, 0.0, 0.0, 1.0, x0, y0],
    }
}

/// Leaf pages in document order, with inherited attributes resolved. Cycles and absurdly deep
/// trees are cut off rather than followed, as is a tree whose inherited values would take more
/// than [`MAX_INHERITED_COPIES`] bytes to copy into its leaves.
pub fn pages(doc: &Document) -> Vec<Page> {
    PageTree::new(doc).collect()
}

/// Leaf page `index` (0-based), walking the page tree only as far as it.
pub fn page_at(doc: &Document, index: usize) -> Option<Page> {
    PageTree::new(doc).nth(index)
}

/// Approximate bytes of inherited values copied into leaf dictionaries by one page walk.
pub const MAX_INHERITED_COPIES: usize = 1 << 30;

/// Approximate heap bytes of `o`: one [`Object`] per node plus string, name and key bytes.
/// Values nested deeper than the parser allows weigh as too large.
fn weight(o: &Object, depth: usize) -> usize {
    if depth > 256 {
        return usize::MAX;
    }
    let own = std::mem::size_of::<Object>();
    match o {
        Object::String(s) => own.saturating_add(s.bytes.len()),
        Object::Name(n) => own.saturating_add(n.len()),
        Object::Array(a) => a.iter().fold(own, |n, v| n.saturating_add(weight(v, depth + 1))),
        Object::Dict(d) => d.iter().fold(own, |n, (k, v)| n.saturating_add(k.len()).saturating_add(weight(v, depth + 1))),
        Object::Stream(s) => s.dict.iter().fold(own, |n, (k, v)| n.saturating_add(k.len()).saturating_add(weight(v, depth + 1))),
        _ => own,
    }
}

// Retain the owner of each inherited value rather than deep-cloning direct Resources on
// every edge. Only the final Page dictionaries need owned copies of those values. Each owner
// carries the value's weight, measured once where the value is declared.
type Inherited = [Option<(std::sync::Arc<Object>, usize)>; 4];

struct Children {
    owner: std::sync::Arc<Object>,
    next: usize,
    inherited: Inherited,
}

impl Children {
    fn kids(&self) -> Option<&Vec<Object>> {
        match &*self.owner {
            Object::Dict(d) => d.get(b"Kids")?.as_array(),
            other => other.as_array(),
        }
    }
}

struct PageTree<'a> {
    doc: &'a Document,
    seen: std::collections::HashSet<ObjRef>,
    // One cursor per ancestor, never one entry per child. This also preserves the first
    // depth-first occurrence's attributes when malformed trees share a child.
    pending: Vec<Children>,
    // Weight left for copying inherited values into leaves. A large direct value on an
    // ancestor of many leaves would otherwise be copied once per leaf.
    budget: usize,
}

impl<'a> PageTree<'a> {
    fn new(doc: &'a Document) -> Self {
        Self::with_budget(doc, MAX_INHERITED_COPIES)
    }

    fn with_budget(doc: &'a Document, budget: usize) -> Self {
        let top = doc.root().and_then(|r| doc.get(r).as_dict().and_then(|d| d.reference(b"Pages")));
        let pending = top
            .into_iter()
            .map(|r| Children { owner: std::sync::Arc::new(Object::Array(vec![Object::Ref(r)])), next: 0, inherited: Default::default() })
            .collect();
        Self { doc, seen: Default::default(), pending, budget }
    }
}

impl Iterator for PageTree<'_> {
    type Item = Page;

    fn next(&mut self) -> Option<Page> {
        while let Some(parent) = self.pending.last_mut() {
            let Some(child) = parent.kids().and_then(|kids| kids.get(parent.next)) else {
                self.pending.pop();
                continue;
            };
            let node = child.as_ref();
            // A successful get means next is strictly below the allocated array length.
            parent.next += 1;
            let Some(node) = node else { continue };
            if self.seen.len() >= 1_000_000 {
                self.pending.clear();
                return None;
            }
            if !self.seen.insert(node) {
                continue;
            }
            let obj = self.doc.get(node);
            let Some(d) = obj.as_dict() else { continue };
            let mut inherited = parent.inherited.clone();
            for (key, owner) in INHERITABLE.iter().zip(&mut inherited) {
                if let Some(value) = d.get(key) {
                    *owner = Some((obj.clone(), weight(value, 0)));
                }
            }
            let is_pages = d.name(b"Type") == Some(b"Pages") || (d.contains(b"Kids") && d.name(b"Type") != Some(b"Page"));
            if is_pages {
                let owner = match d.get(b"Kids") {
                    Some(Object::Ref(r)) => self.doc.get(*r),
                    Some(Object::Array(_)) => obj.clone(),
                    _ => continue,
                };
                self.pending.push(Children { owner, next: 0, inherited });
            } else {
                let mut dict = d.clone();
                for (key, owner) in INHERITABLE.iter().zip(&inherited) {
                    if !dict.contains(key)
                        && let Some((owner, weight)) = owner
                        && let Some(value) = owner.as_dict().and_then(|d| d.get(key))
                    {
                        // Past the budget the walk is cut off, like a tree too large to follow.
                        let Some(left) = self.budget.checked_sub(*weight) else {
                            self.pending.clear();
                            return None;
                        };
                        self.budget = left;
                        dict.set(key.to_vec(), value.clone());
                    }
                }
                return Some(Page { obj: node, dict });
            }
        }
        None
    }
}

