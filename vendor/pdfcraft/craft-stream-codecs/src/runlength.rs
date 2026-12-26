//! RunLengthDecode (ISO 32000-2 §7.4.5): a length byte L of 0–127 copies the next
//! L + 1 bytes, 129–255 repeats the next byte 257 − L times, 128 is EOD.
//! A missing EOD is tolerated; a truncated run is corrupt.

use crate::{Failure, Step};

const NAME: &str = "RunLengthDecode";

pub fn decode(data: &[u8], max: usize) -> Step {
    decode_packets(data, max, Mode::Whole).map(|(out, _)| out)
}

/// Decode one run-length stream and return its bytes and the number of input bytes consumed.
///
/// The count includes the end-of-data byte (128); any bytes after it remain unread. EOF between
/// packets is accepted without an end marker. Each packet must be complete before its output
/// limit is checked, so a truncated packet is corrupt even if its available bytes exceed `max`.
/// An earlier complete packet exceeding the limit still fails before any later packet is read.
/// On corruption, partial output contains only complete preceding packets.
///
/// Output grows as packets arrive instead of reserving space for the input, which may include
/// an arbitrarily long program after the end marker. The existing [`decode`] retains its
/// allocation and partial-literal limit policy.
pub fn decode_prefix(data: &[u8], max: usize) -> Result<(Vec<u8>, usize), Failure> {
    decode_packets(data, max, Mode::Prefix)
}

enum Mode {
    Whole,
    Prefix,
}

fn decode_packets(data: &[u8], max: usize, mode: Mode) -> Result<(Vec<u8>, usize), Failure> {
    let mut out = match mode {
        Mode::Whole => Vec::with_capacity(data.len().saturating_mul(2).min(max)),
        Mode::Prefix => Vec::new(),
    };
    let mut i = 0;
    while let Some(&l) = data.get(i) {
        i += 1;
        match l {
            128 => break,
            0..=127 => {
                let n = usize::from(l) + 1;
                let avail = n.min(data.len() - i);
                if matches!(mode, Mode::Prefix) && avail < n {
                    return Err(Failure::corrupt(NAME, "truncated literal run", out));
                }
                if out.len() + avail > max {
                    return Err(Failure::limit(max));
                }
                out.extend_from_slice(&data[i..i + avail]);
                i += avail;
                if avail < n {
                    return Err(Failure::corrupt(NAME, "truncated literal run", out));
                }
            }
            _ => {
                let Some(&b) = data.get(i) else {
                    return Err(Failure::corrupt(NAME, "truncated repeat run", out));
                };
                i += 1;
                let n = 257 - usize::from(l);
                if out.len() + n > max {
                    return Err(Failure::limit(max));
                }
                out.resize(out.len() + n, b);
            }
        }
    }
    Ok((out, i))
}

pub fn encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 128 + 2);
    encode_packets(data, &mut out, 2);
    out.push(128);
    out
}

/// Append a TIFF PackBits row without an end-of-data marker.
///
/// Runs of three or more bytes use repeat packets; pairs remain in literal packets.
/// Existing output is retained, permitting rows to be appended directly to a strip.
/// PostScript callers can append their own EOD byte after the final row.
pub fn encode_packbits_into(data: &[u8], out: &mut Vec<u8>) {
    encode_packets(data, out, 3);
}

fn encode_packets(data: &[u8], out: &mut Vec<u8>, repeat_min: usize) {
    let n = data.len();
    let mut i = 0;
    while i < n {
        let mut run = 1;
        while i + run < n && run < 128 && data[i + run] == data[i] {
            run += 1;
        }
        if run >= repeat_min {
            out.push((257 - run) as u8);
            out.push(data[i]);
            i += run;
            continue;
        }
        // Literal: extend until a repeat begins or 128 bytes.
        let start = i;
        let mut j = i + 1;
        while j < n && j - start < 128 && !data.get(j..).and_then(|rest| rest.get(..repeat_min)).is_some_and(|run| run.iter().all(|b| *b == data[j]))
        {
            j += 1;
        }
        out.push((j - start - 1) as u8);
        out.extend_from_slice(&data[start..j]);
        i = j;
    }
}

