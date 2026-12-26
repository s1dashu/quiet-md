//! The reader in a window of GPUI's test platform: a file opened, read, searched, left and changed.

use super::{Editor, Failure, Moving, PdfView, Shows, State, outline, pixels};
use super::layout::Zoom;
use gpui::{AppContext as _, Entity, Focusable as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, PlatformInput, Point, TestAppContext, VisualTestContext, point, px, size};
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
    cx.update(|cx| { super::k::bind_keys(cx); crate::input::bind_keys(cx) });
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

// ---- changing one

use super::edit::{At, Tool};
use quiet_pdf::edit::{Mark, Markup, Outline};

fn drag(cx: &mut VisualTestContext, pts: &[Point<Pixels>]) {
    cx.simulate_mouse_move(pts[0], None, Modifiers::default());
    cx.simulate_mouse_down(pts[0], MouseButton::Left, Modifiers::default());
    for p in &pts[1..] { cx.simulate_mouse_move(*p, MouseButton::Left, Modifiers::default()); }
    cx.simulate_mouse_up(*pts.last().unwrap(), MouseButton::Left, Modifiers::default());
}
fn take(v: &Entity<PdfView>, cx: &mut VisualTestContext, t: Tool) { v.update(cx, |v, cx| v.take_tool(Some(t), cx)); draw(cx) }
/// The annotations the file on the disk has, but for the book's own link.
fn on_disk(p: &Path) -> Vec<Mark> {
    use quiet_pdf::Reader as _;
    quiet_pdf::worker::Local::open(std::fs::read(p).unwrap(), None, quiet_pdf::Options::default()).unwrap().marks().unwrap().into_iter().filter(|m| m.kind != "Link" && m.kind != "Popup").collect()
}
fn picked(v: &Entity<PdfView>, cx: &mut VisualTestContext) -> Option<At> { cx.update(|_, cx| v.read(cx).edit.picked) }

#[gpui::test]
fn words_are_marked_and_unmarked(cx: &mut TestAppContext) {
    let was = book(&pages(4));
    let (_d, p) = Dir::with(&was);
    let (_e, v, mut cx) = open(cx, &p, 1200.);
    // the tool, then the words
    take(&v, &mut cx, Tool::Mark(Markup::Highlight));
    let (a, b) = (spot(&v, &mut cx, 0, 73., 77.), spot(&v, &mut cx, 0, 200., 77.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let m = on_disk(&p);
    assert_eq!((m.len(), m[0].kind.as_str(), m[0].page), (1, "Highlight", 0));
    assert!(m[0].rect.x0 < 75. && m[0].rect.x1 > 180. && m[0].rect.x1 < 215., "{:?}", m[0].rect);
    cx.update(|_, cx| {
        let v = v.read(cx);
        assert!(v.edit.ghosts.is_empty(), "the page has it");
        assert_eq!(v.edit.tool, Some(Tool::Mark(Markup::Highlight)), "the highlighter stays in hand");
        assert!(v.cache.sharp.iter().filter(|(k, _)| k.page == 0).any(|(_, p)| p.rev == 1));
    });
    // the words first, then the bar's button
    v.update(&mut cx, |v, cx| v.take_tool(None, cx));
    let (a, b) = (spot(&v, &mut cx, 0, 73., 101.), spot(&v, &mut cx, 0, 150., 101.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    v.update(&mut cx, |v, cx| v.mark_selection(Markup::Underline, None, cx));
    draw(&mut cx);
    assert_eq!(on_disk(&p).iter().map(|m| m.kind.as_str()).collect::<Vec<_>>(), ["Highlight", "Underline"]);
    // a click on what is marked picks it; the words under it can still be selected; ⌫ takes it away
    let on = spot(&v, &mut cx, 0, 100., 77.);
    cx.simulate_click(on, Modifiers::default());
    draw(&mut cx);
    assert!(picked(&v, &mut cx).is_some());
    cx.simulate_keystrokes("backspace");
    draw(&mut cx);
    assert_eq!(on_disk(&p).len(), 1);
    // all of it undone: the very bytes it was
    for _ in 0..3 { cx.dispatch_action(super::k::Undo); draw(&mut cx); }
    assert!(std::fs::read(&p).unwrap() == was);
    cx.update(|_, cx| assert_eq!((v.read(cx).edit.undo, v.read(cx).edit.redo), (0, 3)));
    cx.dispatch_action(super::k::Redo);
    draw(&mut cx);
    assert_eq!(on_disk(&p).len(), 1);
}

#[gpui::test]
fn drawn_moved_and_rubbed_out(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(4)));
    let (_e, v, mut cx) = open(cx, &p, 1200.);
    // two strokes in a row are one drawing
    take(&v, &mut cx, Tool::Pen);
    for y in [300., 330.] {
        let s: Vec<_> = (0..8).map(|i| spot(&v, &mut cx, 0, 100. + 10. * i as f32, y + (i % 2) as f32 * 6.)).collect();
        drag(&mut cx, &s);
    }
    // the pen up for a while, then the file
    draw(&mut cx);
    draw(&mut cx);
    let m = on_disk(&p);
    assert_eq!((m.len(), m[0].kind.as_str()), (1, "Ink"));
    // a rectangle goes back to the pointer, picked; its line moves it, its inside does not
    take(&v, &mut cx, Tool::Box(Outline::Rectangle));
    let (a, b) = (spot(&v, &mut cx, 0, 300., 300.), spot(&v, &mut cx, 0, 400., 380.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let at = picked(&v, &mut cx).expect("what was drawn is picked");
    cx.update(|_, cx| assert_eq!(v.read(cx).edit.tool, None));
    let rect = |cx: &mut VisualTestContext| cx.update(|_, cx| v.read(cx).mark(at).unwrap().rect);
    let r = rect(&mut cx);
    let (a, b) = (spot(&v, &mut cx, 0, 330., 300.), spot(&v, &mut cx, 0, 350., 340.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let moved = rect(&mut cx);
    assert!((moved.x0 - r.x0 - 20.).abs() < 0.6 && (moved.y0 - r.y0 - 40.).abs() < 0.6, "{r:?} {moved:?}");
    // by its corner
    let (a, b) = (spot(&v, &mut cx, 0, moved.x1, moved.y1), spot(&v, &mut cx, 0, moved.x1 + 50., moved.y1 + 30.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let sized = rect(&mut cx);
    assert!((sized.x1 - moved.x1 - 50.).abs() < 1. && (sized.x0 - moved.x0).abs() < 1., "{moved:?} {sized:?}");
    cx.simulate_keystrokes("right");
    draw(&mut cx);
    assert!((rect(&mut cx).x0 - sized.x0 - 1.).abs() < 0.1);
    cx.simulate_keystrokes("escape");
    assert_eq!(picked(&v, &mut cx), None);
    // rubbed through the middle, the drawing is what is left; undone, whole
    take(&v, &mut cx, Tool::Eraser);
    let s = [spot(&v, &mut cx, 0, 135., 290.), spot(&v, &mut cx, 0, 135., 345.)];
    drag(&mut cx, &s);
    draw(&mut cx);
    let left = |p: &Path| on_disk(p).iter().find(|m| m.kind == "Ink").map(|m| m.rect);
    assert!(left(&p).is_some());
    cx.update(|_, cx| assert_eq!(v.read(cx).edit.undo, 6));
}

#[gpui::test]
fn words_and_notes_are_written(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(4)));
    let (_e, v, mut cx) = open(cx, &p, 1200.);
    take(&v, &mut cx, Tool::Text);
    let at = spot(&v, &mut cx, 0, 100., 400.);
    cx.simulate_click(at, Modifiers::default());
    draw(&mut cx);
    cx.update(|window, cx| { let w = v.read(cx).edit.words.as_ref().expect("typing"); assert!(gpui::Focusable::focus_handle(w.field.read(cx), cx).is_focused(window)) });
    cx.simulate_input("批准 OK");
    cx.update(|_, cx| assert_eq!(v.read(cx).edit.words.as_ref().map(|w| w.field.read(cx).text.clone()).as_deref(), Some("批准 OK")));
    cx.simulate_keystrokes("escape");
    draw(&mut cx);
    let m = on_disk(&p);
    assert_eq!((m.len(), m[0].kind.as_str(), m[0].text.as_deref()), (1, "FreeText", Some("批准 OK")));
    // twice clicked, it is typed on
    let (x, y) = (m[0].rect.x0 + 10., (m[0].rect.y0 + m[0].rect.y1) / 2.);
    let at = spot(&v, &mut cx, 0, x, y);
    cx.simulate_click(at, Modifiers::default());
    cx.simulate_event(MouseDownEvent { position: at, modifiers: Modifiers::default(), button: MouseButton::Left, click_count: 2, first_mouse: false });
    cx.simulate_event(MouseUpEvent { position: at, modifiers: Modifiers::default(), button: MouseButton::Left, click_count: 2 });
    draw(&mut cx);
    cx.update(|_, cx| assert!(v.read(cx).edit.words.is_some()));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("again");
    cx.update(|_, cx| assert_eq!(v.read(cx).edit.words.as_ref().map(|w| w.field.read(cx).text.clone()).as_deref(), Some("again")));
    // a click elsewhere ends it
    let off = spot(&v, &mut cx, 0, 400., 250.);
    cx.simulate_click(off, Modifiers::default());
    draw(&mut cx);
    cx.update(|_, cx| { let v = v.read(cx); assert!(v.edit.words.is_none()); assert_eq!((v.edit.undo, v.unsaved(), v.edit.marks.as_ref().unwrap().iter().find(|m| m.kind == "FreeText").and_then(|m| m.text.as_deref())), (2, false, Some("again"))) });
    assert_eq!(on_disk(&p)[0].text.as_deref(), Some("again"));
    // a note is nothing until it has words
    take(&v, &mut cx, Tool::Note);
    cx.simulate_click(off, Modifiers::default());
    draw(&mut cx);
    cx.simulate_keystrokes("escape");
    draw(&mut cx);
    assert_eq!(on_disk(&p).len(), 1);
    take(&v, &mut cx, Tool::Note);
    cx.simulate_click(off, Modifiers::default());
    draw(&mut cx);
    cx.simulate_input("look here");
    cx.simulate_keystrokes("enter");
    draw(&mut cx);
    let m = on_disk(&p);
    assert_eq!((m.len(), m[1].kind.as_str(), m[1].text.as_deref()), (2, "Text", Some("look here")));
    // and is answered
    let on = spot(&v, &mut cx, 0, m[1].rect.x0 + 8., m[1].rect.y0 + 8.);
    cx.simulate_click(on, Modifiers::default());
    draw(&mut cx);
    // beside the pages it is shown first, and typed in once its box is clicked
    cx.update(|window, cx| { let f = v.read(cx).edit.card.as_ref().unwrap().field.clone(); assert!(!f.read(cx).is_focused(window) && v.read(cx).notes_shown()); window.focus(&f.focus_handle(cx), cx) });
    draw(&mut cx);
    cx.simulate_input("yes");
    cx.simulate_keystrokes("enter");
    draw(&mut cx);
    let m = on_disk(&p);
    assert_eq!(m.iter().find(|m| m.reply_to.is_some()).and_then(|m| m.text.as_deref()), Some("yes"));
}

#[gpui::test]
fn another_programs_changes_are_not_written_over(cx: &mut TestAppContext) {
    let (d, p) = Dir::with(&book(&pages(3)));
    let (_e, v, mut cx) = open(cx, &p, 1200.);
    let other = book(&pages(7));
    std::fs::write(&p, &other).unwrap();
    take(&v, &mut cx, Tool::Box(Outline::Oval));
    let (a, b) = (spot(&v, &mut cx, 0, 300., 300.), spot(&v, &mut cx, 0, 400., 380.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    assert!(std::fs::read(&p).unwrap() == other);
    let beside: Vec<_> = std::fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().path()).filter(|f| *f != p).collect();
    assert_eq!(beside.len(), 1);
    assert_eq!(on_disk(&beside[0]).len(), 1);
    cx.update(|_, cx| assert_eq!(v.read(cx).sheets.all.len(), 7));
}

#[gpui::test]
fn left_at_once_it_is_still_saved(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(3)));
    let (_e, v, mut cx) = open(cx, &p, 1200.);
    take(&v, &mut cx, Tool::Pen);
    let s: Vec<_> = (0..5).map(|i| spot(&v, &mut cx, 0, 100. + 10. * i as f32, 300.)).collect();
    drag(&mut cx, &s);
    // the app quitting, the stroke not lifted yet
    cx.update(|_, cx| super::flush_all(cx));
    assert_eq!(on_disk(&p).len(), 1);
}

#[gpui::test]
fn pages_are_arranged_in_the_panel(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(6)));
    let (_, v, mut cx) = open(cx, &p, 1200.);
    v.update(&mut cx, |v, cx| { v.side.tab = Some(super::side::Tab::Pages); cx.notify() });
    draw(&mut cx);
    // the middle of page `n`'s cell
    let cell = |cx: &mut VisualTestContext, n: usize, dx: f32| cx.update(|_, cx| v.read(cx).cell_middle(n) + point(px(dx), px(0.)));
    let words = |cx: &mut VisualTestContext| cx.update(|_, cx| { let v = v.read(cx); let d = v.doc.clone().unwrap(); (0..d.pages().len()).map(|n| d.text(n).unwrap().text.chars().find(|c| c.is_ascii_digit()).unwrap_or('-')).collect::<String>() });
    assert_eq!(words(&mut cx), "123456");
    cx.update(|_, cx| assert!(v.read(cx).cache.thumbs.len() >= 6, "each has its picture"));
    // pages 2 and 3, by their cells, dragged after page 5
    let (a, b) = (cell(&mut cx, 1, 0.), cell(&mut cx, 2, 0.));
    cx.simulate_click(a, Modifiers::default());
    cx.simulate_click(b, Modifiers::shift());
    draw(&mut cx);
    cx.update(|_, cx| assert_eq!(v.read(cx).side.picked, [1, 2].into()));
    let to = cell(&mut cx, 4, 30.);
    cx.simulate_mouse_down(b, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(b + point(px(10.), px(10.)), MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    draw(&mut cx);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    draw(&mut cx);
    assert_eq!(words(&mut cx), "145236");
    cx.update(|_, cx| { let v = v.read(cx); assert_eq!(v.side.picked, [3, 4].into(), "they stay picked where they went") });
    // turned, taken out, and all of it back
    v.update(&mut cx, |v, cx| v.turn_pages(90, cx));
    draw(&mut cx);
    cx.update(|_, cx| assert_eq!(v.read(cx).doc.as_ref().unwrap().pages().iter().map(|p| p.rotation).collect::<Vec<_>>(), vec![0, 0, 0, 90, 90, 0]));
    v.update(&mut cx, |v, cx| assert!(v.side_key("delete", cx)));
    draw(&mut cx);
    assert_eq!(words(&mut cx), "1456");
    for _ in 0..3 { v.update(&mut cx, |v, cx| v.step_edit(true, cx)); draw(&mut cx); }
    assert_eq!(words(&mut cx), "123456");
}

#[gpui::test]
fn page_numbers_and_a_bookmark(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(3)));
    let (_, v, mut cx) = open(cx, &p, 1200.);
    cx.update(|window, cx| v.update(cx, |v, cx| v.open_dialog(super::dialogs::Kind::Header, window, cx)));
    draw(&mut cx);
    cx.update(|window, cx| v.update(cx, |v, cx| { assert!(v.asking.is_some()); v.fill_dialog(&[(1, "Report"), (8, "2-3")], cx); v.answer(window, cx) }));
    draw(&mut cx);
    cx.update(|_, cx| {
        let v = v.read(cx);
        assert!(v.asking.is_none());
        let t = |n: usize| v.doc.as_ref().unwrap().text(n).unwrap().text;
        assert!(!t(0).contains("Report") && t(1).contains("Report") && t(2).contains("Report"));
    });
    cx.update(|window, cx| v.update(cx, |v, cx| v.add_bookmark(window, cx)));
    draw(&mut cx);
    cx.update(|_, cx| { let t = v.read(cx).outline.top_level(); assert!(t.iter().any(|t| t == &(0, "Page 1 begins here".to_string())), "{t:?}") });
}

#[gpui::test]
fn a_form_is_made_and_filled(cx: &mut TestAppContext) {
    use super::forms::New;
    let (_d, p) = Dir::with(&book(&pages(3)));
    let (_, v, mut cx) = open(cx, &p, 1200.);
    let fields = |p: &Path| { use quiet_pdf::Reader as _; quiet_pdf::worker::Local::open(std::fs::read(p).unwrap(), None, quiet_pdf::Options::default()).unwrap().fields().unwrap() };
    v.update(&mut cx, |v, cx| v.make_form(true, cx));
    for (i, (name, k)) in [("Price", New::Text), ("Count", New::Text), ("Total", New::Text), ("Agree", New::Check)].into_iter().enumerate() {
        v.update(&mut cx, |v, cx| { v.forms.tool = Some(k); cx.notify() });
        let y = 300. + 40. * i as f32;
        let (a, b) = (spot(&v, &mut cx, 0, 100., y), spot(&v, &mut cx, 0, if k == New::Check { 120. } else { 260. }, y + 20.));
        drag(&mut cx, &[a, b]);
        draw(&mut cx);
        cx.update(|window, cx| v.update(cx, |v, cx| { assert!(v.forms.picked.is_some(), "{name}"); if i == 2 { v.answer_field(&[(0, name), (5, "Price, Count")], 1, 2, window, cx) } else { v.answer_field(&[(0, name)], 0, 0, window, cx) } }));
        draw(&mut cx);
    }
    assert_eq!(fields(&p).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Price", "Count", "Total", "Agree"]);
    // moved by the pointer
    v.update(&mut cx, |v, cx| { v.forms.tool = None; cx.notify() });
    let (a, b) = (spot(&v, &mut cx, 0, 110., 430.), spot(&v, &mut cx, 0, 150., 430.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let f = fields(&p);
    assert!((f[3].boxes[0].1.x0 - 140.).abs() < 1.5, "{:?}", f[3].boxes);
    // filled: a click, typing, Tab, typing; the total is worked out
    v.update(&mut cx, |v, cx| v.make_form(false, cx));
    draw(&mut cx);
    let at = spot(&v, &mut cx, 0, 150., 310.);
    cx.simulate_click(at, Modifiers::default());
    draw(&mut cx);
    cx.simulate_input("12.5");
    cx.simulate_keystrokes("tab");
    draw(&mut cx);
    cx.simulate_input("4");
    cx.simulate_keystrokes("enter");
    draw(&mut cx);
    let f = fields(&p);
    assert_eq!((f[0].value.concat(), f[1].value.concat(), f[2].value.concat().parse::<f32>().ok()), ("12.5".into(), "4".into(), Some(50.)));
    // the box, clicked; then by the keys
    let at = spot(&v, &mut cx, 0, 150., 430.);
    cx.simulate_click(at, Modifiers::default());
    draw(&mut cx);
    assert!(fields(&p)[3].boxes[0].2);
    cx.simulate_keystrokes("space");
    draw(&mut cx);
    assert!(!fields(&p)[3].boxes[0].2);
    cx.update(|_, cx| assert!(v.read(cx).edit.ghosts.is_empty()));
}

#[gpui::test]
fn the_page_s_own_words_and_pictures_are_changed(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(3)));
    let (_, v, mut cx) = open(cx, &p, 1200.);
    let held = |p: &Path| { use quiet_pdf::Reader as _; quiet_pdf::worker::Local::open(std::fs::read(p).unwrap(), None, quiet_pdf::Options::default()).unwrap().contents(0).unwrap() };
    let texts = |p: &Path| held(p).words.into_iter().map(|w| w.text).collect::<Vec<_>>();
    v.update(&mut cx, |v, cx| v.edit_content(true, cx));
    draw(&mut cx);
    let r = held(&p).words[0].rect;
    let at = |r: quiet_pdf::Rect| ((r.x0 + r.x1) / 2., (r.y0 + r.y1) / 2.);
    let press = |cx: &mut VisualTestContext, q: (f32, f32), n: usize| { let q = spot(&v, cx, 0, q.0, q.1); cx.simulate_event(MouseDownEvent { position: q, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: n, first_mouse: false }); cx.simulate_event(MouseUpEvent { position: q, button: MouseButton::Left, modifiers: Modifiers::default(), click_count: n }); draw(cx) };
    // a click types in it
    press(&mut cx, at(r), 1);
    draw(&mut cx);
    cx.update(|_, cx| assert!(v.read(cx).content.typing.is_some()));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("Quite other words");
    cx.simulate_keystrokes("escape");
    draw(&mut cx);
    assert!(texts(&p).iter().any(|t| t.starts_with("Quite other words")), "{:?}", texts(&p));
    // still picked: larger, then moved by the keys, then by the pointer
    cx.update(|_, cx| { let v = v.read(cx); assert!(v.edit.ghosts.is_empty() && v.paragraph().is_some_and(|p| p.2.text.starts_with("Quite")), "{:?}", v.content.picked) });
    v.update(&mut cx, |v, cx| v.dress(quiet_pdf::edit::Type { size: Some(30.), ..Default::default() }, cx));
    draw(&mut cx);
    let find = |p: &Path| held(p).words.into_iter().find(|w| w.text.starts_with("Quite")).unwrap();
    assert!((find(&p).size - 30.).abs() < 0.5);
    let x = find(&p).rect.x0;
    cx.simulate_keystrokes("right");
    draw(&mut cx);
    assert!((find(&p).rect.x0 - x - 1.).abs() < 0.2);
    let r = find(&p).rect;
    let (a, b) = (at(r), (at(r).0 + 50., at(r).1 + 200.));
    let (a, b) = (spot(&v, &mut cx, 0, a.0, a.1), spot(&v, &mut cx, 0, b.0, b.1));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    assert!((find(&p).rect.y0 - r.y0 - 200.).abs() < 3. && (find(&p).rect.x0 - r.x0 - 50.).abs() < 3.);
    // new words
    v.update(&mut cx, |v, cx| { v.content.tool = Some(super::content::New::Words); cx.notify() });
    press(&mut cx, (150., 380.), 1);
    cx.simulate_input("Added here");
    cx.simulate_keystrokes("escape");
    draw(&mut cx);
    assert!(texts(&p).contains(&"Added here".to_string()), "{:?}", texts(&p));
    // a picture: put in, stretched by its corner, turned, cropped, taken out
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    v.update(&mut cx, |v, cx| { v.content.tool = Some(super::content::New::Picture(std::sync::Arc::new(png.into_inner()), 0.5, None)); cx.notify() });
    press(&mut cx, (300., 450.), 1);
    let i = held(&p).images[0].rect;
    cx.update(|_, cx| assert!(v.read(cx).picture().is_some()));
    let (a, b) = (spot(&v, &mut cx, 0, i.x1, i.y1), spot(&v, &mut cx, 0, i.x1 + 40., i.y1 + 20.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let j = held(&p).images[0].rect;
    assert!((j.width() - i.width() - 40.).abs() < 3. && (j.width() / j.height() - 2.).abs() < 0.05, "{i:?} {j:?}");
    v.update(&mut cx, |v, cx| v.alter(quiet_pdf::edit::Alter::Turn(1), vec![], cx));
    draw(&mut cx);
    assert!((held(&p).images[0].rect.height() - j.width()).abs() < 1.);
    v.update(&mut cx, |v, cx| { let r = v.picture().unwrap().1.rect; v.content.crop = Some(quiet_pdf::Rect { y1: (r.y0 + r.y1) / 2., ..r }); cx.notify() });
    cx.simulate_keystrokes("enter");
    draw(&mut cx);
    assert!(held(&p).images[0].cropped && (held(&p).images[0].rect.height() - j.width() / 2.).abs() < 1.);
    cx.simulate_keystrokes("backspace");
    draw(&mut cx);
    assert!(held(&p).images.is_empty());
    // all of it undone
    for _ in 0..12 { cx.dispatch_action(super::k::Undo); draw(&mut cx) }
    assert!(texts(&p)[0].starts_with("Page 1 begins here"), "{:?}", texts(&p));
    // esc leaves
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| assert!(!v.read(cx).content.on));
}

/// Moved again and again before the file has the first of it: seen where it is, and there in the end.
#[gpui::test]
fn what_is_moved_needn_t_wait_for_the_file(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(1)));
    let (_, v, mut cx) = open(cx, &p, 1200.);
    let held = |p: &Path| { use quiet_pdf::Reader as _; quiet_pdf::worker::Local::open(std::fs::read(p).unwrap(), None, quiet_pdf::Options::default()).unwrap().contents(0).unwrap() };
    v.update(&mut cx, |v, cx| v.edit_content(true, cx));
    draw(&mut cx);
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let im = std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 255, 255])))]));
    v.update(&mut cx, |v, cx| { v.content.tool = Some(super::content::New::Picture(std::sync::Arc::new(png.into_inner()), 0.5, Some(im))); cx.notify() });
    let q = spot(&v, &mut cx, 0, 300., 450.);
    let mods = Modifiers::default();
    // all of it in one go, nothing run between
    cx.update(|window, cx| v.update(cx, |v, cx| {
        v.press(&MouseDownEvent { position: q, button: MouseButton::Left, modifiers: mods, click_count: 1, first_mouse: false }, window, cx);
        let i = v.picture().expect("picked at once").1.rect;
        assert!(!v.quiet_now() && v.edit.ghosts.len() == 1);
        for _ in 0..3 { assert!(v.nudge_content((10., 0.), cx)) }
        let now = v.picture().unwrap().1.rect;
        assert!((now.x0 - i.x0 - 30.).abs() < 0.1 && v.edit.ghosts.len() == 1, "one of it is seen, where it is now");
    }));
    let was = cx.update(|_, cx| v.read(cx).picture().unwrap().1.rect);
    draw(&mut cx);
    v.update(&mut cx, |v, cx| v.save_now(cx));
    draw(&mut cx);
    let r = held(&p).images[0].rect;
    assert!((r.x0 - was.x0).abs() < 0.5 && (r.y0 - was.y0).abs() < 0.5, "{r:?} {was:?}");
    cx.update(|_, cx| { let v = v.read(cx); assert!(v.edit.ghosts.is_empty() && v.picture().is_some_and(|p| (p.1.rect.x0 - was.x0).abs() < 0.5)); assert_eq!(v.edit.undo, 2, "put in, and moved once") });
    // taken back it is still picked, where it was; let go of with esc it goes back
    cx.dispatch_action(super::k::Undo);
    draw(&mut cx);
    cx.update(|_, cx| assert!(v.read(cx).picture().is_some_and(|p| (p.1.rect.x0 - was.x0 + 30.).abs() < 0.5)));
    let to = spot(&v, &mut cx, 0, 350., 550.);
    cx.simulate_event(MouseDownEvent { position: q, button: MouseButton::Left, modifiers: mods, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: mods });
    cx.simulate_keystrokes("escape");
    cx.simulate_event(MouseUpEvent { position: to, button: MouseButton::Left, modifiers: mods, click_count: 1 });
    draw(&mut cx);
    cx.update(|_, cx| { let v = v.read(cx); assert!(v.picture().is_some() && v.edit.undo == 1) });
    // taken back once more there is no picture, and nothing picked
    cx.dispatch_action(super::k::Undo);
    draw(&mut cx);
    cx.update(|_, cx| assert!(v.read(cx).content.picked.is_none()));
}

#[gpui::test]
fn words_are_blacked_out_for_good(cx: &mut TestAppContext) {
    let (_d, p) = Dir::with(&book(&pages(3)));
    let (_, v, mut cx) = open(cx, &p, 1200.);
    use quiet_pdf::Reader as _;
    let held = |p: &Path, n: usize| quiet_pdf::worker::Local::open(std::fs::read(p).unwrap(), None, quiet_pdf::Options::default()).unwrap().text(n).unwrap().text;
    let was = held(&p, 0);
    let word = was.split_whitespace().next().unwrap().to_string();
    v.update(&mut cx, |v, cx| v.black_out(true, cx));
    draw(&mut cx);
    cx.update(|window, cx| v.update(cx, |v, cx| v.open_find(window, cx)));
    let field = cx.update(|_, cx| v.read(cx).find.as_ref().unwrap().field.clone());
    field.update(&mut cx, |f, cx| { f.set_text(&word, cx); cx.emit(crate::input::TextFieldEvent::Changed) });
    draw(&mut cx);
    v.update(&mut cx, |v, cx| v.black_hits(cx));
    draw(&mut cx);
    let n = cx.update(|_, cx| v.read(cx).black.areas.len());
    assert!(n > 0);
    // chosen twice it is there once; the last taken back, and chosen again
    v.update(&mut cx, |v, cx| v.black_hits(cx));
    draw(&mut cx);
    assert_eq!(cx.update(|_, cx| v.read(cx).black.areas.len()), n);
    cx.dispatch_action(super::k::Undo);
    draw(&mut cx);
    cx.update(|_, cx| { let v = v.read(cx); assert_eq!((v.black.areas.len(), v.edit.undo), (n - 1, 0)) });
    v.update(&mut cx, |v, cx| v.black_hits(cx));
    draw(&mut cx);
    assert_eq!(held(&p, 0), was, "nothing is changed yet");
    cx.update(|window, cx| v.update(cx, |v, cx| v.apply_black(window, cx)));
    draw(&mut cx);
    v.update(&mut cx, |v, cx| v.save_now(cx));
    draw(&mut cx);
    assert!(!held(&p, 0).contains(&word) && !cx.update(|_, cx| v.read(cx).black.on));
    v.update(&mut cx, |v, cx| v.step_edit(true, cx));
    draw(&mut cx);
    v.update(&mut cx, |v, cx| v.save_now(cx));
    draw(&mut cx);
    assert_eq!(held(&p, 0), was);
}

#[test]
fn when_it_was_said() {
    use super::tools;
    // the same moment, written in two places
    assert_eq!(tools::when("D:20200229083000+08'00'"), tools::when("20200229003000Z"));
    assert_ne!(tools::when("D:20200229083000Z"), tools::when("D:20200301083000Z"));
    assert_eq!(tools::when("D:20200229083000Z"), Some(crate::ui::format_visit(1_582_965_000)));
    assert_eq!(tools::when("yesterday"), None);
}

/// Copied, cut, put down again, made twice and moved together: by keys, by the menu, several at once.
#[gpui::test]
fn what_is_picked_is_copied_and_several_go_together(cx: &mut TestAppContext) {
    let was = book(&pages(3));
    let (_d, p) = Dir::with(&was);
    let (_e, v, mut cx) = open(cx, &p, 1200.);
    let held = |p: &Path| { use quiet_pdf::Reader as _; quiet_pdf::worker::Local::open(std::fs::read(p).unwrap(), None, quiet_pdf::Options::default()).unwrap().contents(0).unwrap() };
    let click = |cx: &mut VisualTestContext, x: f32, y: f32, m: Modifiers| { let q = spot(&v, cx, 0, x, y); cx.simulate_click(q, m); draw(cx) };
    // ---- annotations: two boxes
    for x in [300., 420.] {
        take(&v, &mut cx, Tool::Box(Outline::Rectangle));
        let (a, b) = (spot(&v, &mut cx, 0, x, 300.), spot(&v, &mut cx, 0, x + 60., 350.));
        drag(&mut cx, &[a, b]);
        draw(&mut cx);
    }
    // one copied and put down again: beside itself, picked
    cx.simulate_keystrokes("cmd-c");
    draw(&mut cx);
    cx.simulate_keystrokes("cmd-v");
    draw(&mut cx);
    let m = on_disk(&p);
    assert_eq!(m.len(), 3);
    assert!((m[2].rect.x0 - m[1].rect.x0 - 18.).abs() < 0.6 && (m[2].rect.y0 - m[1].rect.y0 - 18.).abs() < 0.6, "{:?} {:?}", m[1].rect, m[2].rect);
    assert_eq!(picked(&v, &mut cx), Some((0, m[2].index)));
    // made twice, and cut: the clipboard's is put where it was
    cx.simulate_keystrokes("cmd-d");
    draw(&mut cx);
    assert_eq!(on_disk(&p).len(), 4);
    let last = on_disk(&p)[3].rect;
    cx.simulate_keystrokes("cmd-x");
    draw(&mut cx);
    assert_eq!(on_disk(&p).len(), 3);
    cx.simulate_keystrokes("cmd-v");
    draw(&mut cx);
    assert!((on_disk(&p)[3].rect.x0 - last.x0).abs() < 0.6, "{last:?}");
    // all of them, moved in one step and taken back in one
    cx.dispatch_action(super::k::SelectAll);
    cx.update(|_, cx| assert_eq!(v.read(cx).marks_picked().len(), 4));
    let (before, undo) = (on_disk(&p), cx.update(|_, cx| v.read(cx).edit.undo));
    let (a, b) = (spot(&v, &mut cx, 0, 330., 300.), spot(&v, &mut cx, 0, 350., 420.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    let after = on_disk(&p);
    assert!(before.iter().zip(&after).all(|(a, b)| (b.rect.y0 - a.rect.y0 - 120.).abs() < 0.6 && (b.rect.x0 - a.rect.x0 - 20.).abs() < 0.6), "{after:?}");
    cx.update(|_, cx| { assert_eq!(v.read(cx).edit.undo, undo + 1); assert_eq!(v.read(cx).marks_picked().len(), 4) });
    cx.dispatch_action(super::k::Undo);
    draw(&mut cx);
    assert!((on_disk(&p)[0].rect.y0 - before[0].rect.y0).abs() < 0.1);
    // one of them clicked is picked alone; ⇧ adds one; a box around picks what it meets
    click(&mut cx, 330., 300., Modifiers::default());
    cx.update(|_, cx| assert_eq!(v.read(cx).marks_picked().len(), 1));
    click(&mut cx, 450., 300., Modifiers::shift());
    cx.update(|_, cx| assert_eq!(v.read(cx).marks_picked().len(), 2));
    click(&mut cx, 450., 300., Modifiers::shift());
    cx.update(|_, cx| assert_eq!(v.read(cx).marks_picked().len(), 1));
    let (a, b) = (spot(&v, &mut cx, 0, 280., 280.), spot(&v, &mut cx, 0, 380., 370.));
    drag(&mut cx, &[a, b]);
    draw(&mut cx);
    cx.update(|_, cx| assert_eq!(v.read(cx).marks_picked().len(), 1));
    // the right button picks what is under it, with a menu about it
    let q = spot(&v, &mut cx, 0, 450., 300.);
    cx.simulate_mouse_down(q, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(q, MouseButton::Right, Modifiers::default());
    draw(&mut cx);
    cx.update(|_, cx| { let v = v.read(cx); assert!(v.menu.is_some()); assert!((v.mark(v.edit.picked.unwrap()).unwrap().rect.x0 - 420.).abs() < 2.) });
    cx.simulate_keystrokes("escape");
    draw(&mut cx);
    cx.update(|_, cx| { let v = v.read(cx); assert!(v.menu.is_none() && v.edit.picked.is_some()) });
    // all gone at once
    click(&mut cx, 330., 300., Modifiers::default());
    cx.dispatch_action(super::k::SelectAll);
    cx.simulate_keystrokes("backspace");
    draw(&mut cx);
    assert!(on_disk(&p).is_empty());

    // ---- the page's own: words, and a picture from the clipboard
    v.update(&mut cx, |v, cx| v.edit_content(true, cx));
    draw(&mut cx);
    let words = held(&p).words.len();
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    cx.write_to_clipboard(gpui::ClipboardItem { entries: vec![gpui::ClipboardEntry::Image(gpui::Image::from_bytes(gpui::ImageFormat::Png, png.into_inner()))] });
    cx.simulate_keystrokes("cmd-v");
    draw(&mut cx);
    assert_eq!(held(&p).images.len(), 1);
    cx.update(|_, cx| assert!(v.read(cx).picture().is_some()));
    // all of the page's, copied and put down: every one of them twice
    cx.dispatch_action(super::k::SelectAll);
    cx.update(|_, cx| assert_eq!(v.read(cx).content_picked().len(), words + 1));
    cx.simulate_keystrokes("cmd-c");
    draw(&mut cx);
    let said = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    assert!(said.contains("Page 1 begins here"), "{said}");
    cx.simulate_keystrokes("cmd-v");
    draw(&mut cx);
    assert_eq!(held(&p).images.len(), 2);
    cx.update(|_, cx| assert_eq!(v.read(cx).content_picked().len(), words + 1));
    // those just put down, nudged twice, then gone: the first ones are as they were
    let first = held(&p);
    for _ in 0..2 { cx.simulate_keystrokes("down"); }
    draw(&mut cx);
    cx.update(|_, cx| assert_eq!(v.read(cx).content_picked().len(), words + 1));
    cx.simulate_keystrokes("backspace");
    draw(&mut cx);
    let now = held(&p);
    assert_eq!(now.images.len(), 1);
    assert!((now.images[0].rect.x0 - first.images[0].rect.x0).abs() < 0.1 && (now.images[0].rect.y0 - first.images[0].rect.y0).abs() < 0.1);
    // words from elsewhere
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("From elsewhere".into()));
    cx.simulate_keystrokes("cmd-v");
    draw(&mut cx);
    assert!(held(&p).words.iter().any(|w| w.text.contains("From elsewhere")), "{:?}", held(&p).words.iter().map(|w| &w.text).collect::<Vec<_>>());
    // back to the very bytes it was
    for _ in 0..30 { cx.dispatch_action(super::k::Undo); draw(&mut cx) }
    assert!(std::fs::read(&p).unwrap() == was);
}
