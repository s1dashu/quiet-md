//! How wide a picture in a page shows: one rule for every window it is drawn in (the desktop, a
//! phone, the web), so a picture set to 50% on one shows at 50% on the others.
//!
//! - A picture in a row of pictures (`picture_row`) fills its column: the columns' shares size
//!   the row, and the row stays side by side however narrow the page.
//! - A picture set to 25 / 50 / 75 / 100% keeps that share of its column (`share`), as the window
//!   or the device changes.
//! - Otherwise its width in pixels as set (dragged), or the file's own; never wider than the column.
use crate::model::{Block, BlockKind};

/// The narrowest a picture shows.
pub const MIN_WIDTH: f32 = 32.;

/// The width a picture asks for in a column `column` wide, before it is kept to the column:
/// its row's column, its share of the column, its width as set; None: the file's own size.
pub fn wanted_width(width: Option<f32>, share: Option<f32>, column: f32, in_row: bool) -> Option<f32> {
    if in_row { return Some(column) }
    match share.filter(|s| *s > 0. && *s <= 1.) {
        Some(s) => Some((column * s).round()),
        None => width.filter(|w| *w > 0.),
    }
}

/// The width a picture shows at: `wanted_width`, or `natural` (the visible part's own width),
/// kept between `MIN_WIDTH` and the column.
pub fn shown_width(width: Option<f32>, share: Option<f32>, natural: Option<f32>, column: f32, in_row: bool) -> Option<f32> {
    let w = wanted_width(width, share, column, in_row).or(natural.filter(|n| *n > 0.))?;
    Some(w.clamp(MIN_WIDTH, column.max(MIN_WIDTH)))
}

/// A grid whose every column holds pictures and nothing else: a row of pictures, made by
/// dropping one beside another or by inserting several at once.
pub fn picture_row(grid: &Block) -> bool {
    matches!(grid.kind, BlockKind::Grid)
        && grid.children.len() >= 2
        && grid.children.iter().all(|c| matches!(c.kind, BlockKind::Column { .. })
            && !c.children.is_empty()
            && c.children.iter().all(|b| matches!(b.kind, BlockKind::Image { .. })))
}

/// How much of a picture file `pixel_size` reads first: every format's size is in its first bytes,
/// a JPEG's after what it carries ahead of the frame (EXIF, a thumbnail), so read more when not.
pub const HEAD: usize = 64 * 1024;

/// A picture's size in pixels from the start of its file (PNG, GIF, BMP, WebP, JPEG: what a folder
/// shows as pictures, `shown::PICTURES`), as stored (a JPEG's EXIF turn not applied, as the
/// desktop's decoder reads it). None: not one of them, or its size lies past `head`.
pub fn pixel_size(head: &[u8]) -> Option<(u32, u32)> {
    let u16be = |i: usize| head.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as u32);
    let u16le = |i: usize| head.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32);
    let u32be = |i: usize| head.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let u32le = |i: usize| head.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let u24le = |i: usize| head.get(i..i + 3).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]));
    let size = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        (u32be(16)?, u32be(20)?)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        (u16le(6)?, u16le(8)?)
    } else if head.starts_with(b"BM") {
        // BITMAPCOREHEADER's sizes are 16-bit; the later headers' 32-bit, a height below 0 drawn top down
        if u32le(14)? == 12 { (u16le(18)?, u16le(20)?) } else { (u32le(18)?, (u32le(22)? as i32).unsigned_abs()) }
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        match head.get(12..16)? {
            b"VP8 " => (u16le(26)? & 0x3fff, u16le(28)? & 0x3fff),
            b"VP8L" => {
                let b = head.get(21..25)?;
                (1 + (b[0] as u32 | (b[1] as u32 & 0x3f) << 8), 1 + (b[1] as u32 >> 6 | (b[2] as u32) << 2 | (b[3] as u32 & 0xf) << 10))
            }
            b"VP8X" => (1 + u24le(24)?, 1 + u24le(27)?),
            _ => return None,
        }
    } else if head.starts_with(&[0xff, 0xd8]) {
        // the segments up to the frame's header (SOF0–SOF15 but DHT, JPG and DAC): its height, then width
        let mut i = 2;
        loop {
            while head.get(i) == Some(&0xff) && head.get(i + 1) == Some(&0xff) { i += 1 }
            if *head.get(i)? != 0xff { return None }
            let m = *head.get(i + 1)?;
            if matches!(m, 0xc0..=0xcf) && !matches!(m, 0xc4 | 0xc8 | 0xcc) { break (u16be(i + 7)?, u16be(i + 5)?) }
            if matches!(m, 0xd0..=0xd9 | 0x01) { i += 2; continue }
            i += 2 + u16be(i + 2)? as usize;
        }
    } else {
        return None;
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RichText;

    fn pic() -> Block {
        Block::new(BlockKind::Image { src_kind: "src".into(), src: "a.png".into(), width: None, height: None, caption: None, crop: None, share: None }, RichText::default())
    }
    fn col(children: Vec<Block>) -> Block { Block::new(BlockKind::Column { ratio: 0.5 }, RichText::default()).with_children(children) }

    #[test]
    fn a_share_follows_the_column_where_pixels_do_not() {
        // 50% set on a 720 page: 360 there, half a phone's 360 column, half a wider window's.
        assert_eq!(shown_width(Some(360.), Some(0.5), Some(1600.), 720., false), Some(360.));
        assert_eq!(shown_width(Some(360.), Some(0.5), Some(1600.), 360., false), Some(180.));
        assert_eq!(shown_width(Some(360.), Some(0.5), Some(1600.), 1000., false), Some(500.));
        // dragged to 360: 360 wherever it fits, the column where it doesn't
        assert_eq!(shown_width(Some(360.), None, Some(1600.), 1000., false), Some(360.));
        assert_eq!(shown_width(Some(360.), None, Some(1600.), 300., false), Some(300.));
        // neither: the file's own width, kept to the column
        assert_eq!(shown_width(None, None, Some(200.), 720., false), Some(200.));
        assert_eq!(shown_width(None, None, Some(1600.), 720., false), Some(720.));
        assert_eq!(shown_width(None, None, None, 720., false), None);
        // nonsense shares are ignored; never narrower than MIN_WIDTH
        assert_eq!(shown_width(Some(300.), Some(0.), None, 720., false), Some(300.));
        assert_eq!(shown_width(Some(300.), Some(3.), None, 720., false), Some(300.));
        assert_eq!(shown_width(Some(300.), Some(0.01), None, 720., false), Some(MIN_WIDTH));
    }

    #[test]
    fn a_picture_in_a_row_fills_its_column() {
        assert_eq!(shown_width(Some(120.), Some(0.25), Some(1600.), 230., true), Some(230.));
        assert_eq!(shown_width(None, None, Some(40.), 230., true), Some(230.));
    }

    #[test]
    fn a_row_of_pictures_is_a_grid_of_pictures_only() {
        let grid = |cols: Vec<Block>| Block::new(BlockKind::Grid, RichText::default()).with_children(cols);
        assert!(picture_row(&grid(vec![col(vec![pic()]), col(vec![pic()])])));
        assert!(picture_row(&grid(vec![col(vec![pic(), pic()]), col(vec![pic()])])));
        assert!(!picture_row(&grid(vec![col(vec![pic()]), col(vec![Block::text("x")])])));
        assert!(!picture_row(&grid(vec![col(vec![pic()]), col(vec![])])));
        assert!(!picture_row(&grid(vec![col(vec![pic()])])));
        assert!(!picture_row(&col(vec![pic()])));
    }

    /// Each format's size from its first bytes, as written by an encoder (the fixtures' headers).
    #[test]
    fn pixel_sizes_from_headers() {
        let png = [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(), &30u32.to_be_bytes(), &10u32.to_be_bytes(), &[8, 6, 0, 0, 0]].concat();
        assert_eq!(pixel_size(&png), Some((30, 10)));
        assert_eq!(pixel_size(&png[..20]), None, "cut short");
        let gif = [b"GIF89a".as_slice(), &640u16.to_le_bytes(), &480u16.to_le_bytes(), &[0xf7, 0, 0]].concat();
        assert_eq!(pixel_size(&gif), Some((640, 480)));
        let bmp = |h: i32| [b"BM".as_slice(), &[0; 12], &40u32.to_le_bytes(), &7u32.to_le_bytes(), &h.to_le_bytes()].concat();
        assert_eq!((pixel_size(&bmp(5)), pixel_size(&bmp(-5))), (Some((7, 5)), Some((7, 5))));
        let core = [b"BM".as_slice(), &[0; 12], &12u32.to_le_bytes(), &9u16.to_le_bytes(), &4u16.to_le_bytes()].concat();
        assert_eq!(pixel_size(&core), Some((9, 4)));
        let riff = |kind: &[u8], body: &[u8]| [b"RIFF".as_slice(), &[0; 4], b"WEBP", kind, &[0; 4], body].concat();
        assert_eq!(pixel_size(&riff(b"VP8 ", &[0, 0, 0, 0x9d, 0x01, 0x2a, 100, 0, 50, 0])), Some((100, 50)));
        // VP8L: 14 bits each of width − 1 and height − 1 after the 0x2f signature
        let (w, h) = (300u32 - 1, 200u32 - 1);
        let bits = w | h << 14;
        assert_eq!(pixel_size(&riff(b"VP8L", &[0x2f, bits as u8, (bits >> 8) as u8, (bits >> 16) as u8, (bits >> 24) as u8])), Some((300, 200)));
        assert_eq!(pixel_size(&riff(b"VP8X", &[0, 0, 0, 0, 0xff, 0x03, 0, 0x7f, 0x02, 0])), Some((1024, 640)));
        // JPEG: past an APP1 (EXIF) segment and a fill byte, the frame's header (SOF2, progressive)
        let jpg = [[0xff, 0xd8, 0xff, 0xe1, 0, 6].as_slice(), b"Exif", &[0xff, 0xff, 0xc2, 0, 11, 8], &480u16.to_be_bytes(), &640u16.to_be_bytes(), &[3]].concat();
        assert_eq!(pixel_size(&jpg), Some((640, 480)));
        assert_eq!(pixel_size(&[0xff, 0xd8, 0xff, 0xe1, 0x40, 0]), None, "the frame past the head");
        let dht = [[0xff, 0xd8, 0xff, 0xc4, 0, 4, 0, 0].as_slice(), &[0xff, 0xc0, 0, 11, 8, 0, 2, 0, 3, 3]].concat();
        assert_eq!(pixel_size(&dht), Some((3, 2)), "not a DHT's");
        assert_eq!(pixel_size(b"not a picture"), None);
    }
}
