//! Mind map core engine: tree model, automatic layout, editing ops, interop (OPML/XMind), and `.mindmap` file I/O.
//! Free of GPUI so it builds and tests independently in `fdl_core`.

pub mod card_body;
pub mod interop;
pub mod layout;
pub mod markdown;
pub mod model;
pub mod ops;
pub mod outline;

pub use interop::{from_freemind, from_opml, from_xmind_bytes, to_opml, to_xmind_bytes};
pub use layout::{
    ApproxMeasure, ATTACH_ROW_GAP, ATTACH_ROW_H, AttachmentPill, BADGE_OFFSET, BADGE_RADIUS, BoundaryBox,
    CARD_BODY_FONT_SIZE, CARD_BODY_LINE_RATIO,
    CARD_BODY_PAD_X, CARD_BODY_PAD_Y, CARD_BULLET_W, CARD_HEADER_PAD_X, CARD_HEADER_PAD_Y, CARD_INDENT_W,
    CARD_LINE_GAP, CARD_MIN_W, CARD_TOGGLE_W, CalloutBox, DEFAULT_NODE_MAX_WIDTH, DropPosition, DropTarget, EdgeLayout,
    IMAGE_BADGE_W, IMAGE_GAP, LINE_HEIGHT_RATIO, LINK_W, Layout, NOTE_FONT_SIZE, NOTE_GAP, NOTE_INDICATOR_W,
    NOTE_LINE_HEIGHT_RATIO, NOTE_MAX_LINES, NavDir, NodeBox, NodeMetrics, PRIORITY_W, PROGRESS_W, SummaryBox,
    TAG_ROW_GAP, TAG_ROW_H, TABLE_CELL_PX, TABLE_CELL_PY, TABLE_FONT_SIZE, TABLE_GAP, TEXT_W_SLACK, TableLayout,
    TextMeasure, compute, compute_editing, compute_editing_ext, compute_from, effective_max_text_w,
    measure_plain_node_size, node_metrics,
};
pub use markdown::{
    from_markdown, parse_outline_nodes, subtree_to_outline, to_markdown, to_markdown_doc, to_markdown_doc_with_cloze,
};
pub use model::{
    CanvasBg, CardBodyLine, CardBulletKind, ClozeExport, CopiedStyle, EdgeStyle, FORMAT_VERSION, FloatingTopic,
    FontSize, GridStyle, HighlightColor, ImageDisplayMode, InlineClozeSpan, InlineColor, InlineSpan, InlineStyle,
    LayoutKind, MapAttachment, MapAttachmentKind, MindMap, MindNode, NodeAttachmentRef, NodeId, NodeImage, NodeShape,
    NodeNumberingMode, NodeSummary, NodeTable, NodeTableCell, NumberingKind, ParsedInlineText, Relationship, Side, TableAlign, TableVAlign, ThemeKind,
    card_body_cloze_count, inline_cloze_count, parse_card_body, parse_inline_clozes, parse_inline_rich,
    parse_inline_tags, render_clozes_for_markdown, strip_inline_clozes, strip_inline_formatting,
};
pub use ops::{MindMapEditor, MindMapHistory, NumberingTrigger, parse_numbering_trigger};
pub use outline::{
    OUTLINE_CLOZE_BG, OUTLINE_CLOZE_HIGHLIGHT_BG, OutlineMapping, card_node_to_doc, doc_to_card_node_fields,
    inline_to_richtext, is_outline_cloze_mark, mindmap_to_outline_doc, richtext_to_inline,
    sync_outline_to_mindmap, sync_outline_to_mindmap_with_focus,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mindmap_file::{mindmap_of, parse_file};
    use crate::mindmap_svg::{to_svg, to_svg_subtree, to_svg_subtree_with_cloze, to_svg_transparent, to_svg_with_cloze};

    #[test]
    fn json_round_trip_and_plain_text() {
        let map = MindMap::starter("产品规划");
        let json = map.file_json();
        let back = MindMap::from_file(&json).unwrap();
        assert_eq!(back, map);
        let text = back.plain_text();
        assert!(text.contains("产品规划") && text.contains("分支主题 1"));
    }

    #[test]
    fn editor_crud_and_undo_redo() {
        let mut ed = MindMapEditor::new(MindMap::single("Root"));
        assert_eq!(ed.selected, "root");

        // Tab -> add child
        let c1 = ed.add_child("root", "Child 1").unwrap();
        assert_eq!(ed.selected, c1);
        assert_eq!(ed.map.node_count(), 2);

        // Enter -> add sibling
        let c2 = ed.add_sibling(&c1, "Child 2").unwrap();
        assert_eq!(ed.selected, c2);
        assert_eq!(ed.map.root.children.len(), 2);

        // Shift+Tab -> insert parent
        let p = ed.insert_parent(&c2, "Group").unwrap();
        assert_eq!(ed.selected, p);
        assert_eq!(ed.map.find(&p).unwrap().children[0].id, c2);

        // Edit text
        assert!(ed.set_text(&p, "Renamed".into()));
        assert_eq!(ed.map.find(&p).unwrap().text, "Renamed");

        // Collapse & visibility
        assert!(ed.toggle_collapse(&p));
        assert!(!ed.map.is_visible(&c2));
        assert!(ed.toggle_collapse(&p));
        assert!(ed.map.is_visible(&c2));

        // Delete node
        assert!(ed.delete_node(&p));
        assert!(ed.map.find(&p).is_none());
        assert_eq!(ed.selected, c1);

        // Cannot delete root
        assert!(!ed.delete_node("root"));

        // Undo all the way back to single root, then redo
        let after_delete = ed.map.clone();
        while ed.undo() {}
        assert_eq!(ed.map.node_count(), 1);
        while ed.redo() {}
        assert_eq!(ed.map, after_delete);
    }

    #[test]
    fn layout_has_no_overlapping_nodes() {
        let mut ed = MindMapEditor::new(MindMap::starter("Root"));
        for i in 1..=3 {
            let pid = format!("n{i}");
            ed.add_child(&pid, &format!("Sub {i}.1"));
            ed.add_child(&pid, &format!("Sub {i}.2"));
        }
        for kind in [
            LayoutKind::MindMap,
            LayoutKind::LogicRight,
            LayoutKind::LogicLeft,
            LayoutKind::OrgDown,
            LayoutKind::Fishbone,
            LayoutKind::Timeline,
        ] {
            ed.set_layout(kind);
            let lay = compute(&ed.map, &ApproxMeasure);
            assert_eq!(lay.nodes.len(), ed.map.node_count());
            assert_eq!(lay.edges.len(), ed.map.node_count() - 1);
            for i in 0..lay.nodes.len() {
                for j in (i + 1)..lay.nodes.len() {
                    let (a, b) = (&lay.nodes[i], &lay.nodes[j]);
                    let overlap_x = a.x < b.right() && b.x < a.right();
                    let overlap_y = a.y < b.bottom() && b.y < a.bottom();
                    assert!(!(overlap_x && overlap_y), "nodes {} and {} overlap in {:?}", a.id, b.id, kind);
                }
            }
        }
    }

    #[test]
    fn navigation_and_reparent_prevent_cycles() {
        let mut ed = MindMapEditor::new(MindMap::starter("Root"));
        let sub = ed.add_child("n1", "Leaf").unwrap();
        // Cannot reparent n1 under its own descendant
        assert!(!ed.reparent("n1", &sub, None));
        // Can reparent leaf under n2
        assert!(ed.reparent(&sub, "n2", None));
        assert_eq!(ed.map.parent_of(&sub).unwrap().0.id, "n2");

        let lay = compute(&ed.map, &ApproxMeasure);
        ed.select("root");
        assert!(ed.navigate(&lay, NavDir::Right));
        assert_ne!(ed.selected, "root");
        assert!(ed.navigate(&lay, NavDir::Left));
        assert_eq!(ed.selected, "root");
    }

    #[test]
    fn markdown_round_trip_and_clipboard_paste() {
        let mut ed = MindMapEditor::new(MindMap::single("年度计划"));
        let pasted = ed.paste_outline("root", "- Q1 目标\n  - 上线 MVP\n  - 收集反馈\n- Q2 目标\n  - 生态扩展\n");
        assert_eq!(pasted.len(), 2);
        assert_eq!(ed.map.node_count(), 6);

        let md = to_markdown(&ed.map);
        assert!(md.starts_with("# 年度计划\n") && md.contains("## Q1 目标\n") && md.contains("- 上线 MVP\n"));
        let parsed = from_markdown(&md, "fallback");
        assert_eq!(parsed.root.text, "年度计划");
        assert_eq!(parsed.node_count(), 6);

        let copied = ed.copy_subtree(&pasted[0]).unwrap();
        assert!(copied.contains("- Q1 目标\n") && copied.contains("  - 上线 MVP\n"));
    }

    #[test]
    fn search_focus_branch_and_svg_export() {
        let mut ed = MindMapEditor::new(MindMap::starter("Root"));
        let sub = ed.add_child("n1", "关键里程碑").unwrap();
        assert!(ed.toggle_collapse("n1"));
        assert!(!ed.map.is_visible(&sub));

        let hits = ed.search_nodes("里程碑");
        assert_eq!(hits, vec![sub.clone()]);
        assert!(ed.focus_node(&sub));
        assert!(ed.map.is_visible(&sub));

        let branch = ed.active_branch(&sub);
        assert!(branch.contains("root") && branch.contains("n1") && branch.contains(&sub));
        assert!(!branch.contains("n2"));

        let svg = to_svg(&ed.map);
        assert!(svg.starts_with("<svg ") && svg.contains("关键里程碑") && svg.ends_with("</svg>\n"));
    }

    #[test]
    fn store_persists_and_reloads_mindmap_file() {
        let dir = crate::vfs::temp_dir().join(format!("quiet-mindmap-test-{}", uuid::Uuid::new_v4()));
        let mut store = crate::store::Store::open_at(dir.clone()).unwrap();
        let starter = MindMap::starter("产品路线");
        let id = store.create_mindmap_in("产品路线", &starter, None).unwrap();
        assert_eq!(store.kind(&id), crate::doc_kind::DocKind::MindMap);

        let doc = store.load(&id).unwrap();
        assert_eq!(mindmap_of(&doc), Some(&starter));
        assert!(doc.plain_text().contains("产品路线"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn todo_checkbox_note_and_expand_collapse_all() {
        let mut ed = MindMapEditor::new(MindMap::starter("项目"));
        let sub = ed.add_child("n1", "完成架构").unwrap();
        let sub2 = ed.add_child("n1", "补充测试").unwrap();
        assert!(ed.cycle_todo(&sub));
        assert!(ed.cycle_todo(&sub2));
        assert_eq!(ed.map.find(&sub).unwrap().todo, Some(false));
        assert!(ed.toggle_todo_checked(&sub));
        assert_eq!(ed.map.find(&sub).unwrap().todo, Some(true));
        // Parent todo progress rollup: 1 done / 2 total
        assert_eq!(ed.map.find("n1").unwrap().child_todo_progress(), Some((1, 2)));
        assert_eq!(ed.map.stats(), (6, 1, 2));

        assert!(ed.set_note(&sub, Some("详细设计文档链接".into())));
        assert!(ed.map.plain_text().contains("详细设计文档链接"));

        let md = to_markdown(&ed.map);
        assert!(md.contains("- [x] 完成架构"));
        let back = from_markdown(&md, "项目");
        assert_eq!(back.root.children[0].children[0].todo, Some(true));

        assert!(ed.collapse_branches());
        assert!(!ed.map.is_visible(&sub));
        assert!(ed.expand_all());
        assert!(ed.map.is_visible(&sub));
    }

    #[test]
    fn theme_edge_style_tags_boundary_and_summary() {
        let mut ed = MindMapEditor::new(MindMap::starter("架构"));
        ed.add_child("n1", "模块 A");
        ed.add_child("n1", "模块 B");
        assert!(ed.set_theme(ThemeKind::Ocean));
        assert!(ed.set_edge_style(EdgeStyle::Orthogonal));
        assert!(ed.set_node_color("n1", Some("#e11d48".into())));
        assert!(ed.toggle_tag("n1", "P0"));
        assert!(ed.toggle_boundary("n1"));
        assert!(ed.set_boundary_label("n1", Some("核心域".into())));
        assert!(ed.set_summary("n1", Some("核心子系统".into())));

        let lay = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay.boundaries.len(), 1);
        assert_eq!(lay.boundaries[0].label, "核心域");
        assert_eq!(lay.summaries.len(), 1);
        assert_eq!(lay.summaries[0].label, "核心子系统");

        // Round-trip JSON preserves all new style/structure fields
        let back = MindMap::from_file(&ed.map.file_json()).unwrap();
        assert_eq!(back, ed.map);
    }

    #[test]
    fn relationships_add_dedup_single_delete_and_cleanup() {
        let mut ed = MindMapEditor::new(MindMap::starter("关联"));
        // Cannot self-link
        assert!(ed.add_relationship("n1", "n1", None).is_none());
        let rid = ed.add_relationship("n1", "n2", Some("依赖".into())).unwrap();
        let rid2 = ed.add_relationship("n1", "n3", Some("参考".into())).unwrap();
        assert!(!rid.is_empty());
        // Duplicate link is ignored
        assert!(ed.add_relationship("n2", "n1", None).is_none());
        assert!(ed.has_relationships("n1"));
        assert!(ed.set_relationship_label(&rid, Some("强依赖".into())));
        assert!(ed.set_node_icon("n1", Some("🎯".into())));

        let svg = to_svg(&ed.map);
        assert!(svg.contains("stroke-dasharray=\"5 4\"") && svg.contains("🎯"));

        // Delete a single relationship independently
        assert!(ed.remove_relationship(&rid2));
        assert_eq!(ed.map.relationships.len(), 1);

        // Deleting n2 automatically cleans up dangling relationship
        assert!(ed.delete_node("n2"));
        assert!(!ed.has_relationships("n1"));
    }

    #[test]
    fn multi_select_batch_ops_and_sibling_drop_reorder() {
        let mut ed = MindMapEditor::new(MindMap::starter("多选测试"));
        let before = DropTarget { target_id: "n1".into(), position: DropPosition::Before, side: Some(Side::Right), indicator: None };
        assert!(ed.apply_drop("n3", &before));
        let order: Vec<&str> = ed.map.root.children.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(order, vec!["n3", "n1", "n2"]);
        assert_eq!(ed.map.root.children[0].side, Some(Side::Right));

        let flip = DropTarget { target_id: "root".into(), position: DropPosition::Into, side: Some(Side::Left), indicator: None };
        assert!(ed.apply_drop("n3", &flip));
        assert_eq!(ed.map.find("n3").unwrap().side, Some(Side::Left));

        ed.select("n1");
        assert!(ed.toggle_select("n2"));
        assert_eq!(ed.selected_ids().len(), 2);
        assert!(ed.set_selected_color(Some("#4f46e5".into())));
        assert_eq!(ed.map.find("n1").unwrap().color.as_deref(), Some("#4f46e5"));
        assert_eq!(ed.map.find("n2").unwrap().color.as_deref(), Some("#4f46e5"));
        assert!(ed.delete_selected());
        assert_eq!(ed.map.root.children.len(), 1);
        assert!(ed.undo());
        assert_eq!(ed.map.root.children.len(), 3);

        let lay = compute(&ed.map, &ApproxMeasure);
        let n1 = lay.node("n1").unwrap();
        let drop_right = lay.compute_drop_target(&ed.map, "n3", [n1.right() + 45., n1.cy()]).unwrap();
        assert_eq!(drop_right.target_id, "n1");
        assert_eq!(drop_right.position, DropPosition::Into);
        let drop_above = lay.compute_drop_target(&ed.map, "n3", [n1.cx(), n1.y - 18.]).unwrap();
        assert_eq!(drop_above.target_id, "n1");
        assert_eq!(drop_above.position, DropPosition::Before);
    }

    #[test]
    fn delete_keep_children_links_priority_shapes_brush_and_floating() {
        let mut ed = MindMapEditor::new(MindMap::starter("高级功能"));
        let c1 = ed.add_child("n1", "子项 A").unwrap();
        let c2 = ed.add_child("n1", "子项 B").unwrap();

        // Delete n1 while promoting c1, c2 to root
        assert!(ed.delete_node_keep_children("n1"));
        assert!(ed.map.find("n1").is_none());
        assert_eq!(ed.map.parent_of(&c1).unwrap().0.id, "root");
        assert_eq!(ed.map.parent_of(&c2).unwrap().0.id, "root");

        // Link, Priority, Shape, Bold, Style Brush
        assert!(ed.set_link(&c1, Some("https://example.com".into())));
        ed.select(&c1);
        assert!(ed.set_selected_priority(Some(1)));
        assert!(ed.set_selected_shape(Some(NodeShape::Pill)));
        assert!(ed.toggle_selected_bold());
        let style = ed.copy_style(&c1).unwrap();
        ed.select(&c2);
        assert!(ed.paste_style(&style));
        let n_c2 = ed.map.find(&c2).unwrap();
        assert_eq!(n_c2.shape, Some(NodeShape::Pill));
        assert_eq!(n_c2.bold, Some(true));
        assert_eq!(n_c2.priority, Some(1));

        // Floating topic: create, grow child, move, then snap-attach into main tree
        let fid = ed.add_floating("自由主题", 320., -160.);
        assert!(ed.map.is_floating_root(&fid));
        let fchild = ed.add_child(&fid, "自由子节点").unwrap();
        assert!(ed.move_floating(&fid, 380., -140.));
        let lay = compute(&ed.map, &ApproxMeasure);
        assert!(lay.node(&fid).is_some() && lay.node(&fchild).is_some());

        assert!(ed.reparent(&fid, "n2", None));
        assert!(ed.map.floating.is_empty());
        assert_eq!(ed.map.parent_of(&fid).unwrap().0.id, "n2");
    }

    #[test]
    fn opml_and_xmind_round_trip() {
        let mut ed = MindMapEditor::new(MindMap::starter("路线图"));
        let sub = ed.add_child("n1", "调研").unwrap();
        ed.set_note(&sub, Some("竞品分析备注".into()));
        ed.set_link(&sub, Some("https://quiet.md".into()));
        ed.select(&sub);
        ed.set_selected_priority(Some(2));
        ed.cycle_todo(&sub);
        ed.toggle_todo_checked(&sub);
        ed.toggle_tag(&sub, "Q1");
        ed.add_relationship("n1", "n2", Some("配合".into()));
        ed.add_floating("临时灵感", 300., -120.);

        // OPML round-trip
        let opml = to_opml(&ed.map);
        assert!(opml.contains("<opml version=\"2.0\">") && opml.contains("竞品分析备注"));
        let from_o = from_opml(&opml, "fallback").unwrap();
        assert_eq!(from_o.root.text, "路线图");
        assert_eq!(from_o.floating.len(), 1);
        let sub_o = &from_o.root.children[0].children[0];
        assert_eq!(sub_o.link.as_deref(), Some("https://quiet.md"));
        assert_eq!(sub_o.priority, Some(2));
        assert_eq!(sub_o.todo, Some(true));
        assert_eq!(sub_o.tags, vec!["Q1"]);

        // XMind (.xmind ZIP) round-trip
        let xmind_bytes = to_xmind_bytes(&ed.map).unwrap();
        assert_eq!(&xmind_bytes[0..4], b"PK\x03\x04");
        let from_x = from_xmind_bytes(&xmind_bytes).unwrap();
        assert_eq!(from_x.root.text, "路线图");
        assert_eq!(from_x.floating.len(), 1);
        assert_eq!(from_x.relationships.len(), 1);
        assert_eq!(from_x.relationships[0].label.as_deref(), Some("配合"));
        let sub_x = &from_x.root.children[0].children[0];
        assert_eq!(sub_x.note.as_deref(), Some("竞品分析备注"));
        assert_eq!(sub_x.link.as_deref(), Some("https://quiet.md"));
        assert_eq!(sub_x.priority, Some(2));
        assert_eq!(sub_x.todo, Some(true));
        assert_eq!(sub_x.tags, vec!["Q1"]);
    }

    #[test]
    fn numbering_formats_layout_and_cloze_marks() {
        assert_eq!(NumberingKind::Number.format(&[3]), Some("3.".into()));
        assert_eq!(NumberingKind::LowerAlpha.format(&[1]), Some("a.".into()));
        assert_eq!(NumberingKind::LowerAlpha.format(&[27]), Some("aa.".into()));
        assert_eq!(NumberingKind::Alpha.format(&[1]), Some("A.".into()));
        assert_eq!(NumberingKind::Alpha.format(&[27]), Some("AA.".into()));
        assert_eq!(NumberingKind::Decimal.format(&[2]), Some("2.".into()));
        assert_eq!(NumberingKind::Decimal.format(&[2, 1, 3]), Some("2.1.3".into()));
        assert_eq!(NumberingKind::Decimal.format(&[1, 1, 1, 1]), Some("1.1.1.1".into()));

        let mut ed = MindMapEditor::new(MindMap::starter("记忆卡片"));
        let sub = ed.add_child("n1", "关键概念").unwrap();
        assert!(ed.set_numbering(NumberingKind::Decimal));
        ed.select(&sub);
        assert!(ed.toggle_selected_cloze());
        assert!(ed.map.has_cloze_marks());

        let lay = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay.node("root").unwrap().number, None);
        assert_eq!(lay.node("n1").unwrap().number.as_deref(), Some("1."));
        assert_eq!(lay.node(&sub).unwrap().number.as_deref(), Some("1.1"));
        assert!(lay.node(&sub).unwrap().cloze);
        assert!(lay.node(&sub).unwrap().number_w > 0.);

        // Verify no overlaps when numbering is active across all layouts
        for kind in [LayoutKind::MindMap, LayoutKind::LogicRight, LayoutKind::LogicLeft, LayoutKind::OrgDown, LayoutKind::Fishbone, LayoutKind::Timeline] {
            ed.set_layout(kind);
            let l = compute(&ed.map, &ApproxMeasure);
            for i in 0..l.nodes.len() {
                for j in (i + 1)..l.nodes.len() {
                    let (a, b) = (&l.nodes[i], &l.nodes[j]);
                    let ox = a.x < b.right() && b.x < a.right();
                    let oy = a.y < b.bottom() && b.y < a.bottom();
                    assert!(!(ox && oy), "overlap with numbering in {kind:?}");
                }
            }
        }

        let svg = to_svg(&ed.map);
        assert!(svg.contains("1.1"));

        // JSON round-trip preserves numbering & cloze
        let back = MindMap::from_file(&ed.map.file_json()).unwrap();
        assert_eq!(back.numbering, NumberingKind::Decimal);
        assert!(back.find(&sub).unwrap().cloze);

        // Inline cloze parsing (`{{...}}`) and Presentation Mode helpers
        let (disp, spans) = parse_inline_clozes("HTTP 基于 {{TCP}}，端口 {{80}}");
        assert_eq!(disp, "HTTP 基于 TCP，端口 80");
        assert_eq!(spans.len(), 2);
        assert_eq!(&disp[spans[0].start..spans[0].end], "TCP");
        assert_eq!(&disp[spans[1].start..spans[1].end], "80");
        assert_eq!(strip_inline_clozes("无挖空"), "无挖空");

        ed.set_text(&sub, "核心原理是 {{双向链表}} 与 {{哈希表}}".into());
        let items = ed.map.inline_cloze_items();
        assert_eq!(items, vec![(sub.clone(), 0), (sub.clone(), 1)]);

        let order = ed.map.presentation_order();
        assert_eq!(order[0], "root");
        assert!(order.contains(&sub));
        assert_eq!(ed.map.ancestor_path(&sub), vec!["root".to_string(), "n1".to_string(), sub.clone()]);
        let pfocus = ed.map.presentation_focus_set("n1");
        assert!(pfocus.contains("root") && pfocus.contains("n1") && pfocus.contains(&sub) && !pfocus.contains("n2"));
    }

    #[test]
    fn drill_down_depth_expand_balance_and_find_replace() {
        let mut ed = MindMapEditor::new(MindMap::starter("总览"));
        let l2 = ed.add_child("n1", "模块 Alpha").unwrap();
        let l3 = ed.add_child(&l2, "细节 alpha 实现").unwrap();
        ed.toggle_tag(&l2, "后端");
        ed.toggle_tag(&l3, "P0");
        assert_eq!(ed.map.all_tags(), vec!["后端", "P0"]);

        // Drill-down layout centered on n1
        let drilled = compute_from(&ed.map, Some("n1"), &ApproxMeasure);
        assert_eq!(drilled.nodes.len(), 3);
        assert_eq!(drilled.node("n1").unwrap().depth, 0);
        assert!(drilled.node("n2").is_none());

        // Expand to depth 1 collapses n1 (hiding l2 & l3); depth 2 reveals l2 but hides l3
        assert!(ed.expand_to_depth(1));
        assert!(!ed.map.is_visible(&l2));
        assert!(ed.expand_to_depth(2));
        assert!(ed.map.is_visible(&l2));
        assert!(!ed.map.is_visible(&l3));
        assert!(ed.expand_to_depth(3));
        assert!(ed.map.is_visible(&l3));

        // Balance sides resets manual left/right overrides
        ed.map.root.children[0].side = Some(Side::Left);
        ed.map.root.children[1].side = Some(Side::Left);
        assert!(ed.balance_sides());
        assert!(ed.map.root.children.iter().all(|c| c.side.is_none()));

        // Find & replace (single node + replace_all with single undo step)
        assert_eq!(ed.search_nodes("alpha").len(), 2);
        assert!(ed.replace_in_node(&l2, "alpha", "Beta"));
        assert_eq!(ed.map.find(&l2).unwrap().text, "模块 Beta");
        assert_eq!(ed.replace_all("alpha", "Beta"), 1);
        assert_eq!(ed.map.find(&l3).unwrap().text, "细节 Beta 实现");
        assert!(ed.undo());
        assert_eq!(ed.map.find(&l3).unwrap().text, "细节 alpha 实现");
    }

    #[test]
    fn new_layouts_chinese_numbering_callouts_templates_and_freemind() {
        // Chinese numbering + per-branch override
        assert_eq!(NumberingKind::Chinese.format(&[1]), Some("一.".into()));
        assert_eq!(NumberingKind::Chinese.format(&[12]), Some("十二.".into()));
        assert_eq!(NumberingKind::Chinese.format(&[25]), Some("二十五.".into()));

        let mut ed = MindMapEditor::new(MindMap::starter("进阶导图"));
        let sub = ed.add_child("n1", "子项 A").unwrap();
        let sub2 = ed.add_child("n1", "子项 B").unwrap();
        assert!(ed.set_numbering(NumberingKind::Chinese));
        assert!(ed.set_branch_numbering("n1", Some(NumberingKind::Alpha)));
        assert!(ed.set_callout("n1", Some("重点关注".into())));
        assert!(ed.set_selected_fill_color(Some("#fef3c7".into())));
        assert!(ed.set_selected_text_color(Some("#92400e".into())));
        assert!(ed.toggle_selected_italic());
        assert!(ed.toggle_selected_strikethrough());
        assert!(ed.set_selected_font_size(Some(FontSize::Large)));
        assert!(ed.set_node_max_width(&sub2, Some(340)));
        assert!(ed.set_canvas_bg(CanvasBg::Warm));
        assert!(ed.set_grid_style(GridStyle::Grid));

        let rid = ed.add_relationship("n1", "n2", Some("联动".into())).unwrap();
        assert!(ed.toggle_relationship_dashed(&rid));
        assert!(ed.toggle_relationship_bidirectional(&rid));
        assert!(ed.set_relationship_color(&rid, Some("#e11d48".into())));
        assert!(ed.set_relationship_ctrl_offset(&rid, Some([15., -25.])));

        // Verify Tree, Brace, Matrix layouts have zero overlapping nodes
        for kind in [LayoutKind::Tree, LayoutKind::Brace, LayoutKind::Matrix] {
            ed.set_layout(kind);
            let lay = compute(&ed.map, &ApproxMeasure);
            assert_eq!(lay.nodes.len(), ed.map.node_count());
            assert_eq!(lay.callouts.len(), 1);
            assert_eq!(lay.node("n1").unwrap().number.as_deref(), Some("一."));
            assert_eq!(lay.node(&sub).unwrap().number.as_deref(), Some("A."));
            for i in 0..lay.nodes.len() {
                for j in (i + 1)..lay.nodes.len() {
                    let (a, b) = (&lay.nodes[i], &lay.nodes[j]);
                    let ox = a.x < b.right() && b.x < a.right();
                    let oy = a.y < b.bottom() && b.y < a.bottom();
                    assert!(!(ox && oy), "overlap in {kind:?} between {} and {}", a.id, b.id);
                }
            }
            if kind == LayoutKind::Matrix {
                let root = lay.node("root").unwrap();
                let mf = lay.matrix_frame.as_ref().expect("matrix layout produces outer table frame");
                assert!(mf.rect[1] > root.bottom(), "matrix frame sits cleanly below root");
                assert!(mf.col0_w > 0. && mf.col0_w < mf.rect[2]);
                assert!(lay.matrix_dividers.iter().all(|d| (d[0] - mf.rect[0]).abs() < 0.5 && (d[2] - (mf.rect[0] + mf.rect[2])).abs() < 0.5));
            }
        }

        // Transparent SVG omits background rect
        let svg_tr = to_svg_transparent(&ed.map);
        assert!(!svg_tr.contains("fill=\"#fffce8\"") && svg_tr.contains("重点关注"));

        // Rich Markdown export
        ed.set_link(&sub, Some("https://quiet.md".into()));
        ed.set_note(&sub, Some("补充说明".into()));
        let md_doc = to_markdown_doc(&ed.map);
        assert!(md_doc.contains("[子项 A](https://quiet.md)") && md_doc.contains("> 补充说明") && md_doc.contains("*(重点关注)*"));

        // FreeMind .mm XML import
        let mm = r#"<map version="1.0.1">
            <node TEXT="项目规划">
                <node TEXT="阶段一" POSITION="right" LINK="https://example.com">
                    <icon BUILTIN="full-1"/>
                    <richcontent TYPE="NOTE"><html><body><p>核心备注</p></body></html></richcontent>
                </node>
                <node TEXT="阶段二" POSITION="left"><icon BUILTIN="button_ok"/></node>
            </node>
        </map>"#;
        let parsed = from_freemind(mm, "fallback").unwrap();
        assert_eq!(parsed.root.text, "项目规划");
        assert_eq!(parsed.root.children.len(), 2);
        assert_eq!(parsed.root.children[0].priority, Some(1));
        assert_eq!(parsed.root.children[0].link.as_deref(), Some("https://example.com"));
        assert_eq!(parsed.root.children[0].note.as_deref(), Some("核心备注"));
        assert_eq!(parsed.root.children[1].todo, Some(true));
    }

    #[test]
    fn inline_rich_text_tags_inline_notes_hide_completed_and_image_display() {
        // 1. Inline rich text + nesting + clozes + inline #tags
        let raw = "学习 ==**核心原理**== 与 [r:{{所有权}}] __借用__ ~~旧写法~~ #重点 #Rust C# #node:n1";
        let parsed = parse_inline_rich(raw);
        assert_eq!(parsed.plain, "学习 核心原理 与 所有权 借用 旧写法 #重点 #Rust C# #node:n1");
        assert_eq!(parsed.clozes.len(), 1);
        assert_eq!(&parsed.plain[parsed.clozes[0].start..parsed.clozes[0].end], "所有权");
        assert_eq!(parsed.inline_tags, vec!["重点".to_string(), "Rust".to_string()]);
        assert_eq!(inline_cloze_count(raw), 1);
        assert!(parsed.spans.iter().any(|sp| sp.style.bold && sp.style.highlight.is_some() && &parsed.plain[sp.start..sp.end] == "核心原理"));
        assert!(parsed.spans.iter().any(|sp| sp.style.color == Some(InlineColor::Red) && sp.style.cloze_index == Some(0)));
        assert!(parsed.spans.iter().any(|sp| sp.style.underline && &parsed.plain[sp.start..sp.end] == "借用"));
        assert!(parsed.spans.iter().any(|sp| sp.style.strikethrough && &parsed.plain[sp.start..sp.end] == "旧写法"));
        assert!(parsed.spans.iter().any(|sp| sp.style.is_tag && sp.tag.as_deref() == Some("重点")));

        // 2. Map-wide tag collection includes both explicit tags and inline #tags
        let mut ed = MindMapEditor::new(MindMap::starter("读书笔记"));
        let n1 = "n1";
        assert!(ed.set_text(n1, "掌握 [r:第一性原理] #精华".into()));
        assert!(ed.toggle_tag("n2", "行动"));
        let tags = ed.map.all_tags();
        assert!(tags.contains(&"精华".to_string()) && tags.contains(&"行动".to_string()));
        assert!(ed.map.find(n1).unwrap().has_tag("精华"));
        // Search works against clean rich text & notes
        assert!(ed.set_note(n1, Some("这是节点下方的内联描述说明".into())));
        assert_eq!(ed.search_nodes("第一性原理"), vec![n1.to_string()]);
        assert_eq!(ed.search_nodes("内联描述"), vec![n1.to_string()]);

        // 3. Inline notes toggle increases box height and produces clickable note_rect + SVG output
        let lay_without_notes = compute(&ed.map, &ApproxMeasure);
        let h_before = lay_without_notes.node(n1).unwrap().h;
        assert!(lay_without_notes.node(n1).unwrap().note_rect().is_none());

        assert!(ed.toggle_show_notes());
        let lay_with_notes = compute(&ed.map, &ApproxMeasure);
        let nb = lay_with_notes.node(n1).unwrap();
        assert!(nb.h > h_before);
        let nr = nb.note_rect().expect("inline note rect expected");
        assert_eq!(lay_with_notes.hit_note(nr[0] + 4., nr[1] + 4.).map(|x| x.id.as_str()), Some(n1));
        let svg = to_svg(&ed.map);
        assert!(svg.contains("内联描述说明") && svg.contains("#dc2626"));

        // 4. Hide completed todos prunes done nodes cleanly and preserves count
        assert!(ed.cycle_todo("n2"));
        assert!(ed.toggle_todo_checked("n2"));
        assert_eq!(ed.map.completed_todo_count(), 1);
        assert!(ed.toggle_hide_completed());
        let lay_hidden = compute(&ed.map, &ApproxMeasure);
        assert!(lay_hidden.node("n2").is_none());
        assert_eq!(lay_hidden.nodes.len(), ed.map.node_count() - 1);
        assert!(ed.toggle_hide_completed());
        assert!(compute(&ed.map, &ApproxMeasure).node("n2").is_some());

        // 5. ImageDisplayMode: Normal -> Compact -> Hidden badge (still hit-testable!)
        let img = NodeImage { data_url: "data:image/png;base64,iVBOR".into(), width: 320, height: 200, scale_pct: None };
        assert!(ed.set_node_image("n3", Some(img)));
        let lay_norm = compute(&ed.map, &ApproxMeasure);
        let r_norm = lay_norm.node("n3").unwrap().image_rect().unwrap();
        assert!(ed.set_image_display(ImageDisplayMode::Compact));
        let lay_comp = compute(&ed.map, &ApproxMeasure);
        let r_comp = lay_comp.node("n3").unwrap().image_rect().unwrap();
        assert!(r_comp[2] < r_norm[2] && r_comp[3] < r_norm[3]);
        assert!(ed.set_image_display(ImageDisplayMode::Hidden));
        let lay_hid = compute(&ed.map, &ApproxMeasure);
        let nb_hid = lay_hid.node("n3").unwrap();
        assert!(nb_hid.image_rect().is_none());
        let br = nb_hid.image_badge_rect().expect("hidden image badge expected");
        assert_eq!(lay_hid.hit_image(br[0] + 4., br[1] + 4.).map(|x| x.id.as_str()), Some("n3"));

        // 6. JSON round-trip preserves all new display fields
        let back = MindMap::from_file(&ed.map.file_json()).unwrap();
        assert_eq!(back, ed.map);
    }

    #[test]
    fn fingerprint_tracks_style_canvas_and_svg_parity() {
        let mut ed = MindMapEditor::new(MindMap::starter("导出与指纹"));
        let fp0 = ed.map.fingerprint();

        // Changing canvas bg, grid, node shape, font size, relationship label must change fingerprint
        ed.set_canvas_bg(CanvasBg::Warm);
        let fp1 = ed.map.fingerprint();
        assert_ne!(fp0, fp1);

        ed.set_grid_style(GridStyle::Grid);
        let fp2 = ed.map.fingerprint();
        assert_ne!(fp1, fp2);

        ed.select("n1");
        ed.set_selected_shape(Some(NodeShape::Pill));
        let fp3 = ed.map.fingerprint();
        assert_ne!(fp2, fp3);

        ed.set_selected_font_size(Some(FontSize::Large));
        let fp4 = ed.map.fingerprint();
        assert_ne!(fp3, fp4);

        // Highlight span + bidirectional labeled relationship export cleanly to SVG
        ed.set_text("n1", "普通 ==高亮重点== 尾部".into());
        let rel_id = ed.add_relationship("n1", "n2", Some("双向依赖".into())).unwrap();
        ed.toggle_relationship_bidirectional(&rel_id);
        let fp5 = ed.map.fingerprint();
        assert_ne!(fp4, fp5);

        let svg = to_svg(&ed.map);
        assert!(svg.contains("fill=\"#fef08a\""), "expected yellow highlight rect in SVG");
        assert!(svg.contains("双向依赖"), "expected relationship label in SVG");
        assert!(svg.matches("stroke-linejoin=\"round\"").count() >= 2, "expected bidirectional arrowheads in SVG");
    }

    #[test]
    fn root_can_collapse_and_editing_layout_measures_raw_markup() {
        let mut ed = MindMapEditor::new(MindMap::starter("中心主题"));
        let lay_open = compute(&ed.map, &ApproxMeasure);
        let root_box = lay_open.node("root").unwrap();
        assert!(root_box.badge_center().is_some(), "root with children should expose collapse badge");
        assert!(lay_open.nodes.len() > 1);

        // Collapse root -> hides all level-1 branches and keeps root visible with hidden_count
        assert!(ed.toggle_collapse("root"));
        let lay_collapsed = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay_collapsed.nodes.len(), 1);
        let root_col = lay_collapsed.node("root").unwrap();
        assert!(root_col.collapsed && root_col.hidden_count == 3);
        assert!(ed.map.is_visible("root") && !ed.map.is_visible("n1"));

        // LogicLeft puts root's badge on its left side
        ed.set_layout(LayoutKind::LogicLeft);
        let lay_left = compute(&ed.map, &ApproxMeasure);
        let r_left = lay_left.node("root").unwrap();
        assert!(r_left.badge_center().unwrap()[0] < r_left.x);

        // Expand root again
        assert!(ed.toggle_collapse("root"));
        assert!(compute(&ed.map, &ApproxMeasure).nodes.len() > 1);

        // Editing layout measures raw inline syntax rather than stripped text
        ed.set_text("n1", "**重点** ==高亮== {{挖空词}}".into());
        let normal_w = compute_from(&ed.map, None, &ApproxMeasure).node("n1").unwrap().w;
        let editing_w = compute_editing(&ed.map, None, Some("n1"), &ApproxMeasure).node("n1").unwrap().w;
        assert!(editing_w > normal_w, "editing layout should reserve space for raw inline syntax");
    }

    #[test]
    fn node_table_crud_gfm_layout_hit_test_and_svg() {
        let mut ed = MindMapEditor::new(MindMap::starter("产品对比"));
        let fp0 = ed.map.fingerprint();
        assert!(ed.insert_default_table("n1", 2, 2));
        assert_ne!(ed.map.fingerprint(), fp0);
        assert!(ed.set_table_cell("n1", 0, 0, "维度".into()));
        assert!(ed.set_table_cell("n1", 0, 1, "得分".into()));
        assert!(ed.set_table_cell("n1", 1, 0, "性能".into()));
        assert!(ed.set_table_cell("n1", 1, 1, "98".into()));
        assert!(ed.cycle_table_col_align("n1", 1)); // Center
        assert!(ed.cycle_table_col_align("n1", 1)); // Right
        assert!(ed.add_table_row("n1", Some(1)));
        assert!(ed.set_table_cell("n1", 2, 0, "易用性".into()));
        assert!(ed.add_table_col("n1", Some(1)));
        assert_eq!(ed.map.find("n1").unwrap().table.as_ref().unwrap().nrows(), 3);
        assert_eq!(ed.map.find("n1").unwrap().table.as_ref().unwrap().ncols(), 3);
        assert!(ed.remove_table_col("n1", 2));
        assert!(ed.remove_table_row("n1", 2));

        // GFM Markdown round-trip & document Markdown export
        let gfm = ed.map.find("n1").unwrap().table.as_ref().unwrap().to_gfm_markdown();
        assert!(gfm.contains("| 维度 | 得分 |") && gfm.contains("---:") && gfm.contains("| 性能 | 98 |"));
        let parsed = NodeTable::from_gfm_markdown(&gfm).expect("parse GFM table");
        assert_eq!(&parsed, ed.map.find("n1").unwrap().table.as_ref().unwrap());
        assert!(to_markdown_doc(&ed.map).contains("| 维度 | 得分 |"));

        // Layout sizing, cell hit-test, SVG export, and JSON round-trip
        let lay = compute(&ed.map, &ApproxMeasure);
        let n1 = lay.node("n1").unwrap();
        let [cx, cy, cw, ch] = n1.table_cell_rect(1, 1).expect("cell (1,1) rect");
        let hit = lay.hit_table_cell(cx + cw * 0.5, cy + ch * 0.5).expect("hit cell (1,1)");
        assert_eq!((hit.0.id.as_str(), hit.1, hit.2), ("n1", 1, 1));
        assert!(to_svg(&ed.map).contains("性能") && to_svg(&ed.map).contains("98"));
        assert!(ed.map.plain_text().contains("性能"));

        // Merge / unmerge, header_col, bg, valign, row/col reorder, and manual col_widths
        assert!(ed.insert_table_row_at("n1", 2));
        assert!(ed.set_table_cell("n1", 2, 0, "稳定".into()));
        assert!(ed.set_table_cell("n1", 2, 1, "99".into()));
        assert!(ed.move_table_row("n1", 2, -1));
        assert_eq!(ed.map.find("n1").unwrap().table.as_ref().unwrap().cell(1, 0), "稳定");
        assert!(ed.merge_table_cells("n1", (1, 0), (2, 0)));
        assert!(!ed.move_table_row("n1", 1, 1), "cannot swap rows across a vertical merge");
        assert!(ed.toggle_table_header_col("n1"));
        assert!(ed.set_table_cells_bg("n1", (1, 0), (1, 0), Some("light-blue".into())));
        assert!(ed.cycle_table_cells_valign("n1", (1, 0), (1, 0))); // Middle
        assert!(ed.set_table_col_width("n1", 0, Some(150)));
        let lay_m = compute(&ed.map, &ApproxMeasure);
        let n1_m = lay_m.node("n1").unwrap();
        let [mcx, mcy, mcw, mch] = n1_m.table_cell_rect(2, 0).expect("covered slot resolves to origin");
        assert!(mch >= 52., "merged 2-row cell spans both rows");
        let mhit = lay_m.hit_table_cell(mcx + mcw * 0.5, mcy + mch * 0.75).expect("hit lower half of merged cell");
        assert_eq!((mhit.0.id.as_str(), mhit.1, mhit.2), ("n1", 1, 0));
        assert!(ed.unmerge_table_cell("n1", 1, 0));
        assert!(!ed.map.find("n1").unwrap().table.as_ref().unwrap().cell_ref(1, 0).unwrap().is_merged());

        let back = MindMap::from_file(&ed.map.file_json()).unwrap();
        assert_eq!(back, ed.map);

        // Legacy string-grid table JSON remains backward-compatible
        let legacy_json = r#"{"rows":[["列 1","列 2"],["内容",""]],"header_row":true}"#;
        let legacy_tbl: NodeTable = serde_json::from_str(legacy_json).expect("deserialize legacy table");
        assert_eq!(legacy_tbl.cell(0, 0), "列 1");
        assert_eq!(legacy_tbl.cell(0, 1), "列 2");
        assert_eq!(legacy_tbl.cell(1, 0), "内容");
        assert!(legacy_tbl.header_row);

        // Merge-aware Tab / Shift+Tab / Enter cell navigation, clear_table_cells undo, and wide-node table fill
        let mut ed2 = MindMapEditor::new(MindMap::single("表导航"));
        let tid = ed2.add_child("root", "宽表节点").unwrap();
        assert!(ed2.insert_default_table(&tid, 3, 3));
        assert!(ed2.set_table_cell(&tid, 0, 0, "合并头".into()));
        assert!(ed2.set_table_cell(&tid, 0, 2, "右格".into()));
        assert!(ed2.merge_table_cells(&tid, (0, 0), (1, 1)));
        let t2 = ed2.map.find(&tid).unwrap().table.as_ref().unwrap();
        assert_eq!(t2.next_cell(0, 0), Some((0, 2)), "Tab skips horizontally covered slot (0,1)");
        assert_eq!(t2.next_cell(0, 2), Some((1, 2)), "Tab skips covered slots (1,0) and (1,1)");
        assert_eq!(t2.prev_cell(1, 2), Some((0, 2)));
        assert_eq!(t2.prev_cell(0, 2), Some((0, 0)));
        assert_eq!(t2.cell_below(0, 0), Some((2, 0)), "Enter jumps past rowspan=2");
        assert!(ed2.clear_table_cells(&tid, (0, 0), (0, 2)));
        assert_eq!(ed2.map.find(&tid).unwrap().table.as_ref().unwrap().cell(0, 0), "");
        assert_eq!(ed2.map.find(&tid).unwrap().table.as_ref().unwrap().cell(0, 2), "");
        assert!(ed2.undo());
        assert_eq!(ed2.map.find(&tid).unwrap().table.as_ref().unwrap().cell(0, 0), "合并头\n列 2");
        assert!(ed2.set_node_max_width(&tid, Some(420)));
        let lay_w = compute(&ed2.map, &ApproxMeasure);
        let nb_w = lay_w.node(&tid).unwrap();
        let [_, _, tw_fill, _] = nb_w.table_rect().unwrap();
        assert!(tw_fill >= 418., "auto table columns stretch to fill wide node: got {tw_fill}");
    }

    #[test]
    fn study_card_layout_bullets_multicolor_highlights_outline_and_markdown() {
        let mut ed = MindMapEditor::new(MindMap::single("知识卡片测试"));
        let cid = ed.add_child("root", "运维过程-系统容量管理主要活动").unwrap();
        assert!(ed.toggle_card_shape(&cid));
        let body = "◆ 容量管理流程所涉及的活动主要包括：\n\
                    - [r:==g:监控业务活动模式和服务级别计划==]，生成定期与临时报告。\n\
                    - 正确理解客户==g:当前和未来==对IT==g:资源的需求==。\n\
                    - [r:==g:先采取提高服务和组件绩效的活动==。]";
        assert!(ed.set_note(&cid, Some(body.into())));

        // Pre-parsed card body lines & multi-color highlights
        let lay = compute(&ed.map, &ApproxMeasure);
        let nb = lay.node(&cid).unwrap();
        assert!(nb.is_card());
        assert_eq!(nb.card_body_lines.len(), 4);
        assert_eq!(nb.card_body_lines[0].bullet, CardBulletKind::Diamond);
        assert_eq!(nb.card_body_lines[1].bullet, CardBulletKind::Dot);
        assert_eq!(nb.card_body_lines[1].bullet_color, None);
        assert!(nb.card_body_lines[1].parsed.spans.iter().any(|sp| sp.style.highlight == Some(HighlightColor::Green)));
        assert!(nb.card_header_rect().is_some());
        assert!(nb.card_toggle_rect().is_some());
        let expanded_h = nb.h;
        assert!(expanded_h > nb.card_header_h + 40.);

        // Folding card body hides body & shrinks card to header band height
        assert!(ed.toggle_card_collapsed(&cid));
        let lay_fold = compute(&ed.map, &ApproxMeasure);
        let nb_fold = lay_fold.node(&cid).unwrap();
        assert!(nb_fold.card_collapsed);
        assert!(nb_fold.card_body_text_rect().is_none());
        assert!((nb_fold.h - nb_fold.card_header_h).abs() < 1.0);
        assert!(ed.toggle_card_collapsed(&cid));

        // Lossless Outline Mode round-trip preserves Card shape, green highlight, and red text in note!
        let (doc, mapping) = mindmap_to_outline_doc(&ed.map);
        let synced = sync_outline_to_mindmap(&ed.map, &doc, &mapping);
        let sn = synced.find(&cid).unwrap();
        assert_eq!(sn.shape, Some(NodeShape::Card));
        let sn_note = sn.note.as_deref().unwrap();
        assert!(sn_note.contains("==g:") && sn_note.contains("[r:"), "synced note kept rich marks: {sn_note}");

        // Markdown export stays clean standard Markdown (no `==g:` or `[r:` leaks)
        let md = to_markdown_doc(&ed.map);
        assert!(md.contains("运维过程-系统容量管理主要活动"));
        assert!(!md.contains("==g:") && !md.contains("[r:"));

        // SVG export includes green highlight `#98f5a8` and card body text
        let svg = to_svg(&ed.map);
        assert!(svg.contains("#98f5a8") && svg.contains("监控业务活动模式"));

        // Native Quiet.md Markdown parser reuse: headings, nested lists, todos, quotes, code blocks, dividers, inline code
        let md_cid = ed.add_child("root", "Markdown 知识卡片").unwrap();
        assert!(ed.toggle_card_shape(&md_cid));
        let md_body = concat!(
            "## 核心步骤\n",
            "1. 使用 `markdown_to_blocks` 解析\n",
            "    - 嵌套子项 ==g:零重复代码==\n",
            "- [x] 已完成任务\n",
            "- [ ] 待办任务\n",
            "> 复用 Quiet.md 原生解析器\n",
            "---\n",
            "```rust\n",
            "let ok = true;\n",
            "```",
        );
        assert!(ed.set_card_fields(&md_cid, "Markdown 知识卡片".into(), Some(md_body.into()), false));
        let lay_md = compute(&ed.map, &ApproxMeasure);
        let nb_md = lay_md.node(&md_cid).unwrap();
        assert!(nb_md.card_edit_rect().is_some());
        let kinds: Vec<CardBulletKind> = nb_md.card_body_lines.iter().map(|l| l.bullet).collect();
        assert!(kinds.contains(&CardBulletKind::Heading(2)), "got kinds: {kinds:?}");
        assert!(kinds.contains(&CardBulletKind::Ordered(1)), "got kinds: {kinds:?}");
        assert!(kinds.contains(&CardBulletKind::Todo(true)), "got kinds: {kinds:?}");
        assert!(kinds.contains(&CardBulletKind::Todo(false)), "got kinds: {kinds:?}");
        assert!(kinds.contains(&CardBulletKind::Quote), "got kinds: {kinds:?}");
        assert!(kinds.contains(&CardBulletKind::Divider), "got kinds: {kinds:?}");
        assert!(kinds.contains(&CardBulletKind::Code), "got kinds: {kinds:?}");
        assert!(nb_md.card_body_lines.iter().any(|l| l.indent_level >= 1), "nested list should carry indent_level >= 1");
        assert!(nb_md.card_body_lines.iter().any(|l| l.parsed.spans.iter().any(|sp| sp.style.code)));

        // Card drawer Document round-trip (card_node_to_doc <-> doc_to_card_node_fields)
        let card_node = ed.map.find(&md_cid).unwrap();
        let card_doc = card_node_to_doc(card_node);
        let (rt_title, rt_body) = doc_to_card_node_fields(&card_doc);
        assert_eq!(rt_title, "Markdown 知识卡片");
        let rt_body = rt_body.expect("card body preserved");
        assert!(rt_body.contains("## 核心步骤") && rt_body.contains("`markdown_to_blocks`") && rt_body.contains("==g:零重复代码=="), "round-tripped body: {rt_body}");
        assert!(rt_body.contains("- [x] 已完成任务") && rt_body.contains("> 复用 Quiet.md 原生解析器") && rt_body.contains("---"));

        // Coalesced card drawer edits fold into a single MindMap undo step
        assert!(ed.set_card_fields(&md_cid, "Markdown 知识卡片 v2".into(), Some(rt_body.clone()), false));
        assert!(ed.set_card_fields(&md_cid, "Markdown 知识卡片 v3".into(), Some(rt_body), true));
        assert_eq!(ed.map.find(&md_cid).unwrap().text, "Markdown 知识卡片 v3");
        assert!(ed.undo());
        assert_eq!(ed.map.find(&md_cid).unwrap().text, "Markdown 知识卡片");
    }

    #[test]
    fn attachments_bidirectional_links_layout_hit_test_outline_and_markdown() {
        let mut ed = MindMapEditor::new(MindMap::single("附件关联测试"));
        let n1 = ed.add_child("root", "系统容量管理").unwrap();
        let n2 = ed.add_child("root", "运维安全规范").unwrap();
        assert!(ed.toggle_card_shape(&n1));
        assert!(ed.set_note(&n1, Some("◆ 核心活动要点".into())));

        // Add external PDF + internal library note (with dedup by path)
        let pdf_id = ed.add_attachment("运维手册.pdf".into(), ".assets/files/u1/运维手册.pdf".into(), MapAttachmentKind::External);
        assert_eq!(ed.add_attachment("重复.pdf".into(), ".assets/files/u1/运维手册.pdf".into(), MapAttachmentKind::External), pdf_id);
        let note_id = ed.add_attachment("安全架构笔记".into(), "安全架构笔记.md".into(), MapAttachmentKind::LibraryNote);

        // Link nodes with page anchors + reverse lookup
        assert!(ed.link_node_attachment(&n1, &pdf_id, Some(12), None));
        assert!(ed.link_node_attachment(&n1, &note_id, None, None));
        assert!(ed.link_node_attachment(&n2, &pdf_id, Some(25), None));
        let refs_all = ed.map.nodes_for_attachment(&pdf_id, None);
        assert_eq!(refs_all.len(), 2);
        assert_eq!(ed.map.nodes_for_attachment(&pdf_id, Some(12)).len(), 1);

        // Layout pre-computes attachment pills & hit-tests cleanly
        let lay = compute(&ed.map, &ApproxMeasure);
        let nb1 = lay.node(&n1).unwrap();
        let rects = nb1.attachment_rects();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].0.label, "运维手册.pdf · P.12");
        assert!(!rects[0].0.is_library_note);
        assert!(rects[1].0.is_library_note);
        let [px, py, pw, ph] = rects[0].1;
        let hit = lay.hit_attachment(px + pw * 0.5, py + ph * 0.5).expect("hit attachment pill");
        assert_eq!(hit.0.id, n1);
        assert_eq!(hit.1.attachment_id, pdf_id);
        assert_eq!(hit.1.page, Some(12));

        // Add card directly from attachment page
        let card_id = ed.add_card_from_attachment(&n2, "运维手册 · P.26".into(), None, &pdf_id, Some(26)).unwrap();
        let card_n = ed.map.find(&card_id).unwrap();
        assert_eq!(card_n.shape, Some(NodeShape::Card));
        assert_eq!(card_n.attachments.len(), 1);
        assert_eq!(card_n.attachments[0].page, Some(26));

        // Lossless Outline Mode round-trip preserves both map attachments and node attachment refs
        let (doc, mapping) = mindmap_to_outline_doc(&ed.map);
        let synced = sync_outline_to_mindmap(&ed.map, &doc, &mapping);
        assert_eq!(synced.attachments.len(), 2);
        assert_eq!(synced.find(&n1).unwrap().attachments.len(), 2);

        // Markdown & SVG export include attachment references cleanly
        let md = to_markdown_doc(&ed.map);
        assert!(md.contains("[运维手册.pdf (P.12)](.assets/files/u1/运维手册.pdf)"));
        assert!(md.contains("[安全架构笔记](安全架构笔记.md)"));
        let svg = to_svg(&ed.map);
        assert!(svg.contains("运维手册.pdf · P.12"));

        // Removing an attachment cleans up every node reference cleanly
        assert!(ed.remove_attachment(&pdf_id));
        assert!(ed.map.attachment(&pdf_id).is_none());
        assert_eq!(ed.map.find(&n1).unwrap().attachments.len(), 1);
        assert!(ed.map.find(&n2).unwrap().attachments.is_empty());

        // MarginNote-style multi-card merge: deduplicates attachments & tags, merges bodies, 1 undo step
        let pdf2 = ed.add_attachment("教材.pdf".into(), ".assets/files/u2/教材.pdf".into(), MapAttachmentKind::External);
        let m1 = ed.add_child("root", "容量监控").unwrap();
        let m2 = ed.add_child("root", "容量规划").unwrap();
        assert!(ed.toggle_card_shape(&m1));
        assert!(ed.set_note(&m1, Some("- 监控业务模式".into())));
        assert!(ed.link_node_attachment(&m1, &pdf2, Some(3), None));
        assert!(ed.set_note(&m2, Some("- 制订容量计划".into())));
        assert!(ed.link_node_attachment(&m2, &pdf2, Some(5), None));
        assert!(ed.toggle_tag(&m2, "高频"));
        ed.set_selection(vec![m1.clone(), m2.clone()]);
        assert_eq!(ed.merge_selected_cards(), Some(m1.clone()));
        assert!(ed.map.find(&m2).is_none());
        let merged = ed.map.find(&m1).unwrap();
        assert_eq!(merged.shape, Some(NodeShape::Card));
        assert!(merged.note.as_deref().unwrap().contains("监控业务模式"));
        assert!(merged.note.as_deref().unwrap().contains("制订容量计划"));
        assert_eq!(merged.attachments.len(), 2);
        assert!(merged.tags.contains(&"高频".to_string()));
        assert!(ed.undo());
        assert!(ed.map.find(&m2).is_some());

        // Subtree standalone SVG export
        let sub_svg = to_svg_subtree(&ed.map, &m1, false).expect("subtree svg");
        assert!(sub_svg.contains("容量监控") && !sub_svg.contains("容量规划"));
    }

    #[test]
    fn universal_cloze_and_wysiwyg_export() {
        let mut map = MindMap::single("{{RootTitle}} 总览");
        map.show_notes = true;
        let mut ed = MindMapEditor::new(map);
        let c1 = ed.add_child("root", "卡片标题 {{TitleBlank}}").unwrap();
        assert!(ed.toggle_card_shape(&c1));
        assert!(ed.set_note(&c1, Some("- 第一行 {{CardBlankOne}}\n- 第二行 =={{CardBlankTwo}}==".into())));
        let mut tbl = NodeTable::new(2, 2);
        tbl.set_cell(0, 0, "指标".into());
        tbl.set_cell(0, 1, "{{HeaderBlank}}".into());
        tbl.set_cell(1, 0, "结果".into());
        tbl.set_cell(1, 1, "核心 {{CellBlank}} 值".into());
        assert!(ed.set_node_table(&c1, Some(tbl)));
        assert!(ed.set_callout(&c1, Some("提示 {{CalloutBlank}}".into())));
        assert!(ed.set_boundary_label(&c1, Some("范围 {{BoundaryBlank}}".into())));
        let c1_child = ed.add_child(&c1, "子节点").unwrap();
        assert!(ed.set_note(&c1_child, Some("备注 {{InlineNoteBlank}}".into())));
        assert!(ed.set_summary(&c1, Some("汇总 {{SummaryBlank}}".into())));
        let rel_id = ed.add_relationship("root", &c1, Some("关联 {{RelBlank}}".into())).unwrap();

        let node_c1 = ed.map.find(&c1).unwrap();
        assert_eq!(node_c1.text_cloze_count(), 1);
        assert_eq!(node_c1.note_cloze_count(), 2);
        assert_eq!(node_c1.table_cloze_count(), 2);
        assert_eq!(node_c1.callout_cloze_count(), 1);
        assert_eq!(node_c1.boundary_cloze_count(), 1);
        assert_eq!(node_c1.summary_cloze_count(), 1);
        assert_eq!(node_c1.total_inline_cloze_count(), 8);
        assert!(node_c1.has_any_inline_cloze());

        // Layout assigns strictly non-overlapping sequential cloze bases
        let lay = compute(&ed.map, &ApproxMeasure);
        let nb1 = lay.node(&c1).unwrap();
        assert_eq!(nb1.note_cloze_base, 1);
        assert_eq!(nb1.table_cloze_base, 3);
        assert_eq!(nb1.callout_cloze_base, 5);
        assert_eq!(nb1.boundary_cloze_base, 6);
        assert_eq!(nb1.summary_cloze_base, 7);

        // Total inline cloze items = 1 (root) + 8 (c1) + 1 (c1_child note) + 1 (rel) = 11
        let items = ed.map.inline_cloze_items();
        assert_eq!(items.len(), 11);
        assert!(items.contains(&(MindMap::rel_cloze_key(&rel_id), 0)));

        // Normal SVG export (cloze = None) shows ALL full answers cleanly
        let svg_normal = to_svg(&ed.map);
        for ans in [
            "RootTitle", "TitleBlank", "CardBlankOne", "CardBlankTwo",
            "HeaderBlank", "CellBlank", "CalloutBlank", "BoundaryBlank",
            "SummaryBlank", "InlineNoteBlank", "RelBlank",
        ] {
            assert!(svg_normal.contains(ans), "normal SVG should contain {ans}");
        }

        // Cloze SVG export with ONLY CardBlankTwo (index 2) & CellBlank (index 4) revealed:
        // every other secret answer MUST be absent from the SVG source and replaced by dashed '?' pills!
        let mut revealed = std::collections::HashSet::new();
        revealed.insert((c1.clone(), 2)); // CardBlankTwo
        revealed.insert((c1.clone(), 4)); // CellBlank
        let ce = ClozeExport { revealed: &revealed };
        let svg_cloze = to_svg_with_cloze(&ed.map, false, Some(&ce));
        assert!(svg_cloze.contains("CardBlankTwo"), "revealed card blank should appear in SVG");
        assert!(svg_cloze.contains("CellBlank"), "revealed cell blank should appear in SVG");
        assert!(svg_cloze.contains("#5856d5"), "cloze indigo underline styling should appear");
        assert!(svg_cloze.contains("stroke-width=\"1.9\""), "hidden cloze solid blank line should appear");
        for hidden in [
            "RootTitle", "TitleBlank", "CardBlankOne", "HeaderBlank",
            "CalloutBlank", "BoundaryBlank", "SummaryBlank", "InlineNoteBlank", "RelBlank",
        ] {
            assert!(!svg_cloze.contains(hidden), "hidden cloze {hidden} MUST NOT leak into Cloze SVG");
        }

        // Subtree Cloze SVG export also hides unrevealed answers
        let sub_cloze = to_svg_subtree_with_cloze(&ed.map, &c1, false, Some(&ce)).unwrap();
        assert!(sub_cloze.contains("CardBlankTwo") && !sub_cloze.contains("CardBlankOne"));
        assert!(!sub_cloze.contains("TitleBlank"));

        // Markdown export: normal shows full text; Cloze mode writes `______` for hidden blanks
        let md_normal = to_markdown_doc(&ed.map);
        assert!(md_normal.contains("CardBlankOne") && md_normal.contains("CellBlank") && md_normal.contains("CalloutBlank"));
        let md_cloze = to_markdown_doc_with_cloze(&ed.map, Some(&ce));
        assert!(md_cloze.contains("______"));
        assert!(md_cloze.contains("CardBlankTwo"));
        assert!(md_cloze.contains("CellBlank"));
        for hidden in ["RootTitle", "TitleBlank", "CardBlankOne", "HeaderBlank", "CalloutBlank", "InlineNoteBlank"] {
            assert!(!md_cloze.contains(hidden), "hidden cloze {hidden} MUST NOT leak into Cloze Markdown");
        }
    }

    #[test]
    fn compute_drop_target_over_descendant_never_snaps_to_other_branch() {
        let mut ed = MindMapEditor::new(MindMap::single("根"));
        let a = ed.add_child("root", "甲 | 任务").unwrap();
        let a_child = ed.add_child(&a, "回归甲").unwrap();
        let b = ed.add_child("root", "乙 | 交付").unwrap();
        let lay = compute(&ed.map, &ApproxMeasure);
        let nb_a = lay.node(&a).unwrap();
        let nb_ac = lay.node(&a_child).unwrap();
        let nb_b = lay.node(&b).unwrap();
        // Dropping on own child or self MUST return None (never hijack sibling `乙 | 交付`).
        assert!(lay.compute_drop_target(&ed.map, &a, [nb_ac.cx(), nb_ac.cy()]).is_none());
        assert!(lay.compute_drop_target(&ed.map, &a, [nb_a.cx(), nb_a.cy()]).is_none());
        // Dropping on unrelated sibling still resolves cleanly to `乙 | 交付`.
        let onto_b = lay.compute_drop_target(&ed.map, &a, [nb_b.cx(), nb_b.cy()]).expect("valid drop on sibling");
        assert_eq!(onto_b.target_id, b);

        // Inserting an imported subtree keeps existing branches intact and avoids ID collisions.
        let imported = MindMap::starter("导入子图");
        let sub_id = ed.insert_subtree(&b, imported.root).expect("insert subtree");
        assert_ne!(sub_id, "root");
        assert_eq!(ed.map.find(&b).unwrap().children.len(), 1);
        assert_eq!(ed.map.find(&sub_id).unwrap().text, "导入子图");
        assert_eq!(ed.map.find(&sub_id).unwrap().children.len(), 3);
        assert!(ed.undo());
        assert!(ed.map.find(&b).unwrap().children.is_empty());
    }

    #[test]
    fn xmind_range_summary_child_branches_layout_delete_and_svg() {
        let mut ed = MindMapEditor::new(MindMap::single("中心"));
        let a = ed.add_child("root", "分支 A").unwrap();
        let b = ed.add_child("root", "分支 B").unwrap();
        let c = ed.add_child("root", "分支 C").unwrap();

        // Multi-select A & B -> create XMind range summary covering 0..=1
        ed.set_selection(vec![a.clone(), b.clone()]);
        let sm_id = ed.add_summary_for_selection("阶段一概括").expect("create range summary");
        assert!(ed.map.is_summary_root(&sm_id));
        assert_eq!(ed.map.root.summaries.len(), 1);
        assert_eq!((ed.map.root.summaries[0].start, ed.map.root.summaries[0].end), (0, 1));

        // Grow 4 child branches off the summary topic itself (tall summary > A..=B height!)
        let sm_child = ed.add_child(&sm_id, "概括子项 1").expect("child 1 under summary");
        let _sm_c2 = ed.add_child(&sm_id, "概括子项 2").unwrap();
        let _sm_c3 = ed.add_child(&sm_id, "概括子项 3").unwrap();
        let sm_c4 = ed.add_child(&sm_id, "概括子项 4").unwrap();
        assert_eq!(ed.map.find(&sm_id).unwrap().children.len(), 4);

        // Layout places brace + first-class summary NodeBox + children to the right of A..=B,
        // AND pushes sibling C cleanly below the tall summary subtree (zero overlap!).
        let lay = compute(&ed.map, &ApproxMeasure);
        let nb_a = lay.node(&a).unwrap();
        let nb_b = lay.node(&b).unwrap();
        let nb_c = lay.node(&c).unwrap();
        let nb_sm = lay.node(&sm_id).expect("summary topic laid out as NodeBox");
        let nb_smc = lay.node(&sm_child).expect("summary child laid out as NodeBox");
        let nb_smc4 = lay.node(&sm_c4).expect("4th summary child laid out as NodeBox");
        assert!(nb_sm.x > nb_a.right().max(nb_b.right()));
        assert!(nb_smc.x > nb_sm.right());
        assert!(nb_c.y >= nb_smc4.bottom() - 0.5, "sibling C (y={}) must clear tall summary bottom ({})", nb_c.y, nb_smc4.bottom());
        assert_eq!(lay.summaries.len(), 1);
        assert!(lay.summaries[0].brace_only);

        // Arrow-key navigation jumps into & out of the summary seamlessly
        assert_eq!(lay.navigate(&ed.map, &a, NavDir::Right).as_deref(), Some(sm_id.as_str()));
        assert_eq!(lay.navigate(&ed.map, &sm_id, NavDir::Left).as_deref(), Some(a.as_str()));
        assert!(lay.navigate(&ed.map, &sm_id, NavDir::Right).is_some());

        // Resizing summary range via handle commit + undo
        assert!(ed.set_summary_range(&sm_id, 0, 2));
        assert_eq!(ed.summary_range_of(&sm_id), Some((0, 2)));
        assert!(ed.undo());
        assert_eq!(ed.summary_range_of(&sm_id), Some((0, 1)));

        // Outline Mode round-trip preserves summaries and re-anchors ranges when a sibling is prepended
        let (mut doc, mapping) = mindmap_to_outline_doc(&ed.map);
        doc.blocks.insert(0, crate::model::Block::new(crate::model::BlockKind::Bullet, crate::model::RichText::plain("前置新分支")));
        let synced = sync_outline_to_mindmap(&ed.map, &doc, &mapping);
        assert_eq!(synced.root.summaries.len(), 1);
        assert_eq!((synced.root.summaries[0].start, synced.root.summaries[0].end), (1, 2));
        assert_eq!(synced.root.summaries[0].topic.children.len(), 4);

        // XMind `.xmind` export + import round-trip preserves summaries & their children!
        let xbytes = to_xmind_bytes(&ed.map).expect("to_xmind_bytes");
        let xmap = from_xmind_bytes(&xbytes).expect("from_xmind_bytes");
        assert_eq!(xmap.root.summaries.len(), 1);
        assert_eq!((xmap.root.summaries[0].start, xmap.root.summaries[0].end), (0, 1));
        assert_eq!(xmap.root.summaries[0].topic.text, "阶段一概括");
        assert_eq!(xmap.root.summaries[0].topic.children.len(), 4);

        // JSON round-trip and SVG export preserve summary + child
        let json = ed.map.file_json();
        let reloaded = MindMap::from_file(&json).unwrap();
        assert_eq!(reloaded.root.summaries.len(), 1);
        assert_eq!(reloaded.find(&sm_child).unwrap().text, "概括子项 1");
        let svg = to_svg(&ed.map);
        assert!(svg.contains("阶段一概括") && svg.contains("概括子项 1"));

        // Deleting a summary deletes ONLY the summary & its children, never A/B/C!
        assert!(ed.delete_node(&sm_id));
        assert!(ed.map.root.summaries.is_empty());
        assert_eq!(ed.map.root.children.len(), 3);
        assert!(ed.map.find(&c).is_some());
        assert!(ed.undo());
        assert_eq!(ed.map.root.summaries.len(), 1);
    }

    #[test]
    fn card_body_todo_toggle_and_weak_clozes_round_trip() {
        let mut ed = MindMapEditor::new(MindMap::starter("知识卡片测试"));
        ed.toggle_card_shape("n1");
        ed.set_note("n1", Some("## 标题\n- [x] 已完成任务 {{关键点}}\n- [ ] 待办任务\n```bash\necho hi\n```".into()));
        // Toggle 2nd todo unchecked -> checked
        assert!(ed.toggle_card_body_todo("n1", 1));
        assert!(ed.map.find("n1").unwrap().note.as_deref().unwrap().contains("- [x] 待办任务"));
        assert!(ed.undo());
        assert!(ed.map.find("n1").unwrap().note.as_deref().unwrap().contains("- [ ] 待办任务"));
        // Toggle weak cloze bookmark + JSON round-trip persistence
        assert!(ed.toggle_weak_cloze("n1", 0));
        assert!(ed.map.is_weak_cloze("n1", 0));
        let reloaded = MindMap::from_file(&ed.map.file_json()).unwrap();
        assert!(reloaded.is_weak_cloze("n1", 0));
        assert!(!ed.toggle_weak_cloze("n1", 0));
        assert!(!ed.map.is_weak_cloze("n1", 0));
    }

    #[test]
    fn per_node_numbering_delete_inherit_continue_and_restart() {
        let mut ed = MindMapEditor::new(MindMap::starter("序号控制"));
        assert!(ed.set_numbering(NumberingKind::Number));
        // Initial: n1=1., n2=2., n3=3.
        let lay = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay.node("n1").unwrap().number.as_deref(), Some("1."));
        assert_eq!(lay.node("n2").unwrap().number.as_deref(), Some("2."));
        assert_eq!(lay.node("n3").unwrap().number.as_deref(), Some("3."));

        // Deleting number on n3 (Backspace at start) -> n3 has no number; adding sibling n4 inherits Off!
        assert!(ed.set_node_numbering_mode("n3", NodeNumberingMode::Off));
        let n4 = ed.add_sibling("n3", "默认无序号").unwrap();
        assert_eq!(ed.map.find(&n4).unwrap().number_mode, NodeNumberingMode::Off);
        // Adding child under unnumbered node also inherits Off
        let n4_c = ed.add_child(&n4, "子节点也无序号").unwrap();
        assert_eq!(ed.map.find(&n4_c).unwrap().number_mode, NodeNumberingMode::Off);
        let lay2 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay2.node("n2").unwrap().number.as_deref(), Some("2."));
        assert_eq!(lay2.node("n3").unwrap().number.as_deref(), None);
        assert_eq!(lay2.node(&n4).unwrap().number.as_deref(), None);
        assert_eq!(lay2.node(&n4_c).unwrap().number.as_deref(), None);

        // Preview on n4: Continue -> "3.", Restart -> "1."
        assert_eq!(ed.map.preview_node_number(&n4, NodeNumberingMode::Auto).as_deref(), Some("3."));
        assert_eq!(ed.map.preview_node_number(&n4, NodeNumberingMode::Restart).as_deref(), Some("1."));

        // Choose Continue on n4 -> becomes "3.", next sibling becomes "4."
        assert!(ed.set_node_numbering_mode(&n4, NodeNumberingMode::Auto));
        let n5 = ed.add_sibling(&n4, "继续后新增").unwrap();
        let lay3 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay3.node(&n4).unwrap().number.as_deref(), Some("3."));
        assert_eq!(lay3.node(&n5).unwrap().number.as_deref(), Some("4."));

        // Switch n4 to Restart -> becomes "1.", next sibling n5 becomes "2."!
        assert!(ed.set_node_numbering_mode(&n4, NodeNumberingMode::Restart));
        let lay4 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay4.node(&n4).unwrap().number.as_deref(), Some("1."));
        assert_eq!(lay4.node(&n5).unwrap().number.as_deref(), Some("2."));

        // JSON round-trip preserves Off and Restart cleanly
        let back = MindMap::from_file(&ed.map.file_json()).unwrap();
        assert_eq!(back.find("n3").unwrap().number_mode, NodeNumberingMode::Off);
        assert_eq!(back.find(&n4).unwrap().number_mode, NodeNumberingMode::Restart);
        assert_eq!(back.find(&n5).unwrap().number_mode, NodeNumberingMode::Auto);
    }

    #[test]
    fn floating_topic_adaptively_avoids_overlapping_main_tree_and_peers() {
        let mut ed = MindMapEditor::new(MindMap::starter("主树"));
        // Place two floating topics right on top of the main tree (x=0, y=0) and add children to the first
        let f1 = ed.add_floating("自由主题 1", 0., 0.);
        let _f1c = ed.add_child(&f1, "较长的自由主题子节点防止碰撞").unwrap();
        let _f2 = ed.add_floating("自由主题 2", 0., 0.);
        let lay = compute(&ed.map, &ApproxMeasure);
        for i in 0..lay.nodes.len() {
            for j in (i + 1)..lay.nodes.len() {
                let (a, b) = (&lay.nodes[i], &lay.nodes[j]);
                let ox = a.x < b.right() && a.right() > b.x;
                let oy = a.y < b.bottom() && a.bottom() > b.y;
                assert!(!(ox && oy), "nodes {} and {} overlapped: {:?} vs {:?}", a.id, b.id, (a.x, a.y, a.w, a.h), (b.x, b.y, b.w, b.h));
            }
        }
    }

    #[test]
    fn relationship_routes_around_intermediate_node_and_clips_to_borders() {
        let mut ed = MindMapEditor::new(MindMap::starter("联系线避让"));
        // Link n1 (top) -> n3 (bottom), with n2 sitting directly between them!
        assert!(ed.add_relationship("n1", "n3", Some("依赖".into())).is_some());
        let lay = compute(&ed.map, &ApproxMeasure);
        let rel = &ed.map.relationships[0];
        let (start, end, ctrl) = lay.relationship_geometry(rel).expect("relationship geometry");
        let a = lay.node("n1").unwrap();
        let b = lay.node("n3").unwrap();
        let mid_blocker = lay.node("n2").unwrap();
        // Anchors must lie outside n1/n3 interior (clipped to border + 3px), not at node centers
        assert!((start[0] - a.cx()).abs() > 1. || (start[1] - a.cy()).abs() > 1.);
        assert!((end[0] - b.cx()).abs() > 1. || (end[1] - b.cy()).abs() > 1.);
        // Sampled curve points must avoid passing through intermediate node n2
        for step in 1..24 {
            let t = step as f32 / 24.0;
            let u = 1.0 - t;
            let px = u * u * start[0] + 2. * u * t * ctrl[0] + t * t * end[0];
            let py = u * u * start[1] + 2. * u * t * ctrl[1] + t * t * end[1];
            let inside_n2 = px > mid_blocker.x && px < mid_blocker.right() && py > mid_blocker.y && py < mid_blocker.bottom();
            assert!(!inside_n2, "relationship curve pierced intermediate node n2 at ({px}, {py})");
        }
    }

    #[test]
    fn default_node_width_and_per_node_override_round_trip() {
        let mut ed = MindMapEditor::new(MindMap::starter("宽度测试"));
        let long_text = "这是一段比较长的测试节点文本内容用于验证默认自动折行宽度以及全图自定义默认宽度和单节点覆盖效果";
        assert!(ed.set_text("n1", long_text.into()));
        assert!(ed.set_text("n2", long_text.into()));
        let fp0 = ed.map.fingerprint();
        let lay_def = compute(&ed.map, &ApproxMeasure);
        let w_def = lay_def.node("n1").unwrap().w;
        // Built-in default 280px wraps long CJK text instead of stretching to 520px+
        assert!(w_def <= 340., "default width should wrap cleanly near 280px, got {w_def}");

        // Customize map-wide default width to 180px -> narrows both n1 and n2
        assert!(ed.set_default_node_width(Some(180)));
        assert_ne!(ed.map.fingerprint(), fp0);
        let lay_narrow = compute(&ed.map, &ApproxMeasure);
        assert!(lay_narrow.node("n1").unwrap().w < w_def - 40.);
        assert!((lay_narrow.node("n1").unwrap().w - lay_narrow.node("n2").unwrap().w).abs() < 1.);

        // Override only n1 to 400px -> n1 widens while n2 stays at map default 180px
        ed.select("n1");
        assert!(ed.set_selected_max_width(Some(400)));
        let lay_mix = compute(&ed.map, &ApproxMeasure);
        assert!(lay_mix.node("n1").unwrap().w > lay_mix.node("n2").unwrap().w + 150.);

        // JSON round-trip preserves default_node_width and per-node max_width
        let json = serde_json::to_string(&ed.map).unwrap();
        let back = MindMap::from_file(&json).unwrap();
        assert_eq!(back.default_node_width, Some(180));
        assert_eq!(back.find("n1").unwrap().max_width, Some(400));
        assert_eq!(back.find("n2").unwrap().max_width, None);

        // Reset n1 back to map default
        assert!(ed.set_selected_max_width(None));
        let lay_reset = compute(&ed.map, &ApproxMeasure);
        assert!((lay_reset.node("n1").unwrap().w - lay_reset.node("n2").unwrap().w).abs() < 1.);

        // Short text with a large custom max_width must hug its actual text width (never leave trailing void)
        assert!(ed.set_text("n3", "大口径方大姐夫".into()));
        let w_short_auto = compute(&ed.map, &ApproxMeasure).node("n3").unwrap().w;
        assert!(ed.set_node_max_width("n3", Some(420)));
        let w_short_wide_cap = compute(&ed.map, &ApproxMeasure).node("n3").unwrap().w;
        assert!((w_short_auto - w_short_wide_cap).abs() < 1., "short node bloated with trailing void: auto={w_short_auto}, capped={w_short_wide_cap}");
    }

    #[test]
    fn auto_numbering_trigger_parses_and_activates() {
        let t = |s: &str| parse_numbering_trigger(s).map(|x| (x.prefix_len, x.kind, x.start_index, x.decimal_prefix));
        assert_eq!(t("1. "), Some((3, NumberingKind::Number, 1, vec![])));
        assert_eq!(t("1. AutoNumber"), Some((3, NumberingKind::Number, 1, vec![])));
        assert_eq!(t("3. "), Some((3, NumberingKind::Number, 3, vec![])));
        assert_eq!(t(" 3. "), Some((4, NumberingKind::Number, 3, vec![])));
        assert_eq!(t(" 3. 都快放假"), Some((4, NumberingKind::Number, 3, vec![])));
        assert_eq!(t("4.  都快放假"), Some((4, NumberingKind::Number, 4, vec![])));
        assert_eq!(t("3。 "), Some(("3。 ".len(), NumberingKind::Number, 3, vec![])));
        assert_eq!(t("3． "), Some(("3． ".len(), NumberingKind::Number, 3, vec![])));
        assert_eq!(t("A. "), Some((3, NumberingKind::Alpha, 1, vec![])));
        assert_eq!(t("a. "), Some((3, NumberingKind::LowerAlpha, 1, vec![])));
        assert_eq!(t("c. "), Some((3, NumberingKind::LowerAlpha, 3, vec![])));
        assert_eq!(t("C. "), Some((3, NumberingKind::Alpha, 3, vec![])));
        assert_eq!(t("I. "), Some((3, NumberingKind::Alpha, 9, vec![])));
        assert_eq!(t("IV. "), None);
        assert_eq!(t("II. "), None);
        assert_eq!(t("1.1 "), Some((4, NumberingKind::Decimal, 1, vec![1])));
        assert_eq!(t("1.3 "), Some((4, NumberingKind::Decimal, 3, vec![1])));
        assert_eq!(t("1.1.1 "), Some((6, NumberingKind::Decimal, 1, vec![1, 1])));
        assert_eq!(t("1.1.1.1 "), Some((8, NumberingKind::Decimal, 1, vec![1, 1, 1])));
        assert_eq!(t(" 4.1.5 大口径方"), Some((7, NumberingKind::Decimal, 5, vec![4, 1])));
        assert_eq!(t("1.2. "), Some((5, NumberingKind::Decimal, 2, vec![1])));
        assert_eq!(t("一. "), Some((5, NumberingKind::Chinese, 1, vec![])));
        assert_eq!(t("三、 "), Some((7, NumberingKind::Chinese, 3, vec![])));
        assert_eq!(t("十二. "), Some((8, NumberingKind::Chinese, 12, vec![])));
        assert_eq!(t("0. "), None);
        assert_eq!(t("0.1 "), None);
        assert_eq!(t("1.0 "), None);
        assert_eq!(t("hello. "), None);
        assert_eq!(t("1."), None);

        // 1. After "1. ", typing "3. " on the next sibling honors exact "3." and Enter continues "4."!
        let mut ed = MindMapEditor::new(MindMap::starter("Root"));
        assert!(ed.trigger_node_numbering("n1", &parse_numbering_trigger("1. ").unwrap()));
        assert!(ed.trigger_node_numbering("n2", &parse_numbering_trigger("3. ").unwrap()));
        let n2b = ed.add_sibling("n2", "续四").unwrap();
        let lay_jump = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay_jump.node("n1").unwrap().number.as_deref(), Some("1."));
        assert_eq!(lay_jump.node("n2").unwrap().number.as_deref(), Some("3."));
        assert_eq!(lay_jump.node(&n2b).unwrap().number.as_deref(), Some("4."));

        // Pressing Tab on a "1." node adds a normal unnumbered child!
        let c1 = ed.add_child("n1", "普通子节点").unwrap();
        assert_eq!(ed.map.find(&c1).unwrap().number_mode, NodeNumberingMode::Off);
        assert_eq!(compute(&ed.map, &ApproxMeasure).node(&c1).unwrap().number, None);

        // Under "1.", typing "1.3 " honors exact "1.3", Enter -> "1.4", Tab -> normal unnumbered g1!
        assert!(ed.trigger_node_numbering(&c1, &parse_numbering_trigger("1.3 ").unwrap()));
        let c2 = ed.add_sibling(&c1, "二级续编").unwrap();
        let g1 = ed.add_child(&c1, "三级普通").unwrap();
        assert_eq!(ed.map.find(&g1).unwrap().number_mode, NodeNumberingMode::Off);
        let lay_dec = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay_dec.node("n1").unwrap().number.as_deref(), Some("1."));
        assert_eq!(lay_dec.node(&c1).unwrap().number.as_deref(), Some("1.3"));
        assert_eq!(lay_dec.node(&c2).unwrap().number.as_deref(), Some("1.4"));
        assert_eq!(lay_dec.node(&g1).unwrap().number, None);

        // Under "1.3", typing "1.3.5 " honors exact "1.3.5", Enter -> "1.3.6", and typing "1.3.9 " jumps to "1.3.9"!
        assert!(ed.trigger_node_numbering(&g1, &parse_numbering_trigger("1.3.5 ").unwrap()));
        let g2 = ed.add_sibling(&g1, "三级续编").unwrap();
        let g3 = ed.add_sibling(&g2, "三级跳号").unwrap();
        assert!(ed.trigger_node_numbering(&g3, &parse_numbering_trigger("1.3.9 ").unwrap()));
        let lay_dec3 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay_dec3.node(&g1).unwrap().number.as_deref(), Some("1.3.5"));
        assert_eq!(lay_dec3.node(&g2).unwrap().number.as_deref(), Some("1.3.6"));
        assert_eq!(lay_dec3.node(&g3).unwrap().number.as_deref(), Some("1.3.9"));

        // Skipping an unnumbered sibling: n1=1., n2=3., n2b=4., n3=Off -> typing " 5. 都快放假" continues naturally at "5."!
        assert_eq!(ed.map.find("n3").unwrap().number_mode, NodeNumberingMode::Off);
        let n4 = ed.add_sibling("n3", "分支主题").unwrap();
        let trig5 = parse_numbering_trigger(" 5. 都快放假").unwrap();
        assert_eq!(trig5.prefix_len, 4);
        assert_eq!(trig5.start_index, 5);
        assert!(ed.trigger_node_numbering(&n4, &trig5));
        assert_eq!(ed.map.find(&n4).unwrap().number_start, None, "matching natural seq keeps dynamic Auto");
        let n5 = ed.add_sibling(&n4, "dkjf").unwrap();
        let lay_cont = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay_cont.node("n3").unwrap().number, None);
        assert_eq!(lay_cont.node(&n4).unwrap().number.as_deref(), Some("5."));
        assert_eq!(lay_cont.node(&n5).unwrap().number.as_deref(), Some("6."));

        // Standalone decimal + sibling prefix switching ("1.1", "1.2", then "2.3", "2.4") + JSON round-trip!
        let mut ed2 = MindMapEditor::new(MindMap::starter("Standalone"));
        assert!(ed2.trigger_node_numbering("n1", &parse_numbering_trigger("1.1 ").unwrap()));
        let s2 = ed2.add_sibling("n1", "第二项").unwrap();
        let s3 = ed2.add_sibling(&s2, "换前缀").unwrap();
        assert!(ed2.trigger_node_numbering(&s3, &parse_numbering_trigger("2.3 ").unwrap()));
        let s4 = ed2.add_sibling(&s3, "续2.4").unwrap();
        let sc1 = ed2.add_child(&s3, "普通子项").unwrap();
        assert!(ed2.trigger_node_numbering(&sc1, &parse_numbering_trigger("2.3.1 ").unwrap()));
        let lay_s = compute(&ed2.map, &ApproxMeasure);
        assert_eq!(lay_s.node("n1").unwrap().number.as_deref(), Some("1.1"));
        assert_eq!(lay_s.node(&s2).unwrap().number.as_deref(), Some("1.2"));
        assert_eq!(lay_s.node(&s3).unwrap().number.as_deref(), Some("2.3"));
        assert_eq!(lay_s.node(&s4).unwrap().number.as_deref(), Some("2.4"));
        assert_eq!(lay_s.node(&sc1).unwrap().number.as_deref(), Some("2.3.1"));
        let reloaded = MindMap::from_file(&ed2.map.file_json()).unwrap();
        let lay_re = compute(&reloaded, &ApproxMeasure);
        assert_eq!(lay_re.node("n1").unwrap().number.as_deref(), Some("1.1"));
        assert_eq!(lay_re.node(&s3).unwrap().number.as_deref(), Some("2.3"));
        assert_eq!(lay_re.node(&s4).unwrap().number.as_deref(), Some("2.4"));
        assert_eq!(lay_re.node(&sc1).unwrap().number.as_deref(), Some("2.3.1"));

        // Mixing all 5 supported formats freely on siblings/children: 1., 1.1.1.1, a., 一., A.
        let mut ed3 = MindMapEditor::new(MindMap::starter("AllFive"));
        assert!(ed3.trigger_node_numbering("n1", &parse_numbering_trigger("1. ").unwrap()));
        assert!(ed3.trigger_node_numbering("n2", &parse_numbering_trigger("a. ").unwrap()));
        let n2b = ed3.add_sibling("n2", "b项").unwrap();
        assert!(ed3.trigger_node_numbering("n3", &parse_numbering_trigger("一. ").unwrap()));
        let n3b = ed3.add_sibling("n3", "二项").unwrap();
        let n4 = ed3.add_sibling(&n3b, "大写A").unwrap();
        assert!(ed3.trigger_node_numbering(&n4, &parse_numbering_trigger("A. ").unwrap()));
        let n4b = ed3.add_sibling(&n4, "大写B").unwrap();
        let n5 = ed3.add_sibling(&n4b, "四级").unwrap();
        assert!(ed3.trigger_node_numbering(&n5, &parse_numbering_trigger("1.1.1.1 ").unwrap()));
        let n5b = ed3.add_sibling(&n5, "四级二").unwrap();
        let lay_mix = compute(&ed3.map, &ApproxMeasure);
        let lbls = ed3.map.computed_number_labels();
        for (id, exp) in [
            ("n1", "1."), ("n2", "a."), (n2b.as_str(), "b."), ("n3", "一."), (n3b.as_str(), "二."),
            (n4.as_str(), "A."), (n4b.as_str(), "B."), (n5.as_str(), "1.1.1.1"), (n5b.as_str(), "1.1.1.2"),
        ] {
            assert_eq!(lay_mix.node(id).unwrap().number.as_deref(), Some(exp));
            assert_eq!(lbls.get(id).map(String::as_str), Some(exp));
        }
        // Removed legacy `"roman"` deserializes safely as `NumberingKind::None`
        let legacy: NumberingKind = serde_json::from_str("\"roman\"").unwrap();
        assert_eq!(legacy, NumberingKind::None);
    }

    #[test]
    fn clear_todo_and_set_node_shape_restore_normal_with_undo() {
        let mut ed = MindMapEditor::new(MindMap::starter("Root"));
        assert!(!ed.clear_todo("n1"));
        assert!(ed.cycle_todo("n1"));
        assert_eq!(ed.map.find("n1").unwrap().todo, Some(false));
        assert!(ed.clear_todo("n1"));
        assert_eq!(ed.map.find("n1").unwrap().todo, None);
        assert!(ed.undo());
        assert_eq!(ed.map.find("n1").unwrap().todo, Some(false));
        assert!(ed.toggle_todo_checked("n1"));
        assert_eq!(ed.map.find("n1").unwrap().todo, Some(true));
        assert!(ed.clear_todo("n1"));
        assert_eq!(ed.map.find("n1").unwrap().todo, None);

        assert!(ed.set_node_shape("n1", Some(NodeShape::Card)));
        assert_eq!(ed.map.find("n1").unwrap().shape, Some(NodeShape::Card));
        assert!(ed.set_node_shape("n1", None));
        assert_eq!(ed.map.find("n1").unwrap().shape, None);
        assert!(!ed.set_node_shape("n1", None));
    }

    #[test]
    fn card_body_height_matches_final_rendered_width_without_excess_bottom_gap() {
        let mut ed = MindMapEditor::new(MindMap::single("Root"));
        let cid = ed.add_child("root", "运维过程-系统{{容量管理}}主要活动").unwrap();
        assert!(ed.set_node_shape(&cid, Some(NodeShape::Card)));
        assert!(ed.set_note(&cid, Some(
            "◆ 容量管理流程所涉及的活动主要包括：\n\
            - =={green}{red:监控业务活动模式和服务级别计划}==，生成服务和组件的性能与容量的定期与临时报告。\n\
            - 正确理解客户=={green}当前和未来==对IT=={green}资源的需求==，并能预测客户未来需求。\n\
            - 可以=={green}结合财务管理，影响需求管理==。\n\
            - {red:采取一些调整活动，以}=={green}{red:充分利用现有的IT资源}==。\n\
            - =={green}{red:制订能够满足{{服务级别协议}}的容量计划}==，让服务提供商能{{持续}}提供在{{SLA}}中约定的服务质量，并提供详细的容量计划时间表，以满足在服务组合和SLR中规定的未来的服务。\n\
            - =={green}{red:先采取提高服务和组件绩效的活动}==。\n\n"
            .to_string(),
        )));
        // Narrow max_width below CARD_MIN_W inner width (252) must not reserve phantom lines
        assert!(ed.set_node_max_width(&cid, Some(220)));
        let lay_narrow = compute(&ed.map, &ApproxMeasure);
        let nb_narrow = lay_narrow.node(&cid).unwrap();
        assert!(ed.set_node_max_width(&cid, Some(252)));
        let lay_min = compute(&ed.map, &ApproxMeasure);
        let nb_min = lay_min.node(&cid).unwrap();
        // Both clamp to the same final width (CARD_MIN_W = 280 -> actual inner = 252) so heights match exactly
        assert_eq!(nb_narrow.w, nb_min.w);
        assert_eq!(nb_narrow.card_body_h, nb_min.card_body_h);
        assert_eq!(nb_narrow.h, nb_min.h);
        // Trailing blank lines are stripped
        assert_eq!(nb_narrow.card_body_lines.len(), 7);
    }

    #[test]
    fn batch_numbering_formats_modes_partial_siblings_and_undo() {
        let mut ed = MindMapEditor::new(MindMap::single("Root"));
        let a = ed.add_child("root", "A").unwrap();
        let a1 = ed.add_child(&a, "A1").unwrap();
        let b = ed.add_child("root", "B").unwrap();
        let c = ed.add_child("root", "C").unwrap();
        let d = ed.add_child("root", "D").unwrap();

        // Batch-number a subset [B, C, D] with `1.` -> A and A1 stay unnumbered, B=1., C=2., D=3.
        ed.set_selection(vec![d.clone(), b.clone(), c.clone()]); // out-of-order selection still numbers in tree order
        assert!(ed.set_selected_numbering(NumberingKind::Number));
        let lay1 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay1.node(&a).unwrap().number, None);
        assert_eq!(lay1.node(&a1).unwrap().number, None);
        assert_eq!(lay1.node(&b).unwrap().number.as_deref(), Some("1."));
        assert_eq!(lay1.node(&c).unwrap().number.as_deref(), Some("2."));
        assert_eq!(lay1.node(&d).unwrap().number.as_deref(), Some("3."));

        // Switch middle subset [C] to Chinese `一.` without corrupting D's `Number` format
        ed.set_selection(vec![b.clone(), c.clone()]);
        assert!(ed.set_selected_numbering(NumberingKind::Chinese));
        let lay2 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay2.node(&b).unwrap().number.as_deref(), Some("一."));
        assert_eq!(lay2.node(&c).unwrap().number.as_deref(), Some("二."));
        assert_eq!(lay2.node(&d).unwrap().number.as_deref(), Some("3."));

        // Batch-restart [C, D] -> C restarts at 1 (一.), D continues (二.), not both 1
        ed.set_selection(vec![c.clone(), d.clone()]);
        assert!(ed.set_selected_numbering_mode(NodeNumberingMode::Restart));
        let lay3 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay3.node(&b).unwrap().number.as_deref(), Some("一."));
        assert_eq!(lay3.node(&c).unwrap().number.as_deref(), Some("一."));
        assert_eq!(lay3.node(&d).unwrap().number.as_deref(), Some("2."));

        // Batch-clear [B, C, D] in one undoable step
        ed.set_selection(vec![b.clone(), c.clone(), d.clone()]);
        assert!(ed.set_selected_numbering(NumberingKind::None));
        let lay4 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay4.node(&b).unwrap().number, None);
        assert_eq!(lay4.node(&c).unwrap().number, None);
        assert_eq!(lay4.node(&d).unwrap().number, None);
        // Repeating clear is a no-op
        assert!(!ed.set_selected_numbering(NumberingKind::None));
        // Single undo restores all 3 numbered nodes at once
        assert!(ed.undo());
        let lay5 = compute(&ed.map, &ApproxMeasure);
        assert_eq!(lay5.node(&b).unwrap().number.as_deref(), Some("一."));
        assert_eq!(lay5.node(&c).unwrap().number.as_deref(), Some("一."));
        assert_eq!(lay5.node(&d).unwrap().number.as_deref(), Some("2."));
    }

    #[test]
    fn multi_select_copy_group_parent_and_batch_drop() {
        let mut ed = MindMapEditor::new(MindMap::single("Root"));
        let a = ed.add_child("root", "A").unwrap();
        let a1 = ed.add_child(&a, "A1").unwrap();
        let b = ed.add_child("root", "B").unwrap();
        let c = ed.add_child("root", "C").unwrap();
        let d = ed.add_child("root", "D").unwrap();

        // Multi-select copy deduplicates A1 (child of A) and preserves DFS order [A(+A1), C]
        ed.set_selection(vec![c.clone(), a1.clone(), a.clone()]);
        let copied = ed.copy_selected().unwrap();
        assert_eq!(copied, "- A\n  - A1\n- C\n");

        // Multi-select Shift+Tab groups [B, C] under one new wrapper parent at index 1
        ed.set_selection(vec![c.clone(), b.clone()]);
        let grp = ed.insert_parent_for_selection("分组").unwrap();
        assert_eq!(ed.map.root.children.len(), 3); // [A, grp, D]
        assert_eq!(ed.map.root.children[1].id, grp);
        let grp_children: Vec<&str> = ed.map.root.children[1].children.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(grp_children, vec!["B", "C"]);
        assert!(ed.undo());
        assert_eq!(ed.map.root.children.len(), 4);

        // Batch drag-drop [B, C] into D in one undo step
        ed.set_selection(vec![c.clone(), b.clone()]);
        let drop_into = DropTarget { target_id: d.clone(), position: DropPosition::Into, side: None, indicator: None };
        assert!(ed.apply_drop_many(&ed.selected_ids(), &drop_into));
        assert_eq!(ed.map.root.children.len(), 2); // [A, D]
        let d_children: Vec<&str> = ed.map.find(&d).unwrap().children.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(d_children, vec!["B", "C"]);
        assert!(ed.undo());
        assert_eq!(ed.map.root.children.len(), 4);
    }

    #[test]
    fn newer_format_version_opens_read_only_and_preserves_file_bytes() {
        let dir = crate::vfs::temp_dir().join(format!("quiet-mm-v2-{}", crate::vfs::process_id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = crate::store::Store::open_library(dir.clone()).unwrap();
        let id = store.create_mindmap_in("未来版本测试", &MindMap::starter("未来版本测试"), None).unwrap();
        let path = store.file_path(&id).unwrap();

        // Simulate a newer format file (version: 2 + unknown top-level metadata).
        let orig = std::fs::read_to_string(&path).unwrap();
        let mut val: serde_json::Value = serde_json::from_str(&orig).unwrap();
        val["version"] = serde_json::json!(FORMAT_VERSION + 1);
        val["future_metadata"] = serde_json::json!({ "flag": true });
        let future_bytes = format!("{}\n", serde_json::to_string_pretty(&val).unwrap());
        std::fs::write(&path, &future_bytes).unwrap();

        let doc = store.load_for_edit(&id, false).unwrap();
        let loaded = mindmap_of(&doc).unwrap();
        assert!(loaded.is_unsupported_version());
        assert_eq!(loaded.version, FORMAT_VERSION + 1);
        assert_eq!(loaded.file_json(), future_bytes);

        // Editor mutations are refused in read-only mode.
        let mut ed = MindMapEditor::new(loaded.clone());
        assert!(ed.is_read_only());
        assert!(ed.add_child("root", "不应写入").is_none());
        assert!(!ed.delete_node("n1"));

        // Store save refuses to overwrite a higher-version file; disk bytes stay identical.
        assert!(store.save(&id, &doc).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), future_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outline_round_trip_preserves_canvas_undo_and_redo_history() {
        let mut ed = MindMapEditor::new(MindMap::starter("Root"));
        assert!(ed.select("n1"));
        let child = ed.add_child("n1", "分支主题").unwrap();
        assert!(ed.set_text(&child, "Read {{Quiet}}".into()));

        // Switch to Outline without making edits, then return to Canvas.
        let before_outline = ed.map.clone();
        let saved_history = ed.history();
        let (outline_doc, mapping) = mindmap_to_outline_doc(&before_outline);
        let synced = sync_outline_to_mindmap(&before_outline, &outline_doc, &mapping);

        let mut restored = MindMapEditor::new(before_outline);
        restored.restore_history(saved_history);
        assert!(!restored.apply_outline_sync(synced, Some(&child)));
        assert!(restored.can_undo());
        assert!(restored.undo());
        assert_eq!(restored.map.find(&child).unwrap().text, "分支主题");
        assert!(restored.can_redo());
        assert!(restored.redo());
        assert_eq!(restored.map.find(&child).unwrap().text, "Read {{Quiet}}");

        // Now switch to Outline, make an edit, return, and undo both Outline and earlier Canvas edits.
        let before2 = restored.map.clone();
        let hist2 = restored.history();
        let (mut outline_doc2, mapping2) = mindmap_to_outline_doc(&before2);
        let bid = mapping2.block_for_node(&child).unwrap();
        fn rename_block(blocks: &mut [crate::model::Block], id: crate::model::BlockId, text: &str) {
            for b in blocks {
                if b.id == id { b.text = crate::model::RichText::plain(text); return; }
                rename_block(&mut b.children, id, text);
            }
        }
        rename_block(&mut outline_doc2.blocks, bid, "Edited in Outline");
        let synced2 = sync_outline_to_mindmap(&before2, &outline_doc2, &mapping2);
        let mut restored2 = MindMapEditor::new(before2);
        restored2.restore_history(hist2);
        assert!(restored2.apply_outline_sync(synced2, Some(&child)));
        assert_eq!(restored2.map.find(&child).unwrap().text, "Edited in Outline");
        assert!(restored2.undo());
        assert_eq!(restored2.map.find(&child).unwrap().text, "Read {{Quiet}}");
        assert!(restored2.undo());
        assert_eq!(restored2.map.find(&child).unwrap().text, "分支主题");
        assert!(restored2.redo());
        assert_eq!(restored2.map.find(&child).unwrap().text, "Read {{Quiet}}");
        assert!(restored2.redo());
        assert_eq!(restored2.map.find(&child).unwrap().text, "Edited in Outline");
    }

    #[test]
    #[ignore]
    fn perf_benchmark_2000_nodes() {
        let mut map = MindMap::single("2000节点性能基准");
        let mut all_ids = vec![];
        for b in 0..10 {
            let mut br = MindNode::new(format!("b{b}"), format!("主分支 {b}"));
            for s in 0..10 {
                let mut sub = MindNode::new(format!("b{b}_{s}"), format!("二级主题 {b}-{s}"));
                for l in 0..19 {
                    let nid = format!("b{b}_{s}_{l}");
                    all_ids.push(nid.clone());
                    sub.children.push(MindNode::new(nid, format!("普通节点文本内容 {b}-{s}-{l}")));
                }
                br.children.push(sub);
            }
            map.root.children.push(br);
        }
        for r in 0..20 {
            let a = &all_ids[(r * 73) % all_ids.len()];
            let b = &all_ids[(r * 137 + 500) % all_ids.len()];
            map.relationships.push(Relationship {
                id: format!("rel_{r}"),
                from: a.clone(),
                to: b.clone(),
                label: Some(format!("关联 {r}")),
                color: None,
                dashed: false,
                bidirectional: false,
                ctrl_offset: None,
            });
        }
        assert!(map.node_count() >= 2000);
        let m = ApproxMeasure;

        // 1. Full layout compute (5 runs)
        let t0 = web_time::Instant::now();
        let mut lay = compute(&map, &m);
        for _ in 0..4 { lay = compute(&map, &m); }
        let layout_us = t0.elapsed().as_micros() as f64 / 5.0;

        // 2. 500x 120Hz mouse-move hit tests (hit_node + hit_badge + hit_node_resize_edge + hit_table_col_border)
        let pts: Vec<[f32; 2]> = (0..500).map(|i| {
            let nb = &lay.nodes[(i * 17) % lay.nodes.len()];
            [nb.cx(), nb.cy()]
        }).collect();
        let t1 = web_time::Instant::now();
        let mut hits = 0usize;
        for &[x, y] in &pts {
            if lay.hit_node(x, y).is_some() { hits += 1; }
            if lay.hit_badge(x, y).is_some() { hits += 1; }
            if lay.hit_node_resize_edge(x, y).is_some() { hits += 1; }
            if lay.hit_table_col_border(x, y).is_some() { hits += 1; }
        }
        let hit_total_us = t1.elapsed().as_micros() as f64;

        // 3. 200x drag-and-drop magnetic compute_drop_target while dragging a 200-node branch (`b0`)
        let t2 = web_time::Instant::now();
        let mut drops = 0usize;
        for &[x, y] in pts.iter().take(200) {
            if lay.compute_drop_target(&map, "b0", [x + 25., y + 10.]).is_some() { drops += 1; }
        }
        let drop_total_us = t2.elapsed().as_micros() as f64;

        // 4. 60 frames x 20 relationships geometry routing
        let t3 = web_time::Instant::now();
        let mut rel_ok = 0usize;
        for _ in 0..60 {
            for rel in &map.relationships {
                if lay.relationship_geometry(rel).is_some() { rel_ok += 1; }
            }
        }
        let rel_total_us = t3.elapsed().as_micros() as f64;

        // 5. 100x viewport/marquee nodes_in_rect queries (800x600 window)
        let t4 = web_time::Instant::now();
        let mut rect_cnt = 0usize;
        for &[x, y] in pts.iter().take(100) {
            rect_cnt += lay.nodes_in_rect([x - 400., y - 300., x + 400., y + 300.]).len();
        }
        let rect_total_us = t4.elapsed().as_micros() as f64;

        // 6. 10,000x parse_inline_rich on plain node text
        let t5 = web_time::Instant::now();
        let mut plain_len = 0usize;
        for _ in 0..10_000 {
            plain_len += parse_inline_rich("普通节点文本内容 3-7-12").plain.len();
        }
        let parse_total_us = t5.elapsed().as_micros() as f64;

        // 7. 200x live-edit plain node size check (keystroke fast path vs full relayout)
        let target_id = &all_ids[100];
        let target_nb = lay.node(target_id).unwrap();
        let target_text = map.find(target_id).unwrap().text.clone();
        let exact = measure_plain_node_size(
            &map, target_id, target_nb.depth, &target_text,
            target_nb.todo_progress.is_some(), target_nb.number_w, &m,
        ).unwrap();
        assert!((exact.0 - target_nb.w).abs() < 0.01 && (exact.1 - target_nb.h).abs() < 0.01);
        let t6 = web_time::Instant::now();
        let mut same_box = 0usize;
        for i in 0..200 {
            let text = format!("{}{}", &target_text[..target_text.len() - 1], i % 10);
            if let Some((w, h)) = measure_plain_node_size(
                &map,
                target_id,
                target_nb.depth,
                &text,
                target_nb.todo_progress.is_some(),
                target_nb.number_w,
                &m,
            ) && (w - target_nb.w).abs() < 0.5 && (h - target_nb.h).abs() < 0.5
            {
                same_box += 1;
            }
        }
        let live_edit_total_us = t6.elapsed().as_micros() as f64;

        // 8. Round 3: 50x consecutive add_sibling + next_id + Select-All batch style/copy/delete
        let t7 = web_time::Instant::now();
        for _ in 0..50 { std::hint::black_box(map.next_id()); }
        let next_id_avg_us = t7.elapsed().as_micros() as f64 / 50.0;

        let mut ed_add = MindMapEditor::new(map.clone());
        let mut cur_id = all_ids[0].clone();
        let t8 = web_time::Instant::now();
        for _ in 0..50 { cur_id = ed_add.add_sibling(&cur_id, "分支主题").unwrap(); }
        let add_sibling_avg_us = t8.elapsed().as_micros() as f64 / 50.0;

        let mut ed_batch = MindMapEditor::new(map.clone());
        assert!(ed_batch.select_all(&lay));
        let t9 = web_time::Instant::now();
        assert!(ed_batch.set_selected_color(Some("#4f46e5".into())));
        let batch_color_us = t9.elapsed().as_micros() as f64;

        let t10 = web_time::Instant::now();
        let copied_len = ed_batch.copy_selected().map_or(0, |s| s.len());
        let batch_copy_us = t10.elapsed().as_micros() as f64;

        let t11 = web_time::Instant::now();
        assert!(ed_batch.delete_selected());
        let batch_delete_us = t11.elapsed().as_micros() as f64;
        assert_eq!(ed_batch.map.node_count(), 1);

        eprintln!(
            "BENCH_2000 nodes={} hits={} drops={} rels={} rect={} plain={} same_box={} copied={}\n\
             layout_compute_avg: {:.1} us\n\
             hit_test_500x4:     {:.1} us ({:.2} us/move)\n\
             drop_target_200x:   {:.1} us ({:.2} us/move)\n\
             rel_geom_60f_20r:   {:.1} us ({:.2} us/frame)\n\
             nodes_in_rect_100x: {:.1} us ({:.2} us/query)\n\
             parse_inline_10kx:  {:.1} us\n\
             live_edit_200x:     {:.1} us ({:.2} us/keystroke)\n\
             next_id_avg:        {:.1} us\n\
             add_sibling_avg:    {:.1} us\n\
             select_all_color:   {:.1} us\n\
             select_all_copy:    {:.1} us\n\
             select_all_delete:  {:.1} us",
            lay.nodes.len(), hits, drops, rel_ok, rect_cnt, plain_len, same_box, copied_len,
            layout_us,
            hit_total_us, hit_total_us / 500.0,
            drop_total_us, drop_total_us / 200.0,
            rel_total_us, rel_total_us / 60.0,
            rect_total_us, rect_total_us / 100.0,
            parse_total_us,
            live_edit_total_us, live_edit_total_us / 200.0,
            next_id_avg_us,
            add_sibling_avg_us,
            batch_color_us,
            batch_copy_us,
            batch_delete_us,
        );
    }

    #[test]
    fn markdown_export_matches_outline_hierarchy() {
        let mut ed = MindMapEditor::new(MindMap::single("未命名思维导图"));
        let _b1 = ed.add_child("root", "分支主题 1").unwrap();
        let b2 = ed.add_child("root", "分支主题 2").unwrap();
        let _c1 = ed.add_child(&b2, "分支主题地方").unwrap();
        let _c2 = ed.add_child(&b2, "分支主题").unwrap();
        let _b3 = ed.add_child("root", "地方").unwrap();

        // 1. Quiet's document export (`下载为 -> Markdown` / `复制为 Markdown`) on a standalone `.mindmap`
        //    must match Outline mode's nested bullet list without duplicating the root title or flattening `<br>`.
        let doc = parse_file(&ed.map.file_json(), "未命名思维导图").unwrap();
        let exported = crate::markdown::to_markdown(&doc);
        assert_eq!(
            exported,
            "# 未命名思维导图\n\n- 分支主题 1\n- 分支主题 2\n    - 分支主题地方\n    - 分支主题\n- 地方\n"
        );
        assert!(!exported.contains("<br>"));
        // Re-opening the exported `.md` in Quiet parses back into the exact nested bullet tree.
        let reopened = crate::markdown::parse_file(&exported, "未命名思维导图", None);
        assert_eq!(reopened.blocks.len(), 4); // H1 + 3 top-level bullets
        assert_eq!(reopened.blocks[2].children.len(), 2);

        // 2. MindMap's own `导出为 Markdown (.md)` matches the same nested bullet structure & round-trips.
        let md_doc = to_markdown_doc(&ed.map);
        assert_eq!(
            md_doc,
            "# 未命名思维导图\n\n- 分支主题 1\n- 分支主题 2\n  - 分支主题地方\n  - 分支主题\n- 地方\n"
        );
        let back = from_markdown(&md_doc, "fallback");
        assert_eq!(back.root.text, "未命名思维导图");
        assert_eq!(back.root.children.len(), 3);
        assert_eq!(back.root.children[1].children.len(), 2);

        // 3. Embedded mindmap inside another document preserves its own root topic as the outer bullet.
        let embedded_doc = crate::model::Document {
            title: crate::model::RichText::plain("会议纪要"),
            blocks: vec![
                crate::model::Block::text("前言"),
                crate::model::Block::new(
                    crate::model::BlockKind::MindMap(std::sync::Arc::new(ed.map.clone())),
                    crate::model::RichText::default(),
                ),
            ],
            ..Default::default()
        };
        let embedded_md = crate::markdown::to_markdown(&embedded_doc);
        assert!(embedded_md.contains("# 会议纪要\n\n前言\n\n- 未命名思维导图\n    - 分支主题 1\n    - 分支主题 2\n        - 分支主题地方\n"));
    }
}
