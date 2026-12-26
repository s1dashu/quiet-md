//! JBIG2 decoding for `JBIG2Decode` (ISO 32000-2 §7.4.7), through `hayro-jbig2`.

use crate::CodecError;

/// The largest JBIG2 page [`decode_jbig2_within`] decodes, in pixels. The decoder decodes a page whole,
/// and takes pages of up to this many (20,000 × 10,000 decodes). It is also the most
/// [`encode_jbig2_generic`](crate::encode_jbig2_generic) encodes, so what it stores reads back.
pub const MAX_JBIG2_PIXELS: u64 = 1 << 28;

/// A `JBIG2Decode` stream's `data`, with what its `/JBIG2Globals` stream decodes to, decoded as the
/// filter gives it: `rows` rows of `columns` 1-bit samples, most significant bit first, each
/// starting on a new byte, with black as 0 (JBIG2 codes black as 1).
///
/// The JBIG2 page has to be the image's size, `columns` × `rows`: a PDF renderer draws the
/// whole page into the image, so the rows of a page of another height wouldn't be the image's. The
/// decoder decodes the page whole, so it is checked before it is decoded, and has to fit in `max`
/// bytes as such rows and have at most [`MAX_JBIG2_PIXELS`]. Regions inside it are bounded by the
/// decoder alone: a region may claim more pixels than its page, and is decoded before it is cut to
/// the page. With no rows asked for, nothing is decoded.
///
/// Errors: `data` or `globals` that don't decode, or a page of another size
/// ([`CodecError::Corrupt`]); a page past `max` ([`CodecError::LimitExceeded`]) or
/// [`MAX_JBIG2_PIXELS`] ([`CodecError::Unsupported`], or `Corrupt` from the decoder, which has the
/// same cap and can refuse the page first).
///
/// quiet: on the released hayro-jbig2 0.5, which counts memory, not steps: `work` pays for the bytes
/// read and the page's pixels, a byte of pixels a step, and the decoder may hold at most 256 MB.
pub fn decode_jbig2_within(data: &[u8], globals: Option<&[u8]>, columns: u32, rows: u32, max: usize, work: &mut u64) -> Result<Vec<u8>, CodecError> {
    if rows == 0 {
        return Ok(Vec::new());
    }
    if *work == 0 {
        return Err(CodecError::Spent);
    }
    let corrupt = |detail: String| CodecError::Corrupt { filter: "JBIG2Decode", detail };
    if u64::from(columns) * u64::from(rows) > MAX_JBIG2_PIXELS {
        return Err(CodecError::Unsupported(format!("JBIG2 pages of {columns} × {rows} pixels")));
    }
    let stride = (columns as usize).div_ceil(8);
    let bytes = stride.saturating_mul(rows as usize);
    if bytes > max {
        return Err(CodecError::LimitExceeded(max));
    }
    let cost = data.len().saturating_add(globals.map_or(0, <[u8]>::len)).saturating_add(bytes) as u64;
    if cost > *work {
        *work = 0;
        return Err(CodecError::Spent);
    }
    *work -= cost;
    let settings = hayro_jbig2::DecodeSettings { memory_limit: Some(256 << 20), ..Default::default() };
    let shared = globals.map(|g| hayro_jbig2::Globals::new(g, &settings)).transpose().map_err(|e| corrupt(e.to_string()))?;
    let page = hayro_jbig2::Page::new_embedded(data, shared.as_ref(), &settings).map_err(|e| corrupt(e.to_string()))?;
    if (page.width(), page.height()) != (columns, rows) {
        return Err(corrupt(format!("a page of {} × {} pixels for an image of {columns} × {rows}", page.width(), page.height())));
    }
    let bitmap = page.decode().map_err(|e| corrupt(e.to_string()))?;
    let mut out = Vec::with_capacity(bytes);
    for row in bitmap.rows() {
        out.extend(row.iter().flat_map(|w| (!w).to_be_bytes()).take(stride));
    }
    // the bits past the last column are 0, as in every other row here
    if columns % 8 != 0 {
        out.chunks_mut(stride).for_each(|r| if let Some(b) = r.last_mut() { *b &= 0xFFu8 << (8 - columns % 8) });
    }
    Ok(out)
}
