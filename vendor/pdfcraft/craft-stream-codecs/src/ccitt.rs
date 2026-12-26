//! CCITT fax for `CCITTFaxDecode` (ISO 32000-2 §7.4.6): Group 4 (ITU-T T.6) encoding, with `/K -1`,
//! and decoding of Group 3 (T.4) and Group 4. The coding is the `fax` crate's and the decoding the
//! `hayro-ccitt` crate's; this module checks what they are given and bounds what they give.

use fax::encoder::Encoder;
use fax::{Color, VecWriter};

use crate::CodecError;

/// The widest row [`encode_g4`] encodes. The encoder counts the positions in a row in 16 bits
/// and adds two of them, so a row stays within half that range.
pub const MAX_G4_COLUMNS: u32 = 32_767;

/// `rows` rows of `columns` 1-bit samples, most significant bit first, each row starting on a new
/// byte (as a PDF image's samples are packed), encoded as CCITT Group 4 with an end-of-block mark.
///
/// A 0 bit is coded black and a 1 bit white, so the stream decodes to the same bits with
/// `/BlackIs1 false`, the default: an image keeps its colour space and decode array. Bytes after
/// the last row are ignored, as are the bits that pad a row to a whole byte.
///
/// Errors: no rows or columns, or rows wider than [`MAX_G4_COLUMNS`] ([`CodecError::Unsupported`]);
/// fewer bytes than the rows need ([`CodecError::Corrupt`]).
pub fn encode_g4(data: &[u8], columns: u32, rows: u32) -> Result<Vec<u8>, CodecError> {
    let width = match u16::try_from(columns) {
        Ok(w) if w > 0 && columns <= MAX_G4_COLUMNS => w,
        _ => return Err(CodecError::Unsupported(format!("CCITT Group 4 encoding of rows {columns} samples wide"))),
    };
    if rows == 0 {
        return Err(CodecError::Unsupported("CCITT Group 4 encoding of an image without rows".into()));
    }
    let stride = usize::from(width).div_ceil(8);
    let samples = usize::try_from(rows).ok().and_then(|r| r.checked_mul(stride)).and_then(|n| data.get(..n)).ok_or_else(|| CodecError::Corrupt {
        filter: "CCITTFaxDecode",
        detail: format!("{} bytes for {rows} rows of {columns} samples", data.len()),
    })?;
    let mut encoder = Encoder::new(VecWriter::new());
    for row in samples.chunks_exact(stride) {
        let pels = (0..usize::from(width)).map(|x| {
            let white = row.get(x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0);
            if white { Color::White } else { Color::Black }
        });
        // `VecWriter` writes to memory: its error type has no values.
        if let Err(never) = encoder.encode_line(pels, width) {
            match never {}
        }
    }
    match encoder.finish() {
        Ok(writer) => Ok(writer.finish()),
        Err(never) => match never {},
    }
}

/// The widest row [`decode_ccitt_within`] decodes: its row buffer stays within 128 KiB.
pub const MAX_CCITT_COLUMNS: u32 = 1 << 20;

/// A `CCITTFaxDecode` stream's `/DecodeParms` (ISO 32000-2 Table 11). [`Default`] gives the
/// table's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CcittParams {
    /// `/K`: negative for Group 4, 0 for Group 3 one-dimensional, positive for Group 3 mixed.
    pub k: i64,
    pub columns: i64,
    /// `/Rows`: 0 when not given.
    pub rows: i64,
    pub end_of_line: bool,
    pub encoded_byte_align: bool,
    pub end_of_block: bool,
    pub black_is_1: bool,
}

impl Default for CcittParams {
    fn default() -> Self {
        CcittParams { k: 0, columns: 1728, rows: 0, end_of_line: false, encoded_byte_align: false, end_of_block: true, black_is_1: false }
    }
}

/// What [`decode_ccitt_within`] decodes once it is paid for.
fn decode_ccitt(data: &[u8], p: &CcittParams, max_rows: u32) -> Result<Vec<u8>, CodecError> {
    let columns = u32::try_from(p.columns)
        .ok()
        .filter(|c| (1..=MAX_CCITT_COLUMNS).contains(c))
        .ok_or_else(|| CodecError::Unsupported(format!("CCITT fax rows {} samples wide", p.columns)))?;
    let rows = u32::try_from(p.rows).ok().filter(|r| *r > 0).map_or(max_rows, |r| r.min(max_rows));
    if rows == 0 {
        return Ok(Vec::new());
    }
    let settings = hayro_ccitt::DecodeSettings {
        columns,
        rows,
        end_of_block: p.end_of_block,
        end_of_line: p.end_of_line,
        // Group 3 rows on bytes may have end-of-line codes whatever `end_of_line` says (the filter
        // always accepts them), with the fill starting each code on a byte or ending it on one (T.4's
        // fill, as TIFF writes it). Read unaligned, the codes mark the rows either way; without
        // codes, the rows are read on bytes. A reading that comes up short isn't tried the other
        // way: data cut short would then read as other rows.
        rows_are_byte_aligned: p.encoded_byte_align && (p.k < 0 || !starts_with_end_of_line(data)),
        encoding: match p.k {
            ..0 => hayro_ccitt::EncodingMode::Group4,
            0 => hayro_ccitt::EncodingMode::Group3_1D,
            _ => hayro_ccitt::EncodingMode::Group3_2D,
        },
        strict: false,
        cancel: None,
    };
    // u32 to usize: wasm32 and up have at least 32-bit usize.
    let mut out = Rows::new(columns as usize, rows as usize, p.black_is_1);
    // The rows decoded before damaged data are kept.
    let _ = hayro_ccitt::decode(data, &mut out, &settings);
    Ok(out.out)
}

/// The steps of reading a byte of fax code ([`decode_ccitt_within`]): noise takes 114 ns a byte of
/// rows and about two bytes of code to a byte of rows, so that and a step a byte of rows is about
/// what a step of JBIG2 decoding takes.
const CODE_WORK: u64 = 4;

/// CCITT fax `data` decoded as `CCITTFaxDecode` gives it: rows of `columns` 1-bit samples, most
/// significant bit first, each starting on a new byte, with black as 0 (as 1 with `black_is_1`).
///
/// At most `max_rows` rows are decoded (fewer when `rows` says so), so the output is bounded by
/// the caller. Damaged data gives the rows decoded before the damage, as viewers show them: a
/// caller that needs a number of rows checks it got them.
///
/// Group 3 rows on bytes (`k` from 0, `encoded_byte_align`) are read by their end-of-line codes,
/// whether the fill starts each code on a byte or ends it on one, when `data` starts with one (T.4
/// sends one before the first row when it sends them at all), and on bytes otherwise, whatever
/// `end_of_line` says. Group 4 is read as its parameters say. Data with codes but none before the
/// first row is read on bytes, as hayro's renderer draws it; with `k` 0 and the fill ending each
/// code on a byte, that may be other rows than were coded.
///
/// Errors: `columns` that aren't from 1 to [`MAX_CCITT_COLUMNS`] ([`CodecError::Unsupported`]).
///
/// Decoding spends from `work`, what decoding may still cost across a run of images, and there is
/// no way in without it: a
/// byte of rows a step, whether or not the data holds them, and `CODE_WORK` a byte of `data`.
/// A blank row takes a bit of code, so the rows are what a few bytes can ask for. It is all paid
/// before anything is decoded, and what `work` can't pay for spends all of it.
pub fn decode_ccitt_within(data: &[u8], p: &CcittParams, max_rows: u32, work: &mut u64) -> Result<Vec<u8>, CodecError> {
    let rows = u32::try_from(p.rows).ok().filter(|r| *r > 0).map_or(max_rows, |r| r.min(max_rows));
    let stride = u64::try_from(p.columns).unwrap_or(0).div_ceil(8);
    crate::pay(work, stride.saturating_mul(u64::from(rows)).saturating_add((data.len() as u64).saturating_mul(CODE_WORK)))?;
    decode_ccitt(data, p, max_rows)
}

/// Whether CCITT fax `data` starts with an end-of-line code: a 1 after 11 zeros or more, fill
/// included. T.4 sends one before the first row when it sends them at all, and no other code starts
/// with more than eight zeros.
fn starts_with_end_of_line(data: &[u8]) -> bool {
    let Some((i, b)) = data.iter().enumerate().find(|(_, b)| **b != 0) else { return false };
    i.saturating_mul(8).saturating_add(b.leading_zeros() as usize) >= 11
}

/// Rows of 1-bit samples filled from a decoder's pixels: `columns` a row, each row on a new byte, at
/// most `rows` rows. Pixels past a row's end and rows past the last are dropped.
/// Reason a raw CCITT fax decode stopped or failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CcittErrorKind {
    UnexpectedEof,
    Overflow,
    InvalidData,
}

impl std::fmt::Display for CcittErrorKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnexpectedEof => f.write_str("unexpected end of CCITT stream"),
            Self::Overflow => f.write_str("CCITT stream overflow"),
            Self::InvalidData => f.write_str("invalid CCITT data"),
        }
    }
}

/// Result of [`decode_ccitt_raw`], including any partial rows decoded before an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CcittRawOutput {
    pub data: Vec<u8>,
    pub rows_decoded: u32,
    pub bytes_consumed: usize,
    pub error: Option<CcittErrorKind>,
}

/// Decodes CCITT Group 3 or Group 4 fax `data` with caller-specified `params` and `max_rows`,
/// returning packed MSB-first rows, rows decoded, input bytes consumed, and any decode error.
///
/// The rows are read as the parameters say, as PostScript's `CCITTFaxDecode` filter reads them:
/// on bytes exactly when `encoded_byte_align` is set, whatever codes the data holds (unlike
/// [`decode_ccitt_within`], which reads Group 3 rows with end-of-line codes by those codes). At
/// most `rows` rows are read when it is above 0; a caller that ends the rows at the end-of-block
/// code alone passes 0.
pub fn decode_ccitt_raw(data: &[u8], p: &CcittParams, max_rows: u32) -> Result<CcittRawOutput, CodecError> {
    if p.columns <= 0 || p.columns > i64::from(MAX_CCITT_COLUMNS) {
        return Err(CodecError::Corrupt { filter: "CCITTFaxDecode", detail: format!("CCITT columns {} outside 1..={MAX_CCITT_COLUMNS}", p.columns) });
    }
    let columns = u32::try_from(p.columns).map_err(|_| CodecError::Corrupt { filter: "CCITTFaxDecode", detail: "invalid CCITT columns".into() })?;
    let rows = if p.rows > 0 { u32::try_from(p.rows).unwrap_or(max_rows).min(max_rows) } else { max_rows };
    let settings = hayro_ccitt::DecodeSettings {
        columns,
        rows,
        end_of_block: p.end_of_block,
        end_of_line: p.end_of_line,
        rows_are_byte_aligned: p.encoded_byte_align,
        encoding: match p.k {
            ..0 => hayro_ccitt::EncodingMode::Group4,
            0 => hayro_ccitt::EncodingMode::Group3_1D,
            _ => hayro_ccitt::EncodingMode::Group3_2D,
        },
        strict: false,
        cancel: None,
    };
    let mut out = Rows::new(columns as usize, rows as usize, p.black_is_1);
    let (bytes_consumed, error) = match hayro_ccitt::decode(data, &mut out, &settings) {
        Ok(used) => (used, None),
        Err(e) => {
            let kind = match e {
                hayro_ccitt::DecodeError::UnexpectedEof => CcittErrorKind::UnexpectedEof,
                hayro_ccitt::DecodeError::Overflow => CcittErrorKind::Overflow,
                _ => CcittErrorKind::InvalidData,
            };
            let used = if out.done > 0 {
                let mut drop_rows = Rows::new(columns as usize, out.done, p.black_is_1);
                let retry = hayro_ccitt::DecodeSettings { rows: u32::try_from(out.done).unwrap_or(u32::MAX), ..settings };
                hayro_ccitt::decode(data, &mut drop_rows, &retry).unwrap_or(data.len())
            } else {
                0
            };
            (used, Some(kind))
        }
    };
    Ok(CcittRawOutput { data: out.out, rows_decoded: u32::try_from(out.done).unwrap_or(u32::MAX), bytes_consumed, error })
}

pub(crate) struct Rows {
    pub(crate) out: Vec<u8>,
    row: Vec<u8>,
    x: usize,
    columns: usize,
    rows: usize,
    done: usize,
    black_is_1: bool,
}

impl Rows {
    pub(crate) fn new(columns: usize, rows: usize, black_is_1: bool) -> Self {
        Rows { out: Vec::new(), row: vec![0; columns.div_ceil(8)], x: 0, columns, rows, done: 0, black_is_1 }
    }

    /// `count` pixels, white or black.
    pub(crate) fn push(&mut self, white: bool, count: usize) {
        let end = self.x.saturating_add(count);
        if white != self.black_is_1 {
            for x in self.x..end.min(self.columns) {
                if let Some(b) = self.row.get_mut(x / 8) {
                    *b |= 0x80 >> (x % 8);
                }
            }
        }
        self.x = end;
    }

    /// The row filled so far kept, if fewer than `rows` are, and the next one begun.
    pub(crate) fn end_row(&mut self) {
        if self.done < self.rows {
            self.out.extend_from_slice(&self.row);
            self.done += 1;
        }
        self.row.fill(0);
        self.x = 0;
    }
}

impl hayro_ccitt::Decoder for Rows {
    // quiet: hayro-ccitt 0.6 gives a row as where its colour changes, from white.
    fn push_row(&mut self, changes: &[u32]) {
        let (mut at, mut white) = (0usize, true);
        for c in changes {
            let c = *c as usize;
            self.push(white, c.saturating_sub(at));
            (at, white) = (c.max(at), !white);
        }
        self.push(white, self.columns.saturating_sub(at));
        self.end_row();
    }
}
