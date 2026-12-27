//! The reader in a window of GPUI's test platform: a file opened, read, searched, left and changed.

use super::{Editor, Failure, Moving, PdfView, Shows, State, outline, pixels};
use super::layout::Zoom;
use gpui::{AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, PlatformInput, Point, TestAppContext, VisualTestContext, point, px, size};
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::fmt::Write as _;

/// A PDF of `pages` (their lines of text), an outline entry and a link from the first page to the last.
fn book(pages: &[Vec<String>]) -> Vec<u8> {
    let n = pages.len();
    // 1 catalog, 2 pages, 3 font, 4 outlines, 5.. its entries, then a page and its content each
    let first = 5 + n;
    let mut objs: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>".into(),
        format!("<< /Type /Pages /Count {n} /Kids [{}] >>", (0..n).map(|i| format!("{} 0 R", first + 2 * i)).collect::<Vec<_>>().join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        format!("<< /Type /Outlines /First 5 0 R /Last {} 0 R /Count {n} >>", 4 + n),
    ];
    for i in 0..n {
        let next = if i + 1 < n { format!("/Next {} 0 R", 6 + i) } else { String::new() };
        let prev = if i > 0 { format!("/Prev {} 0 R", 4 + i) } else { String::new() };
        objs.push(format!("<< /Title (Chapter {}) /Parent 4 0 R {prev} {next} /Dest [{} 0 R /XYZ 0 800 0] >>", i + 1, first + 2 * i));
    }
    for (i, lines) in pages.iter().enumerate() {
        let mut c = String::from("BT /F1 20 Tf 72 760 Td 24 TL ");
        for l in lines { let _ = write!(c, "({l}) Tj T* "); }
        c.push_str("ET");
        let link = if i == 0 { format!("/Annots [<< /Type /Annot /Subtype /Link /Rect [72 100 300 140] /Dest [{} 0 R /XYZ 0 842 0] >>]", first + 2 * (n - 1)) } else { String::new() };
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R {link} >>", first + 2 * i + 1));
        objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
    }
    let mut out = String::from("%PDF-1.7\n");
    let mut at = vec![];
    for (i, o) in objs.iter().enumerate() { at.push(out.len()); let _ = write!(out, "{} 0 obj\n{o}\nendobj\n", i + 1); }
    let x = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for a in at { let _ = writeln!(out, "{a:010} 00000 n "); }
    let _ = write!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1);
    out.into_bytes()
}

fn pages(n: usize) -> Vec<Vec<String>> { (1..=n).map(|i| vec![format!("Page {i} begins here"), if i % 3 == 0 { "a needle in it".into() } else { "nothing much".into() }]).collect() }

struct Dir(PathBuf);
impl Dir {
    fn with(data: &[u8]) -> (Dir, PathBuf) {
        let d = std::env::temp_dir().join(format!("quiet-pdf-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("a.pdf");
        std::fs::write(&p, data).unwrap();
        (Dir(d), p)
    }
}
impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..6 {
        cx.run_until_parked();
        cx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
        cx.executor().advance_clock(Duration::from_millis(200));
    }
    cx.run_until_parked();
}

fn open(cx: &mut TestAppContext, p: &Path, wide: f32) -> (Entity<Editor>, Entity<PdfView>, VisualTestContext) {
    let p = p.to_path_buf();
    let (editor, mut cx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| {
        let mut e = Editor::new(crate::model::Document::default(), 0, None, window, cx);
        e.pdf_file = Some(p);
        e.cat_pinned = true;
        e
    }));
    cx.simulate_resize(size(px(wide), px(800.)));
    draw(&mut cx);
    let v = cx.update(|_, cx| editor.read(cx).pdf.clone()).expect("the reader");
    (editor, v, cx)
}

/// The window's point for one of page `n`'s, in its points.
fn spot(v: &Entity<PdfView>, cx: &mut VisualTestContext, n: usize, x: f32, y: f32) -> Point<Pixels> {
    cx.update(|_, cx| { let v = v.read(cx); let (s, (vx, vy, ..)) = (v.sheets.all[n], v.window_on()); v.area.get().origin + point(px(s.x + x * s.k - vx), px(s.y + y * s.k - vy)) })
}

#[gpui::test]
fn a_file_opens_scrolls_and_keeps_its_place(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(12)));
    let (editor, v, mut cx) = open(cx, &p, 1200.);
    cx.update(|_, cx| {
        let v = v.read(cx);
        assert!(matches!(v.state, State::Open));
        assert_eq!((v.sheets.all.len(), v.shown.clone(), v.sheets.zoom), (12, 0..1, 1.));
        assert!(v.cache.sharp.keys().any(|k| k.page == 0), "the page in sight is drawn sharp");
        assert_eq!(v.outline_shows(v.whole.get().0), Shows::Docked);
        assert_eq!(f32::from(v.area.get().size.width), 1200. - outline::WIDTH);
        assert_eq!(editor.read(cx).scroll_top(), None);
    });
    // a link to the last page, and the way back
    v.update(&mut cx, |v, cx| v.scroll_by(400., cx));
    draw(&mut cx);
    let at = spot(&v, &mut cx, 0, 100., 842. - 120.);
    cx.simulate_mouse_move(at, None, Modifiers::default());
    cx.simulate_click(at, Modifiers::default());
    draw(&mut cx);
    cx.update(|_, cx| { let v = v.read(cx); assert_eq!(v.shown.end, 12); assert_eq!(v.back.map(|b| b.0), Some(0)); });
    // the place is the editor's to remember, and the same words stay up as the pane narrows
    let was = cx.update(|_, cx| editor.read(cx).scroll_top()).expect("a place");
    cx.simulate_resize(size(px(500.), px(800.)));
    draw(&mut cx);
    cx.update(|_, cx| {
        let e = editor.read(cx);
        assert!(e.scroll_top().is_some_and(|n| n.0.abs_diff(was.0) <= 1), "{was:?} {:?}", e.scroll_top());
        let v = v.read(cx);
        assert_eq!(v.outline_shows(v.whole.get().0), Shows::Button);
        assert!(v.sheets.zoom < 1. && v.sheets.width <= 500.);
    });
    v.update(&mut cx, |v, cx| v.go_back(cx));
    draw(&mut cx);
    cx.update(|_, cx| assert_eq!(editor.read(cx).scroll_top().map(|p| p.0), Some(0)));
}

#[gpui::test]
fn text_is_selected_and_copied(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(3)));
    let (_, v, mut cx) = open(cx, &p, 900.);
    let (a, b) = (spot(&v, &mut cx, 0, 70., 75.), spot(&v, &mut cx, 0, 560., 100.));
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::default());
    draw(&mut cx);
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::default());
    draw(&mut cx);
    v.update(&mut cx, |v, cx| { assert!(v.drag.is_none()); v.copy(cx) });
    cx.run_until_parked();
    let copied = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied(&mut cx).as_deref(), Some("Page 1 begins here\nnothing much"));
    // pressed, dragged and let go within one frame
    v.update(&mut cx, |v, cx| { v.sel = None; cx.notify() });
    draw(&mut cx);
    cx.update(|window, cx| {
        let left = MouseButton::Left;
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: left, position: a, click_count: 1, ..Default::default() }), cx);
        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: b, pressed_button: Some(left), ..Default::default() }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: left, position: b, click_count: 1, ..Default::default() }), cx);
    });
    draw(&mut cx);
    v.update(&mut cx, |v, cx| { assert!(v.drag.is_none()); v.copy(cx) });
    assert_eq!(copied(&mut cx).as_deref(), Some("Page 1 begins here\nnothing much"));
    // all of it, pages not read yet too
    v.update(&mut cx, |v, cx| { v.select_all(cx); v.copy(cx) });
    cx.run_until_parked();
    assert_eq!(copied(&mut cx).map(|s| s.lines().count()), Some(6));
}

#[gpui::test]
fn find_goes_from_hit_to_hit(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(40)));
    let (editor, v, mut cx) = open(cx, &p, 900.);
    editor.update_in(&mut cx, |e, window, cx| e.open_find(false, window, cx));
    let field = cx.update(|_, cx| v.read(cx).find.as_ref().map(|f| f.field.clone())).expect("the bar");
    cx.simulate_input("NEEDLE");
    draw(&mut cx); draw(&mut cx);
    let now = |cx: &mut VisualTestContext| cx.update(|_, cx| { let v = v.read(cx); let f = v.find.as_ref().unwrap(); (f.current.map(|c| c.0), f.hits.values().map(Vec::len).sum::<usize>(), v.shown.clone()) });
    let (at, n, shown) = now(&mut cx);
    assert_eq!((at, n), (Some(2), 13));
    assert!(shown.contains(&2), "{shown:?}");
    v.update(&mut cx, |v, cx| v.step_find(false, cx));
    draw(&mut cx);
    let (at, _, shown) = now(&mut cx);
    assert!(at == Some(38) && shown.contains(&38), "{at:?} {shown:?}");
    // Esc leaves the hit selected
    v.update_in(&mut cx, |v, window, cx| v.close_find(window, cx));
    assert_eq!(cx.update(|_, cx| v.read(cx).short_selection()).as_deref(), Some("needle"));
    drop(field);
}

#[gpui::test]
fn sizes_keep_what_is_under_the_pointer(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(20)));
    let (_, v, mut cx) = open(cx, &p, 900.);
    v.update(&mut cx, |v, cx| v.go(9, None, false, cx));
    draw(&mut cx);
    let at = spot(&v, &mut cx, 9, 300., 200.);
    let was = cx.update(|_, cx| v.read(cx).sheets.zoom);
    // after a key, the pointer not moved since
    cx.simulate_keystrokes("escape");
    cx.simulate_event(PinchEvent { position: at, delta: 0.5, ..Default::default() });
    assert!(cx.update(|_, cx| matches!(v.read(cx).zoom, Zoom::At(z) if (z - was * 1.5).abs() < 0.01)), "{was}");
    draw(&mut cx);
    let now = spot(&v, &mut cx, 9, 300., 200.);
    assert!((now.y - at.y).abs() < px(1.5) && (now.x - at.x).abs() < px(1.5), "{at:?} {now:?}");
    cx.update(|_, cx| {
        let v = v.read(cx);
        assert_eq!(v.moving, Moving::Still);
        let w = pixels(v.sheets.all[9].w, v.sheets.all[9].h, v.sf).0;
        assert!(v.cache.sharp.keys().filter(|k| k.page == 9).all(|k| k.w == w), "the pictures of the size before went");
    });
}

#[gpui::test]
fn a_password_is_asked_for(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(include_bytes!("../../../crates/pdf/tests/fixtures/encrypted-user.pdf"));
    let (_, v, mut cx) = open(cx, &p, 900.);
    assert!(cx.update(|_, cx| matches!(v.read(cx).state, State::Locked { wrong: false, .. })));
    v.update(&mut cx, |v, cx| { v.password.update(cx, |f, cx| f.set_text("nope", cx)); v.try_password(cx) });
    draw(&mut cx);
    assert!(cx.update(|_, cx| matches!(v.read(cx).state, State::Locked { wrong: true, busy: false })));
    v.update(&mut cx, |v, cx| { v.password.update(cx, |f, cx| f.set_text("quiet", cx)); v.try_password(cx) });
    draw(&mut cx);
    assert!(cx.update(|_, cx| matches!(v.read(cx).state, State::Open) && v.read(cx).password.read(cx).text.is_empty()));
}

#[gpui::test]
fn broken_changed_and_gone(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(b"not a pdf at all");
    let (_, v, mut cx) = open(cx, &p, 900.);
    assert!(cx.update(|_, cx| matches!(v.read(cx).state, State::Failed(Failure::Broken))));
    // mended while it is open
    std::fs::write(&p, book(&pages(5))).unwrap();
    v.update(&mut cx, |v, cx| v.file_changed(cx));
    draw(&mut cx);
    assert_eq!(cx.update(|_, cx| v.read(cx).sheets.all.len()), 5);
    // longer now: read again
    std::fs::write(&p, book(&pages(8))).unwrap();
    v.update(&mut cx, |v, cx| v.file_changed(cx));
    draw(&mut cx);
    assert_eq!(cx.update(|_, cx| v.read(cx).sheets.all.len()), 8);
    // gone: what was read stays up
    std::fs::remove_file(&p).unwrap();
    v.update(&mut cx, |v, cx| v.file_changed(cx));
    draw(&mut cx);
    assert!(cx.update(|_, cx| matches!(v.read(cx).state, State::Open)));
}
