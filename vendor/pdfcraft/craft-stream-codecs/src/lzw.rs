//! LZWDecode (ISO 32000-2 §7.4.4.2): variable-width codes of 9–12 bits, MSB first,
//! 256 = clear-table, 257 = EOD, first free code 258. With `EarlyChange` 1 (the
//! default) the code width grows one code early.
//!
//! Tolerated: data ending without EOD, a missing initial clear-table code, a table that
//! fills up without a clear-table code (entries are then no longer added).

use std::collections::HashMap;

use crate::{Failure, Step};

const NAME: &str = "LZWDecode";
const CLEAR: u16 = 256;
const EOD: u16 = 257;
const FIRST: usize = 258;
const TABLE: usize = 4096;
/// The encoder emits clear-table when its next free code reaches this value.
const ENCODER_RESET_AT: usize = TABLE;

/// The code width a decoder uses when its next free code is `next`.
fn width(next: usize, early: bool) -> u32 {
    match next + usize::from(early) {
        0..512 => 9,
        512..1024 => 10,
        1024..2048 => 11,
        _ => 12,
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u32,
    bits: u32,
}

impl BitReader<'_> {
    fn read(&mut self, n: u32) -> Option<u16> {
        while self.bits < n {
            let &b = self.data.get(self.pos)?;
            self.pos += 1;
            self.acc = (self.acc << 8) | u32::from(b);
            self.bits += 8;
        }
        self.bits -= n;
        let v = (self.acc >> self.bits) & ((1 << n) - 1);
        self.acc &= (1 << self.bits) - 1;
        Some(v as u16)
    }
}

pub fn decode(data: &[u8], early: bool, max: usize) -> Step {
    let out = Vec::with_capacity(data.len().saturating_mul(2).min(max));
    decode_stream(data, early, max, out).map(|(out, _)| out)
}

/// Decode one LZW stream and return its bytes and the number of input bytes consumed.
///
/// The count includes the byte containing the final bits of the end-of-data code (257).
/// Later bytes remain unread. If the input ends without EOD, complete codes still decode
/// and the count includes all bytes available. As in [`decode`], `early` selects the early
/// width change and `max` bounds the decoded output.
///
/// Output grows as codes arrive because the input may include a program after the compressed data.
pub fn decode_prefix(data: &[u8], early: bool, max: usize) -> Result<(Vec<u8>, usize), Failure> {
    decode_stream(data, early, max, Vec::new())
}

fn decode_stream(data: &[u8], early: bool, max: usize, mut out: Vec<u8>) -> Result<(Vec<u8>, usize), Failure> {
    // Table entry = (prefix code, last byte, first byte, length).
    let mut prefix = vec![0u16; TABLE];
    let mut last = vec![0u8; TABLE];
    let mut first = vec![0u8; TABLE];
    let mut len = vec![0u16; TABLE];
    for i in 0..256 {
        last[i] = i as u8;
        first[i] = i as u8;
        len[i] = 1;
    }
    let mut next = FIRST;
    let mut w = 9;
    let mut prev: Option<usize> = None;
    let mut r = BitReader { data, pos: 0, acc: 0, bits: 0 };

    while let Some(code) = r.read(w) {
        match code {
            CLEAR => {
                next = FIRST;
                w = 9;
                prev = None;
                continue;
            }
            EOD => break,
            _ => {}
        }
        let code = usize::from(code);
        if let Some(p) = prev {
            let head = if code < next {
                first[code]
            } else if code == next && next < TABLE {
                first[p]
            } else {
                return Err(Failure::corrupt(NAME, format!("code {code} not in table (next {next})"), out));
            };
            if next < TABLE {
                prefix[next] = p as u16;
                last[next] = head;
                first[next] = first[p];
                len[next] = len[p] + 1;
                next += 1;
            }
        } else if code >= 256 {
            return Err(Failure::corrupt(NAME, format!("code {code} before any table entry"), out));
        }
        // Emit the string for `code`, walking the prefix chain backwards.
        let n = usize::from(len[code]);
        if out.len() + n > max {
            return Err(Failure::limit(max));
        }
        let start = out.len();
        out.resize(start + n, 0);
        let mut c = code;
        for slot in out[start..].iter_mut().rev() {
            *slot = last[c];
            c = usize::from(prefix[c]);
        }
        prev = Some(code);
        w = width(next, early);
    }
    Ok((out, r.pos))
}

struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    bits: u32,
}

impl BitWriter {
    fn write(&mut self, code: u16, n: u32) {
        self.acc = (self.acc << n) | u32::from(code);
        self.bits += n;
        while self.bits >= 8 {
            self.bits -= 8;
            self.out.push((self.acc >> self.bits) as u8);
        }
        self.acc &= (1 << self.bits) - 1;
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push((self.acc << (8 - self.bits)) as u8);
        }
        self.out
    }
}

/// Greedy LZW with a leading clear-table code and a trailing EOD.
pub fn encode(data: &[u8], early: bool) -> Vec<u8> {
    let mut wr = BitWriter { out: Vec::with_capacity(data.len() / 2 + 8), acc: 0, bits: 0 };
    let mut dict: HashMap<(u16, u8), u16> = HashMap::new();
    // `next` is the encoder's next free code; `dnext` mirrors the decoder's, which lags
    // one entry behind (the decoder adds an entry only once it sees the following code).
    let mut next = FIRST;
    let mut dnext = FIRST;
    let mut codes_since_clear = 0usize;
    wr.write(CLEAR, 9);
    let emit = |wr: &mut BitWriter, code: u16, dnext: &mut usize, since: &mut usize| {
        wr.write(code, width(*dnext, early));
        if *since > 0 && *dnext < TABLE {
            *dnext += 1;
        }
        *since += 1;
    };
    let Some((&b0, rest)) = data.split_first() else {
        wr.write(EOD, 9);
        return wr.finish();
    };
    let mut cur = u16::from(b0);
    for &b in rest {
        if let Some(&c) = dict.get(&(cur, b)) {
            cur = c;
            continue;
        }
        emit(&mut wr, cur, &mut dnext, &mut codes_since_clear);
        dict.insert((cur, b), next as u16);
        next += 1;
        if next == ENCODER_RESET_AT {
            wr.write(CLEAR, width(dnext, early));
            dict.clear();
            next = FIRST;
            dnext = FIRST;
            codes_since_clear = 0;
        }
        cur = u16::from(b);
    }
    emit(&mut wr, cur, &mut dnext, &mut codes_since_clear);
    wr.write(EOD, width(dnext, early));
    wr.finish()
}

