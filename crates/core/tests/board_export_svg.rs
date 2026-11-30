//! The standalone SVG export's new options: dark canvas, glyph outlines and
//! color-glyph bitmaps (the board's PNG / PDF export), and the default
//! export's bytes, which Markdown / HTML keep.

use fdl_core::board::display::TextRun;
use fdl_core::board::export_svg::{SvgExportOpts, TextImage, export_to_svg};
use fdl_core::whiteboard::{ApproxMeasure, Board};

const FIXTURE: &str = include_str!("fixtures/board/all-elements.excalidraw");

fn fixture() -> (Vec<fdl_core::board::types::Element>, std::collections::BTreeMap<String, fdl_core::board::types::FileData>) {
    let b = Board::from_file(FIXTURE).unwrap();
    (b.elements, b.files)
}

#[test]
fn the_default_export_is_byte_identical_to_the_baseline() {
    // Captured before the export options were added, from the same fixture.
    let (elements, files) = fixture();
    let svg = export_to_svg(&elements, &files, &ApproxMeasure, &SvgExportOpts::default());
    let mut h: u64 = 0xcbf29ce484222325;
    for byte in svg.as_bytes() {
        h ^= *byte as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    assert_eq!((svg.len(), h), (12777, 0x9967071f32b1df43), "the default SVG export changed");
}

#[test]
fn svg_export_follows_the_dark_canvas_when_asked() {
    use fdl_core::board::display::canvas_color;
    let (elements, files) = fixture();
    let m = ApproxMeasure;
    let light = export_to_svg(&elements, &files, &m, &SvgExportOpts { background: "#ffffff".into(), ..Default::default() });
    let dark = export_to_svg(&elements, &files, &m, &SvgExportOpts { background: "#ffffff".into(), dark: true, ..Default::default() });
    assert!(light.contains(r##"fill="#ffffff""##), "the light export keeps the stored background");
    assert!(dark.contains(&format!(r##"fill="{}""##, canvas_color("#ffffff", true).hex_rgb())), "the dark export paints the filtered canvas");
    assert_ne!(light, dark, "element paints are filtered too");
}

#[test]
fn svg_text_can_be_glyph_outlines() {
    let (elements, files) = fixture();
    let m = ApproxMeasure;
    let paths = |_: &TextRun| Some("M0 0L10 10".to_string());
    let svg = export_to_svg(&elements, &files, &m, &SvgExportOpts { text_paths: Some(&paths), ..Default::default() });
    assert!(svg.contains(r#"<path d="M0 0L10 10""#), "the callback's outlines are written");
    assert!(!svg.contains("<text"), "no text elements remain");
    assert!(!svg.contains("@font-face"), "no fonts are embedded for outlines");
    let plain = export_to_svg(&elements, &files, &m, &SvgExportOpts::default());
    assert!(plain.contains("<text") && !plain.contains(r#"<path d="M0 0L10 10""#), "the default export still writes text");
}

#[test]
fn a_selection_exports_at_its_own_size() {
    use fdl_core::board::selection::{SelectedOpts, get_selected_elements};
    let (elements, files) = fixture();
    let all = export_to_svg(&elements, &files, &ApproxMeasure, &SvgExportOpts::default());
    let mut ids = std::collections::BTreeSet::new();
    ids.insert("rect1".to_string());
    let selected: Vec<_> = get_selected_elements(&elements, &ids, SelectedOpts { include_bound_text_element: true, include_elements_in_frames: true }).into_iter().cloned().collect();
    let got: std::collections::BTreeSet<&str> = selected.iter().map(|e| e.id.as_str()).collect();
    assert!(got.contains("rect1") && got.contains("text1"), "the bound text comes along: {got:?}");
    let no_files: std::collections::BTreeMap<String, fdl_core::board::types::FileData> = Default::default();
    let one = export_to_svg(&selected, &no_files, &ApproxMeasure, &SvgExportOpts::default());
    let width = |svg: &str| -> f64 {
        let i = svg.find(" viewBox=\"0 0 ").unwrap() + " viewBox=\"0 0 ".len();
        svg[i..].split_whitespace().next().unwrap().parse().unwrap()
    };
    // rect1 is 200 wide; with the export padding the selection is 220.
    assert!((width(&one) - 220.).abs() < 0.01, "selection width {}", width(&one));
    assert!(width(&one) < width(&all), "the selection is smaller than the whole board");
}

#[test]
fn a_selection_brings_a_frames_contents_and_bound_text() {
    use fdl_core::board::selection::{SelectedOpts, get_selected_elements};
    let (elements, _) = fixture();
    let mut ids = std::collections::BTreeSet::new();
    ids.insert("frame1".to_string());
    let selected: Vec<_> = get_selected_elements(&elements, &ids, SelectedOpts { include_bound_text_element: true, include_elements_in_frames: true }).into_iter().cloned().collect();
    let got: std::collections::BTreeSet<&str> = selected.iter().map(|e| e.id.as_str()).collect();
    assert!(got.contains("frame1") && got.contains("rect2") && got.contains("img1"), "frame contents included: {got:?}");
    assert!(!got.contains("ell1"), "outside elements stay out");
}

#[test]
fn svg_text_can_embed_color_glyph_bitmaps() {
    let (elements, files) = fixture();
    let m = ApproxMeasure;
    let images = |_: &TextRun| vec![TextImage {
        href: "data:image/png;base64,AA==".into(), x: 1., y: 2., width: 3., height: 4.,
    }];
    // Emoji-only text has no outline: its bitmaps alone still replace <text>.
    let svg = export_to_svg(&elements, &files, &m, &SvgExportOpts { text_images: Some(&images), ..Default::default() });
    assert!(svg.contains(r#"<image href="data:image/png;base64,AA==" x="1" y="2" width="3" height="4"></image>"#), "the callback's bitmaps are written");
    assert!(!svg.contains("<text"), "no text elements remain: {svg}");
    // A callback with no bitmaps must leave the export exactly as before.
    let paths = |_: &TextRun| Some("M0 0L10 10".to_string());
    let none = |_: &TextRun| Vec::new();
    let plain = export_to_svg(&elements, &files, &m, &SvgExportOpts { text_paths: Some(&paths), ..Default::default() });
    let with_callback = export_to_svg(&elements, &files, &m, &SvgExportOpts { text_paths: Some(&paths), text_images: Some(&none), ..Default::default() });
    assert_eq!(plain, with_callback, "no emoji bitmaps leave the SVG byte-identical");
}
