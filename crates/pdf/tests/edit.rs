//! Changing files, through the worker as the app does it: each change is drawn and read back from the
//! changed file, opened again from its bytes.

mod support;

use quiet_pdf::edit::*;
use quiet_pdf::worker::{Client, WorkerLimits};
use quiet_pdf::*;
use support::*;

fn worker() -> &'static str { env!("CARGO_BIN_EXE_quiet-pdf-worker") }
fn open_with(b: Vec<u8>, p: Option<&str>) -> Result<Client, Error> { Client::open(worker(), b, p, Limits::default(), WorkerLimits::default()) }
fn open(b: Vec<u8>) -> Client { open_with(b, None).expect("opens") }
fn saved(c: &Client) -> Vec<u8> { c.bytes().unwrap().parts().concat() }
fn near(a: &Rect, b: &Rect, by: f32) -> bool { [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(a, b)| (a - b).abs() <= by) }
fn r(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect { Rect { x0, y0, x1, y1 } }
/// Pixels in `area` (points) of page `p` that aren't white, and whether they are `rgb`, about.
fn ink(c: &dyn Reader, p: usize, area: Rect, rgb: Option<[u8; 3]>) -> usize {
    let b = c.render(&RenderRequest::page(p, 1.), None).unwrap();
    (area.y0 as u32..area.y1 as u32).flat_map(|y| (area.x0 as u32..area.x1 as u32).map(move |x| ((y * b.width + x) * 4) as usize))
        .filter(|i| { let q = &b.rgba[*i..i + 3]; match rgb { None => q.iter().any(|v| *v < 200), Some(c) => q.iter().zip(c).all(|(a, b)| a.abs_diff(b) < 40) } }).count()
}
const RED: Look = Look { color: [1., 0., 0.], opacity: 1., width: 3., fill: None };
fn add(c: &Client, page: usize, shape: Shape, look: Look, text: &str) -> Edited { c.edit(&Edit::Add { page, shape, look, text: text.into() }, &[]).unwrap_or_else(|e| panic!("{e}")) }

#[test]
fn markup_is_drawn_read_back_and_undone() {
    for xref_stream in [false, true] {
        let original = hello(xref_stream);
        let c = open(original.clone());
        let t = c.text(0).unwrap();
        let at = t.rects(t.find("quiet")[0].clone())[0];
        for kind in [Markup::Highlight, Markup::Underline, Markup::StrikeOut, Markup::Squiggly] {
            add(&c, 0, Shape::Markup { kind, rects: vec![at] }, Look { color: [1., 1., 0.], ..Look::default() }, if kind == Markup::Highlight { "看这里" } else { "" });
        }
        assert!(ink(&c, 0, at, Some([255, 255, 0])) > 50);
        let file = saved(&c);
        assert!(file.starts_with(&original), "the original bytes come first");
        let again = open(file);
        let m = again.marks().unwrap();
        assert_eq!(m.iter().map(|m| m.kind.as_str()).collect::<Vec<_>>(), ["Highlight", "Underline", "StrikeOut", "Squiggly"]);
        assert_eq!((m[0].text.as_deref(), m[0].author.as_deref()), (Some("看这里"), None));
        assert!(near(&m[0].quads[0], &at, 0.6), "{:?} {at:?}", m[0].quads);
        assert_eq!(again.text(0).unwrap().text, t.text, "the page itself is unchanged");
        // One section for all four, and the original back when all are undone.
        for left in (0..4).rev() { assert_eq!(c.step(true).unwrap().unwrap().undo, left) }
        assert_eq!(c.step(true).unwrap(), None);
        assert_eq!(saved(&c), original);
        for n in 1..=4 { assert_eq!(c.step(false).unwrap().unwrap().undo, n) }
        assert_eq!(open(saved(&c)).marks().unwrap().len(), 4);
    }
}

#[test]
fn shapes_on_a_straight_and_a_turned_page() {
    let c = open(rotated());
    for p in 0..c.pages().len() {
        let area = r(100., 100., 200., 160.);
        let shapes = [
            (Shape::Box(Outline::Rectangle, area), "Square"), (Shape::Box(Outline::Oval, area), "Circle"),
            (Shape::Line { from: (100., 100.), to: (200., 160.), arrow: true }, "Line"),
            (Shape::Ink(vec![vec![(100., 100.), (150., 160.), (200., 100.)]]), "Ink"), (Shape::Signature(vec![vec![(100., 100.), (150., 160.), (200., 100.)]]), "Ink"),
            (Shape::Marker(vec![vec![(100., 130.), (200., 130.)]]), "Ink"), (Shape::Tick(Tick::Check, area), "Stamp"),
            (Shape::Text { rect: area, size: 20. }, "FreeText"), (Shape::Note((100., 100.)), "Text"),
        ];
        for (shape, kind) in shapes {
            let clean = ink(&c, p, area, None);
            let done = add(&c, p, shape.clone(), RED, "Hi 你好");
            assert_eq!(done.touched, Touched::Pages(vec![p]));
            assert!(ink(&c, p, area, None) > clean + 20, "page {p} {shape:?} isn't drawn");
            let m = c.marks().unwrap().into_iter().rfind(|m| m.page == p).unwrap();
            assert_eq!(m.kind, kind, "{shape:?}");
            if kind == "Text" { assert!(near(&m.rect, &r(100., 100., 120., 120.), 0.1), "{:?}", m.rect) }
            assert!(kind == "Text" || near(&m.rect, &area, 32.), "page {p} {shape:?}: {:?}", m.rect);
            c.step(true).unwrap().unwrap();
        }
    }
}

#[test]
fn words_in_a_box_stand_upright() {
    // Red words in a wide box: on every page they must run along its top, whatever way the page is turned.
    let c = open(rotated());
    for p in 0..c.pages().len() {
        let area = r(100., 100., 300., 200.);
        add(&c, p, Shape::Text { rect: area, size: 20. }, RED, "MMMMMMMM 中文字");
        let (top, below) = (ink(&c, p, r(100., 100., 300., 130.), Some([255, 0, 0])), ink(&c, p, r(100., 140., 300., 200.), Some([255, 0, 0])));
        assert!(top > 200 && below < 20, "page {p}, turned {}: {top} in the first line, {below} under it", c.pages()[p].rotation);
        c.step(true).unwrap();
    }
}

#[test]
fn an_annotation_is_changed_moved_answered_and_taken_away() {
    let c = open(hello(false));
    let area = r(100., 300., 200., 360.);
    add(&c, 0, Shape::Box(Outline::Rectangle, area), RED, "");
    let at = (0, c.marks().unwrap()[0].index);
    c.edit(&Edit::Restyle { at, color: Some([0., 0., 1.]), opacity: None, width: Some(6.), fill: Some(Some([0., 1., 0.])), size: None }, &[]).unwrap();
    assert!(ink(&c, 0, area, Some([0, 255, 0])) > 3000 && ink(&c, 0, r(90., 290., 210., 370.), Some([0, 0, 255])) > 500);
    c.edit(&Edit::Move { at, by: (50., 40.) }, &[]).unwrap();
    assert!(near(&c.marks().unwrap()[0].rect, &r(150., 340., 250., 400.), 8.), "{:?}", c.marks().unwrap()[0].rect);
    c.edit(&Edit::Resize { at, rect: r(300., 300., 350., 330.) }, &[]).unwrap();
    assert!(near(&c.marks().unwrap()[0].rect, &r(300., 300., 350., 330.), 8.));
    c.edit(&Edit::SetText { at, text: "为什么？".into() }, &[]).unwrap();
    c.edit(&Edit::Reply { at, text: "因为".into() }, &[]).unwrap();
    let m = open(saved(&c)).marks().unwrap();
    assert_eq!((m[0].text.as_deref(), m[1].text.as_deref(), m[1].reply_to), (Some("为什么？"), Some("因为"), Some(at)));
    c.edit(&Edit::Remove(vec![at]), &[]).unwrap();
    assert!(c.marks().unwrap().is_empty(), "its answers go with it");
    // Part of a drawing rubbed out: two strokes are left.
    add(&c, 0, Shape::Ink(vec![(0..50).map(|i| (100. + i as f32 * 4., 500.)).collect()]), RED, "");
    let at = (0, c.marks().unwrap()[0].index);
    let before = ink(&c, 0, r(90., 480., 310., 520.), None);
    c.edit(&Edit::Erase { at, path: vec![(200., 480.), (200., 520.)], radius: 15. }, &[]).unwrap();
    assert!(ink(&c, 0, r(190., 490., 210., 510.), None) == 0 && ink(&c, 0, r(90., 480., 310., 520.), None) > before / 2);
}

#[test]
fn pictures() {
    let c = open(rotated());
    let mut png = Vec::new();
    image::RgbaImage::from_fn(40, 20, |x, _| if x < 20 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 0, 0]) })
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    for p in 0..c.pages().len() {
        c.edit(&Edit::Add { page: p, shape: Shape::Picture(r(100., 100., 180., 140.)), look: Look::default(), text: String::new() }, &png).unwrap();
        // Upright, its left half red and its right half not there.
        assert!(ink(&c, p, r(102., 102., 138., 138.), Some([255, 0, 0])) > 1200, "page {p}");
        assert!(ink(&c, p, r(142., 102., 178., 138.), Some([255, 0, 0])) == 0, "page {p}");
    }
    c.edit(&Edit::Add { page: 0, shape: Shape::Picture(r(200., 200., 240., 240.)), look: Look::default(), text: String::new() }, &fixture("red8.jpg")).unwrap();
    assert!(ink(&c, 0, r(202., 202., 238., 238.), Some([192, 40, 40])) > 1200);
    let n = saved(&c);
    assert!(matches!(c.edit(&Edit::Add { page: 0, shape: Shape::Picture(r(0., 0., 9., 9.)), look: Look::default(), text: String::new() }, b"not a picture"), Err(Error::Refused(_))));
    assert_eq!(saved(&c), n, "a change that can't be made changes nothing");
}

fn numbered(n: usize) -> Vec<u8> {
    let c: Vec<String> = (1..=n).map(|i| format!("BT /F1 20 Tf 72 700 Td (Page {i}) Tj ET")).collect();
    let pages: Vec<(&[u8], &str)> = c.iter().map(|c| (c.as_bytes(), "/MediaBox [0 0 595 842]")).collect();
    file(&doc(&pages, "/Font << /F1 3 0 R >>", vec![Obj::Plain("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into())], ""), false)
}
fn order(c: &dyn Reader) -> String { (0..c.pages().len()).map(|p| c.text(p).unwrap().text.trim().trim_start_matches("Page ").to_string()).collect::<Vec<_>>().join(" ").trim().into() }

#[test]
fn pages_are_arranged() {
    let c = open(numbered(5));
    let e = |x: Edit| c.edit(&x, &[]).unwrap_or_else(|e| panic!("{x:?}: {e}"));
    assert_eq!(e(Edit::MovePages { pages: vec![0, 1], to: 4 }).touched, Touched::All);
    assert_eq!(order(&c), "3 4 1 2 5");
    e(Edit::DeletePages(vec![1, 4]));
    assert_eq!(order(&c), "3 1 2");
    e(Edit::DuplicatePages(vec![0]));
    assert_eq!(order(&c), "3 3 1 2");
    e(Edit::Rotate { pages: vec![2], by: 90 });
    assert_eq!((c.pages()[2].width, c.pages()[2].rotation), (842., 90));
    e(Edit::InsertBlank { at: 1, width: 300., height: 400. });
    assert_eq!((c.pages().len(), c.pages()[1].width), (5, 300.));
    c.edit(&Edit::InsertFile { at: 5, name: "other.pdf".into(), password: None }, &numbered(2)).unwrap();
    assert_eq!(order(&open(saved(&c))), "3  3 1 2 1 2");
    assert_eq!(order(&open(c.extract(&[0, 4]).unwrap())), "3 2");
    // Cut on the page as shown: 20 off the left of a page lying on its side.
    let (w, h) = (c.pages()[3].width, c.pages()[3].height);
    assert_eq!(c.pages()[3].rotation, 90);
    let before = c.render(&RenderRequest::page(3, 1.), None).unwrap();
    e(Edit::CropPages { pages: vec![3], margins: Crop { left: 20., ..Default::default() } });
    assert_eq!((c.pages()[3].width, c.pages()[3].height), (w - 20., h));
    let after = c.render(&RenderRequest::page(3, 1.), None).unwrap();
    let row = |b: &Bitmap, y: usize, from: usize| b.rgba[(y * b.width as usize + from) * 4..(y + 1) * b.width as usize * 4].to_vec();
    assert!((0..h as usize).all(|y| row(&before, y, 20) == row(&after, y, 0)));
    while c.step(true).unwrap().is_some() {}
    assert_eq!(saved(&c), numbered(5));
    assert!(matches!(c.edit(&Edit::DeletePages((0..5).collect()), &[]), Err(Error::Refused(_))), "a file keeps a page");
}

#[test]
fn a_form_is_made_and_filled() {
    let c = open(hello(false));
    let field = |rect, kind| { c.edit(&Edit::AddField { page: 0, rect, kind }, &[]).unwrap(); };
    field(r(100., 300., 300., 324.), FieldKind::Text { lines: false });
    field(r(100., 340., 116., 356.), FieldKind::CheckBox);
    field(r(100., 380., 200., 400.), FieldKind::Combo(vec!["One".into(), "Two".into()]));
    let f = c.fields().unwrap();
    assert_eq!(f.iter().map(|f| f.kind).collect::<Vec<_>>(), [Kind::Text, Kind::Check, Kind::Combo]);
    assert!(near(&f[0].boxes[0].1, &r(100., 300., 300., 324.), 1.));
    let fill = |n: usize, value| c.edit(&Edit::Fill { field: f[n].name.clone(), value }, &[]).unwrap();
    let was = ink(&c, 0, r(102., 302., 298., 322.), None);
    assert_eq!(fill(0, Value::Text("Zhang 张三".into())).touched, Touched::Pages(vec![0]));
    assert!(ink(&c, 0, r(102., 302., 298., 322.), None) > was + 60);
    fill(1, Value::Check(true));
    fill(2, Value::Choice(vec![1]));
    let g = open(saved(&c)).fields().unwrap();
    assert_eq!((g[0].value.as_slice(), g[1].boxes[0].2, g[2].selected.as_slice()), (["Zhang 张三".to_string()].as_slice(), true, [1].as_slice()));
    c.edit(&Edit::ClearForm, &[]).unwrap();
    let g = c.fields().unwrap();
    assert!(g[0].value.join("").is_empty() && !g[1].boxes[0].2);
    c.edit(&Edit::DeleteField(f[0].name.clone()), &[]).unwrap();
    assert_eq!(c.fields().unwrap().len(), 2);
}

#[test]
fn a_password_is_set_and_taken_off() {
    let c = open(hello(false));
    add(&c, 0, Shape::Box(Outline::Rectangle, r(100., 300., 200., 360.)), RED, "");
    c.edit(&Edit::SetPassword(Some("开门".into())), &[]).unwrap();
    let locked = saved(&c);
    assert_eq!(open_with(locked.clone(), None).err(), Some(Error::Password));
    let d = open_with(locked, Some("开门")).unwrap();
    assert_eq!(d.marks().unwrap().len(), 1);
    // Into an encrypted file, and still encrypted after.
    add(&d, 0, Shape::Note((50., 50.)), RED, "in here");
    assert_eq!(open_with(saved(&d), None).err(), Some(Error::Password));
    assert_eq!(open_with(saved(&d), Some("开门")).unwrap().marks().unwrap().len(), 2);
    d.edit(&Edit::SetPassword(None), &[]).unwrap();
    assert_eq!(open(saved(&d)).marks().unwrap().len(), 2);
    // Undone, it asks again.
    d.step(true).unwrap().unwrap();
    assert_eq!(open_with(saved(&d), None).err(), Some(Error::Password));
}

#[test]
fn bookmarks_and_the_title() {
    let c = open(numbered(3));
    for (t, p) in [("Third", 2), ("First 第一", 0)] { c.edit(&Edit::AddBookmark { title: t.into(), page: p }, &[]).unwrap(); }
    let titles = |c: &Client| c.outline().unwrap().into_iter().map(|o| o.title).collect::<Vec<_>>();
    assert_eq!(titles(&c), ["First 第一", "Third"]);
    c.edit(&Edit::RenameBookmark { path: vec![1], title: "Last".into() }, &[]).unwrap();
    c.edit(&Edit::DeleteBookmark(vec![0]), &[]).unwrap();
    assert_eq!(titles(&open(saved(&c))), ["Last"]);
    c.edit(&Edit::SetInfo { key: "Title".into(), value: "题".into() }, &[]).unwrap();
}

/// A worker that dies keeps nothing: the next call gives another one the file as it was changed.
#[test]
fn changes_outlive_the_worker() {
    let c = Client::open(worker(), numbered(2), None, Limits::default(), WorkerLimits { memory: 1 << 30, deadline: std::time::Duration::from_millis(1500) }).unwrap();
    add(&c, 0, Shape::Box(Outline::Rectangle, r(100., 300., 200., 360.)), RED, "");
    c.edit(&Edit::DeletePages(vec![1]), &[]).unwrap();
    c.kill();
    assert_eq!((c.pages().len(), order(&c).as_str(), c.marks().unwrap().len()), (1, "1", 1));
    add(&c, 0, Shape::Note((50., 50.)), RED, "after");
    assert_eq!(open(saved(&c)).marks().unwrap().len(), 2);
}
