//! Changing a file: `Session` holds it in PdfCraft's object layer (vendor/pdfcraft) with the changes made
//! so far, and writes it out again after each one for the reader to draw.
//!
//! The file the session was opened with stays its base: a write is that file, untouched, with one
//! section after it holding every change since (an incremental update). So undoing everything gives the
//! file back byte for byte, and saving after each of a hundred changes doesn't leave a hundred
//! sections in it. A password set or taken off, and a redaction, write the whole file anew: nothing of
//! what was there may stay behind.
//!
//! Every place and size here is in view space, as everywhere in this crate (see the crate docs).

use crate::geometry::Geometry;
pub use crate::rewrite::{Paragraph, Type};
pub use crate::sheet::Align;
use crate::{Error, Rect};
use kurbo::{Affine, Point};
use pdfcraft_annot as an;
use pdfcraft_cos as cos;
use pdfcraft_edit as ed;
use pdfcraft_forms as forms;
use pdfcraft_forms::af;
use pdfcraft_organize as org;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type Pt = (f32, f32);
pub type Color = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Markup { Highlight, Underline, StrikeOut, Squiggly }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outline { Rectangle, Oval }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tick { Check, Cross, Dot }

/// How an annotation is drawn. `width` is a line's; `fill` a shape's or a text box's ground.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look { pub color: Color, pub opacity: f32, pub width: f32, pub fill: Option<Color> }
impl Default for Look { fn default() -> Self { Look { color: [0., 0., 0.], opacity: 1., width: 1., fill: None } } }

/// Something put on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Markup { kind: Markup, rects: Vec<Rect> },
    /// A note's icon, its top left corner.
    Note(Pt),
    Text { rect: Rect, size: f32 },
    Ink(Vec<Vec<Pt>>),
    Marker(Vec<Vec<Pt>>),
    Box(Outline, Rect),
    Line { from: Pt, to: Pt, arrow: bool },
    Tick(Tick, Rect),
    /// A signature drawn by hand, its strokes in the page's space.
    Signature(Vec<Vec<Pt>>),
    /// Words with a line from their box to what they are about.
    Callout { rect: Rect, point: Pt, size: f32 },
    /// Words in a frame, as a rubber stamp leaves them: its middle and its height.
    Stamp { at: Pt, height: f32, words: String },
    /// A file kept in this one (its bytes come with the call), a paperclip where it hangs.
    File { at: Pt, name: String },
    /// A picture (PNG or JPEG bytes come with the call) filling the box: a stamp, a photographed signature.
    Picture(Rect),
}

/// The pages a call is about, from 0.
pub type Pages = Vec<usize>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value { Text(String), Check(bool), /// A radio button, by its place among the field's boxes.
    Radio(usize), Choice(Vec<usize>) }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FieldKind { Text { lines: bool }, Date, CheckBox, Radio { group: Option<String>, name: String }, Combo(Vec<String>), List(Vec<String>), Signature }

/// How what is typed in a field reads: `1234.5` as `1,234.50`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Format { None, Number { decimals: u8 }, Percent { decimals: u8 }, Date, /// One this kernel keeps but doesn't set.
    Other }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op { Sum, Product, Average, Least, Most }

/// A field worked out from others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Calc { None, Of(Op, Vec<String>), /// `Price * Count`, by the fields' names.
    Formula(String), /// A script of the file's own, which isn't run.
    Other }

/// What of a field to change; `None` leaves it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Props {
    pub name: Option<String>, pub tip: Option<String>, pub required: Option<bool>, pub read_only: Option<bool>, pub lines: Option<bool>,
    pub max_len: Option<Option<usize>>, pub options: Option<Vec<String>>, /// 0 fits the words to the box.
    pub size: Option<f32>, pub format: Option<Format>, pub calc: Option<Calc>, /// Which of its boxes, and where to.
    pub rect: Option<(usize, Rect)>,
}

/// Which edge of a page a line of text goes along.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Crop { pub left: f32, pub top: f32, pub right: f32, pub bottom: f32 }

/// Lines along the top and the bottom of pages: left, middle and right of each. `<<1>>` is the page's
/// number and `<<n>>` how many there are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header { pub text: [String; 6], pub size: f32, pub color: Color, /// The first page's number.
    pub start: u32 }

/// Words across the middle of pages. `size` 0 fits them to the page; `turn` is in degrees, anticlockwise.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Watermark { pub text: String, pub size: f32, pub color: Color, pub opacity: f32, pub turn: f32, pub behind: bool }

/// What was put on pages and can be taken off again whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Print { Header, Watermark, Background }

/// What a file says of itself, and what `Edit::Header` and the like left on its pages.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct About { /// Title, Author, Subject, Keywords, Creator, Producer, CreationDate, ModDate, those it has.
    pub info: Vec<(String, String)>, pub prints: Vec<Print>, pub header: Option<Header>, pub version: String, /// It asks for a password on opening.
    #[serde(default)] pub locked: bool }

/// One change. `at` for an annotation is its page and its place among that page's (`Mark::index`).
/// The bytes that go with a comment (`Add` of a note, `SetText`, `Reply`) are the name of whose it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Edit {
    Add { page: usize, shape: Shape, look: Look, text: String },
    SetText { at: (usize, usize), text: String },
    /// What is `None` stays as it is; `fill: Some(None)` takes it off.
    Restyle { at: (usize, usize), color: Option<Color>, opacity: Option<f32>, width: Option<f32>, fill: Option<Option<Color>>, size: Option<f32> },
    Move { at: (usize, usize), by: Pt },
    Resize { at: (usize, usize), rect: Rect },
    /// The two ends of a line.
    Reshape { at: (usize, usize), points: Vec<Pt> },
    Remove(Vec<(usize, usize)>),
    Reply { at: (usize, usize), text: String },
    Erase { at: (usize, usize), path: Vec<Pt>, radius: f32 },

    Rotate { pages: Pages, by: i32 },
    DeletePages(Pages),
    /// `to` counts the places between pages as they are now: 0 is before the first.
    MovePages { pages: Pages, to: usize },
    DuplicatePages(Pages),
    InsertBlank { at: usize, width: f32, height: f32 },
    /// Another PDF (its bytes come with the call), all of its pages.
    InsertFile { at: usize, name: String, password: Option<String> },
    /// Margins cut off, as the page is shown; all zero gives the page back whole.
    CropPages { pages: Pages, margins: Crop },

    /// To this size, the page's own way up kept, what is on it scaled to fit.
    ResizePages { pages: Pages, width: f32, height: f32 },
    /// In place of the one these pages had.
    Header { pages: Pages, header: Header },
    Watermark { pages: Pages, mark: Watermark },
    Background { pages: Pages, color: Color },
    RemovePrint { pages: Pages, what: Print },

    AddBookmark { title: String, page: usize },
    RenameBookmark { path: Vec<usize>, title: String },
    DeleteBookmark(Vec<usize>),
    /// Keys and their words; an empty one goes.
    SetInfo(Vec<(String, String)>),

    Fill { field: String, value: Value },
    ClearForm,
    AddField { page: usize, rect: Rect, kind: FieldKind },
    SetField { name: String, props: Props },
    /// One of its boxes: a radio button of several. The last takes the field with it.
    DeleteField { name: String, at: usize },
    /// Fields where a page has blanks, boxes and rules for them (its words come with the call, `words`).
    FindFields(Pages),

    /// A paragraph of the page's own, `at` its place among `Contents::words` and `was` its text:
    /// put into other words, another look, or another place (`to`: its corner and its width).
    Reword { page: usize, at: usize, was: String, text: String, set: Type, to: Option<Rect> },
    /// New words in the page itself, not an annotation on it.
    Write { page: usize, rect: Rect, text: String, set: Type },
    /// A picture of the page's own, by its place among `Contents::images`.
    Image { page: usize, at: usize, change: Alter },
    /// A picture in the page itself (its bytes come with the call).
    PutImage { page: usize, rect: Rect },

    /// What `Reader::copy` gave (it comes with the call), `by` further on than it was.
    Paste { page: usize, by: Pt },
    /// Several, one step to undo. Each is about the page as it was before the first; pictures taken off
    /// come last to first.
    Together(Vec<Edit>),

    /// Asked for on opening from now on; `None` takes the password off.
    SetPassword(Option<String>),
    /// What is under these boxes taken out of the file for good (words, parts of pictures, drawings,
    /// comments), black in its place (`blackout`). Read back by two readers before it counts: `Error::Remains`.
    Redact(Vec<(usize, Vec<Rect>)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Alter {
    /// Moved and stretched to this box.
    Place(Rect),
    /// Quarter turns clockwise.
    Turn(i32), FlipAcross, FlipDown,
    Opacity(f32),
    /// Another in its place, as large as fits there (its bytes come with the call).
    Replace,
    /// Only this part of it shown; `Uncrop` shows it whole again.
    Crop(Rect), Uncrop,
    Front, Back, Delete,
}

/// What a page itself holds that can be changed, front to back last to first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contents { pub words: Vec<Paragraph>, pub images: Vec<Image> }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image { /// Its place among the page's, for `Edit::Image`.
    pub at: usize, pub rect: Rect, pub opacity: f32, /// Its own size, in pixels; none for a drawing.
    pub pixels: Option<(u32, u32)>, pub cropped: bool, /// When it is painted (`Paragraph::z`).
    pub z: usize }

/// An annotation, with what can be changed about it. Links and form fields are left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub page: usize,
    pub index: usize,
    /// The PDF subtype: Highlight, Text, FreeText, Ink, Square, Circle, Line, Stamp…
    pub kind: String,
    pub rect: Rect,
    pub quads: Vec<Rect>,
    /// A line's ends.
    pub points: Vec<Pt>,
    pub color: Option<Color>,
    pub opacity: f32,
    pub width: Option<f32>,
    pub fill: Option<Color>,
    pub size: Option<f32>,
    pub text: Option<String>,
    pub author: Option<String>,
    pub modified: Option<String>,
    pub locked: bool,
    /// The one it answers.
    pub reply_to: Option<(usize, usize)>,
    /// Colour and width can be changed (its appearance is one this kernel draws).
    pub restylable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub tip: Option<String>,
    pub kind: Kind,
    pub value: Vec<String>,
    /// Shown names of a choice, in order.
    pub options: Vec<String>,
    pub selected: Vec<usize>,
    pub read_only: bool,
    pub required: bool,
    pub max_len: Option<usize>,
    /// Several of its choices at once.
    pub multi: bool,
    /// 0 left, 1 middle, 2 right.
    pub align: u8,
    /// Its words' size; 0 fits them to the box.
    pub size: f32,
    pub format: Format,
    pub calc: Calc,
    /// Its place in the order Tab goes in.
    pub tab: usize,
    /// Where it shows: page, box, and for a check or radio button whether it is on.
    pub boxes: Vec<(usize, Rect, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind { Text, Lines, Password, Check, Radio, Button, Combo, Editable, List, Signature }

/// Pages to draw again after a change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Touched { Pages(Vec<usize>), /// Pages came, went or moved.
    All }
impl Touched {
    fn one(p: usize) -> Self { Touched::Pages(vec![p]) }
}

const UNDO: usize = 200;
/// The side of a note's icon.
pub const NOTE: f32 = 20.;

struct Step { before: cos::Document, password: Option<String>, touched: Touched }

pub(crate) struct Session {
    pub(crate) doc: cos::Document,
    undo: Vec<Step>,
    redo: Vec<Step>,
    password: Option<String>,
    /// It holds the file as it was rebuilt (`repair`), not as it is on disk.
    pub(crate) rebuilt: bool,
    /// Of the change just made (`Edited::pictured`).
    pub(crate) pictured: Vec<usize>,
    made: u64,
}

/// A panic in here is a broken file's: the call fails.
fn caught<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::Engine("a change failed".into())))
}

pub(crate) fn no(e: impl std::fmt::Display) -> Error { Error::Refused(e.to_string()) }

/// From view space to a page's own.
pub(crate) struct Place<'a> { pub g: &'a Geometry, back: Affine }
impl<'a> Place<'a> {
    pub fn on(geometry: &'a [Geometry], page: usize) -> Result<Self, Error> {
        let g = geometry.get(page).ok_or(Error::NoPage(page))?;
        Ok(Place { g, back: g.to_view.inverse() })
    }
    fn pt(&self, p: Pt) -> [f64; 2] { let q = self.back * Point::new(p.0 as f64, p.1 as f64); [q.x, q.y] }
    pub fn rect(&self, r: &Rect) -> [f64; 4] {
        let (a, b) = (self.pt((r.x0, r.y0)), self.pt((r.x1, r.y1)));
        [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
    }
    /// Top left, top right, bottom left, bottom right as shown, so a marked line on a turned page
    /// is underlined under its text.
    pub fn quad(&self, r: &Rect) -> [f64; 8] {
        let c = [(r.x0, r.y0), (r.x1, r.y0), (r.x0, r.y1), (r.x1, r.y1)].map(|p| self.pt(p));
        [c[0][0], c[0][1], c[1][0], c[1][1], c[2][0], c[2][1], c[3][0], c[3][1]]
    }
    fn strokes(&self, s: &[Vec<Pt>]) -> Vec<Vec<[f64; 2]>> { s.iter().map(|l| l.iter().map(|p| self.pt(*p)).collect()).collect() }
    fn seen(&self, r: [f32; 4]) -> Rect { Rect::of(self.g.to_view.transform_rect_bbox(kurbo::Rect::new(r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64).abs())) }
    fn seen_pt(&self, p: [f32; 2]) -> Pt { let q = self.g.to_view * Point::new(p[0] as f64, p[1] as f64); (q.x as f32, q.y as f32) }
}

fn rgb(c: Color) -> an::Rgb { c.map(|v| v.clamp(0., 1.) as _) }
/// Whose a comment is.
fn named(with: &[u8]) -> String { String::from_utf8_lossy(with).chars().filter(|c| !c.is_control()).take(200).collect::<String>().trim().to_string() }
fn finite(shape: &Shape) -> bool {
    let r = |r: &Rect| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite());
    let p = |p: &Pt| p.0.is_finite() && p.1.is_finite();
    match shape {
        Shape::Markup { rects, .. } => !rects.is_empty() && rects.iter().all(r),
        Shape::Note(a) => p(a),
        Shape::Text { rect, size } => r(rect) && size.is_finite(),
        Shape::Ink(s) | Shape::Marker(s) | Shape::Signature(s) => s.iter().any(|l| !l.is_empty()) && s.iter().flatten().all(p),
        Shape::Callout { rect, point, size } => r(rect) && p(point) && size.is_finite(),
        Shape::Stamp { at, height, words } => p(at) && height.is_finite() && !words.trim().is_empty(),
        Shape::File { at, .. } => p(at),
        Shape::Box(_, a) | Shape::Tick(_, a) | Shape::Picture(a) => r(a),
        Shape::Line { from, to, .. } => p(from) && p(to),
    }
}

impl Session {
    pub fn open(data: Arc<Vec<u8>>, password: Option<&str>) -> Result<Session, Error> {
        let doc = caught(|| cos::Document::open_with_password(data, password).map_err(no))?;
        crate::faces::provide();
        Ok(Session { doc, undo: Vec::new(), redo: Vec::new(), password: password.map(str::to_string), rebuilt: false, pictured: Vec::new(), made: 0 })
    }

    /// How many changes can be undone and redone.
    pub fn depth(&self) -> (usize, usize) { (self.undo.len(), self.redo.len()) }
    /// What the file as it is now opens with.
    pub fn password(&self) -> Option<&str> { self.password.as_deref() }

    /// The file with its changes, and how much of its front is the base's, unchanged.
    pub fn write(&self) -> Result<(Vec<u8>, usize), Error> { caught(|| self.written()) }

    fn written(&self) -> Result<(Vec<u8>, usize), Error> { self.written_of(&self.doc) }
    pub(crate) fn written_of(&self, doc: &cos::Document) -> Result<(Vec<u8>, usize), Error> {
        let base = doc.bytes();
        if !doc.is_modified() && !doc.full_save_required() { return Ok((base.to_vec(), if self.rebuilt { 0 } else { base.len() })) }
        let o = cos::SaveOptions { mod_date: Some(now()), id_seed: seed(), drop_unlinked: true, object_streams: true, ..Default::default() };
        let out = if doc.full_save_required() { cos::write_full(doc, &o) } else { cos::write_incremental(doc, &o) }.map_err(no)?;
        let kept = if !self.rebuilt && out.starts_with(base) { base.len() } else { 0 };
        Ok((out, kept))
    }

    pub(crate) fn meta(&mut self) -> an::Meta { self.made += 1; an::Meta { date: Some(now()), id: format!("quiet-{:x}-{}", seed(), self.made) } }

    /// Makes `edit`; `with` is the bytes that came with it (a picture, another file). A change that
    /// can't be made leaves the file as it was.
    pub fn apply(&mut self, edit: &Edit, with: Vec<u8>, geometry: &[Geometry]) -> Result<Touched, Error> {
        self.allowed(edit)?;
        let (before, password) = (self.doc.clone(), self.password.clone());
        match caught(|| self.make(edit, with, geometry)) {
            Ok(touched) => {
                self.undo.push(Step { before, password, touched: touched.clone() });
                if self.undo.len() > UNDO { self.undo.remove(0); }
                self.redo.clear();
                Ok(touched)
            }
            Err(e) => { (self.doc, self.password) = (before, password); Err(e) }
        }
    }

    /// The change just made, undone and not to be made again.
    /// The file as it would be with `edit` made, the session left as it is; and where the words it is
    /// about would be.
    pub fn tried(&mut self, edit: &Edit, with: Vec<u8>, geometry: &[Geometry]) -> Result<(Vec<u8>, Option<Rect>), Error> {
        self.allowed(edit)?;
        let (doc, password, pictured) = (self.doc.clone(), self.password.clone(), self.pictured.clone());
        let r = caught(|| {
            self.make(edit, with, geometry)?;
            let words = match edit { Edit::Reword { page, text, to, .. } => Some((*page, text, *to)), Edit::Write { page, text, rect, .. } => Some((*page, text, Some(*rect))), _ => None }.filter(|w| !w.1.trim().is_empty());
            let at = words.and_then(|(page, text, to)| {
                let solid = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                let (want, all) = (solid(text), crate::rewrite::words(&self.doc, page, geometry.get(page)?).ok()?);
                all.into_iter().filter(|w| solid(&w.text) == want).min_by(|a, b| { let far = |r: &Rect| to.map_or(0., |t| (r.x0 - t.x0).abs() + (r.y0 - t.y0).abs()); far(&a.rect).total_cmp(&far(&b.rect)) }).map(|w| w.rect)
            });
            Ok((self.written()?.0, at))
        });
        (self.doc, self.password, self.pictured) = (doc, password, pictured);
        r
    }
    pub fn forget(&mut self) { if let Some(s) = self.undo.pop() { (self.doc, self.password) = (s.before, s.password) } }

    /// Back one change, or forward again. `None` when there is none.
    pub fn step(&mut self, back: bool) -> Option<Touched> {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let s = from.pop()?;
        let now = std::mem::replace(&mut self.doc, s.before);
        let password = std::mem::replace(&mut self.password, s.password);
        to.push(Step { before: now, password, touched: s.touched.clone() });
        Some(s.touched)
    }

    /// A file opened with its reader's password may forbid changes; its owner's password lifts that.
    fn allowed(&self, edit: &Edit) -> Result<(), Error> {
        let Some(p) = self.doc.permissions() else { return Ok(()) };
        let ok = match edit {
            Edit::Add { .. } | Edit::SetText { .. } | Edit::Restyle { .. } | Edit::Move { .. } | Edit::Resize { .. } | Edit::Reshape { .. } | Edit::Remove(_) | Edit::Reply { .. } | Edit::Erase { .. } => p.annotate(),
            Edit::Fill { .. } | Edit::ClearForm => p.fill_forms() || p.annotate(),
            Edit::Rotate { .. } | Edit::DeletePages(_) | Edit::MovePages { .. } | Edit::DuplicatePages(_) | Edit::InsertBlank { .. } | Edit::InsertFile { .. } | Edit::AddBookmark { .. } | Edit::RenameBookmark { .. } | Edit::DeleteBookmark(_) => p.assemble() || p.modify(),
            Edit::SetPassword(_) => p.owner,
            Edit::Paste { .. } => p.modify(),
            Edit::Together(all) => return all.iter().try_for_each(|e| self.allowed(e)),
            Edit::CropPages { .. } | Edit::ResizePages { .. } | Edit::Header { .. } | Edit::Watermark { .. } | Edit::Background { .. } | Edit::RemovePrint { .. } | Edit::SetInfo(_) | Edit::AddField { .. } | Edit::DeleteField { .. } | Edit::SetField { .. } | Edit::FindFields(_) | Edit::Reword { .. } | Edit::Write { .. } | Edit::Image { .. } | Edit::PutImage { .. } | Edit::Redact(_) => p.modify(),
        };
        if ok { Ok(()) } else { Err(Error::Forbidden) }
    }

    fn make(&mut self, edit: &Edit, with: Vec<u8>, geometry: &[Geometry]) -> Result<Touched, Error> {
        match edit {
            Edit::Together(all) => return self.together(all, geometry),
            Edit::Paste { page, by } => {
                let g = geometry.get(*page).ok_or(Error::NoPage(*page))?;
                let mut doc = self.doc.clone();
                crate::clip::paste(&mut doc, *page, g, with, *by, &mut || self.meta())?;
                self.doc = doc;
                return Ok(Touched::one(*page))
            }
            _ => {}
        }
        let meta = self.meta();
        let doc = &mut self.doc;
        let on = |p: usize| Place::on(geometry, p);
        Ok(match edit {
            Edit::Add { page, shape, look, text } => {
                if !finite(shape) { return Err(Error::Refused("nothing to add".into())) }
                let p = on(*page)?;
                let mut style = an::Style { color: rgb(look.color), opacity: look.opacity.clamp(0., 1.) as f64, width: look.width.clamp(0., 200.) as f64, fill: look.fill.map(rgb), ..Default::default() };
                let by = if matches!(shape, Shape::Note(_)) { named(&with) } else { String::new() };
                let shape = match shape {
                    Shape::Markup { kind, rects } => an::Shape::TextMarkup {
                        kind: match kind { Markup::Highlight => an::Markup::Highlight, Markup::Underline => an::Markup::Underline, Markup::StrikeOut => an::Markup::StrikeOut, Markup::Squiggly => an::Markup::Squiggly },
                        quads: rects.iter().map(|r| p.quad(r)).collect(),
                    },
                    Shape::Note((x, y)) => {
                        let b = p.rect(&Rect { x0: *x, y0: *y, x1: x + NOTE, y1: y + NOTE });
                        an::Shape::Note { at: [b[0], b[3]], icon: an::NoteIcon::Comment }
                    }
                    Shape::Text { rect, size } => {
                        // The words' own colour; no line around them.
                        style.width = 0.;
                        let rect = &Rect { y1: rect.y0 + tall(text, *size, rect.x1 - rect.x0, 0.).max(rect.y1 - rect.y0), ..*rect };
                        an::Shape::TextBox { rect: p.rect(rect), font_size: size.clamp(1., 500.) as f64 }
                    }
                    Shape::Ink(s) => an::Shape::Ink { strokes: p.strokes(s) },
                    Shape::Marker(s) => an::Shape::FreehandHighlight { strokes: p.strokes(s) },
                    Shape::Box(Outline::Rectangle, r) => an::Shape::Rectangle { rect: p.rect(r) },
                    Shape::Box(Outline::Oval, r) => an::Shape::Oval { rect: p.rect(r) },
                    Shape::Line { from, to, arrow } => an::Shape::Line { from: p.pt(*from), to: p.pt(*to), start: an::LineEnding::None, end: if *arrow { an::LineEnding::OpenArrow } else { an::LineEnding::None } },
                    Shape::Tick(t, r) => an::Shape::Mark { rect: p.rect(r), mark: match t { Tick::Check => an::FillMark::Check, Tick::Cross => an::FillMark::Cross, Tick::Dot => an::FillMark::Dot } },
                    Shape::Signature(s) => an::Shape::Signature { strokes: p.strokes(s) },
                    Shape::Callout { rect, point, size } => {
                        // The line leaves the middle of the side nearest to what it points at, after a short level run.
                        style.width = style.width.max(0.5);
                        let rect = &Rect { y1: rect.y0 + tall(text, *size, rect.x1 - rect.x0, style.width as f32).max(rect.y1 - rect.y0), ..*rect };
                        let mid = (rect.y0 + rect.y1) / 2.;
                        let knee = if point.0 < (rect.x0 + rect.x1) / 2. { (rect.x0 - 12., mid) } else { (rect.x1 + 12., mid) };
                        an::Shape::Callout { rect: p.rect(rect), knee: p.pt(knee), point: p.pt(*point), font_size: size.clamp(1., 500.) as f64, ending: an::LineEnding::OpenArrow }
                    }
                    Shape::Stamp { at, height, words } => stamp(&p, *at, height.clamp(8., 400.), words.trim())?,
                    Shape::File { at: (x, y), name } => {
                        let b = p.rect(&Rect { x0: *x, y0: *y, x1: x + NOTE, y1: y + NOTE });
                        an::Shape::Attachment { at: [b[0], b[3]], icon: an::AttachIcon::Paperclip, file: name.clone(), data: with }
                    }
                    Shape::Picture(r) => {
                        let (picture, w, h) = crate::picture::embed(doc, &with)?;
                        an::Shape::CustomStamp { rect: p.rect(r), name: "Quiet".into(), picture, image: true, size: (w as f64, h as f64), line: None }
                    }
                };
                let turned = p.g.rotation;
                let upright = matches!(shape, an::Shape::CustomStamp { .. } | an::Shape::Note { .. } | an::Shape::Attachment { .. });
                let i = an::add_annotation(doc, &an::NewAnnotation { page: *page, shape, style, contents: text.clone(), author: by }, &meta).map_err(no)?;
                if upright && turned != 0 { an::orient_image_stamp(doc, *page, i, turned as i64).map_err(no)? }
                Touched::one(*page)
            }
            Edit::SetText { at, text } => { an::set_contents(doc, at.0, at.1, text, &meta).map_err(no)?; let by = named(&with); if !by.is_empty() { an::set_info(doc, at.0, at.1, Some(&by), None, None, &meta).map_err(no)? } fit(doc, *at, &on(at.0)?, true, &meta)?; Touched::one(at.0) }
            Edit::Restyle { at, color, opacity, width, fill, size } => {
                if color.is_some() || opacity.is_some() || width.is_some() {
                    an::set_style(doc, at.0, at.1, an::StyleChange::new(color.map(rgb), opacity.map(|v| v.clamp(0., 1.) as f64), width.map(|v| v.clamp(0., 200.) as f64), None), &meta).map_err(no)?;
                }
                if let Some(f) = fill { an::set_fill(doc, at.0, at.1, f.map(rgb), &meta).map_err(no)? }
                if let Some(s) = size { an::set_font_size(doc, at.0, at.1, s.clamp(1., 500.) as f64, &meta).map_err(no)?; fit(doc, *at, &on(at.0)?, true, &meta)? }
                Touched::one(at.0)
            }
            Edit::Move { at, by } => {
                let p = on(at.0)?;
                let (a, b) = (p.pt((0., 0.)), p.pt(*by));
                an::move_annotation(doc, at.0, at.1, b[0] - a[0], b[1] - a[1], &meta).map_err(no)?;
                Touched::one(at.0)
            }
            Edit::Resize { at, rect } => {
                let p = on(at.0)?;
                an::set_rect(doc, at.0, at.1, p.rect(rect), &meta).map_err(no)?;
                fit(doc, *at, &p, false, &meta)?;
                Touched::one(at.0)
            }
            Edit::Reshape { at, points } => {
                let p = on(at.0)?;
                an::set_points(doc, at.0, at.1, &points.iter().map(|q| p.pt(*q)).collect::<Vec<_>>(), &meta).map_err(no)?;
                Touched::one(at.0)
            }
            Edit::Remove(all) => {
                // From the back, so the places of the ones still to go stay theirs. One that went with
                // another (a note's answers) is gone already.
                let mut all = all.clone();
                all.sort_unstable();
                all.dedup();
                for (page, i) in all.iter().rev() {
                    match an::delete_annotation(doc, *page, *i) { Err(e) if all.len() == 1 => return Err(no(e)), _ => {} }
                }
                Touched::Pages(all.iter().map(|a| a.0).collect::<std::collections::BTreeSet<_>>().into_iter().collect())
            }
            Edit::Reply { at, text } => { an::add_reply(doc, at.0, at.1, text, &named(&with), &meta).map_err(no)?; Touched::one(at.0) }
            Edit::Erase { at, path, radius } => {
                let p = on(at.0)?;
                an::erase_ink(doc, at.0, at.1, &path.iter().map(|q| p.pt(*q)).collect::<Vec<_>>(), radius.clamp(0.5, 100.) as f64, &meta).map_err(no)?;
                Touched::one(at.0)
            }

            Edit::Rotate { pages, by } => { org::rotate_pages(doc, pages, *by as i64).map_err(no)?; Touched::All }
            Edit::DeletePages(pages) => { org::delete_pages(doc, pages).map_err(no)?; Touched::All }
            Edit::MovePages { pages, to } => { org::move_pages(doc, pages, to - pages.iter().filter(|p| *p < to).count()).map_err(no)?; Touched::All }
            Edit::DuplicatePages(pages) => { org::duplicate_pages(doc, pages, None).map_err(no)?; Touched::All }
            Edit::InsertBlank { at, width, height } => { org::insert_blank_page(doc, *at, width.clamp(36., 14400.) as f64, height.clamp(36., 14400.) as f64).map_err(no)?; Touched::All }
            Edit::InsertFile { at, name, password } => {
                let src = cos::Document::open_with_password(Arc::new(with), password.as_deref()).map_err(no)?;
                let n = org::page_count(&src).map_err(no)?;
                org::insert_file_pages(doc, &src, name, &(0..n).collect::<Vec<_>>(), *at, org::FieldConflicts::default()).map_err(no)?;
                Touched::All
            }
            Edit::CropPages { pages, margins: m } => {
                let boxes = org::page_boxes(doc).map_err(no)?;
                for &i in pages {
                    let (g, media) = (on(i)?.g, *boxes.get(i).ok_or(Error::NoPage(i))?);
                    let spec = if *m == Crop::default() { org::BoxSpec::Remove } else {
                        // What is cut is measured on the page as shown: turn it to the page's own sides.
                        let s = [m.left, m.top, m.right, m.bottom].map(|v| v.max(0.) as f64);
                        let [l, t, r, b] = match g.rotation { 90 => [s[1], s[2], s[3], s[0]], 180 => [s[2], s[3], s[0], s[1]], 270 => [s[3], s[0], s[1], s[2]], _ => s };
                        let c = media[1];
                        let new = [c[0] + l, c[1] + b, c[2] - r, c[3] - t];
                        if new[2] - new[0] < 18. || new[3] - new[1] < 18. { return Err(Error::Refused("nothing would be left of the page".into())) }
                        org::BoxSpec::Rect(new)
                    };
                    org::set_page_box(doc, &[i], org::PageBox::Crop, spec).map_err(no)?;
                }
                Touched::All
            }

            Edit::ResizePages { pages, width, height } => {
                let r = org::ScaleRequest { width: width.clamp(36., 14400.) as f64, height: height.clamp(36., 14400.) as f64, mode: org::ScaleMode::Fit, orientation: org::ScaleOrientation::Match, shared: Default::default() };
                org::scale_pages(doc, pages, r).map_err(no)?;
                Touched::All
            }
            Edit::Header { pages, header: h } => {
                let hf = ed::HeaderFooter { text: h.text.clone(), font_size: h.size.clamp(4., 72.) as f64, color: h.color.map(|v| v.clamp(0., 1.) as _), start_number: h.start, ..Default::default() };
                ed::add_header_footer(doc, pages, &hf, true, &ed::Context { date: today() }).map_err(no)?;
                Touched::Pages(pages.clone())
            }
            Edit::Watermark { pages, mark: m } => {
                let wm = ed::Watermark { text: m.text.clone(), font_size: m.size.clamp(0., 500.) as f64, color: m.color.map(|v| v.clamp(0., 1.) as _), opacity: m.opacity.clamp(0., 1.) as f64, rotation: m.turn as f64, behind: m.behind, ..Default::default() };
                ed::add_watermark(doc, pages, &wm, true).map_err(no)?;
                Touched::Pages(pages.clone())
            }
            Edit::Background { pages, color } => {
                ed::add_background(doc, pages, &ed::Background { color: color.map(|v| v.clamp(0., 1.) as _), opacity: 1., replace_backdrop: true, ..Default::default() }, true).map_err(no)?;
                Touched::Pages(pages.clone())
            }
            Edit::RemovePrint { pages, what } => { ed::remove_marks(doc, pages, kind_of(*what)).map_err(no)?; Touched::Pages(pages.clone()) }

            Edit::AddBookmark { title, page } => {
                let at = org::top_level_bookmarks(doc).iter().position(|b| b.page.is_some_and(|p| p > *page)).unwrap_or(usize::MAX);
                let at = at.min(org::top_level_bookmarks(doc).len());
                org::add_bookmark(doc, &[], at, title, *page).map_err(no)?;
                Touched::Pages(vec![])
            }
            Edit::RenameBookmark { path, title } => { org::rename_bookmark(doc, path, title).map_err(no)?; Touched::Pages(vec![]) }
            Edit::DeleteBookmark(path) => { org::delete_bookmark(doc, path).map_err(no)?; Touched::Pages(vec![]) }
            Edit::SetInfo(all) => { for (k, v) in all { org::set_info(doc, k, v).map_err(no)? } Touched::Pages(vec![]) }

            Edit::Fill { field, value } => {
                let v = match value {
                    Value::Text(s) => forms::FieldValue::Text(s.clone()),
                    Value::Check(b) => forms::FieldValue::Check(*b),
                    Value::Radio(i) => forms::FieldValue::Widget(*i),
                    Value::Choice(c) => forms::FieldValue::ChoiceIndices(c.clone()),
                };
                forms::set_value(doc, field, &v).map_err(no)?;
                // A total that adds this one up may be on any page.
                let sums = forms::recalculate(doc).map_err(no)?;
                if sums > 0 { return Ok(Touched::Pages(form_pages(doc))) }
                Touched::Pages(pages_of(doc, field))
            }
            Edit::ClearForm => { forms::reset(doc, None).map_err(no)?; Touched::Pages(form_pages(doc)) }
            Edit::AddField { page, rect, kind } => {
                let kind = match kind {
                    FieldKind::Text { lines } => forms::NewField::Text { multiline: *lines },
                    FieldKind::Date => forms::NewField::Date,
                    FieldKind::CheckBox => forms::NewField::CheckBox,
                    FieldKind::Radio { group, name } => forms::NewField::Radio { group: group.clone(), export: name.clone() },
                    FieldKind::Combo(o) => forms::NewField::Combo { options: o.clone(), editable: false },
                    FieldKind::List(o) => forms::NewField::List { options: o.clone(), multi: false },
                    FieldKind::Signature => forms::NewField::Signature,
                };
                forms::add_field(doc, *page, on(*page)?.rect(rect), &kind, None).map_err(no)?;
                Touched::one(*page)
            }
            Edit::SetField { name, props: p } => {
                let before = pages_of(doc, name);
                let place = match &p.rect { Some((i, r)) => { let page = forms::fields(doc).iter().find(|f| f.name == *name).and_then(|f| f.widgets.get(*i)?.page).ok_or_else(|| Error::Refused("no such field".into()))?; Some((*i, on(page)?.rect(r))) } None => None };
                let props = forms::FieldProps {
                    name: p.name.clone(), tooltip: p.tip.clone(), required: p.required, read_only: p.read_only, multiline: p.lines, max_len: p.max_len, options: p.options.clone(), font_size: p.size.map(|s| s.clamp(0., 200.) as f64), rect: place,
                    format: p.format.as_ref().and_then(|f| Some(match f {
                        Format::None => af::Format::None, Format::Number { decimals } => af::Format::Number { decimals: *decimals, sep: 0, neg: 0, currency: String::new(), prepend: true },
                        Format::Percent { decimals } => af::Format::Percent { decimals: *decimals, sep: 0 }, Format::Date => af::Format::Date("yyyy-mm-dd".into()), Format::Other => return None,
                    })),
                    calculate: p.calc.as_ref().and_then(|c| Some(match c {
                        Calc::None => af::Calculate::None, Calc::Formula(s) => af::Calculate::Notation(s.clone()), Calc::Other => return None,
                        Calc::Of(op, fields) => af::Calculate::Simple { op: match op { Op::Sum => af::CalcOp::Sum, Op::Product => af::CalcOp::Product, Op::Average => af::CalcOp::Average, Op::Least => af::CalcOp::Minimum, Op::Most => af::CalcOp::Maximum }, fields: fields.clone() },
                    })),
                    ..Default::default()
                };
                forms::set_props(doc, name, &props).map_err(no)?;
                if p.calc.is_some() || p.format.is_some() { forms::recalculate(doc).map_err(no)?; return Ok(Touched::Pages(form_pages(doc))) }
                Touched::Pages(before)
            }
            Edit::DeleteField { name, at } => { let p = pages_of(doc, name); forms::delete_widget(doc, name, *at).map_err(no)?; Touched::Pages(p) }
            Edit::FindFields(pages) => {
                let words: Words = serde_json::from_slice(&with).map_err(no)?;
                let mut there = forms::fields(doc);
                let mut touched = vec![];
                for (page, words) in pages.iter().zip(words) {
                    let p = on(*page)?;
                    let words: Vec<_> = words.into_iter().map(|(text, r)| forms::detect::Word { text, rect: p.rect(&r) }).collect();
                    let taken: Vec<String> = there.iter().map(|f| f.name.clone()).collect();
                    let boxes: Vec<[f64; 4]> = there.iter().flat_map(|f| &f.widgets).filter(|w| w.page == Some(*page)).map(|w| w.rect).collect();
                    let found = forms::detect::detect(&words, &forms::detect::page_shapes(doc, *page), &boxes, &taken);
                    if found.is_empty() { continue }
                    for f in found {
                        let kind = if f.kind == forms::detect::Kind::CheckBox { forms::NewField::CheckBox } else { forms::NewField::Text { multiline: f.rect[3] - f.rect[1] > 40. } };
                        let name = forms::add_field(doc, *page, f.rect, &kind, Some(&f.name)).map_err(no)?;
                        if let forms::detect::Kind::Comb { cells } = f.kind { forms::set_props(doc, &name, &forms::FieldProps { max_len: Some(Some(cells)), flags: vec![(forms::flags::COMB, true)], ..Default::default() }).map_err(no)?; }
                    }
                    there = forms::fields(doc);
                    touched.push(*page);
                }
                if touched.is_empty() { return Err(Error::Nothing) }
                Touched::Pages(touched)
            }

            Edit::Reword { page, at, was, text, set, to } => {
                let p = on(*page)?;
                let pictures: Vec<Rect> = ed::page_images(doc, *page).unwrap_or_default().iter().filter(|i| !i.is_form).map(|i| p.seen(i.rect.map(|v| v as f32))).collect();
                crate::rewrite::reword(doc, *page, p.g, *at, was, text, set, *to, &pictures)?;
                Touched::one(*page)
            }
            Edit::Write { page, rect, text, set } => { crate::rewrite::write(doc, *page, on(*page)?.g, *rect, text, set)?; Touched::one(*page) }
            Edit::PutImage { page, rect } => { let (image, ..) = crate::picture::embed(doc, &with)?; crate::rewrite::picture(doc, *page, on(*page)?.g, *rect, image)?; Touched::one(*page) }
            Edit::Image { page, at, change } => {
                let p = on(*page)?;
                let i = ed::page_images(doc, *page).map_err(no)?.into_iter().nth(*at).ok_or(Error::Nothing)?;
                let frame = i.frame_rect().unwrap_or(i.rect);
                let side = p.g.rotation % 180 == 90;
                use ed::ImageChange as C;
                let c = match change {
                    Alter::Place(r) => C::Transform(ed::rect_to_rect(frame, p.rect(r))),
                    Alter::Turn(n) => C::Transform(ed::turn_about_centre(frame, *n, false, false)),
                    Alter::FlipAcross => C::Transform(ed::turn_about_centre(frame, 0, !side, side)),
                    Alter::FlipDown => C::Transform(ed::turn_about_centre(frame, 0, side, !side)),
                    Alter::Opacity(v) => C::Opacity(v.clamp(0., 1.) as f64),
                    Alter::Crop(r) => C::Crop(p.rect(r)),
                    Alter::Uncrop => C::RemoveCrop,
                    Alter::Front => C::Arrange(ed::ArrangeOrder::BringToFront),
                    Alter::Back => C::Arrange(ed::ArrangeOrder::SendToBack),
                    Alter::Delete => C::Delete,
                    Alter::Replace => {
                        let (new, w, h) = crate::picture::embed(doc, &with)?;
                        ed::change_image(doc, *page, *at, &C::Replace(new)).map_err(no)?;
                        // As large as fits in the old one's frame, its own shape kept, about the same middle.
                        let m = Affine::new(i.matrix);
                        let c = m.as_coeffs();
                        let (fw, fh) = (c[0].hypot(c[1]), c[2].hypot(c[3]));
                        let k = (fw / w as f64).min(fh / h as f64);
                        let fit = Affine::translate((0.5, 0.5)) * Affine::scale_non_uniform(k * w as f64 / fw.max(1e-6), k * h as f64 / fh.max(1e-6)) * Affine::translate((-0.5, -0.5));
                        if m.determinant().abs() < 1e-9 { return Ok(Touched::one(*page)) }
                        C::Transform((m * fit * m.inverse()).as_coeffs())
                    }
                };
                ed::change_image(doc, *page, *at, &c).map_err(no)?;
                Touched::one(*page)
            }

            Edit::Paste { .. } | Edit::Together(_) => return Err(Error::Nothing),
            Edit::Redact(areas) => { let (d, pages) = crate::blackout::apply(self, areas, geometry)?; self.doc = d; Touched::Pages(pages) }

            Edit::SetPassword(p) => {
                match p {
                    Some(p) if !p.is_empty() => {
                        let mut key = [0u8; 32];
                        getrandom::fill(&mut key).map_err(no)?;
                        doc.set_encryption(&cos::NewEncryption { algorithm: cos::Algorithm::Aes256, user_password: p, owner_password: p, permissions: -4, encrypt_metadata: true, seed: key }).map_err(no)?;
                        self.password = Some(p.clone());
                    }
                    _ => { doc.remove_encryption(); self.password = None }
                }
                Touched::Pages(vec![])
            }
        })
    }

    fn together(&mut self, all: &[Edit], geometry: &[Geometry]) -> Result<Touched, Error> {
        // one paragraph gone or moved, another may have its number, and two may say the same: known by where they are
        let mut was: std::collections::HashMap<usize, Vec<crate::rewrite::Paragraph>> = Default::default();
        for e in all { if let Edit::Reword { page, .. } = e && !was.contains_key(page) { was.insert(*page, crate::rewrite::words(&self.doc, *page, Place::on(geometry, *page)?.g)?); } }
        let mut touched = std::collections::BTreeSet::new();
        for e in all {
            let t = match e {
                Edit::Together(_) => return Err(Error::Nothing),
                Edit::Reword { page, at, was: said, text, set, to } => {
                    let r = was[page].get(*at).filter(|p| p.text == *said).ok_or(Error::Nothing)?.rect;
                    let far = |a: &Rect| (a.x0 - r.x0).abs() + (a.y0 - r.y0).abs();
                    let now = crate::rewrite::words(&self.doc, *page, Place::on(geometry, *page)?.g)?;
                    let at = now.iter().enumerate().filter(|(_, p)| p.text == *said).min_by(|a, b| far(&a.1.rect).total_cmp(&far(&b.1.rect))).ok_or(Error::Nothing)?.0;
                    self.make(&Edit::Reword { page: *page, at, was: said.clone(), text: text.clone(), set: set.clone(), to: *to }, vec![], geometry)?
                }
                e => self.make(e, vec![], geometry)?,
            };
            match t { Touched::Pages(p) => touched.extend(p), Touched::All => return Err(Error::Nothing) }
        }
        Ok(Touched::Pages(touched.into_iter().collect()))
    }

    pub fn copy(&mut self, page: usize, things: &[crate::clip::Thing], geometry: &[Geometry]) -> Result<Vec<u8>, Error> {
        if self.doc.permissions().is_some_and(|p| !(p.copy() || p.modify())) { return Err(Error::Forbidden) }
        let g = geometry.get(page).ok_or(Error::NoPage(page))?;
        let doc = self.doc.clone();
        caught(|| crate::clip::copy(&doc, page, g, things, &mut || self.meta()))
    }

    /// The annotations of the whole file, page by page in the order they are drawn.
    /// As they are drawn: the last on a page is on top, and the newest.
    pub fn marks(&self, geometry: &[Geometry]) -> Vec<Mark> {
        let mut all: Vec<Mark> = an::summaries(&self.doc).into_iter().filter(|s| an::is_comment_subtype(&s.subtype) && !s.is_group_member()).filter_map(|s| {
            let p = Place::on(geometry, s.page).ok()?;
            let x = an::props(&self.doc, s.page, s.index);
            let x = x.as_ref();
            Some(Mark {
                page: s.page, index: s.index, rect: p.seen(s.rect),
                quads: s.quads.iter().map(|q| {
                    let xs = [q[0], q[2], q[4], q[6]]; let ys = [q[1], q[3], q[5], q[7]];
                    let m = |v: [f32; 4]| (v.iter().copied().fold(f32::MAX, f32::min), v.iter().copied().fold(f32::MIN, f32::max));
                    let ((a, c), (b, d)) = (m(xs), m(ys));
                    p.seen([a, b, c, d])
                }).collect(),
                points: s.points.iter().map(|q| p.seen_pt(*q)).collect(),
                color: s.color, opacity: x.map_or(1., |x| x.opacity as f32), width: x.and_then(|x| x.width).map(|v| v as f32),
                fill: x.and_then(|x| x.fill).map(|c| c.map(|v| v as f32)), size: x.and_then(|x| x.font_size).map(|v| v as f32),
                text: s.contents.filter(|t| !t.is_empty()), author: s.author.filter(|t| !t.is_empty()), modified: s.modified,
                locked: s.locked, reply_to: s.parent, restylable: x.is_some_and(|x| x.restylable), kind: s.subtype,
            })
        }).collect();
        all.sort_by_key(|m| (m.page, m.index));
        all
    }

    pub fn contents(&self, page: usize, geometry: &[Geometry]) -> Result<Contents, Error> {
        caught(|| {
            let p = Place::on(geometry, page)?;
            let words = crate::rewrite::words(&self.doc, page, p.g)?;
            let all = ed::page_images(&self.doc, page).unwrap_or_default();
            let clear = ed::image_opacities(&self.doc, page).unwrap_or_default();
            let whole = (p.g.size.0 * p.g.size.1) as f32;
            let images = all.iter().enumerate().filter_map(|(at, i)| {
                let r = p.seen(i.frame_rect().unwrap_or(i.rect).map(|v| v as f32));
                let area = (r.x1 - r.x0) * (r.y1 - r.y0);
                // A form that is the page, or that holds words, is its frame and not a picture on it.
                if i.is_form && (area > whole * 0.8 || words.iter().any(|w| r.x0 <= w.rect.x0 + 2. && r.x1 >= w.rect.x1 - 2. && r.y0 <= w.rect.y0 + 2. && r.y1 >= w.rect.y1 - 2.)) { return None }
                (area > 4. && r.x1 > 0. && r.y1 > 0. && (r.x0 as f64) < p.g.size.0 && (r.y0 as f64) < p.g.size.1).then(|| Image { z: i.op, at, rect: r, opacity: clear.get(at).copied().unwrap_or(1.) as f32, pixels: (!i.is_form).then_some((i.width, i.height)), cropped: i.has_editor_crop() })
            }).collect();
            Ok(Contents { words, images })
        })
    }

    pub fn about(&self) -> About {
        let info = ["Title", "Author", "Subject", "Keywords", "Creator", "Producer", "CreationDate", "ModDate"].into_iter().filter_map(|k| Some((k.to_string(), org::info(&self.doc, k)?))).collect();
        let there = ed::marks_present(&self.doc);
        About {
            info, prints: [Print::Header, Print::Watermark, Print::Background].into_iter().filter(|p| there.contains(&kind_of(*p))).collect(),
            header: ed::header_footers(&self.doc).pop().map(|h| h.settings).map(|h| Header { text: h.text, size: h.font_size as f32, color: h.color.map(|v| v as f32), start: h.start_number }),
            locked: self.password.is_some(),
            version: String::from_utf8_lossy(self.doc.bytes().get(5..8).unwrap_or_default()).into_owned(),
        }
    }

    pub fn fields(&self, geometry: &[Geometry]) -> Vec<Field> {
        forms::fields(&self.doc).into_iter().map(|f| {
            use forms::{FieldKind as K, flags};
            let kind = match f.kind {
                K::Text if f.has(flags::PASSWORD) => Kind::Password,
                K::Text if f.has(flags::MULTILINE) => Kind::Lines,
                K::Text => Kind::Text,
                K::CheckBox => Kind::Check,
                K::Radio => Kind::Radio,
                K::PushButton => Kind::Button,
                K::Combo if f.has(flags::EDIT) => Kind::Editable,
                K::Combo => Kind::Combo,
                K::List => Kind::List,
                K::Signature => Kind::Signature,
            };
            let on = |w: &forms::Widget| w.on_state.as_ref().is_some_and(|s| w.state.as_ref() == Some(s));
            Field {
                boxes: f.widgets.iter().filter_map(|w| { let page = w.page?; Some((page, Place::on(geometry, page).ok()?.seen(w.rect.map(|v| v as f32)), on(w))) }).collect(),
                multi: f.has(flags::MULTI_SELECT), align: f.quadding.clamp(0, 2) as u8,
                size: forms::appearance::parse_da(&f.da).size as f32, tab: f.widgets.iter().map(|w| w.tab).min().unwrap_or(usize::MAX),
                format: match &f.actions.format {
                    af::Format::None if f.actions.unsupported.iter().any(|u| *u != "calculate") => Format::Other, af::Format::None => Format::None,
                    af::Format::Number { decimals, .. } => Format::Number { decimals: *decimals }, af::Format::Percent { decimals, .. } => Format::Percent { decimals: *decimals }, af::Format::Date(_) => Format::Date, _ => Format::Other,
                },
                calc: match &f.actions.calculate {
                    af::Calculate::None if f.actions.scripts.calculate.is_some() => Calc::Other, af::Calculate::None => Calc::None, af::Calculate::Notation(s) => Calc::Formula(s.clone()), af::Calculate::Custom(_) => Calc::Other,
                    af::Calculate::Simple { op, fields } => Calc::Of(match op { af::CalcOp::Sum => Op::Sum, af::CalcOp::Product => Op::Product, af::CalcOp::Average => Op::Average, af::CalcOp::Minimum => Op::Least, af::CalcOp::Maximum => Op::Most }, fields.clone()),
                },
                read_only: f.read_only(), required: f.has(flags::REQUIRED), max_len: f.max_len,
                options: f.options.iter().map(|o| o.1.clone()).collect(), selected: f.selected, value: f.value, tip: f.tooltip, name: f.name, kind,
            }
        }).collect()
    }

    /// The file attached by the annotation at `at`, and what it is called.
    pub fn attached(&self, at: (usize, usize)) -> Result<(String, Vec<u8>), Error> {
        let doc = &self.doc;
        let page = pdfcraft_model::pages(doc).into_iter().nth(at.0).ok_or(Error::NoPage(at.0))?;
        let all = page.dict.get(b"Annots").map(|a| doc.resolve(a)).ok_or(Error::Nothing)?;
        let own = all.as_array().and_then(|a| a.get(at.1)).map(|a| doc.resolve(a)).ok_or(Error::Nothing)?;
        let spec = own.as_dict().and_then(|d| d.get(b"FS")).map(|f| doc.resolve(f)).ok_or(Error::Nothing)?;
        let spec = spec.as_dict().ok_or(Error::Nothing)?;
        let name = [b"UF".as_slice(), b"F"].iter().find_map(|k| doc.resolve(spec.get(k)?).as_string().map(|s| s.to_text())).unwrap_or_default();
        let files = spec.get(b"EF").map(|e| doc.resolve(e)).ok_or(Error::Nothing)?;
        let file = files.as_dict().and_then(|d| [b"F".as_slice(), b"UF"].iter().find_map(|k| d.get(k))).map(|f| doc.resolve(f)).ok_or(Error::Nothing)?;
        let cos::Object::Stream(s) = &*file else { return Err(Error::Nothing) };
        // a small file can say it is a very large one
        Ok((name, cos::DecodeBudget::new(1 << 30, usize::MAX).decode_strict(doc, s).map_err(no)?))
    }

    /// Pages `pages`, or all of them, as a file of their own.
    pub fn extract(&self, pages: &[usize]) -> Result<Vec<u8>, Error> {
        let out = org::extract_pages(&self.doc, pages).map_err(no)?;
        cos::write_full(&out, &cos::SaveOptions { mod_date: Some(now()), id_seed: seed(), object_streams: true, ..Default::default() }).map_err(no)
    }
}

/// The words of the pages `Edit::FindFields` looks at, each with its place.
pub(crate) type Words = Vec<Vec<(String, Rect)>>;
pub(crate) fn words(t: &crate::TextPage) -> Vec<(String, Rect)> {
    let mut out = vec![];
    let mut from = None;
    for (i, c) in t.text.char_indices().chain([(t.text.len(), ' ')]) {
        match (c.is_whitespace(), from) {
            (false, None) => from = Some(i),
            (true, Some(a)) => { if let Some(r) = t.rects(a..i).into_iter().reduce(|a, b| Rect { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }) { out.push((t.text[a..i].to_string(), r)) } from = None }
            _ => {}
        }
    }
    out
}

/// How tall a box `w` wide must be for all of `text`.
fn tall(text: &str, size: f32, w: f32, line: f32) -> f32 {
    use an::appearance as ap;
    let (size, pad) = (size.clamp(1., 500.) as f64, 2. + line as f64);
    (ap::text_lines_height(&pdfcraft_fonts::wrap_with(text, size, (w as f64 - 2. * pad).max(1.), ap::text_width), size) + 2. * pad + 2.) as f32
}

/// A text box as tall as its words, its top staying: `down`, made shorter too.
fn fit(doc: &mut cos::Document, at: (usize, usize), p: &Place, down: bool, meta: &an::Meta) -> Result<(), Error> {
    let Some(x) = an::props(doc, at.0, at.1).filter(|x| x.subtype == "FreeText") else { return Ok(()) };
    // A callout's box is only part of its annotation: it keeps its size.
    let Some(m) = an::summaries(doc).into_iter().find(|s| (s.page, s.index) == at && s.points.is_empty()) else { return Ok(()) };
    let r = p.seen(m.rect);
    let need = tall(m.contents.as_deref().unwrap_or(""), x.font_size.unwrap_or(12.) as f32, r.x1 - r.x0, x.width.unwrap_or(0.) as f32);
    let now = r.y1 - r.y0;
    if need > now + 0.1 || down && need < now - 0.1 { an::set_rect(doc, at.0, at.1, p.rect(&Rect { y1: r.y0 + need, ..r }), meta).map_err(no)? }
    Ok(())
}

/// Words and the frame around them as outlines, so a stamp looks the same everywhere.
fn stamp(p: &Place, at: Pt, h: f32, words: &str) -> Result<an::Shape, Error> {
    let em = h * 0.56;
    let mut x = 0.;
    let mut glyphs = Vec::new();
    for c in words.chars().take(60) {
        let g = pdfcraft_fonts::craft_fonts().iter().find_map(|f| pdfcraft_fonts::craft_glyph(f, c).ok()).ok_or_else(|| Error::Refused(format!("no font has {c}")))?;
        let w = g.width as f32 * em;
        glyphs.push((x, g));
        x += w;
    }
    let (w, line) = (x + h * 0.8, h * 0.07);
    let r = Rect { x0: at.0 - w / 2., y0: at.1 - h / 2., x1: at.0 + w / 2., y1: at.1 + h / 2. };
    let user = p.rect(&r);
    let to = |q: Pt| { let q = p.pt(q); [(q[0] - user[0]) / (user[2] - user[0]), (q[1] - user[1]) / (user[3] - user[1])] };
    let frame = |by: f32, round: f32, back: bool| {
        let mut c: Vec<Pt> = [(r.x1 - by, r.y0 + by, -1f32, 1f32, -90f32), (r.x1 - by, r.y1 - by, -1., -1., 0.), (r.x0 + by, r.y1 - by, 1., -1., 90.), (r.x0 + by, r.y0 + by, 1., 1., 180.)].iter()
            .flat_map(|(x, y, sx, sy, a)| (0..=6).map(move |i| { let t = (a + 15. * i as f32).to_radians(); (x + sx * round + t.cos() * round, y + sy * round + t.sin() * round) })).collect();
        if back { c.reverse() }
        c.into_iter().map(to).collect::<Vec<_>>()
    };
    let mut contours = vec![frame(0., h * 0.16, false), frame(line, h * 0.1, true)];
    let (left, base) = (r.x0 + h * 0.4, r.y0 + h * 0.5 + em * 0.36);
    for (x, g) in glyphs { contours.extend(g.contours.iter().map(|c| c.iter().map(|q| to((left + x + q[0] as f32 * em, base - q[1] as f32 * em))).collect())); }
    Ok(an::Shape::TypedSignature { rect: user, contours })
}

fn form_pages(doc: &cos::Document) -> Vec<usize> {
    forms::fields(doc).iter().flat_map(|f| f.widgets.iter().filter_map(|w| w.page)).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}
fn pages_of(doc: &cos::Document, name: &str) -> Vec<usize> {
    forms::fields(doc).iter().filter(|f| f.name == name).flat_map(|f| f.widgets.iter().filter_map(|w| w.page)).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}

fn unix() -> std::time::Duration { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default() }
fn kind_of(p: Print) -> ed::MarkKind { match p { Print::Header => ed::MarkKind::HeaderFooter, Print::Watermark => ed::MarkKind::Watermark, Print::Background => ed::MarkKind::Background } }
fn today() -> (i64, u32, u32) {
    let d = now();
    let n = |a: usize, b: usize| d.get(a..b).and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
    (n(2, 6) as i64, n(6, 8), n(8, 10))
}
fn now() -> String { cos::pdf_date(unix().as_secs() as i64) }
pub(crate) fn seed() -> u64 { unix().as_nanos() as u64 }
