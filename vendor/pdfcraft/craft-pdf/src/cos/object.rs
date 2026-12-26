//! The PDF object model (ISO 32000-2 §7.3).
//!
//! Dictionaries keep their key order so rewritten objects stay recognisable in diffs and
//! byte-stable when re-serialized. Streams keep their *encoded* bytes; decoding is on demand.

use crate::filters::{Filter, Params};

use crate::cos::{Bytes, CosError};

/// An indirect reference: object number and generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjRef {
    pub num: u32,
    pub generation: u16,
}

impl ObjRef {
    pub const fn new(num: u32, generation: u16) -> Self {
        Self { num, generation }
    }
}

impl std::fmt::Display for ObjRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} R", self.num, self.generation)
    }
}

/// A string object. `hex` records how it was written, so it is re-emitted the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfString {
    pub bytes: Vec<u8>,
    pub hex: bool,
}

impl PdfString {
    pub fn literal(bytes: impl Into<Vec<u8>>) -> Self {
        Self { bytes: bytes.into(), hex: false }
    }

    /// A text string (ISO 32000-2 §7.9.2.2): PDFDocEncoding when possible, else UTF-16BE with BOM.
    pub fn text(s: &str) -> Self {
        if s.chars().all(|c| (' '..='~').contains(&c) || c == '\n' || c == '\r' || c == '\t') {
            return Self::literal(s.as_bytes().to_vec());
        }
        let mut bytes = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            bytes.extend_from_slice(&u.to_be_bytes());
        }
        Self { bytes, hex: false }
    }

    /// Decode a text string: UTF-16BE (BOM), UTF-8 (BOM, PDF 2.0) or PDFDocEncoding.
    ///
    /// Lenient beyond the spec, as readers are: invalid sequences after a BOM decode lossily
    /// instead of dropping the string, a BOM-less string whose bytes are valid UTF-8 with
    /// non-ASCII bytes (written by some producers) is read as UTF-8 rather than as
    /// PDFDocEncoding mojibake, and stray leading U+FEFF (doubled BOMs) are removed.
    pub fn to_text(&self) -> String {
        self.text_chars().collect()
    }

    /// The characters [`PdfString::to_text`] decodes, one at a time, without building a string.
    pub fn text_chars(&self) -> TextChars<'_> {
        let decode = match self.bytes.as_slice() {
            [0xFE, 0xFF, rest @ ..] => {
                let units: fn(&[u8; 2]) -> u16 = |c| u16::from_be_bytes(*c);
                Decode::Utf16(char::decode_utf16(rest.as_chunks::<2>().0.iter().map(units)))
            }
            [0xEF, 0xBB, 0xBF, rest @ ..] => Decode::Utf8Lossy { chunks: rest.utf8_chunks(), valid: "".chars(), replace: false },
            b => match std::str::from_utf8(b) {
                // Pure ASCII is identical either way; only non-ASCII UTF-8 needs the switch.
                Ok(utf8) if !b.is_ascii() => Decode::Utf8(utf8.chars()),
                _ => Decode::PdfDoc(b.iter()),
            },
        };
        TextChars { decode, leading: true }
    }

    /// Whether the string decodes to `s` ([`PdfString::to_text`]), compared without allocating.
    pub fn text_eq(&self, s: &str) -> bool {
        self.text_chars().eq(s.chars())
    }
}

/// The characters of a text string: [`PdfString::text_chars`].
pub struct TextChars<'a> {
    decode: Decode<'a>,
    /// Still at the start, where stray U+FEFF (doubled BOMs) are dropped.
    leading: bool,
}

/// The UTF-16BE code units after a BOM (an odd last byte is left out).
type Utf16Units<'a> = std::iter::Map<std::slice::Iter<'a, [u8; 2]>, fn(&[u8; 2]) -> u16>;

enum Decode<'a> {
    Utf16(std::char::DecodeUtf16<Utf16Units<'a>>),
    /// After a UTF-8 BOM: each invalid sequence is one U+FFFD, as `String::from_utf8_lossy` has it.
    Utf8Lossy {
        chunks: std::str::Utf8Chunks<'a>,
        valid: std::str::Chars<'a>,
        replace: bool,
    },
    Utf8(std::str::Chars<'a>),
    PdfDoc(std::slice::Iter<'a, u8>),
}

impl Iterator for Decode<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Decode::Utf16(units) => units.next().map(|u| u.unwrap_or(char::REPLACEMENT_CHARACTER)),
            Decode::Utf8Lossy { chunks, valid, replace } => loop {
                if let Some(c) = valid.next() {
                    return Some(c);
                }
                if *replace {
                    *replace = false;
                    return Some(char::REPLACEMENT_CHARACTER);
                }
                let chunk = chunks.next()?;
                *valid = chunk.valid().chars();
                *replace = !chunk.invalid().is_empty();
            },
            Decode::Utf8(chars) => chars.next(),
            Decode::PdfDoc(bytes) => bytes.next().map(|&c| crate::crypt::pdfdoc_char(c)),
        }
    }
}

impl Iterator for TextChars<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        loop {
            let c = self.decode.next()?;
            if self.leading && c == '\u{FEFF}' {
                continue;
            }
            self.leading = false;
            return Some(c);
        }
    }
}

/// A name object (without the leading `/`, with `#xx` escapes already decoded).
pub type Name = Vec<u8>;

#[cfg(test)]
thread_local! {
    /// Key comparisons and index lookups made by [`Dict`] on this thread.
    static KEY_COMPARES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Entries from which a [`Dict`] keeps a key index. Smaller dictionaries (nearly all of them)
/// search their entries; a parsed file controls the key count, and a linear search per
/// inserted key would make a dictionary of many distinct keys quadratic to build.
const INDEX_FROM: usize = 32;

/// An ordered dictionary.
#[derive(Clone, Default)]
pub struct Dict {
    entries: Vec<(Name, Object)>,
    /// Key to position in `entries`, kept once the dictionary reaches [`INDEX_FROM`] entries.
    /// Boxed so that every `Dict`, and so every `Object`, grows by one pointer, not by a map.
    #[allow(clippy::box_collection)]
    index: Option<Box<std::collections::HashMap<Name, usize>>>,
}

impl PartialEq for Dict {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl std::fmt::Debug for Dict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dict").field("entries", &self.entries).finish()
    }
}

impl Dict {
    pub fn new() -> Self {
        Self::default()
    }

    fn position(&self, key: &[u8]) -> Option<usize> {
        if let Some(index) = &self.index {
            #[cfg(test)]
            KEY_COMPARES.with(|c| c.set(c.get() + 1));
            return index.get(key).copied();
        }
        self.entries.iter().position(|(k, _)| {
            #[cfg(test)]
            KEY_COMPARES.with(|c| c.set(c.get() + 1));
            k == key
        })
    }

    pub fn get(&self, key: &[u8]) -> Option<&Object> {
        self.position(key).and_then(|i| self.entries.get(i)).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &[u8]) -> Option<&mut Object> {
        let i = self.position(key)?;
        self.entries.get_mut(i).map(|(_, v)| v)
    }

    /// Insert or replace, keeping the position of an existing key.
    pub fn set(&mut self, key: impl Into<Name>, value: impl Into<Object>) {
        let key = key.into();
        let value = value.into();
        match self.position(&key).and_then(|i| self.entries.get_mut(i)) {
            Some((_, v)) => *v = value,
            None => {
                let at = self.entries.len();
                if let Some(index) = &mut self.index {
                    index.insert(key.clone(), at);
                } else if at + 1 >= INDEX_FROM {
                    let index = self.entries.iter().enumerate().map(|(i, (k, _))| (k.clone(), i)).chain([(key.clone(), at)]).collect();
                    self.index = Some(Box::new(index));
                }
                self.entries.push((key, value));
            }
        }
    }

    pub fn remove(&mut self, key: &[u8]) -> Option<Object> {
        let i = self.position(key)?;
        if let Some(index) = &mut self.index {
            index.remove(key);
            index.values_mut().filter(|at| **at > i).for_each(|at| *at -= 1);
        }
        Some(self.entries.remove(i).1)
    }

    pub fn contains(&self, key: &[u8]) -> bool {
        self.get(key).is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Object)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn name(&self, key: &[u8]) -> Option<&[u8]> {
        self.get(key).and_then(Object::as_name)
    }

    pub fn int(&self, key: &[u8]) -> Option<i64> {
        self.get(key).and_then(Object::as_int)
    }

    pub fn reference(&self, key: &[u8]) -> Option<ObjRef> {
        self.get(key).and_then(Object::as_ref)
    }
}

impl FromIterator<(Name, Object)> for Dict {
    fn from_iter<T: IntoIterator<Item = (Name, Object)>>(iter: T) -> Self {
        let mut d = Dict::new();
        for (k, v) in iter {
            d.set(k, v);
        }
        d
    }
}

/// A stream: dictionary plus its data *as stored* (still filtered).
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub dict: Dict,
    pub raw: Bytes,
}

/// Upper bound for a single decoded stream (decompression-bomb defence).
pub const MAX_DECODED: usize = 1 << 30;

/// The most an image's `/JBIG2Globals` stream may decode to: the symbol and pattern dictionaries an
/// encoder shares between pages, themselves coded, so far less than any stream may decode to
/// ([`MAX_DECODED`]). They are decoded before the image's JBIG2 page is read, so the page's size
/// can't bound them: they have a limit of their own.
pub const MAX_JBIG2_GLOBALS: usize = 32 << 20;

impl Stream {
    /// A new stream from already-encoded bytes (`/Length` is set at write time).
    pub fn from_raw(dict: Dict, raw: Vec<u8>) -> Self {
        Self { dict, raw: raw.into() }
    }

    /// A new stream holding `data` compressed with Flate.
    pub fn flate(mut dict: Dict, data: &[u8]) -> Self {
        dict.set(b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec()));
        dict.remove(b"DecodeParms");
        Self { dict, raw: crate::filters::encode_flate(data).into() }
    }

    /// The filter chain declared in the dictionary.
    pub fn filters(&self) -> Vec<(Filter, Params)> {
        let names: Vec<&[u8]> = match self.dict.get(b"Filter") {
            Some(Object::Name(n)) => vec![n],
            Some(Object::Array(a)) => a.iter().filter_map(Object::as_name).collect(),
            _ => Vec::new(),
        };
        let parms: Vec<Option<&Dict>> = match self.dict.get(b"DecodeParms") {
            Some(Object::Dict(d)) => vec![Some(d)],
            Some(Object::Array(a)) => a.iter().map(Object::as_dict).collect(),
            _ => Vec::new(),
        };
        names
            .into_iter()
            .enumerate()
            // `/Crypt` is applied by the security handler when the object is loaded (§7.4.10).
            .filter(|(_, n)| *n != b"Crypt")
            .map(|(i, n)| {
                let p = parms.get(i).copied().flatten();
                let get = |k: &[u8], d: i64| p.and_then(|p| p.int(k)).unwrap_or(d);
                let params = Params {
                    predictor: get(b"Predictor", 1),
                    colors: get(b"Colors", 1),
                    bits_per_component: get(b"BitsPerComponent", 8),
                    columns: get(b"Columns", 1),
                    early_change: get(b"EarlyChange", 1),
                };
                (Filter::from_name(n), params)
            })
            .collect()
    }

    /// [`Stream::filters`], or an error when `/Filter` is present but is not a name or an
    /// array of names (an indirect reference, say): the data is not unfiltered, so it must not
    /// read as decoded.
    pub(crate) fn readable_filters(&self) -> Result<Vec<(Filter, Params)>, crate::filters::FilterError> {
        let readable = match self.dict.get(b"Filter") {
            None | Some(Object::Null | Object::Name(_)) => true,
            Some(Object::Array(a)) => a.iter().all(|f| f.as_name().is_some()),
            Some(_) => false,
        };
        if !readable {
            return Err(crate::filters::FilterError::Unsupported("/Filter is not a name or an array of names".into()));
        }
        Ok(self.filters())
    }

    /// Decoded data, tolerating truncated or corrupt encodings the way viewers do (the data
    /// decoded before the damage is returned). Decoding past
    /// [`crate::cos::budget::MAX_PAGE_DECODED`] (256 MiB), the most the renderer reads from one
    /// stream, is an error. Streams with image codecs fail with
    /// `CosError::Filter` (keep them encoded). Use `decoded_strict` to detect damage.
    pub fn decoded(&self) -> Result<Vec<u8>, CosError> {
        self.decoded_within(crate::cos::budget::MAX_PAGE_DECODED)
    }

    /// Like [`Stream::decoded`], for a stream whose decoded size has a tighter bound than
    /// [`MAX_DECODED`]: decoding past `max` bytes is an error.
    pub fn decoded_within(&self, max: usize) -> Result<Vec<u8>, CosError> {
        let decode =
            |chain: &[(Filter, Params)], data: &[u8], max| crate::filters::decode_tolerant(chain, data, max).map(|(v, _)| (v, 0)).map_err(|e| (e, 0));
        self.decode_chain(max, decode).map(|(v, _)| v).map_err(|(e, _)| CosError::Filter(e.to_string()))
    }

    /// [`Stream::decoded_within`] for a caller charging an allowance: the filter error is kept
    /// typed, so a caller can tell a spent limit from corrupt data, `max` bounds all filter
    /// stages together, and the result gives whether the data stopped at damage (it is then what
    /// decoded before it) and the bytes the stages decoded (the work done, on success and on
    /// failure).
    pub(crate) fn decoded_within_counted(&self, max: usize) -> Result<(Vec<u8>, bool, usize), (crate::filters::FilterError, usize)> {
        let mut damaged = false;
        let decode = |chain: &[(Filter, Params)], data: &[u8], max| {
            crate::filters::decode_tolerant_counted(chain, data, max).map(|(v, partial, spent)| {
                damaged = partial;
                (v, spent)
            })
        };
        self.decode_chain(max, decode).map(|(v, spent)| (v, damaged, spent))
    }

    /// [`Stream::decoded_within_counted`] with every filter stage also held to `each`, as
    /// [`Stream::decoded_within`] holds it, while `max` bounds the stages together
    /// ([`crate::filters::decode_tolerant_counted_each`]). Without filters the data is held to
    /// both.
    pub(crate) fn decoded_within_each_counted(
        &self,
        each: usize,
        max: usize,
    ) -> Result<(Vec<u8>, bool, usize), (crate::filters::FilterError, usize)> {
        let mut damaged = false;
        let decode = |chain: &[(Filter, Params)], data: &[u8], max| {
            crate::filters::decode_tolerant_counted_each(chain, data, each.min(MAX_DECODED), max).map(|(v, partial, spent)| {
                damaged = partial;
                (v, spent)
            })
        };
        let max = if self.readable_filters().is_ok_and(|chain| chain.is_empty()) { max.min(each) } else { max };
        self.decode_chain(max, decode).map(|(v, spent)| (v, damaged, spent))
    }

    /// [`Stream::decoded_within`] spending from `work`, what an operation may still do across a
    /// document's images ([`crate::filters::decode_tolerant_within`]).
    pub(crate) fn decoded_spending(&self, max: usize, work: &mut u64) -> Result<Vec<u8>, CosError> {
        let filter = |e: crate::filters::FilterError| CosError::Filter(e.to_string());
        let chain = self.readable_filters().map_err(filter)?;
        crate::filters::decode_tolerant_within(&chain, &self.raw, max.min(MAX_DECODED), work).map_err(filter)
    }

    /// [`Stream::decoded_spending`] for the samples of an image `rows` high (its `/Height`):
    /// [`crate::filters::decode_image_tolerant_within`].
    pub(crate) fn decoded_image_rows_spending(&self, max: usize, rows: u32, work: &mut u64) -> Result<Vec<u8>, CosError> {
        let filter = |e: crate::filters::FilterError| CosError::Filter(e.to_string());
        let chain = self.readable_filters().map_err(filter)?;
        crate::filters::decode_image_tolerant_within(&chain, &self.raw, max.min(MAX_DECODED), rows, work).map_err(filter)
    }

    /// The stream decoded through its filters by `decode`, or copied when it has none, within
    /// `max` and [`MAX_DECODED`].
    fn decode_chain(
        &self,
        max: usize,
        decode: impl FnOnce(&[(Filter, Params)], &[u8], usize) -> Result<(Vec<u8>, usize), (crate::filters::FilterError, usize)>,
    ) -> Result<(Vec<u8>, usize), (crate::filters::FilterError, usize)> {
        let max = max.min(MAX_DECODED);
        let chain = self.readable_filters().map_err(|e| (e, 0))?;
        if chain.is_empty() {
            return self
                .raw_within_typed(max)
                .map(|v| {
                    let n = v.len();
                    (v, n)
                })
                .map_err(|e| (e, 0));
        }
        decode(&chain, &self.raw, max)
    }

    /// Decoded data, bounded by [`MAX_DECODED`]; any corruption is an error.
    pub fn decoded_strict(&self) -> Result<Vec<u8>, CosError> {
        self.decoded_strict_within(MAX_DECODED)
    }

    /// Like [`Stream::decoded_strict`], bounded by `max` (and [`MAX_DECODED`]): for data that
    /// will be copied elsewhere, where a damaged stream must not pass for a shorter one.
    pub fn decoded_strict_within(&self, max: usize) -> Result<Vec<u8>, CosError> {
        let decode = |chain: &[(Filter, Params)], data: &[u8], max| crate::filters::decode(chain, data, max).map(|v| (v, 0)).map_err(|e| (e, 0));
        self.decode_chain(max, decode).map(|(v, _)| v).map_err(|(e, _)| CosError::Filter(e.to_string()))
    }

    /// [`Stream::decoded_strict`] bounded by `max` and counted like
    /// [`Stream::decoded_within_counted`].
    pub(crate) fn decoded_strict_within_counted(&self, max: usize) -> Result<(Vec<u8>, usize), (crate::filters::FilterError, usize)> {
        self.decode_chain(max, crate::filters::decode_counted)
    }

    /// Data after the first filter alone, bounded by `max`: the rest of the chain stays encoded.
    /// Any corruption in that first filter is an error.
    pub fn decoded_first_filter_strict(&self, max: usize) -> Result<Vec<u8>, CosError> {
        let mut chain = self.readable_filters().map_err(|e| CosError::Filter(e.to_string()))?;
        chain.truncate(1);
        if chain.is_empty() {
            return self.raw_within(max);
        }
        crate::filters::decode(&chain, &self.raw, max.min(MAX_DECODED)).map_err(|e| CosError::Filter(e.to_string()))
    }

    fn raw_within(&self, max: usize) -> Result<Vec<u8>, CosError> {
        self.raw_within_typed(max).map_err(|e| CosError::Filter(e.to_string()))
    }

    fn raw_within_typed(&self, max: usize) -> Result<Vec<u8>, crate::filters::FilterError> {
        let max = max.min(MAX_DECODED);
        // An empty decoder chain still produces an owned output buffer: check its limit
        // before cloning, including streams whose /Crypt filter was applied on load.
        if self.raw.len() > max {
            return Err(crate::filters::FilterError::LimitExceeded(max));
        }
        Ok(self.raw.to_vec())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    String(PdfString),
    Name(Name),
    Array(Vec<Object>),
    Dict(Dict),
    Stream(Stream),
    Ref(ObjRef),
}

impl Object {
    pub fn name(n: &str) -> Self {
        Object::Name(n.as_bytes().to_vec())
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Object::Int(i) => Some(*i),
            Object::Real(r) if r.fract() == 0.0 && r.is_finite() => Some(*r as i64),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Object::Int(i) => Some(*i as f64),
            Object::Real(r) => Some(*r),
            _ => None,
        }
    }

    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Object::Name(n) => Some(n),
            _ => None,
        }
    }

    pub fn as_ref(&self) -> Option<ObjRef> {
        match self {
            Object::Ref(r) => Some(*r),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Object::Dict(d) => Some(d),
            Object::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }

    pub fn as_dict_mut(&mut self) -> Option<&mut Dict> {
        match self {
            Object::Dict(d) => Some(d),
            Object::Stream(s) => Some(&mut s.dict),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<Object>> {
        match self {
            Object::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_string(&self) -> Option<&PdfString> {
        match self {
            Object::String(s) => Some(s),
            _ => None,
        }
    }
}

impl From<i64> for Object {
    fn from(v: i64) -> Self {
        Object::Int(v)
    }
}
impl From<i32> for Object {
    fn from(v: i32) -> Self {
        Object::Int(v as i64)
    }
}
impl From<f64> for Object {
    fn from(v: f64) -> Self {
        Object::Real(v)
    }
}
impl From<bool> for Object {
    fn from(v: bool) -> Self {
        Object::Bool(v)
    }
}
impl From<ObjRef> for Object {
    fn from(v: ObjRef) -> Self {
        Object::Ref(v)
    }
}
impl From<Dict> for Object {
    fn from(v: Dict) -> Self {
        Object::Dict(v)
    }
}
impl From<Vec<Object>> for Object {
    fn from(v: Vec<Object>) -> Self {
        Object::Array(v)
    }
}
impl From<PdfString> for Object {
    fn from(v: PdfString) -> Self {
        Object::String(v)
    }
}
impl From<Stream> for Object {
    fn from(v: Stream) -> Self {
        Object::Stream(v)
    }
}

