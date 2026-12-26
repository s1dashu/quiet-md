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
            (Shape::Text { rect: area, size: 20. }, "FreeText"), (Shape::Callout { rect: area, point: (90., 180.), size: 20. }, "FreeText"),
            (Shape::Stamp { at: (150., 130.), height: 30., words: "OK 已批准".into() }, "Stamp"), (Shape::File { at: (100., 100.), name: "a.txt".into() }, "FileAttachment"), (Shape::Note((100., 100.)), "Text"),
        ];
        for (shape, kind) in shapes {
            let clean = ink(&c, p, area, None);
            let done = add(&c, p, shape.clone(), RED, "Hi 你好");
            assert_eq!(done.touched, Touched::Pages(vec![p]));
            assert!(ink(&c, p, area, None) > clean + 20, "page {p} {shape:?} isn't drawn");
            let m = c.marks().unwrap().into_iter().rfind(|m| m.page == p).unwrap();
            assert_eq!(m.kind, kind, "{shape:?}");
            if matches!(kind, "Text" | "FileAttachment") { assert!(near(&m.rect, &r(100., 100., 120., 120.), 0.1), "{:?}", m.rect) }
            assert!(matches!(kind, "Text" | "FileAttachment") || near(&m.rect, &area, 40.), "page {p} {shape:?}: {:?}", m.rect);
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
    c.edit(&Edit::SetText { at, text: "为什么？".into() }, "小明".as_bytes()).unwrap();
    c.edit(&Edit::Reply { at, text: "因为".into() }, "Ann".as_bytes()).unwrap();
    let m = open(saved(&c)).marks().unwrap();
    assert_eq!((m[0].author.as_deref(), m[1].author.as_deref()), (Some("小明"), Some("Ann")));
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
fn a_text_box_is_as_tall_as_its_words() {
    let c = open(hello(false));
    let height = || { let m = &c.marks().unwrap()[0]; (m.rect.y0, m.rect.y1 - m.rect.y0) };
    add(&c, 0, Shape::Text { rect: r(100., 300., 200., 310.), size: 10. }, RED, "一行");
    let (top, one) = height();
    let at = (0, c.marks().unwrap()[0].index);
    c.edit(&Edit::SetText { at, text: "一二三四五六七八九十，一二三四五六七八九十。".into() }, &[]).unwrap();
    let (y, three) = height();
    assert!((y - top).abs() < 0.1 && (three - one - 24.).abs() < 0.6, "{one} then {three}");
    c.edit(&Edit::Restyle { at, color: None, opacity: None, width: None, fill: None, size: Some(20.) }, &[]).unwrap();
    assert!(height().1 > three * 2.);
    c.edit(&Edit::SetText { at, text: "短".into() }, &[]).unwrap();
    assert!(height().1 < 32.);
    // And its Chinese is Chinese: read back as words, no two characters drawn alike.
    c.edit(&Edit::SetText { at, text: "中文 Ж 한국".into() }, &[]).unwrap();
    assert!(c.marks().unwrap()[0].text.as_deref() == Some("中文 Ж 한국"));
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
fn pages_are_resized_and_printed_on() {
    let was = numbered(4);
    let c = open(was.clone());
    let e = |x: Edit| c.edit(&x, &[]).unwrap_or_else(|e| panic!("{x:?}: {e}"));
    e(Edit::Rotate { pages: vec![3], by: 90 });
    let mark = Watermark { text: "机密 DRAFT".into(), size: 0., color: [0.8, 0.2, 0.2], opacity: 0.4, turn: 45., behind: false };
    e(Edit::Background { pages: vec![1], color: [1., 0.95, 0.7] });
    e(Edit::Watermark { pages: vec![0, 1, 3], mark });
    let header = Header { text: ["季度报告".into(), "".into(), "".into(), "".into(), "第 <<1>> 页，共 <<n>> 页".into(), "".into()], size: 10., color: [0.; 3], start: 1 };
    e(Edit::Header { pages: (0..4).collect(), header: header.clone() });
    // the header along the top and the foot along the bottom, of a turned page as well
    for p in [1, 3] {
        let (w, h) = (c.pages()[p].width, c.pages()[p].height);
        assert!(ink(&c, p, r(40., 20., w / 2., 60.), None) > 60, "{p}: the header");
        assert!(ink(&c, p, r(w / 2. - 80., h - 60., w / 2. + 80., h - 20.), None) > 60, "{p}: the foot");
        assert!(ink(&c, p, r(w / 2. - 100., h / 2. - 100., w / 2. + 100., h / 2. + 100.), Some([235, 173, 173])) + ink(&c, p, r(w / 2. - 100., h / 2. - 100., w / 2. + 100., h / 2. + 100.), Some([235, 168, 138])) > 100, "{p}: the watermark");
    }
    if let Ok(d) = std::env::var("FDL_PDF_SHEET") { for p in 0..4 { let b = c.render(&RenderRequest::page(p, 1.), None).unwrap(); image::RgbaImage::from_raw(b.width, b.height, b.rgba).unwrap().save(format!("{d}/print-{p}.png")).unwrap() } }
    assert!(c.text(1).unwrap().text.contains("第 2 页，共 4 页"), "{:?}", c.text(1).unwrap().text);
    let a = open(saved(&c)).about().unwrap();
    assert_eq!((a.prints, a.header), (vec![Print::Header, Print::Watermark, Print::Background], Some(header)));
    // each comes off whole
    for what in [Print::Header, Print::Watermark, Print::Background] { e(Edit::RemovePrint { pages: (0..4).collect(), what }); }
    assert_eq!(c.about().unwrap().prints, vec![]);
    assert_eq!(c.text(1).unwrap().text.trim(), "Page 2");
    // to A5, each its own way up
    e(Edit::ResizePages { pages: vec![0, 3], width: 420., height: 595. });
    let size = |p: usize| (c.pages()[p].width.round(), c.pages()[p].height.round());
    assert_eq!((size(0), size(1), size(3)), ((420., 595.), (595., 842.), (595., 420.)));
    while c.step(true).unwrap().is_some() {}
    assert_eq!(saved(&c), was);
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
    c.edit(&Edit::DeleteField { name: f[0].name.clone(), at: 0 }, &[]).unwrap();
    assert_eq!(c.fields().unwrap().len(), 2);
}

#[test]
fn fields_are_worked_out_and_found() {
    let c = open(hello(false));
    let e = |x: Edit| c.edit(&x, &[]).unwrap_or_else(|e| panic!("{x:?}: {e}"));
    for (i, n) in ["单价", "数量", "合计"].into_iter().enumerate() {
        let y = 300. + 40. * i as f32;
        let was: Vec<String> = c.fields().unwrap().into_iter().map(|f| f.name).collect();
        e(Edit::AddField { page: 0, rect: r(100., y, 300., y + 24.), kind: FieldKind::Text { lines: false } });
        let new = c.fields().unwrap().into_iter().find(|f| !was.contains(&f.name)).unwrap().name;
        e(Edit::SetField { name: new, props: Props { name: Some(n.into()), format: Some(Format::Number { decimals: 2 }), ..Default::default() } });
    }
    e(Edit::SetField { name: "合计".into(), props: Props { calc: Some(Calc::Of(Op::Product, vec!["单价".into(), "数量".into()])), read_only: Some(true), tip: Some("算出来的".into()), size: Some(14.), rect: Some((0, r(100., 400., 260., 430.))), ..Default::default() } });
    e(Edit::Fill { field: "单价".into(), value: Value::Text("1200.5".into()) });
    e(Edit::Fill { field: "数量".into(), value: Value::Text("2".into()) });
    let f = open(saved(&c)).fields().unwrap();
    let t = f.iter().find(|f| f.name == "合计").unwrap();
    assert_eq!((t.value.concat().parse::<f32>().unwrap(), t.read_only, t.size, &t.format), (2401., true, 14., &Format::Number { decimals: 2 }), "{t:?}");
    assert_eq!(t.calc, Calc::Of(Op::Product, vec!["单价".into(), "数量".into()]));
    assert!(near(&t.boxes[0].1, &r(100., 400., 260., 430.), 1.));
    assert!(ink(&c, 0, t.boxes[0].1, None) > 30, "and shown");
    // two buttons of one choice
    for (i, y) in [(1, 500.), (2, 530.)] { e(Edit::AddField { page: 0, rect: r(100., y, 116., y + 16.), kind: FieldKind::Radio { group: Some("选一个".into()), name: i.to_string() } }); }
    let radio = |c: &Client| c.fields().unwrap().into_iter().find(|f| f.kind == Kind::Radio).unwrap();
    e(Edit::Fill { field: "选一个".into(), value: Value::Radio(1) });
    assert_eq!(radio(&c).boxes.iter().map(|b| b.2).collect::<Vec<_>>(), [false, true]);
    e(Edit::DeleteField { name: "选一个".into(), at: 0 });
    assert_eq!(radio(&c).boxes.len(), 1);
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
    c.edit(&Edit::SetInfo(vec![("Title".into(), "题".into())]), &[]).unwrap();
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

/// Every shape on one page, for eyes: `FDL_PDF_SHEET=<folder> cargo test -p quiet_pdf --test edit sheet -- --ignored`.
#[test]
#[ignore]
fn sheet() {
    let dir = std::path::PathBuf::from(std::env::var("FDL_PDF_SHEET").unwrap());
    for (name, turn) in [("straight", 0), ("turned", 90)] {
        let c = open(hello(false));
        if turn != 0 { c.edit(&Edit::Rotate { pages: vec![0], by: turn }, &[]).unwrap(); }
        let l = |c: Color, w: f32| Look { color: c, width: w, ..Look::default() };
        let (red, blue, ink) = ([0.9, 0.28, 0.3], [0., 0.56, 1.], [0.12; 3]);
        add(&c, 0, Shape::Box(Outline::Rectangle, r(40., 160., 140., 220.)), Look { fill: Some([1., 0.95, 0.7]), ..l(red, 2.) }, "");
        add(&c, 0, Shape::Box(Outline::Oval, r(160., 160., 260., 220.)), l(blue, 2.), "");
        add(&c, 0, Shape::Line { from: (280., 210.), to: (380., 170.), arrow: true }, l(red, 2.), "");
        add(&c, 0, Shape::Note((400., 170.)), l([1., 0.8, 0.], 1.), "note");
        add(&c, 0, Shape::File { at: (440., 170.), name: "a.txt".into() }, l(blue, 1.), "");
        for (i, t) in [Tick::Check, Tick::Cross, Tick::Dot].into_iter().enumerate() { let x = 480. + 24. * i as f32; add(&c, 0, Shape::Tick(t, r(x, 170., x + 16., 186.)), l(ink, 1.), ""); }
        add(&c, 0, Shape::Text { rect: r(40., 250., 240., 300.), size: 14. }, l(ink, 1.), "Text box 文本框，中文和 English 混排，长了会换行");
        add(&c, 0, Shape::Callout { rect: r(330., 250., 500., 290.), point: (270., 300.), size: 12. }, l(red, 1.), "引线标注 callout");
        add(&c, 0, Shape::Stamp { at: (110., 340.), height: 36., words: "已批准".into() }, l(red, 1.), "");
        add(&c, 0, Shape::Stamp { at: (280., 340.), height: 36., words: "CONFIDENTIAL".into() }, l(blue, 1.), "");
        let wave = |y: f32| (0..120).map(|i| (40. + i as f32 * 2., y + (i as f32 * 0.2).sin() * 12.)).collect::<Vec<_>>();
        add(&c, 0, Shape::Ink(vec![wave(400.)]), l(ink, 2.), "");
        add(&c, 0, Shape::Marker(vec![wave(440.)]), Look { opacity: 0.4, ..l([1., 0.85, 0.], 14.) }, "");
        add(&c, 0, Shape::Signature(vec![wave(480.)]), l(ink, 2.), "");
        let b = c.render(&RenderRequest::page(0, 1.6), None).unwrap();
        image::RgbaImage::from_raw(b.width, b.height, b.rgba).unwrap().save(dir.join(format!("{name}.png"))).unwrap();
        std::fs::write(dir.join(format!("{name}.pdf")), saved(&c)).unwrap();
    }
}

/// How long a change takes in real files, and that each still opens: `FDL_PDF_REAL=<folder>`.
#[test]
#[ignore]
fn fields_found() {
    let c = open(std::fs::read(std::env::var("FDL_PDF").unwrap()).unwrap());
    let t = std::time::Instant::now();
    let n = c.pages().len().min(5);
    println!("{:?} {:?}", c.edit(&Edit::FindFields((0..n).collect()), &[]).map(|e| e.touched), t.elapsed());
    for f in c.fields().unwrap() { println!("{:?} {} {:?}", f.kind, f.name, f.boxes) }
}

#[test]
fn a_page_s_own_words_and_pictures_are_changed() {
    let c = open(hello(false));
    let original = saved(&c);
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    // New words, wrapped to their box, then found on the page as its own.
    let long = "The first words of a new paragraph, long enough to need several lines, 中文也在里面，自动换行。";
    c.edit(&Edit::Write { page: 0, rect: r(100., 300., 300., 340.), text: long.into(), set: Type { size: Some(12.), ..Type::default() } }, &[]).unwrap();
    let find = |t: &str| { let all = c.contents(0).unwrap(); let i = all.words.iter().position(|w| w.text == t).unwrap_or_else(|| panic!("{t:?} in {:?}", all.words)); (i, all.words[i].clone()) };
    let (at, w) = find(long);
    assert!(w.rect.y1 - w.rect.y0 > 30. && w.rect.x1 <= 301. && (w.size - 12.).abs() < 0.1, "{w:?}");
    // Changed in the middle: the first line stays where it was, letter for letter.
    let line = |t: &str| { let p = c.text(0).unwrap(); p.rects(p.find(t)[0].clone())[0] };
    let was = line("The first words");
    let text = long.replace("several", "a good many more");
    c.edit(&Edit::Reword { page: 0, at, was: long.into(), text: text.clone(), set: Type::default(), to: None }, &[]).unwrap();
    assert!(near(&line("The first words"), &was, 0.01));
    // In red, larger, narrower and elsewhere.
    let (at, w) = find(&text);
    let to = r(w.rect.x0 + 40., w.rect.y0 + 60., w.rect.x0 + 200., w.rect.y1);
    c.edit(&Edit::Reword { page: 0, at, was: text.clone(), text: text.clone(), set: Type { size: Some(15.), color: Some([1., 0., 0.]), bold: Some(true), ..Type::default() }, to: Some(to) }, &[]).unwrap();
    let (at, w) = find(&text);
    assert!((w.rect.x0 - to.x0).abs() < 1. && w.rect.x1 <= to.x1 + 1. && (w.size - 15.).abs() < 0.1 && w.color == [1., 0., 0.], "{w:?} {to:?}");
    assert!(ink(&c, 0, w.rect, Some([255, 0, 0])) > 300);
    c.edit(&Edit::Reword { page: 0, at, was: text, text: String::new(), set: Type::default(), to: None }, &[]).unwrap();
    assert_eq!(ink(&c, 0, w.rect, None), 0, "gone");

    c.edit(&Edit::PutImage { page: 0, rect: r(100., 400., 180., 440.) }, png.get_ref()).unwrap();
    let pic = |i: usize| c.contents(0).unwrap().images[i].clone();
    let i = c.contents(0).unwrap().images.len() - 1;
    assert!(near(&pic(i).rect, &r(100., 400., 180., 440.), 0.1) && pic(i).pixels == Some((40, 20)));
    let alter = |change: Alter| { c.edit(&Edit::Image { page: 0, at: i, change }, png.get_ref()).unwrap_or_else(|e| panic!("{change:?}: {e}")); };
    alter(Alter::Place(r(200., 400., 240., 480.)));
    assert!(near(&pic(i).rect, &r(200., 400., 240., 480.), 0.1));
    alter(Alter::Opacity(0.5));
    assert!((pic(i).opacity - 0.5).abs() < 0.01 && ink(&c, 0, r(202., 402., 238., 478.), Some([255, 127, 127])) > 2000);
    alter(Alter::Turn(1));
    assert!(near(&pic(i).rect, &r(180., 420., 260., 460.), 0.1), "{:?}", pic(i).rect);
    // Another in its place: its own shape, in the middle.
    alter(Alter::Replace);
    assert!(pic(i).pixels == Some((40, 20)) && near(&pic(i).rect, &r(210., 420., 230., 460.), 0.1), "{:?}", pic(i).rect);
    alter(Alter::Crop(r(212., 430., 222., 450.)));
    assert!(pic(i).cropped && near(&pic(i).rect, &r(212., 430., 222., 450.), 0.6), "{:?}", pic(i).rect);
    alter(Alter::Uncrop);
    for a in [Alter::FlipAcross, Alter::FlipDown, Alter::Delete] { alter(a) }
    assert_eq!(c.contents(0).unwrap().images.len(), i);
    while c.step(true).unwrap().is_some() {}
    assert_eq!(saved(&c), original, "undone, the file is as it was");
}

/// Every paragraph of a page drawn again as it is, a glyph at a time: the picture must not change.
/// Then words put into the longest ones, before and after side by side in FDL_OUT.
#[test]
#[ignore]
fn reworded_real() {
    let (dir, out) = (std::env::var("FDL_PDF_REAL").unwrap(), std::env::var("FDL_OUT").unwrap());
    let only = std::env::var("FDL_ONLY").unwrap_or_default();
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf") && p.to_string_lossy().contains(&only)).collect();
    files.sort();
    for f in files {
        let name = f.file_stem().unwrap().to_string_lossy().into_owned();
        let Ok(c) = open_with(std::fs::read(&f).unwrap(), None) else { continue };
        let n = c.pages().len();
        let pages: Vec<usize> = std::env::var("FDL_PAGE").ok().map(|p| vec![p.parse().unwrap()]).unwrap_or_else(|| { let mut v = vec![0, n / 3, n / 2, n * 2 / 3]; v.dedup(); v });
        for p in pages {
            let t = std::time::Instant::now();
            let all = match c.contents(p) { Ok(a) => a, Err(e) => { println!("{name} p{p}: {e}"); continue } };
            let read = t.elapsed().as_millis();
            let before = c.render(&RenderRequest::page(p, 1.5), None).unwrap();
            let (mut worst, mut refused, mut steps) = (0usize, vec![], 0);
            for (i, w) in all.words.iter().enumerate() {
                match c.edit(&Edit::Reword { page: p, at: i, was: w.text.clone(), text: w.text.clone(), set: Type { color: Some(w.color), ..Type::default() }, to: None }, &[]) { Ok(_) => steps += 1, Err(e) => refused.push(format!("{e} «{}»", w.text.chars().take(20).collect::<String>())) }
            }
            let after = c.render(&RenderRequest::page(p, 1.5), None).unwrap();
            let diff = before.rgba.chunks(4).zip(after.rgba.chunks(4)).filter(|(a, b)| { let l = |p: &[u8]| p[..3].iter().map(|v| *v as i32).sum::<i32>(); (l(a) - l(b)).abs() > 380 }).count();
            worst = worst.max(diff);
            for _ in 0..steps { c.step(true).unwrap(); }
            println!("{name} p{p}: {} paragraphs, {} pictures, read {read} ms; drawn again: {worst} pixels differ; {refused:?}", all.words.len(), all.images.len());
            if std::env::var("FDL_LIST").is_ok() { for w in &all.words { println!("  {:?} {:.1} {:?} {} room {:.0} «{}»", w.rect, w.size, w.align, w.family, w.room, w.text) } }
            // Words put in the middle of the three longest.
            let mut long: Vec<_> = all.words.iter().filter(|w| w.text.chars().count() > 12).collect();
            long.sort_by_key(|w| std::cmp::Reverse(w.text.chars().count()));
            let mut undo = 0;
            for w in long.into_iter().take(3) {
                let chars: Vec<char> = w.text.chars().collect();
                let han = chars.iter().filter(|c| **c as u32 > 0x2E80).count() * 2 > chars.len();
                let at = (chars.len() / 3..chars.len()).find(|i| han || chars[*i] == ' ').unwrap_or(chars.len());
                let text: String = chars[..at].iter().collect::<String>() + if han { "，这里插入了一句新的话，看看换行" } else { " with several NEW quick words put in" } + &chars[at..].iter().collect::<String>();
                let t = std::time::Instant::now();
                match c.edit(&Edit::Reword { page: p, at: usize::MAX, was: w.text.clone(), text: text.clone(), set: Type::default(), to: None }, &[]) {
                    Ok(_) => { undo += 1; let back = c.contents(p).unwrap(); println!("  put in, {} ms; read back {}", t.elapsed().as_millis(), back.words.iter().any(|b| b.text == text)); if std::env::var("FDL_LIST").is_ok() && !back.words.iter().any(|b| b.text == text) { println!("  WANT {text}"); for b in back.words.iter().filter(|b| w.rect.y0 < b.rect.y1 + 20. && w.rect.x0 < b.rect.x1 && w.rect.x1 > b.rect.x0 && b.rect.y0 < w.rect.y1 + 20.) { println!("  GOT  {}", b.text) } } }
                    Err(e) => println!("  not put in: {e}"),
                }
            }
            let new = c.render(&RenderRequest::page(p, 1.5), None).unwrap();
            for _ in 0..undo { c.step(true).unwrap(); }
            let pic = |b: Bitmap| image::RgbaImage::from_raw(b.width, b.height, b.rgba).unwrap();
            let (a, b) = (pic(before), pic(new));
            let mut both = image::RgbaImage::new(a.width() * 2 + 10, a.height());
            image::imageops::replace(&mut both, &a, 0, 0);
            image::imageops::replace(&mut both, &b, a.width() as i64 + 10, 0);
            both.save(format!("{out}/{name}-{p}.png")).unwrap();
        }
    }
}

#[test]
#[ignore]
fn real() {
    let Ok(dir) = std::env::var("FDL_PDF_REAL") else { return };
    for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")) {
        let data = std::fs::read(&f).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let (mb, t) = (data.len() as f32 / 1e6, std::time::Instant::now());
        let c = match open_with(data, None) { Ok(c) => c, Err(e) => { println!("{name}: {e}"); continue } };
        let mut ms = vec![t.elapsed().as_millis()];
        let mut run = |e: Edit| { let t = std::time::Instant::now(); let r = c.edit(&e, &[]); ms.push(t.elapsed().as_millis()); r.err() };
        let shape = |y: f32| Edit::Add { page: 0, shape: Shape::Box(Outline::Rectangle, r(50., y, 150., y + 40.)), look: RED, text: String::new() };
        let mut bad = vec![run(shape(50.)), run(shape(100.)), run(Edit::Rotate { pages: vec![0], by: 90 }), run(Edit::MovePages { pages: vec![0], to: 2.min(c.pages().len()) })];
        let t = std::time::Instant::now();
        let marks = c.marks().map(|m| m.len());
        let look = t.elapsed().as_millis();
        let back = open(saved(&c));
        bad.push(back.render(&RenderRequest::page(0, 0.5), None).err());
        println!("{name}: {mb:.0} MB, {} pages; open, add, add, turn, move {ms:?} ms; {marks:?} marks in {look} ms; {:?}; tail {} KB", c.pages().len(), bad.into_iter().flatten().collect::<Vec<_>>(), c.bytes().unwrap().tail.len() / 1000);
    }
}

/// The file with every stream opened up, to look for what should not be in it.
fn unpacked(b: &[u8]) -> Vec<u8> {
    let mut out = b.to_vec();
    let mut at = 0;
    while let Some(i) = b[at..].windows(6).position(|w| w == b"stream").map(|i| at + i) {
        at = i + 6;
        if i >= 3 && &b[i - 3..i] == b"end" { continue }
        let from = at + if b[at..].starts_with(b"\r\n") { 2 } else { 1 };
        if let Ok(d) = miniz_oxide::inflate::decompress_to_vec_zlib(&b[from..]) { out.extend(d) }
        else if let Err(e) = miniz_oxide::inflate::decompress_to_vec_zlib(&b[from..]) { out.extend(e.output) }
    }
    out
}

#[test]
fn what_is_blacked_out_is_gone_from_the_file() {
    let has = |b: &[u8], w: &[u8]| unpacked(b).windows(w.len()).any(|x| x == w);
    for lock in [None, Some("pw")] {
        let c = open(hello(false));
        c.edit(&Edit::SetInfo(vec![("Title".into(), "All about Quiet things".into())]), &[]).unwrap();
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_fn(40, 20, |x, _| image::Rgba(if x < 20 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })).write_to(&mut png, image::ImageFormat::Png).unwrap();
        c.edit(&Edit::PutImage { page: 0, rect: r(100., 400., 180., 440.) }, png.get_ref()).unwrap();
        c.edit(&Edit::Write { page: 0, rect: r(100., 300., 400., 340.), text: "Pay to account 6222-0007 before Friday".into(), set: Type { size: Some(12.), family: Some("Arial".into()), ..Type::default() } }, &[]).unwrap();
        add(&c, 0, Shape::Note((150., 305.)), RED, "a secret note");
        if lock.is_some() { c.edit(&Edit::SetPassword(lock.map(String::from)), &[]).unwrap(); }
        let before = saved(&c);
        let t = c.text(0).unwrap();
        let words: Vec<Rect> = ["6222-0007", "quiet"].iter().flat_map(|w| t.rects(t.find(w)[0].clone())).collect();
        let was = t.text.clone();
        let e = c.edit(&Edit::Redact(vec![(0, words.iter().copied().chain([r(98., 398., 140., 442.), r(140., 296., 180., 330.)]).collect())]), &[]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(e.touched, Touched::Pages(vec![0]));
        let after = saved(&c);
        assert!(!after.starts_with(&before[..before.len().min(400)]) || lock.is_some(), "written anew");
        let now = c.text(0).unwrap().text;
        assert!(!now.contains("6222") && !now.to_lowercase().contains("quiet"), "{now:?}");
        assert!(now.contains("before Friday") && was.contains("6222-0007"), "what is beside it stays: {now:?}");
        assert!(words.iter().all(|w| ink(&c, 0, *w, Some([0, 0, 0])) > 20), "black where it was");
        assert_eq!(ink(&c, 0, r(100., 400., 138., 440.), Some([255, 0, 0])), 0);
        assert!(ink(&c, 0, r(144., 402., 178., 438.), Some([0, 0, 255])) > 900, "the rest of the picture stays");
        assert_eq!(c.marks().unwrap().len(), 0, "the note under it goes too");
        assert!(c.about().unwrap().info.iter().all(|i| !i.1.contains("Quiet")), "{:?}", c.about().unwrap().info);
        if lock.is_none() {
            assert!(has(&before, b"a secret note") && !has(&after, b"a secret note"));
            // the file's own number is made by chance, and may well have these digits in it
            let mut bare = after.clone();
            while let Some(i) = bare.windows(5).position(|w| w == b"/ID [" || w == b"/ID[<") { let end = bare[i..].iter().position(|c| *c == b']').unwrap(); bare.drain(i..=i + end); }
            assert!(!has(&bare, b"All about Quiet") && !has(&bare, b"6222"));
        } else {
            assert_eq!(open_with(after.clone(), None).err(), Some(Error::Password));
            assert!(open_with(after, lock).is_ok());
        }
        // Until the file is closed it can be taken back.
        c.step(true).unwrap().unwrap();
        assert_eq!(c.text(0).unwrap().text, was);
    }
    let c = open(hello(false));
    assert!(c.edit(&Edit::Redact(vec![(0, vec![r(10., 10., 10., 40.)])]), &[]).is_err());
    assert_eq!(c.edit(&Edit::Redact(vec![(0, vec![])]), &[]).err(), Some(Error::Nothing));
}

/// A page's ground and a line across it are cut, not taken; the page is still a page.
#[test]
fn drawings_are_cut_where_they_are_blacked_out() {
    let page = b"0.2 0.4 1 rg 0 0 612 792 re f 1 0 0 RG 4 w 0 500 m 612 500 l S 0 0.6 0 rg 100 100 m 100 200 200 300 300 100 c h f";
    let c = open(file(&doc(&[(page, "")], "", vec![], ""), false));
    let (at, bump) = (r(200., 280., 300., 300.), r(150., 600., 220., 640.));
    let e = c.edit(&Edit::Redact(vec![(0, vec![at, bump])]), &[]).unwrap();
    assert!(e.pictured.is_empty());
    assert!(ink(&c, 0, at, Some([0, 0, 0])) > 1900 && ink(&c, 0, bump, Some([0, 0, 0])) > 2700);
    assert_eq!(ink(&c, 0, r(0., 290., 190., 294.), Some([255, 0, 0])), 760, "the line goes on to the left");
    assert!(ink(&c, 0, r(310., 290., 600., 294.), Some([255, 0, 0])) == 1160 && ink(&c, 0, r(0., 0., 612., 270.), Some([51, 102, 255])) == 612 * 270);
    assert!(ink(&c, 0, r(230., 600., 280., 680.), Some([0, 153, 0])) > 500, "the rest of the shape");
}

/// Written whole, and changed again after: what is to be saved is the file as it is, each time.
#[test]
fn changes_after_the_file_was_written_whole() {
    for whole in [Edit::Redact(vec![(0, vec![r(10., 700., 40., 740.)])]), Edit::SetPassword(Some("abc".into()))] {
        let locked = matches!(whole, Edit::SetPassword(_));
        let was = hello(false);
        let c = open(was.clone());
        let saved = |c: &Client, pass: Option<&str>| { let n = open_with(c.bytes().unwrap().parts().concat(), pass).unwrap(); (n.marks().unwrap().len(), n.text(0).unwrap().text) };
        c.edit(&whole, &[]).unwrap();
        let pass = locked.then_some("abc");
        let text = saved(&c, pass).1;
        c.edit(&Edit::Add { page: 0, shape: Shape::Note((100., 300.)), look: RED, text: "x".into() }, &[]).unwrap();
        assert_eq!(saved(&c, pass), (1, text.clone()));
        c.step(true).unwrap();
        assert_eq!(saved(&c, pass), (0, text));
        c.step(true).unwrap();
        assert_eq!(c.bytes().unwrap().parts().concat(), was);
    }
}

#[test]
fn an_attached_file_comes_out_again() {
    let c = open(hello(false));
    c.edit(&Edit::Add { page: 0, shape: Shape::File { at: (100., 300.), name: "账单 a.txt".into() }, look: RED, text: String::new() }, b"what is in it").unwrap();
    let m = &c.marks().unwrap()[0];
    assert_eq!(c.attached((m.page, m.index)).unwrap(), ("账单 a.txt".into(), b"what is in it".to_vec()));
    assert!(c.attached((0, 9)).is_err());
}

/// Three words in the middle of each of the first pages of real files, blacked out.
#[test]
#[ignore]
fn blacked_out_real() {
    let only = std::env::var("FDL_ONLY").unwrap_or_default();
    for f in std::fs::read_dir(std::env::var("FDL_PDF_REAL").unwrap()).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf") && p.to_string_lossy().contains(&only)) {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(c) = open_with(std::fs::read(&f).unwrap(), None) else { println!("{name}: closed"); continue };
        for p in [0, 1, 4] {
            let Ok(t) = c.text(p) else { continue };
            let g = t.glyphs.len();
            let area: Vec<Rect> = if g > 40 { t.rects(t.glyphs[g / 2].start as usize..t.glyphs[g / 2 + 12].start as usize) } else { vec![r(100., 100., 200., 160.)] };
            let before = c.render(&RenderRequest::page(p, 1.), None).unwrap();
            let next = c.render(&RenderRequest::page(p + 1, 1.), None).ok();
            let size = saved(&c).len();
            let at = std::time::Instant::now();
            let e = c.edit(&Edit::Redact(vec![(p, area.clone())]), &[]);
            let took = at.elapsed();
            match e {
                Ok(e) => {
                    let how = if e.pictured.is_empty() { "" } else { " AS A PICTURE" };
                    if c.render(&RenderRequest::page(p + 1, 1.), None).ok() != next { println!("{name} p{p}: THE NEXT PAGE CHANGED") }
                    let grown = (saved(&c).len() as i64 - size as i64) / 1024;
                    let after = c.render(&RenderRequest::page(p, 1.), None).unwrap();
                    if let Ok(d) = std::env::var("FDL_OUT") { for (n, b) in [("a", &before), ("b", &after)] { image::RgbaImage::from_raw(b.width, b.height, b.rgba.clone()).unwrap().save(format!("{d}/{name}-{p}{n}.png")).unwrap() } }
                    let other = (0..before.rgba.len() / 4).filter(|i| before.rgba[i * 4..i * 4 + 3].iter().zip(&after.rgba[i * 4..]).any(|(a, b)| a.abs_diff(*b) > 24)).filter(|i| { let (x, y) = ((*i as u32 % before.width) as f32, (*i as u32 / before.width) as f32); !area.iter().any(|r| x > r.x0 - 2. && x < r.x1 + 2. && y > r.y0 - 2. && y < r.y1 + 2.) }).count();
                    println!("{name} p{p}: {took:.1?}, {} boxes, {other} other pixels changed, {grown:+} KB{how}", area.len());
                    c.step(true).unwrap();
                }
                Err(e) => println!("{name} p{p}: {took:.1?} REFUSED {}", e.to_string().chars().take(700).collect::<String>()),
            }
        }
    }
}

/// Lifted off, and laid back on what was under it: the page as it was. Nothing in the file changes.
#[test]
fn a_thing_lifted_off_its_page() {
    let c = open(hello(false));
    add(&c, 0, Shape::Box(Outline::Rectangle, r(60., 60., 260., 160.)), Look { color: [0., 0., 1.], opacity: 1., width: 4., fill: Some([0.9, 0.9, 1.]) }, "");
    add(&c, 0, Shape::Box(Outline::Oval, r(100., 80., 220., 200.)), Look { color: [1., 0., 0.], opacity: 0.5, width: 6., fill: Some([1., 1., 0.]) }, "");
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(40, 20, |x, _| image::Rgb(if x < 20 { [255; 3] } else { [0, 160, 0] })).write_to(&mut png, image::ImageFormat::Png).unwrap();
    c.edit(&Edit::PutImage { page: 0, rect: r(150., 90., 350., 190.) }, png.get_ref()).unwrap();
    let (before, depth) = (saved(&c), c.marks().unwrap().len());
    let words = c.contents(0).unwrap().words[0].clone();
    let q = RenderRequest::page(0, 2.);
    let whole = c.render(&q, None).unwrap();
    for (e, clear) in [(Edit::Remove(vec![(0, 0)]), false), (Edit::Remove(vec![(0, 1)]), true), (Edit::Image { page: 0, at: 0, change: Alter::Delete }, false),
        (Edit::Reword { page: 0, at: 0, was: words.text.clone(), text: String::new(), set: Type::default(), to: None }, false)] {
        let (own, under) = c.lift(&e, &q).unwrap();
        assert_eq!(under, c.trial(&e, &[], &q).unwrap().0);
        assert_ne!(under.rgba, whole.rgba, "{e:?}");
        let off = own.rgba.chunks(4).zip(under.rgba.chunks(4)).zip(whole.rgba.chunks(4)).filter(|((o, u), w)| (0..3).any(|i| (o[i] as i32 + u[i] as i32 * (255 - o[3] as i32) / 255 - w[i] as i32).abs() > 3)).count();
        assert!(off < 20, "{off} pixels are other than they were: {e:?}");
        // it has an inside as clear as it was made, and nothing around it
        let share = own.rgba.chunks(4).filter(|p| p[3] > 0).count() as f32 / (own.rgba.len() / 4) as f32;
        assert!(share > 0.0005 && share < 0.3, "{share} {e:?}");
        assert_eq!(own.rgba.chunks(4).filter(|p| (120..136).contains(&p[3])).count() > 1000, clear, "{e:?}");
    }
    // the white half of the picture, where nothing is over it, is white and not clear
    let (own, _) = c.lift(&Edit::Image { page: 0, at: 0, change: Alter::Delete }, &q).unwrap();
    let i = ((175 * 2 * own.width + 480) * 4) as usize;
    assert_eq!(own.rgba[i..i + 4], [255; 4]);
    // where the words would be, set narrower
    let to = Rect { x1: words.rect.x0 + words.rect.width() / 2., ..words.rect };
    let e = Edit::Reword { page: 0, at: 0, was: words.text.clone(), text: words.text.clone(), set: Type::default(), to: Some(to) };
    let at = c.trial(&e, &[], &q).unwrap().1.unwrap();
    assert!(at.height() > words.rect.height() * 1.5 && at.width() < words.rect.width() * 0.7, "{at:?} {:?}", words.rect);
    assert_eq!((saved(&c), c.marks().unwrap().len()), (before, depth));
    assert!(c.step(true).unwrap().is_some());
}

/// A paragraph, a picture cropped and see-through, and annotations go to the same page, to one turned
/// the other way in another file, and look there as they did.
#[test]
fn things_are_copied_and_put_down() {
    use quiet_pdf::clip::Thing;
    let c = open(hello(false));
    let original = saved(&c);
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_fn(40, 20, |x, _| image::Rgba(if x < 20 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let line = "Words copied, 连同字体";
    c.edit(&Edit::Write { page: 0, rect: r(100., 300., 400., 330.), text: line.into(), set: Type { size: Some(14.), color: Some([0., 0.6, 0.]), ..Type::default() } }, &[]).unwrap();
    c.edit(&Edit::PutImage { page: 0, rect: r(100., 400., 180., 440.) }, png.get_ref()).unwrap();
    let last = |c: &Client| c.contents(0).unwrap().images.last().cloned().unwrap();
    let i = last(&c).at;
    c.edit(&Edit::Image { page: 0, at: i, change: Alter::Crop(r(100., 400., 150., 440.)) }, &[]).unwrap();
    c.edit(&Edit::Image { page: 0, at: i, change: Alter::Opacity(0.5) }, &[]).unwrap();
    add(&c, 0, Shape::Box(Outline::Rectangle, r(300., 400., 360., 440.)), Look { color: [0.; 3], width: 2., fill: Some([1., 1., 0.]), ..Look::default() }, "said");
    let words = |c: &Client| c.contents(0).unwrap().words.into_iter().enumerate().filter(|w| w.1.text == line).collect::<Vec<_>>();
    let (at, w) = words(&c)[0].clone();
    let m = c.marks().unwrap()[0].clone();
    let clip = c.copy(0, &[Thing::Words { at, was: line.into() }, Thing::Image(i), Thing::Mark(m.index)]).unwrap();
    // only what was asked for
    let alone = open(clip.clone());
    let had = alone.contents(0).unwrap();
    assert_eq!((had.words.len(), had.images.len(), alone.marks().unwrap().len()), (1, 1, 1), "{had:?}");

    let area = r(90., 290., 420., 450.);
    let look = |c: &dyn Reader, by: f32| { let b = c.render(&RenderRequest::page(0, 1.), None).unwrap(); let mut out = vec![]; for y in area.y0 as u32..area.y1 as u32 { let at = ((y + by as u32) * b.width + area.x0 as u32) as usize * 4; out.extend(b.rgba[at..at + 4 * area.width() as usize].to_vec()) } out };
    let same = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 40).count();
    let before = look(&c, 0.);
    c.edit(&Edit::Paste { page: 0, by: (0., 200.) }, &clip).unwrap();
    assert!(same(&before, &look(&c, 200.)) < 20, "{}", same(&before, &look(&c, 200.)));
    let all = words(&c);
    assert!(all.len() == 2 && all.iter().any(|x| near(&x.1.rect, &r(w.rect.x0, w.rect.y0 + 200., w.rect.x1, w.rect.y1 + 200.), 0.5)), "{all:?}");
    let im = last(&c);
    assert!(im.cropped && (im.opacity - 0.5).abs() < 0.01 && near(&im.rect, &r(100., 600., 150., 640.), 1.), "{im:?}");
    let marks = c.marks().unwrap();
    assert!(marks.len() == 2 && marks[1].text.as_deref() == Some("said") && near(&marks[1].rect, &r(m.rect.x0, m.rect.y0 + 200., m.rect.x1, m.rect.y1 + 200.), 0.5), "{marks:?}");

    // Two that say the same moved at once: each its own way, and one step back.
    let e = |k: usize, dx: f32| { let (at, w) = &all[k]; Edit::Reword { page: 0, at: *at, was: line.into(), text: line.into(), set: Type::default(), to: Some(r(w.rect.x0 + dx, w.rect.y0, w.rect.x1 + dx, w.rect.y1)) } };
    let undo = c.edit(&Edit::Together(vec![e(0, 30.), e(1, 60.), Edit::Move { at: (0, marks[1].index), by: (5., 0.) }]), &[]).unwrap().undo;
    let mut xs: Vec<f32> = words(&c).iter().map(|w| w.1.rect.x0 - all[0].1.rect.x0).collect();
    xs.sort_by(f32::total_cmp);
    assert!((xs[0] - 30.).abs() < 0.5 && (xs[1] - 60.).abs() < 0.5, "{xs:?}");
    assert_eq!(c.step(true).unwrap().unwrap().undo, undo - 1);
    assert_eq!(words(&c).iter().map(|w| w.1.rect).collect::<Vec<_>>(), all.iter().map(|w| w.1.rect).collect::<Vec<_>>());

    // Into another file, whose page is turned.
    let other = open(hello(true));
    other.edit(&Edit::Rotate { pages: vec![0], by: 90 }, &[]).unwrap();
    other.edit(&Edit::Paste { page: 0, by: (0., 0.) }, &clip).unwrap();
    let there = words(&other);
    assert!(there.len() == 1 && near(&there[0].1.rect, &w.rect, 0.5), "{there:?}");
    assert!(near(&last(&other).rect, &r(100., 400., 150., 440.), 1.));
    assert!(other.edit(&Edit::Paste { page: 0, by: (0., 0.) }, b"not a pdf").is_err());
    while c.step(true).unwrap().is_some() {}
    assert_eq!(saved(&c), original);
}

/// Moved or pasted onto other words, a paragraph stays one of its own.
#[test]
fn words_put_over_others_stay_themselves() {
    use quiet_pdf::clip::Thing;
    let c = open(hello(false));
    let texts = |c: &Client| { let mut t: Vec<String> = c.contents(0).unwrap().words.into_iter().map(|w| w.text).collect(); t.sort(); t };
    let was = texts(&c);
    let w = c.contents(0).unwrap().words[0].clone();
    let clip = c.copy(0, &[Thing::Words { at: 0, was: w.text.clone() }]).unwrap();
    // nearly on itself, exactly on itself, and right under itself
    for by in [(18., 18.), (0., 0.), (3., w.rect.height() * 1.1)] { c.edit(&Edit::Paste { page: 0, by }, &clip).unwrap() ; }
    let mut want = was.clone();
    want.extend([w.text.clone(), w.text.clone(), w.text.clone()]);
    want.sort();
    assert_eq!(texts(&open(saved(&c))), want);
    // one moved over the first, typed in there, and moved away
    let find = |c: &Client, x: f32, y: f32| c.contents(0).unwrap().words.iter().enumerate().filter(|p| p.1.text == w.text).min_by(|a, b| ((a.1.rect.x0 - x).abs() + (a.1.rect.y0 - y).abs()).total_cmp(&((b.1.rect.x0 - x).abs() + (b.1.rect.y0 - y).abs()))).map(|p| (p.0, p.1.rect)).unwrap();
    let (at, r0) = find(&c, w.rect.x0 + 18., w.rect.y0 + 18.);
    let to = r(w.rect.x0 + 4., w.rect.y0 + 5., w.rect.x0 + 4. + r0.width(), w.rect.y0 + 5. + r0.height());
    c.edit(&Edit::Reword { page: 0, at, was: w.text.clone(), text: w.text.clone(), set: Type::default(), to: Some(to) }, &[]).unwrap();
    assert_eq!(texts(&c), want);
    let (at, _) = find(&c, to.x0, to.y0);
    c.edit(&Edit::Reword { page: 0, at, was: w.text.clone(), text: format!("{} more", w.text), set: Type::default(), to: None }, &[]).unwrap();
    assert_eq!(texts(&c).iter().filter(|t| **t == format!("{} more", w.text)).count(), 1, "{:?}", texts(&c));
}

/// Moved half off the page, it is the same paragraph, and comes back whole.
#[test]
fn words_half_off_the_page() {
    let c = open(hello(false));
    let w = c.contents(0).unwrap().words[0].clone();
    let mut at = r(560., 300., 560. + w.rect.width(), 300. + w.rect.height());
    for _ in 0..2 {
        let i = c.contents(0).unwrap().words.iter().position(|p| p.text == w.text).unwrap();
        c.edit(&Edit::Reword { page: 0, at: i, was: w.text.clone(), text: w.text.clone(), set: Type::default(), to: Some(at) }, &[]).unwrap();
        let now = c.contents(0).unwrap().words.into_iter().find(|p| p.text == w.text).expect("still all of it");
        assert!((now.rect.x0 - at.x0).abs() < 0.5 && (now.rect.width() - w.rect.width()).abs() < 0.5, "{:?}", now.rect);
        at = w.rect;
    }
}

/// What is over what: a picture put on words, then words put on the picture.
#[test]
fn what_is_painted_later() {
    let c = open(hello(false));
    let w = c.contents(0).unwrap().words[0].clone();
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    c.edit(&Edit::PutImage { page: 0, rect: w.rect }, png.get_ref()).unwrap();
    c.edit(&Edit::Write { page: 0, rect: w.rect, text: "On top".into(), set: Type::default() }, &[]).unwrap();
    let now = c.contents(0).unwrap();
    let z = |t: &str| now.words.iter().find(|p| p.text == t).unwrap().z;
    let picture = now.images.last().unwrap().z;
    assert!(z(&w.text) < picture && picture < z("On top"));
}
