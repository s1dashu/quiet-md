//! A host's look (`board::look`) and opening zoom (`viewport::open_viewport`): Quiet's 飞书
//! skin, no upstream counterpart. Its own binary: the look is process-wide, and every test
//! here sets the same one, so they can't race board_text's upstream-look tests.

mod board {
    use fdl_core::board::consts::*;
    use fdl_core::board::display::{DisplayItem, RenderOpts, element_display};
    use fdl_core::board::look::{StickyLook, generation, set_sticky_look, sticky_look};
    use fdl_core::board::mutate::fix_timestamp;
    use fdl_core::board::new_element::*;
    use fdl_core::board::random::reseed;
    use fdl_core::board::scene::Scene;
    use fdl_core::board::sticky::*;
    use fdl_core::board::text::*;
    use fdl_core::board::text_measure::*;
    use fdl_core::board::types::*;
    use fdl_core::board::viewport::{Canvas, Offsets, Viewport, open_viewport};
    fn visible(v: &Viewport, c: Canvas) -> [f64; 4] { fdl_core::board::bounds::get_visible_scene_bounds(v.scroll_x, v.scroll_y, c.width, c.height, v.zoom) }

    const M: &TestMeasure = &TestMeasure;
    const FEISHU: StickyLook = StickyLook { footer: false, soft_shadow: true };
    fn setup() { reseed(1); fix_timestamp(Some(1)); reset_char_width_cache(); set_sticky_look(FEISHU); }

    fn note(w: f64, h: f64) -> Element { new_sticky_note_element(ElementOpts { x: 100., y: 100., width: w, height: h, ..Default::default() }, Some(h)) }
    fn label(n: &Element, s: &str, size: f64) -> Element {
        new_text_element(TextOpts { text: s.into(), original_text: Some(s.into()), font_size: Some(size), base_font_size: Some(size), text_align: Some(TextAlign::Center),
            vertical_align: Some(VerticalAlign::Middle), container_id: Some(n.id.clone()), auto_resize: Some(true), ..Default::default() }, ElementOpts::at(n.x, n.y), M)
    }

    #[test]
    fn no_footer_no_date_and_its_room_goes_to_the_label() {
        setup();
        let n = note(160., 160.);
        assert_eq!(get_sticky_note_footer(&n, 0, 0), None);
        assert_eq!(sticky_note_body_inset_y(), STICKY_NOTE_PADDING * 2.);
        let t = label(&n, "a", 24.);
        assert_eq!(get_bound_text_max_height(&n, &t), 160. - STICKY_NOTE_PADDING * 2.);
        // one line is all a note needs: padding, no footer
        let (_, h) = get_sticky_note_min_size(20., font_family::EXCALIFONT);
        assert_eq!(h, STICKY_NOTE_MIN_SIZE.max(25. + STICKY_NOTE_PADDING * 2.));
        // and nothing but paper and shadow is drawn (no date text)
        let d = element_display(&n, &Scene::new(vec![n.clone()]), M, &RenderOpts::default()).unwrap();
        assert!(d.items.iter().all(|i| matches!(i, DisplayItem::Path { .. })));
    }

    #[test]
    fn middle_label_centres_on_the_whole_note() {
        setup();
        let mut n = note(160., 160.);
        let t = label(&n, "a", 24.);
        n.bound_elements = Some(vec![BoundElement { id: t.id.clone(), kind: BoundType::Text }]);
        let mut scene = Scene::new(vec![n.clone(), t.clone()]);
        assert!(redraw_text_bounding_box(&mut scene, &t, Some(&n.id), M));
        let t = scene.get_element(&t.id).unwrap();
        let (top, bottom) = (t.y - n.y, n.y + n.height - (t.y + t.height));
        assert!((top - bottom).abs() < 0.01, "{top} {bottom}");
    }

    #[test]
    fn long_text_shrinks_to_fit_without_the_footer() {
        setup();
        let mut n = note(160., 160.);
        let long = vec!["abcdefgh"; 30].join(" ");
        let t = label(&n, &long, 24.);
        n.bound_elements = Some(vec![BoundElement { id: t.id.clone(), kind: BoundType::Text }]);
        let l = get_sticky_note_layout(&n, Some(&t), &StickyNoteLayoutOpts::default(), M);
        let tl = l.text.unwrap();
        assert!(tl.font_size < 24.);
        // fits inside the padded body, no room left for a footer
        assert!(tl.height <= l.container.height - STICKY_NOTE_PADDING * 2. + 0.01);
    }

    #[test]
    fn soft_shadow_only_under_the_bottom_edge_and_no_edge_line() {
        setup();
        for (w, h) in [(160., 160.), (300., 200.)] {
            let n = note(w, h);
            let d = element_display(&n, &Scene::new(vec![n.clone()]), M, &RenderOpts::default()).unwrap();
            let mut shadows = 0;
            for i in &d.items {
                let DisplayItem::Path { cmds, fill, stroke } = i else { panic!() };
                assert!(stroke.is_none(), "no edge line");
                let a = match &fill.as_ref().unwrap().paint { fdl_core::board::display::Paint::Color(c) => c.a, _ => 255 };
                if a == 255 { continue; }
                shadows += 1;
                assert!(a <= 8, "faint: {a}");
                let pts: Vec<[f64; 2]> = cmds.iter().flat_map(|c| match c { fdl_core::board::shape::PathCmd::MoveTo(p) | fdl_core::board::shape::PathCmd::LineTo(p) => vec![*p], fdl_core::board::shape::PathCmd::CubicTo(a, b, p) => vec![*a, *b, *p], fdl_core::board::shape::PathCmd::QuadTo(a, p) => vec![*a, *p], _ => vec![] }).collect();
                for p in pts {
                    assert!(p[1] >= h - 1. && p[1] <= h + 7., "under the bottom edge: {p:?}");
                    assert!(p[0] > w * 0.02 && p[0] < w * 0.98, "shorter than the note: {p:?}");
                }
            }
            assert!(shadows >= 2);
        }
    }

    #[test]
    fn a_change_of_look_bumps_the_generation() {
        setup();
        let g = generation();
        set_sticky_look(FEISHU);
        assert_eq!(generation(), g);
        assert_eq!(sticky_look(), FEISHU);
    }

    const C: Canvas = Canvas { offset_left: 0., offset_top: 0., width: 1200., height: 800. };

    #[test]
    fn an_empty_board_opens_at_the_zoom_round_the_origin() {
        let v = open_viewport(None, C, None, 1.5);
        assert_eq!(v.zoom, 1.5);
        let [x1, y1, x2, y2] = visible(&v, C);
        assert!(((x1 + x2) / 2.).abs() < 1e-9 && ((y1 + y2) / 2.).abs() < 1e-9);
    }

    #[test]
    fn content_that_fits_opens_at_the_zoom_centred() {
        let v = open_viewport(Some([0., 0., 200., 100.]), C, Some(Offsets { top: 20., right: 20., bottom: 20., left: 20. }), 1.5);
        assert_eq!(v.zoom, 1.5);
        let [x1, y1, x2, y2] = visible(&v, C);
        assert!(((x1 + x2) / 2. - 100.).abs() < 1. && ((y1 + y2) / 2. - 50.).abs() < 1.);
    }

    #[test]
    fn content_too_big_zooms_out_just_enough() {
        let v = open_viewport(Some([0., 0., 3000., 1000.]), C, None, 1.5);
        assert!(v.zoom < 1.5 && v.zoom > 0.3, "{}", v.zoom);
        let [x1, _, x2, _] = visible(&v, C);
        assert!(x1 <= 0.5 && x2 >= 2999.5, "{x1} {x2}");
        assert!(x2 - x1 < 3000. * 1.15, "just enough");
    }
}
