//! A shared allowance for operations that decode many streams.

use std::collections::HashSet;

use crate::filters::FilterError;

use crate::cos::{CosError, Document, ObjRef, Object, Stream};

/// The steps of decoding an operation over a document's images may take whatever the file's size.
/// A step of JBIG2 decoding ([`hayro_jbig2::Image::decode_within`]) is about a pixel, and takes 6 to
/// 16 ns, so this is 2 to 5 minutes, and about as long again for what an operation does with the
/// pixels. A page scanned at 300 dpi takes about 17 million, 8.4 for its pixels and that again to
/// decode them, so this alone reads about 1,000 of them. A byte into or out of a filter is a step
/// too, and takes less: 3 ns at most, or up to 19 ns through a predictor on samples of a bit. A
/// byte Flate reads is [`crate::filters::FLATE_READ_WORK`] steps besides, since inflating blocks
/// that make nothing takes up to 21 ns a byte: about 7 ns a step.
const IMAGE_WORK: u64 = 1 << 34;
/// The steps each byte of the file adds to [`IMAGE_WORK`], so that a long scan is read whole: such a
/// page pays for itself with about 2 KB of the file, about the smallest a page of text is stored
/// in, and a stream of any filter this reads can be decoded about 8 times at Flate's best, 1,032 to
/// one. So what a hostile file can ask for grows with its length, by about 14 minutes for 10 MB.
const IMAGE_WORK_PER_BYTE: u64 = 1 << 13;

/// Decoded bytes one page's content walk may produce in all: its `/Contents` streams and every
/// form XObject it enters, each occurrence counted again.
pub const MAX_PAGE_DECODED: usize = 256 << 20;
/// Form XObjects one page's content walk may enter, each entry counted again.
pub const MAX_PAGE_FORMS: usize = 50_000;

/// The most pixels an image redaction decodes, to clear the ones under a mark or to store again
/// without the `/JBIG2Globals` it shares with a redacted image (an app's redaction).
/// An optimizer that has JBIG2 images share a dictionary should share it only within this many
/// pixels, so that redaction can store each of them again: one it couldn't would refuse the
/// redaction.
pub const MAX_REDACTED_IMAGE_PIXELS: u64 = 64 << 20;

/// The steps a sample of a JPEG costs: a few bytes can hold a page of one grey, and decoding,
/// resampling and storing it took about 20 to 45 ns a sample.
const JPEG_WORK: u64 = 2;
/// The steps a byte of a JPEG costs to read: its tables took 24 ns a byte before a size was known,
/// and images can share one, so reading it again for each has to count.
const JPEG_READ_WORK: u64 = 4;

/// A stream decode within a byte bound, with the bytes its filter stages decoded: the data and
/// whether it stopped at damage, or the error, each with that count.
type Decoder = fn(&Stream, usize) -> Result<(Vec<u8>, bool, usize), (FilterError, usize)>;

/// What one operation over a document's images may still spend decoding them: exporting them,
/// optimizing them, and storing LZW streams with Flate as it does, clearing them for redaction.
///
/// An image has its own limit, which doesn't bound a file of thousands of images made to reach it:
/// a few hundred bytes of JBIG2 can ask for seconds of decoding, 4 KB of Flate inside Flate for a
/// gigabyte, and an image that shares `/JBIG2Globals` decodes them again. So images share this
/// allowance, whatever they do with what they decode and whether or not it works, and past it they
/// aren't decoded. A caller then treats them as it does an image it can't read, and
/// [`ImageBudget::refused`] says how many there were.
///
/// An image also pays for its pixels once decoded, as what reads it goes through them one by one
/// however few bytes coded them: blank rows of fax or Flate take almost none. It pays for no more
/// than its data holds, a bit a pixel at least, so an image declaring a size its data doesn't fill
/// costs what a smaller one would, not the run's allowance. A JPEG pays for its samples when
/// it is decoded ([`ImageBudget::pay_jpeg`]), and is otherwise not charged, as JPEG 2000 isn't:
/// their decoders don't run here.
#[derive(Debug)]
pub struct ImageBudget {
    work: u64,
    refused: usize,
}

impl ImageBudget {
    /// The allowance for an operation on `doc`, which a longer file makes larger. The streams made
    /// or changed since it was opened count as the file's bytes do, so a document built in memory
    /// (combined, created, or given pages of scans) gets what it would once saved and opened again.
    pub fn new(doc: &Document) -> Self {
        let length = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        let edited = doc
            .scan_objects_subset(doc.modified_objects())
            .filter_map(|(_, object)| match &*object.ok()? {
                Object::Stream(s) => Some(length(s.raw.len())),
                _ => None,
            })
            .fold(0u64, u64::saturating_add);
        let bytes = length(doc.bytes().len()).saturating_add(edited);
        Self::with_work(IMAGE_WORK.saturating_add(bytes.saturating_mul(IMAGE_WORK_PER_BYTE)))
    }

    /// An allowance of `work` steps of decoding.
    pub fn with_work(work: u64) -> Self {
        Self { work, refused: 0 }
    }

    /// The samples of image `s`, decoded and charged to the allowance: the one way to decode an
    /// image outside the renderer, so that an operation over many images can't decode them without
    /// one.
    ///
    /// They go through its filters ([`Stream::decoded`]), or, for a CCITT fax or JBIG2 image (its
    /// last filter), through the filters before it and then [`crate::filters::decode_ccitt_within`]
    /// with its [`Document::fax_params`], or [`crate::filters::decode_jbig2_within`] with its
    /// `/JBIG2Globals`, as `CCITTFaxDecode` and `JBIG2Decode` give them (ISO 32000-2 §7.4.6,
    /// §7.4.7). Parameters given by reference count, for every filter
    /// ([`Document::with_direct_parms`]). A fax image's `/Columns` has to be its `/Width`, and a
    /// JBIG2 image's page its `/Width` × `/Height`: a PDF renderer draws the whole page into
    /// the image. Up to its `/Height` rows are decoded, whatever a fax image's `/Rows` says; damaged
    /// fax data gives fewer, so a caller checks it has the rows it needs. Damaged JBIG2 data, and
    /// globals that can't be read (within [`MAX_JBIG2_GLOBALS`](crate::cos::MAX_JBIG2_GLOBALS)), are an
    /// error.
    ///
    /// No stage, the filters before a fax or JBIG2 decoder included, may produce more than `max`
    /// bytes, nor more than [`MAX_DECODED`](crate::cos::MAX_DECODED). A JBIG2 image's `/JBIG2Globals`
    /// are another stream, shared between images, and are decoded within `MAX_JBIG2_GLOBALS`
    /// whatever `max` is. Each filter as it runs, the globals when they have to be read, and the fax
    /// or JBIG2 decoder spend from the allowance, and the image then pays for its pixels; with
    /// nothing left an image is refused before anything is read, its globals included.
    ///
    /// ```
    /// # let doc = craft_pdf::cos::Document::new_empty();
    /// # let s = craft_pdf::cos::Stream::from_raw(craft_pdf::cos::Dict::new(), Vec::new());
    /// let samples = craft_pdf::cos::ImageBudget::new(&doc).decode(&doc, &s, 1 << 20);
    /// assert_eq!(samples.unwrap(), b"");
    /// ```
    ///
    /// `Document` has no way of its own to decode an image:
    ///
    /// ```compile_fail
    /// # let doc = craft_pdf::cos::Document::new_empty();
    /// # let s = craft_pdf::cos::Stream::from_raw(craft_pdf::cos::Dict::new(), Vec::new());
    /// let _ = doc.decoded_image(&s);
    /// ```
    ///
    /// ```compile_fail
    /// # let doc = craft_pdf::cos::Document::new_empty();
    /// # let s = craft_pdf::cos::Stream::from_raw(craft_pdf::cos::Dict::new(), Vec::new());
    /// let _ = doc.decoded_image_within(&s, 1 << 20);
    /// ```
    pub fn decode(&mut self, doc: &Document, s: &Stream, max: usize) -> Result<Vec<u8>, CosError> {
        let decoded = doc.decoded_image_spending(s, max, &mut self.work);
        self.count_refused(s, &decoded);
        self.pay_size(s, decoded?)
    }

    /// Image `s` through its filters alone, charged to the allowance: [`Stream::decoded_within`]
    /// with its `/DecodeParms` given by reference read too ([`Document::with_direct_parms`]), for an
    /// image that has no fax or JBIG2 decoder to go through.
    pub fn decode_filters(&mut self, doc: &Document, s: &Stream, max: usize) -> Result<Vec<u8>, CosError> {
        let decoded = doc.with_direct_parms(s).decoded_spending(max, &mut self.work);
        self.count_refused(s, &decoded);
        let decoded = decoded?;
        if s.filters().iter().all(|(f, _)| f.is_decodable()) { self.pay_size(s, decoded) } else { Ok(decoded) }
    }

    /// `data` through `chain`, any corruption being an error ([`crate::filters::decode_within`]),
    /// for a stream a run rewrites rather than an image it reads, charged to the allowance.
    pub fn decode_chain(
        &mut self,
        chain: &[(crate::filters::Filter, crate::filters::Params)],
        data: &[u8],
        max: usize,
    ) -> Result<Vec<u8>, FilterError> {
        crate::filters::decode_within(chain, data, max, &mut self.work)
    }

    /// Pays `steps` of other work on decoded data, or spends all there is and says so.
    pub fn spend(&mut self, steps: u64) -> bool {
        let left = self.work.checked_sub(steps);
        self.work = left.unwrap_or(0);
        left.is_some()
    }

    /// Pays for `pixels` a decode goes on to work through, or spends all there is, and the image
    /// is refused.
    pub fn pay_pixels(&mut self, pixels: u64) -> bool {
        let paid = self.spend(pixels);
        self.refused += usize::from(!paid);
        paid
    }

    /// Pays for reading JPEG `data` and decoding its `samples`, as [`ImageBudget::pay_pixels`] does.
    /// A caller pays before its tables are parsed, which can be most of the file.
    pub fn pay_jpeg(&mut self, samples: u64, data: &[u8]) -> bool {
        let reading = (data.len() as u64).saturating_mul(JPEG_READ_WORK);
        self.pay_pixels(samples.saturating_mul(JPEG_WORK).saturating_add(reading))
    }

    /// Pays for the pixels of image `s` that its `decoded` data holds, those of its `/Width` and
    /// `/Height` but no more than a bit of the data each, unless it is JBIG2, whose decoder pays for
    /// its page, or isn't decoded here. What can't be paid for refuses the image.
    fn pay_size(&mut self, s: &Stream, decoded: Vec<u8>) -> Result<Vec<u8>, CosError> {
        if !charged(s) || matches!(s.filters().last(), Some((crate::filters::Filter::Jbig2, _))) {
            return Ok(decoded);
        }
        let side = |key: &[u8]| s.dict.int(key).and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
        let held = u64::try_from(decoded.len()).unwrap_or(u64::MAX).saturating_mul(8);
        if self.pay_pixels(side(b"Width").saturating_mul(side(b"Height")).min(held)) {
            Ok(decoded)
        } else {
            Err(CosError::Filter(FilterError::Spent.to_string()))
        }
    }

    /// An image that failed with nothing left was refused, unless it has a filter that costs
    /// nothing here, which fails whatever is left.
    fn count_refused(&mut self, s: &Stream, decoded: &Result<Vec<u8>, CosError>) {
        if decoded.is_err() && self.work == 0 && charged(s) {
            self.refused += 1;
        }
    }

    /// The decodes refused for lack of allowance: an image read twice over is counted twice.
    pub fn refused(&self) -> usize {
        self.refused
    }

    /// Charges `work` steps paid for out of another allowance, by a thread working on its own.
    pub fn charge(&mut self, work: u64) {
        self.work = self.work.saturating_sub(work);
    }

    /// The steps of decoding still allowed.
    pub fn work_left(&self) -> u64 {
        self.work
    }
}

/// Whether `s` can be decoded here and so charged: general filters, a fax or JBIG2 decoder last at
/// most. Those decoders anywhere else can't run.
fn charged(s: &Stream) -> bool {
    use crate::filters::Filter;
    s.readable_filters().is_ok_and(|chain| {
        chain.split_last().is_none_or(|((last, _), before)| {
            (last.is_decodable() || matches!(last, Filter::Jbig2 | Filter::CcittFax)) && before.iter().all(|(f, _)| f.is_decodable())
        })
    })
}

/// What one operation may still decode and enter across all the streams it reads.
///
/// [`MAX_DECODED`](crate::cos::MAX_DECODED) bounds one decode. It does not bound a page whose
/// `/Contents` names the same compressed stream thousands of times, or a form drawn thousands of
/// times from other forms: each occurrence would get a fresh allowance. A `DecodeBudget` is
/// shared by every decode of one operation, so the total decoded bytes and form entries stay
/// under fixed limits however the file repeats its references. A decode that runs past the
/// remaining allowance spends all of it, so a bomb referenced many times is inflated once.
#[derive(Debug)]
pub struct DecodeBudget {
    /// The whole allowance, for errors.
    limit: usize,
    bytes: usize,
    forms: usize,
    seen: HashSet<ObjRef>,
    /// Decodes refused for lack of allowance ([`DecodeBudget::refused`]).
    refusals: usize,
}

impl DecodeBudget {
    /// An allowance of `bytes` decoded bytes and `forms` form entries.
    pub fn new(bytes: usize, forms: usize) -> Self {
        Self { limit: bytes, bytes, forms, seen: HashSet::new(), refusals: 0 }
    }

    /// The allowance for one page: [`MAX_PAGE_DECODED`] bytes and [`MAX_PAGE_FORMS`] forms.
    pub fn page() -> Self {
        Self::new(MAX_PAGE_DECODED, MAX_PAGE_FORMS)
    }

    /// Decoded bytes still allowed.
    pub fn remaining(&self) -> usize {
        self.bytes
    }

    /// How many decodes were refused for lack of allowance: one that came once it was spent, or
    /// ran past what was left. A decode that spent exactly what was left wasn't refused, so an
    /// allowance used up to the byte has none.
    pub fn refused(&self) -> usize {
        self.refusals
    }

    /// Whether the allowance is spent and `stream`, which has data, would be refused, noting the
    /// refusal ([`DecodeBudget::refused`]): a caller asks this before resolving the stream's
    /// parameters, work the allowance doesn't count. A stream without data still reads.
    pub fn refuses(&mut self, stream: &Stream) -> bool {
        let refuses = self.bytes == 0 && !stream.raw.is_empty();
        self.refusals += usize::from(refuses);
        refuses
    }

    /// Whether a decode was refused for lack of allowance or a form entry for lack of visits.
    pub fn exhausted(&self) -> bool {
        self.bytes == 0 || self.forms == 0
    }

    /// `stream` decoded like [`Stream::decoded`], charged to the allowance. Fails, without
    /// decoding, once the allowance is spent. A stream damaged partway gives what decoded before
    /// the damage, so code that writes the stream back reads it with
    /// [`DecodeBudget::decode_with_damage`] instead.
    pub fn decode(&mut self, stream: &Stream) -> Result<Vec<u8>, CosError> {
        self.charge(stream, usize::MAX, Stream::decoded_within_counted).map(|(data, _)| data)
    }

    /// Like [`DecodeBudget::decode`], for a stream with a tighter bound of its own: decoding
    /// past `max` bytes is an error that charges `max`, the work it took to find out.
    pub fn decode_within(&mut self, stream: &Stream, max: usize) -> Result<Vec<u8>, CosError> {
        self.charge(stream, max, Stream::decoded_within_counted).map(|(data, _)| data)
    }

    /// Like [`DecodeBudget::decode_within`], with every filter stage held to `max`, as
    /// [`Stream::decoded_within`] holds it, and the stages together to `max` for each of them, the
    /// stream's `/DecodeParms` given by reference read in `doc` through a view of it that shares
    /// its data and copies no more of its dictionary than its filters and parameters
    /// ([`DecodeBudget::decode_with_damage`] reads it so). A
    /// stream so reads here when it reads without an allowance and the allowance can pay for
    /// what its stages decode, the output of one stage on top of another's. A stage past `max`
    /// is an error that charges what the stages before it decoded and `max`, the work it took to
    /// find out; past the stages' total it charges that total, and past what is left it spends
    /// all of it, as [`DecodeBudget::decode_within`] does.
    pub fn decode_stages_within(&mut self, doc: &Document, stream: &Stream, max: usize) -> Result<Vec<u8>, CosError> {
        // Before the parameters are resolved, work the allowance doesn't count.
        if self.refuses(stream) {
            return Err(CosError::Filter(FilterError::LimitExceeded(self.limit).to_string()));
        }
        let stream = doc.decoding_view(stream);
        let total = max.saturating_mul(stream.filters().len().max(1));
        let room = total.min(self.bytes);
        match stream.decoded_within_each_counted(max, room) {
            Ok((data, _, spent)) => {
                self.bytes = self.bytes.saturating_sub(spent);
                Ok(data)
            }
            // A stage stopped at `max`, below what was left of the room.
            Err((FilterError::LimitExceeded(_), spent)) if room.saturating_sub(spent) > max => {
                self.bytes = self.bytes.saturating_sub(spent.saturating_add(max));
                Err(CosError::Filter(FilterError::LimitExceeded(max).to_string()))
            }
            // At the stages' total, with more left.
            Err((FilterError::LimitExceeded(_), _)) if total < self.bytes => {
                self.bytes = self.bytes.saturating_sub(total);
                Err(CosError::Filter(FilterError::LimitExceeded(total).to_string()))
            }
            Err((FilterError::LimitExceeded(_), _)) => {
                self.bytes = 0;
                self.refusals += 1;
                Err(CosError::Filter(FilterError::LimitExceeded(self.limit).to_string()))
            }
            Err((e, spent)) => {
                self.bytes = self.bytes.saturating_sub(spent);
                Err(CosError::Filter(e.to_string()))
            }
        }
    }

    /// [`DecodeBudget::decode_within`] (`usize::MAX` for no bound of its own), with the stream's
    /// `/DecodeParms` given by reference read in `doc`, also saying whether the stream is damaged:
    /// `true` when a filter stopped at corrupt data, so the bytes are only what decoded before it.
    /// A stream written back from them loses everything after the damage, which other readers may
    /// still read.
    pub fn decode_with_damage(&mut self, doc: &Document, stream: &Stream, max: usize) -> Result<(Vec<u8>, bool), CosError> {
        self.charge(&doc.decoding_view(stream), max, Stream::decoded_within_counted)
    }

    /// `stream` decoded like [`Stream::decoded_strict`] (any corruption is an error), charged to
    /// the allowance, with its `/DecodeParms` given by reference read in `doc`.
    pub fn decode_strict(&mut self, doc: &Document, stream: &Stream) -> Result<Vec<u8>, CosError> {
        let strict: Decoder = |s, max| s.decoded_strict_within_counted(max).map(|(data, spent)| (data, false, spent));
        self.charge(&doc.decoding_view(stream), usize::MAX, strict).map(|(data, _)| data)
    }

    /// Decodes `stream` within `max` and the allowance, charging what every filter stage
    /// decoded: a stage's output counts even when a later stage shrinks it, and a corrupt stream
    /// pays for the bytes decoded before the error, so referencing a stream again and again
    /// spends the allowance by the work each decode does.
    fn charge(&mut self, stream: &Stream, max: usize, decode: Decoder) -> Result<(Vec<u8>, bool), CosError> {
        if self.refuses(stream) {
            return Err(CosError::Filter(FilterError::LimitExceeded(self.limit).to_string()));
        }
        if max < self.bytes {
            let result = decode(stream, max);
            let spent = match &result {
                Ok((_, _, spent)) => *spent,
                Err((FilterError::LimitExceeded(_), _)) => max,
                Err((_, spent)) => *spent,
            };
            self.bytes = self.bytes.saturating_sub(spent);
            return result.map(|(data, damaged, _)| (data, damaged)).map_err(|(e, _)| CosError::Filter(e.to_string()));
        }
        match decode(stream, self.bytes) {
            Ok((data, damaged, spent)) => {
                self.bytes = self.bytes.saturating_sub(spent);
                Ok((data, damaged))
            }
            Err((FilterError::LimitExceeded(_), _)) => {
                self.bytes = 0;
                self.refusals += 1;
                Err(CosError::Filter(FilterError::LimitExceeded(self.limit).to_string()))
            }
            Err((e, spent)) => {
                self.bytes = self.bytes.saturating_sub(spent);
                Err(CosError::Filter(e.to_string()))
            }
        }
    }

    /// Counts one form entry. `false` once [`DecodeBudget::new`]'s `forms` entries are spent:
    /// the caller leaves that form out.
    pub fn enter_form(&mut self) -> bool {
        match self.forms.checked_sub(1) {
            Some(left) => {
                self.forms = left;
                true
            }
            None => false,
        }
    }

    /// `true` the first time `r` is passed to this budget, for callers that need each
    /// referenced stream only once.
    pub fn first_visit(&mut self, r: ObjRef) -> bool {
        self.seen.insert(r)
    }

    /// Each stream `contents` names, decoded against the allowance, in order, its `/DecodeParms`
    /// given by reference read in `doc`. `contents` is a page's `/Contents`: one stream, or an
    /// array whose non-stream entries are left out. A stream that fails to decode, or arrives
    /// after the allowance is spent, is an `Err` in its place, so the caller chooses between
    /// skipping it and giving up.
    pub fn decode_contents(&mut self, doc: &Document, contents: &Object) -> Vec<Result<Vec<u8>, CosError>> {
        self.decode_contents_with_damage(doc, contents).into_iter().map(|read| read.map(|(data, _)| data)).collect()
    }

    /// [`DecodeBudget::decode_contents`], each stream also saying whether it is damaged partway
    /// ([`DecodeBudget::decode_with_damage`], which reads `/DecodeParms` given by reference).
    pub fn decode_contents_with_damage(&mut self, doc: &Document, contents: &Object) -> Vec<Result<(Vec<u8>, bool), CosError>> {
        match &*doc.resolve(contents) {
            Object::Stream(s) => vec![self.decode_with_damage(doc, s, usize::MAX)],
            Object::Array(list) => list
                .iter()
                .filter_map(|entry| match &*doc.resolve(entry) {
                    Object::Stream(s) => Some(self.decode_with_damage(doc, s, usize::MAX)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}


