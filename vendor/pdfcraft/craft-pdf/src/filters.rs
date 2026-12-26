//! PDF stream filters (ISO 32000-2 §7.4): the `/Filter` chain of a stream, for code that edits
//! or writes PDF files. The reader (`read`) decodes streams on its own.
//!
//! Decoding covers the general-purpose filters (`FlateDecode`, `LZWDecode` with
//! TIFF/PNG predictors, `ASCIIHexDecode`, `ASCII85Decode`, `RunLengthDecode`).
//! Image codecs (`DCTDecode`, `JPXDecode`, `JBIG2Decode`, `CCITTFaxDecode`),
//! `Crypt` and unknown filters are reported as [`FilterError::Unsupported`] so
//! callers keep such data encoded. CCITT fax and JBIG2 images decode on their own
//! ([`decode_ccitt_within`], [`decode_jbig2_within`]), each spending from an allowance the
//! caller shares across a run of images.
//!
//! The codecs themselves are `craft-stream-codecs`, re-exported here; this module adds Flate,
//! the chain (stage order, limits across stages, strict and tolerant decoding) and its
//! accounting. 1-bit samples can be encoded as CCITT Group 4 ([`encode_g4`]) or lossless JBIG2
//! ([`encode_jbig2`]), a group of images sharing their marks through `/JBIG2Globals`
//! ([`encode_jbig2_shared`]).
//!
//! Every decoder is bounded by a caller-supplied `max_output` (decompression-bomb
//! defence) and never panics on malformed input.

mod flate;

use std::borrow::Cow;

pub use craft_stream_codecs::{
    CcittParams, CodecError as FilterError, MAX_CCITT_COLUMNS, MAX_G4_COLUMNS, MAX_JBIG2_COLUMNS, MAX_JBIG2_PIXELS, Params, SharedJbig2,
    decode_ccitt_within, decode_jbig2_within, encode_g4, encode_jbig2, encode_jbig2_generic, encode_jbig2_shared,
};
use craft_stream_codecs::{Failure, Step, pay};
use craft_stream_codecs::{ascii85, asciihex, lzw, predictor, runlength};

/// A PDF stream filter, identified by its `/Filter` name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Filter {
    Flate,
    Lzw,
    AsciiHex,
    Ascii85,
    RunLength,
    Dct,
    Jpx,
    Jbig2,
    CcittFax,
    Crypt,
    /// Any other name (kept verbatim, lossily converted to UTF-8).
    Unknown(String),
}

impl Filter {
    /// Parses a filter name. Accepts the full names (ISO 32000-2 Table 6) and the
    /// inline-image abbreviations (Table 92): `Fl`, `LZW`, `AHx`, `A85`, `RL`, `DCT`, `CCF`.
    /// A leading `/` is ignored.
    pub fn from_name(name: &[u8]) -> Filter {
        let n = name.strip_prefix(b"/").unwrap_or(name);
        match n {
            b"FlateDecode" | b"Fl" => Filter::Flate,
            b"LZWDecode" | b"LZW" => Filter::Lzw,
            b"ASCIIHexDecode" | b"AHx" => Filter::AsciiHex,
            b"ASCII85Decode" | b"A85" => Filter::Ascii85,
            b"RunLengthDecode" | b"RL" => Filter::RunLength,
            b"DCTDecode" | b"DCT" => Filter::Dct,
            b"JPXDecode" => Filter::Jpx,
            b"JBIG2Decode" => Filter::Jbig2,
            b"CCITTFaxDecode" | b"CCF" => Filter::CcittFax,
            b"Crypt" => Filter::Crypt,
            other => Filter::Unknown(String::from_utf8_lossy(other).into_owned()),
        }
    }

    /// The full PDF name (without the leading `/`).
    pub fn name(&self) -> &str {
        match self {
            Filter::Flate => "FlateDecode",
            Filter::Lzw => "LZWDecode",
            Filter::AsciiHex => "ASCIIHexDecode",
            Filter::Ascii85 => "ASCII85Decode",
            Filter::RunLength => "RunLengthDecode",
            Filter::Dct => "DCTDecode",
            Filter::Jpx => "JPXDecode",
            Filter::Jbig2 => "JBIG2Decode",
            Filter::CcittFax => "CCITTFaxDecode",
            Filter::Crypt => "Crypt",
            Filter::Unknown(s) => s,
        }
    }

    /// True for the image codecs (DCT, JPX, JBIG2, CCITT fax).
    pub fn is_image_codec(&self) -> bool {
        matches!(self, Filter::Dct | Filter::Jpx | Filter::Jbig2 | Filter::CcittFax)
    }

    /// True for the general-purpose filters, which a chain can hold ([`decode`]).
    pub fn is_decodable(&self) -> bool {
        matches!(self, Filter::Flate | Filter::Lzw | Filter::AsciiHex | Filter::Ascii85 | Filter::RunLength)
    }
}

/// Decodes `data` through `chain` (first element applied first).
///
/// Image codecs, `Crypt` and unknown filters anywhere in the chain give
/// [`FilterError::Unsupported`] (callers keep such data encoded), as does a chain longer than
/// [`MAX_CHAIN`]. `max_output` bounds every intermediate buffer.
pub fn decode(chain: &[(Filter, Params)], data: &[u8], max_output: usize) -> Result<Vec<u8>, FilterError> {
    run(chain, data, max_output, None, true, false, None).map(|(v, _, _)| v).map_err(|(e, _)| e)
}

/// Like [`decode`] for a caller charging an allowance: `max_output` bounds the bytes all stages
/// decode together, each stage getting what the earlier ones left, and the result gives those
/// bytes, on success and on failure. A stage's output counts even when a later stage or its
/// predictor shrinks it.
pub fn decode_counted(chain: &[(Filter, Params)], data: &[u8], max_output: usize) -> Result<(Vec<u8>, usize), (FilterError, usize)> {
    run(chain, data, max_output, Some(max_output), true, false, None).map(|(v, _, spent)| (v, spent))
}

/// Like [`decode`], but on corrupt data returns what was decoded before the error and
/// reports `partial = true` (the behaviour viewers expect). The remaining filters of the
/// chain still run on the partial data. Limit and unsupported errors are still errors.
pub fn decode_tolerant(chain: &[(Filter, Params)], data: &[u8], max_output: usize) -> Result<(Vec<u8>, bool), FilterError> {
    run(chain, data, max_output, None, false, false, None).map(|(v, partial, _)| (v, partial)).map_err(|(e, _)| e)
}

/// [`decode_tolerant`] bounded and counted as [`decode_counted`] is.
pub fn decode_tolerant_counted(chain: &[(Filter, Params)], data: &[u8], max_output: usize) -> Result<(Vec<u8>, bool, usize), (FilterError, usize)> {
    run(chain, data, max_output, Some(max_output), false, false, None)
}

/// [`decode_tolerant_counted`] with the two bounds apart: `max_stage` bounds every stage, as
/// [`decode_tolerant`]'s bound does, and `max_output` the bytes all stages decode together. A
/// stage stopped by either gives [`FilterError::LimitExceeded`] and the bytes decoded before it.
pub fn decode_tolerant_counted_each(
    chain: &[(Filter, Params)],
    data: &[u8],
    max_stage: usize,
    max_output: usize,
) -> Result<(Vec<u8>, bool, usize), (FilterError, usize)> {
    run(chain, data, max_stage, Some(max_output), false, false, None)
}

/// [`decode_tolerant`], spending from `work`, what decoding may still cost across a run of images:
/// a step for each byte of `data`, paid before anything is decoded, [`FLATE_READ_WORK`] for each
/// byte a Flate stage reads, paid before it runs (again if it reads them twice), and one for each
/// byte a stage decodes, so a chain that fails, or a stage that goes past `max_output`, has paid for
/// what it did. No stage decodes past what is left: a chain that `work` can't pay for spends all of
/// it and stops there, so with nothing left nothing is read. A chain that can't be decoded at all
/// costs nothing, whatever is left, so what an image's filters are is known from the error.
///
/// Unlike [`decode_tolerant`], no filters at all gives `data` itself, within `max_output`.
pub fn decode_tolerant_within(chain: &[(Filter, Params)], data: &[u8], max_output: usize, work: &mut u64) -> Result<Vec<u8>, FilterError> {
    spending(chain, data, max_output, work, false, None)
}

/// [`decode_tolerant_within`] for the samples of an image `rows` high (its `/Height`), which the
/// last stage gives. When that stage is Flate with a PNG predictor and gives exactly `rows` rows
/// without the filter-type byte each predicted row starts with (ISO 32000-2 §7.4.4.4), its writer
/// declared the predictor without applying it: the output is taken as the samples, as other
/// readers take it, and reported as the damage it is, like any other corruption tolerated here.
/// Any other output has its predictor undone as [`decode_tolerant_within`] does.
pub fn decode_image_tolerant_within(
    chain: &[(Filter, Params)],
    data: &[u8],
    max_output: usize,
    rows: u32,
    work: &mut u64,
) -> Result<Vec<u8>, FilterError> {
    spending(chain, data, max_output, work, false, usize::try_from(rows).ok())
}

/// [`decode`], spending from `work` as [`decode_tolerant_within`] does: corrupt data is an error,
/// having paid for what was decoded before it.
pub fn decode_within(chain: &[(Filter, Params)], data: &[u8], max_output: usize, work: &mut u64) -> Result<Vec<u8>, FilterError> {
    spending(chain, data, max_output, work, true, None)
}

fn spending(
    chain: &[(Filter, Params)],
    data: &[u8],
    max_output: usize,
    work: &mut u64,
    strict: bool,
    rows: Option<usize>,
) -> Result<Vec<u8>, FilterError> {
    decodable(chain)?;
    pay(work, data.len() as u64)?;
    if chain.is_empty() {
        return if data.len() > max_output { Err(FilterError::LimitExceeded(max_output)) } else { Ok(data.to_vec()) };
    }
    let left = usize::try_from(*work).unwrap_or(usize::MAX);
    match run(chain, data, max_output, Some(left), strict, true, rows) {
        Ok((out, _, decoded)) => pay(work, decoded as u64).map(|()| out),
        // The stage stopped at the lower of the two, which took as much to find out.
        Err((FilterError::LimitExceeded(_), decoded)) if left.saturating_sub(decoded) > max_output => {
            pay(work, (decoded as u64).saturating_add(max_output as u64))?;
            Err(FilterError::LimitExceeded(max_output))
        }
        // Past what is left, a stage stops, or a Flate stage doesn't start.
        Err((FilterError::LimitExceeded(_) | FilterError::Spent, _)) => {
            *work = 0;
            Err(FilterError::Spent)
        }
        Err((e, decoded)) => pay(work, decoded as u64).and(Err(e)),
    }
}

/// Longest filter chain decoded. Real streams use one to three filters; every stage may produce
/// up to the output limit, so the chain length multiplies the work.
pub const MAX_CHAIN: usize = 8;

/// The steps each byte Flate reads costs where decoding is paid for ([`decode_tolerant_within`],
/// [`decode_within`]), besides the step it was paid as input and a step for each byte it makes.
/// Inflating does work for every block it reads, whether or not the block makes anything: an empty
/// fixed-Huffman block is ten bits (RFC 1951 §3.2.6). With flate2's zlib-rs backend (zlib-rs
/// 0.6.8, release build) the slowest blocks measured, empty dynamic ones, took 21 ns a byte read
/// to make nothing, empty fixed ones 9 and fixed ones of a literal each 6, so at this price the
/// worst per byte read comes to about 7 ns a step, inside what a step of JBIG2 decoding takes.
/// (miniz_oxide 0.9.1, flate2's backend here before, took about 1.7 µs for every fixed-Huffman
/// block, empty or not: 1,383 ns a byte read on empty ones.) A stage's start isn't priced, about
/// 0.25 µs: every way to repeat one takes bytes of the file, so what starts cost is bounded by the
/// file's length. Data a real encoder makes took 0.2 to 2.3 ns a byte made, its reading included, so
/// an image pays twice its stored length more than it would unpriced.
pub const FLATE_READ_WORK: u64 = 2;

/// Whether a chain is one [`run`] takes, and if not, the error.
fn decodable(chain: &[(Filter, Params)]) -> Result<(), FilterError> {
    if chain.len() > MAX_CHAIN {
        return Err(FilterError::Unsupported(format!("a chain of {} filters", chain.len())));
    }
    match chain.iter().find(|(f, _)| !f.is_decodable()) {
        Some((f, _)) => Err(FilterError::Unsupported(f.name().to_owned())),
        None => Ok(()),
    }
}

/// The decoded data, whether it is partial and the bytes all stages decoded, or the error and
/// the bytes decoded before it. `max` bounds each stage, and `total` all of them together. With
/// `priced`, the count is steps: each Flate stage also pays [`FLATE_READ_WORK`] for each byte it
/// reads, before it runs, so a stage `total` can't pay for doesn't run
/// ([`FilterError::Spent`]). `rows` is the height of the image whose samples the last stage
/// produces, if it does ([`decode_image_tolerant_within`]).
fn run(
    chain: &[(Filter, Params)],
    data: &[u8],
    max: usize,
    total: Option<usize>,
    strict: bool,
    priced: bool,
    rows: Option<usize>,
) -> Result<(Vec<u8>, bool, usize), (FilterError, usize)> {
    decodable(chain).map_err(|e| (e, 0))?;
    let mut cur: Cow<[u8]> = Cow::Borrowed(data);
    let mut partial = false;
    let mut spent = 0usize;
    let price = usize::try_from(FLATE_READ_WORK).unwrap_or(usize::MAX);
    for (i, (filter, params)) in chain.iter().enumerate() {
        let read = if priced && matches!(filter, Filter::Flate) { price.saturating_mul(cur.len()) } else { 0 };
        let room = total.map_or(usize::MAX, |total| total.saturating_sub(spent));
        if read > room {
            return Err((FilterError::Spent, spent));
        }
        spent = spent.saturating_add(read);
        #[cfg(test)]
        STAGE_BYTES.with(|c| c.set(c.get() + cur.len()));
        let limit = total.map_or(max, |total| max.min(total.saturating_sub(spent)));
        // A second reading of the same bytes (Flate's raw retry) is paid for as the first was, and
        // makes no more than is left once it has been.
        let rows = rows.filter(|_| i + 1 == chain.len());
        let again = room.checked_sub(read.saturating_mul(2)).map(|left| max.min(left));
        let (step, work, again) = decode_one(filter, params, &cur, limit, again, rows);
        if again {
            spent = spent.saturating_add(read);
        }
        spent = spent.saturating_add(work);
        cur = Cow::Owned(match step {
            Ok(v) => v,
            Err(Failure { error: FilterError::Corrupt { .. }, partial: out, .. }) if !strict => {
                partial = true;
                out
            }
            Err(Failure { error: FilterError::LimitExceeded(_), .. }) => return Err((FilterError::LimitExceeded(max), spent)),
            Err(f) => return Err((f.error, spent)),
        });
    }
    Ok((cur.into_owned(), partial, spent))
}

/// One stage's result, the bytes its decoder produced (before any predictor), and whether it
/// read its input twice, which it does only within `again` ([`flate::decode`]); `rows` as for
/// [`run`].
fn decode_one(filter: &Filter, params: &Params, data: &[u8], max: usize, again: Option<usize>, rows: Option<usize>) -> (Step, usize, bool) {
    let once = |(step, n): (Step, usize)| (step, n, false);
    match filter {
        Filter::Flate => {
            let (step, twice) = flate::decode(data, max, again);
            let (step, n) = with_predictor(step, params, "FlateDecode", rows);
            (step, n, twice)
        }
        // LZW rows are predicted whatever their length, as the renderer reads them.
        Filter::Lzw => once(with_predictor(lzw::decode(data, params.early_change != 0, max), params, "LZWDecode", None)),
        Filter::AsciiHex => once(counted(asciihex::decode(data, max))),
        Filter::Ascii85 => once(counted(ascii85::decode(data, max))),
        Filter::RunLength => once(counted(runlength::decode(data, max))),
        other => (Err(Failure { error: FilterError::Unsupported(other.name().to_owned()), partial: Vec::new(), discarded: 0 }), 0, false),
    }
}

/// A step with the bytes it produced: its output, or its partial output and what it threw away.
fn counted(step: Step) -> (Step, usize) {
    let n = match &step {
        Ok(v) => v.len(),
        Err(f) => f.partial.len().saturating_add(f.discarded),
    };
    (step, n)
}

/// Applies the predictor to a decoder's result, including to partial output on failure. The
/// count is the decoder's output: a PNG predictor drops a tag byte per row, but the decoder
/// produced it. `rows` (an image's height, for its last stage) applies only to data that decoded
/// whole: data cut short by damage has its predictor undone as it always had.
fn with_predictor(step: Step, params: &Params, name: &'static str, rows: Option<usize>) -> (Step, usize) {
    let (step, n) = counted(step);
    let step = match step {
        Ok(v) => predictor::decode(params, v, name, rows),
        Err(Failure { error, partial, discarded }) => {
            let partial = match predictor::decode(params, partial, name, None) {
                Ok(v) => v,
                Err(f) => f.partial,
            };
            Err(Failure { error, partial, discarded })
        }
    };
    (step, n)
}

/// Encodes `data` with `filter`. Supported: Flate (zlib, level 6), LZW, ASCIIHex,
/// ASCII85, RunLength. For Flate and LZW, `params.predictor >= 2` applies the
/// predictor first (TIFF 2, PNG 10–15; 15 chooses the per-row optimum).
pub fn encode(filter: &Filter, params: &Params, data: &[u8]) -> Result<Vec<u8>, FilterError> {
    match filter {
        Filter::Flate => Ok(flate::encode(&predictor::encode(params, data)?)),
        Filter::Lzw => Ok(lzw::encode(&predictor::encode(params, data)?, params.early_change != 0)),
        Filter::AsciiHex => Ok(asciihex::encode(data)),
        Filter::Ascii85 => Ok(ascii85::encode(data)),
        Filter::RunLength => Ok(runlength::encode(data)),
        other => Err(FilterError::Unsupported(format!("encoding with {}", other.name()))),
    }
}

/// zlib (RFC 1950) at compression level 6.
pub fn encode_flate(data: &[u8]) -> Vec<u8> {
    flate::encode(data)
}

#[cfg(test)]
thread_local! {
    /// Bytes handed to decoding stages on this thread.
    static STAGE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

