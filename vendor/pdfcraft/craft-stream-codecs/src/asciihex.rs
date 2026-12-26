//! ASCIIHexDecode (ISO 32000-2 §7.4.2): pairs of hex digits, white space ignored,
//! `>` is EOD, an odd final digit is padded with 0. A missing EOD is tolerated.

use crate::{Failure, Step, is_pdf_whitespace};

const NAME: &str = "ASCIIHexDecode";

fn nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn decode(data: &[u8], max: usize) -> Step {
    let mut out = Vec::with_capacity((data.len() / 2).min(max));
    let mut hi: Option<u8> = None;
    for (i, &b) in data.iter().enumerate() {
        if is_pdf_whitespace(b) {
            continue;
        }
        if b == b'>' {
            break;
        }
        let Some(n) = nibble(b) else {
            return Err(Failure::corrupt(NAME, format!("invalid character 0x{b:02x} at offset {i}"), out));
        };
        match hi.take() {
            None => hi = Some(n),
            Some(h) => {
                if out.len() == max {
                    return Err(Failure::limit(max));
                }
                out.push(h << 4 | n);
            }
        }
    }
    if let Some(h) = hi {
        if out.len() == max {
            return Err(Failure::limit(max));
        }
        out.push(h << 4);
    }
    Ok(out)
}

/// Upper-case hex, a newline every 64 digits, terminated by `>`.
pub fn encode(data: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(data.len() * 2 + data.len() / 32 + 1);
    for (i, &b) in data.iter().enumerate() {
        if i > 0 && i % 32 == 0 {
            out.push(b'\n');
        }
        out.push(HEX[usize::from(b >> 4)]);
        out.push(HEX[usize::from(b & 15)]);
    }
    out.push(b'>');
    out
}

