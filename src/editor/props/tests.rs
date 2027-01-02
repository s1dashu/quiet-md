//! The property panel in a window of GPUI's test platform: types kept by empty values, typed, picked, renamed and undone.

use super::{Editor, Kind, Menu, PropEdit, Value, props};
use crate::model::Document;
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, px, size};

fn open(cx: &mut TestAppContext, yaml: &str) -> (Entity<Editor>, VisualTestContext) {
    let doc = Document { props: Some(yaml.into()), ..Default::default() };
    crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| Editor::new(doc, 0, None, window, cx)))
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| { window.refresh(); let a = window.draw(cx); a.clear(cx); });
    cx.run_until_parked();
}

fn kind(e: &Editor, key: &str) -> Option<Kind> { e.core.prop_kind(&props::get(&e.props_src(), key).unwrap()) }

#[gpui::test]
fn an_empty_date_clicked_opens_its_calendar(cx: &mut TestAppContext) {
    crate::prefs::TEST_PROPS.set(true);
    let (ed, mut cx) = open(cx, "日期:\n");
    cx.simulate_resize(size(px(900.), px(600.)));
    cx.update(|window, cx| ed.update(cx, |e, cx| e.set_prop("日期", Value::Text(String::new()).convert(Kind::Date), window, cx)));
    draw(&mut cx);
    let at = cx.update(|_, cx| ed.read(cx).props_ui.val_bounds.borrow()["日期"].center());
    cx.simulate_click(at, Modifiers::default());
    cx.update(|_, cx| assert!(matches!(&ed.read(cx).menu, Some(Menu::PropDate { key, .. }) if key == "日期")));
    crate::prefs::TEST_PROPS.set(false);
}

#[gpui::test]
fn an_empty_date_takes_a_typed_or_picked_date(cx: &mut TestAppContext) {
    let (ed, mut cx) = open(cx, "日期:\n");
    cx.update(|window, cx| ed.update(cx, |e, cx| {
        e.set_prop("日期", Value::Date(String::new()), window, cx);
        e.start_prop_edit(PropEdit::Value("日期".into()), "2026-12-31", window, cx);
        e.commit_prop_edit(window, cx);
        assert_eq!(e.props_src(), "日期: 2026-12-31\n");
        e.pick_date("日期", None, window, cx);
        assert_eq!((e.props_src().as_str(), kind(e, "日期")), ("日期:\n", Some(Kind::Date)));
        e.pick_date("日期", Some((2027, 1, 1)), window, cx);
        assert_eq!(e.props_src(), "日期: 2027-01-01\n");
        e.pick_date("日期", None, window, cx);
        e.set_prop("日期", Value::Text(String::new()), window, cx);
        assert_eq!(kind(e, "日期"), Some(Kind::Text));
        assert!(e.core.undo());
        assert_eq!(kind(e, "日期"), Some(Kind::Date));
    }));
}

#[gpui::test]
fn undo_brings_an_empty_date_back_as_a_date(cx: &mut TestAppContext) {
    let (ed, mut cx) = open(cx, "日期:\n");
    cx.update(|window, cx| ed.update(cx, |e, cx| {
        e.set_prop("日期", Value::Date(String::new()), window, cx);
        let undone = |e: &mut Editor| {
            assert_ne!(e.props_src(), "日期:\n");
            e.core.undo();
            assert_eq!((e.props_src().as_str(), kind(e, "日期")), ("日期:\n", Some(Kind::Date)));
        };
        e.pick_date("日期", Some((2026, 12, 31)), window, cx);
        undone(e);
        e.start_prop_edit(PropEdit::Value("日期".into()), "tomorrow", window, cx);
        e.commit_prop_edit(window, cx);
        undone(e);
        e.start_prop_edit(PropEdit::Key("日期".into()), "截止", window, cx);
        e.commit_prop_edit(window, cx);
        undone(e);
        e.write_props(props::remove(&e.props_src(), "日期"), window, cx);
        undone(e);
        e.remove_props(window, cx);
        undone(e);
    }));
}

#[gpui::test]
fn a_renamed_property_keeps_its_own_type(cx: &mut TestAppContext) {
    let (ed, mut cx) = open(cx, "start:\nend:\nnote:\n");
    cx.update(|window, cx| ed.update(cx, |e, cx| {
        let rename = |e: &mut Editor, from: &str, to: &str, window: &mut gpui::Window, cx: &mut gpui::Context<Editor>| {
            e.start_prop_edit(PropEdit::Key(from.into()), to, window, cx);
            e.commit_prop_edit(window, cx);
        };
        e.set_prop("start", Value::DateTime(String::new()), window, cx);
        e.set_prop("end", Value::Number(String::new()), window, cx);
        // a name already taken: nothing is renamed
        rename(e, "start", "end", window, cx);
        assert_eq!((kind(e, "start"), kind(e, "end")), (Some(Kind::DateTime), Some(Kind::Number)));
        rename(e, "start", "when", window, cx);
        rename(e, "note", "start", window, cx);
        assert_eq!((kind(e, "when"), kind(e, "start")), (Some(Kind::DateTime), Some(Kind::Text)));
        rename(e, "end", "tags", window, cx);
        assert_eq!(kind(e, "tags"), Some(Kind::List));
        e.pick_date("when", Some((2026, 12, 31)), window, cx);
        assert_eq!(e.props_src(), "when: 2026-12-31T00:00\ntags:\nstart:\n");
    }));
}

#[gpui::test]
fn undo_after_reusing_a_property_name_restores_its_type(cx: &mut TestAppContext) {
    let (ed, mut cx) = open(cx, "日期:\n");
    cx.update(|window, cx| ed.update(cx, |e, cx| {
        e.set_prop("日期", Value::Date(String::new()), window, cx);
        let p = props::get(&e.props_src(), "日期").unwrap();
        assert_eq!(p.value.kind(&p.key), Some(Kind::Text));
        let reopened = fdl_core::editor::core::Core::new(e.core.doc.clone());
        assert_eq!(reopened.prop_kind(&p), Some(Kind::Text));
        e.remove_props(window, cx);
        e.write_props("日期:\n".into(), window, cx);
        assert_eq!(kind(e, "日期"), Some(Kind::Text));
        assert!(e.core.undo());
        assert!(e.core.undo());
        assert_eq!(kind(e, "日期"), Some(Kind::Date));
        assert!(e.core.redo());
        assert!(e.core.redo());
        assert_eq!(kind(e, "日期"), Some(Kind::Text));
    }));
}
