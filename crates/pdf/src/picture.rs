//! A PNG or JPEG put into a file as an image: a JPEG as it is, a PNG as colours and a mask.

use crate::Error;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use pdfcraft_cos::{Dict, Document, ObjRef, Object, Stream};
use std::io::Cursor;

/// The longest side a picture is kept at: a phone's photograph is 4032.
const LONGEST: u32 = 4096;

fn no(e: impl std::fmt::Display) -> Error { Error::Refused(format!("the picture can't be read: {e}")) }

/// The image's object, and its size in pixels as shown.
pub(crate) fn embed(doc: &mut Document, bytes: &[u8]) -> Result<(ObjRef, u32, u32), Error> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(no)?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(20_000), Some(20_000), Some(400 << 20));
    reader.limits(limits);
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(no)?;
    let turn = decoder.orientation().map_err(no)?;
    let (w, h) = decoder.dimensions();
    let plain = matches!(decoder.color_type(), image::ColorType::Rgb8 | image::ColorType::L8);
    if format == Some(ImageFormat::Jpeg) && plain && turn == image::metadata::Orientation::NoTransforms && w.max(h) <= LONGEST {
        let gray = decoder.color_type() == image::ColorType::L8;
        // Decoded once, so a broken one is refused here and not shown as nothing later. A CMYK JPEG
        // reads as RGB: only the file's own count of channels tells.
        if channels(bytes) == Some(if gray { 1 } else { 3 }) {
            DynamicImage::from_decoder(decoder).map_err(no)?;
            let mut d = head(w, h, if gray { "DeviceGray" } else { "DeviceRGB" });
            d.set(b"Filter".to_vec(), Object::name("DCTDecode"));
            return Ok((doc.add(Object::Stream(Stream::from_raw(d, bytes.to_vec()))), w, h));
        }
        return pixels(doc, image::load_from_memory(bytes).map_err(no)?);
    }
    let mut im = DynamicImage::from_decoder(decoder).map_err(no)?;
    im.apply_orientation(turn);
    pixels(doc, im)
}

fn pixels(doc: &mut Document, im: DynamicImage) -> Result<(ObjRef, u32, u32), Error> {
    let im = if im.width().max(im.height()) > LONGEST { im.resize(LONGEST, LONGEST, image::imageops::FilterType::Triangle) } else { im };
    let (w, h) = (im.width(), im.height());
    let rgba = im.to_rgba8();
    let mut d = head(w, h, "DeviceRGB");
    if rgba.pixels().any(|p| p[3] != 255) {
        let mask: Vec<u8> = rgba.pixels().map(|p| p[3]).collect();
        let m = doc.add(Object::Stream(Stream::flate(head(w, h, "DeviceGray"), &mask)));
        d.set(b"SMask".to_vec(), Object::Ref(m));
    }
    let rgb: Vec<u8> = rgba.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
    Ok((doc.add(Object::Stream(Stream::flate(d, &rgb))), w, h))
}

fn head(w: u32, h: u32, space: &str) -> Dict {
    let mut d = Dict::new();
    d.set(b"Type".to_vec(), Object::name("XObject"));
    d.set(b"Subtype".to_vec(), Object::name("Image"));
    d.set(b"Width".to_vec(), Object::Int(w as i64));
    d.set(b"Height".to_vec(), Object::Int(h as i64));
    d.set(b"ColorSpace".to_vec(), Object::name(space));
    d.set(b"BitsPerComponent".to_vec(), Object::Int(8));
    d
}

/// The number of channels in a JPEG's frame header.
fn channels(b: &[u8]) -> Option<u8> {
    let mut i = 2;
    loop {
        while *b.get(i)? == 0xFF && *b.get(i + 1)? == 0xFF { i += 1 }
        if *b.get(i)? != 0xFF { return None }
        let m = *b.get(i + 1)?;
        if matches!(m, 0xC0..=0xCF) && !matches!(m, 0xC4 | 0xC8 | 0xCC) { return b.get(i + 9).copied() }
        i += 2 + u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
    }
}
