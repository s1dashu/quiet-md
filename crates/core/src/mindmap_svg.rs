//! Standalone vector SVG export for mind maps (supports themes, edge styles,
//! node shapes, bold, custom colors, priority badges, links, images, child todo progress,
//! tags, checkboxes, titled boundaries, summaries, floating topics, and relationships).

use crate::mindmap::layout::{
    ApproxMeasure, CARD_BODY_FONT_SIZE, CARD_BODY_LINE_RATIO, CARD_BULLET_W, CARD_INDENT_W, CARD_LINE_GAP,
    LINE_HEIGHT_RATIO, Layout, NOTE_FONT_SIZE, NOTE_LINE_HEIGHT_RATIO, TABLE_CELL_PX, TABLE_CELL_PY,
    TABLE_FONT_SIZE, TAG_ROW_H, compute, compute_from, node_metrics,
};
use crate::mindmap_model::{
    CanvasBg, CardBulletKind, ClozeExport, EdgeStyle, InlineSpan, MindMap, NodeShape, ParsedInlineText, Side,
    TableAlign, TableVAlign, ThemeKind, inline_cloze_count, parse_inline_rich, strip_inline_formatting,
};
use std::fmt::Write;

const SVG_UI_FONT: &str = "-apple-system, BlinkMacSystemFont, 'PingFang SC', 'Segoe UI', sans-serif";
const SVG_MONO_FONT: &str = "ui-monospace, Menlo, monospace";

struct SvgLineStyle<'a> {
    x: f32,
    line_top: f32,
    baseline_y: f32,
    line_h: f32,
    font_size: f32,
    font_family: &'a str,
    fg: &'a str,
    accent: &'a str,
    pill_accent: &'a str,
    base_weight: &'a str,
    base_italic: bool,
    base_strike: bool,
    fill_opacity: Option<f32>,
    align: TableAlign,
    is_code_block: bool,
}

#[derive(Clone, Copy)]
struct SvgClozeRef<'a> {
    export: &'a ClozeExport<'a>,
    owner_id: &'a str,
    cloze_base: usize,
}

fn emit_svg_rich_line(
    s: &mut String,
    parsed: &ParsedInlineText,
    p_start: usize,
    p_end: usize,
    style: &SvgLineStyle<'_>,
    cloze: Option<SvgClozeRef<'_>>,
) {
    let slice = &parsed.plain[p_start..p_end];
    let has_cloze_here = cloze.is_some()
        && parsed.spans.iter().any(|sp| {
            sp.style.cloze_index.is_some() && sp.start.max(p_start) < sp.end.min(p_end)
        });
    let fill_op_attr = style.fill_opacity.map(|o| format!(" fill-opacity=\"{o:.2}\"")).unwrap_or_default();
    let italic_attr = if style.base_italic { " font-style=\"italic\"" } else { "" };
    let strike_attr = if style.base_strike { " text-decoration=\"line-through\"" } else { "" };

    if has_cloze_here && let Some(cr) = cloze {
        enum SegKind<'b> {
            Plain(&'b str),
            Styled(&'b str, &'b InlineSpan),
            HiddenCloze(f32),
            RevealedCloze(&'b str, f32),
        }
        let mut pieces: Vec<(SegKind<'_>, f32)> = vec![];
        let mut pos = p_start;
        for sp in &parsed.spans {
            let cs = sp.start.max(p_start);
            let ce = sp.end.min(p_end);
            if cs >= ce { continue; }
            if cs > pos {
                let seg = &parsed.plain[pos..cs];
                pieces.push((SegKind::Plain(seg), approx_text_w(seg, style.font_size)));
            }
            let seg = &parsed.plain[cs..ce];
            if let Some(local_ci) = sp.style.cloze_index {
                let global_ci = cr.cloze_base + local_ci;
                let sw = approx_text_w(seg, style.font_size).max(18.);
                if cr.export.is_revealed(cr.owner_id, global_ci) {
                    pieces.push((SegKind::RevealedCloze(seg, sw), sw));
                } else {
                    pieces.push((SegKind::HiddenCloze(sw), sw));
                }
            } else {
                pieces.push((SegKind::Styled(seg, sp), approx_text_w(seg, style.font_size)));
            }
            pos = ce;
        }
        if pos < p_end {
            let seg = &parsed.plain[pos..p_end];
            pieces.push((SegKind::Plain(seg), approx_text_w(seg, style.font_size)));
        }
        let total_w: f32 = pieces.iter().map(|(_, w)| *w).sum();
        let mut cur_x = match style.align {
            TableAlign::Left => style.x,
            TableAlign::Center => style.x - total_w * 0.5,
            TableAlign::Right => style.x - total_w,
        };
        let box_y = style.line_top + 1.;
        let box_h = (style.line_h - 2.).max(11.);
        let ul_y = style.line_top + style.line_h - 1.5;
        let cloze_stroke = if style.pill_accent.eq_ignore_ascii_case("#ffffff") { "#818cf8" } else { "#5856d5" };
        for (kind, adv) in pieces {
            match kind {
                SegKind::HiddenCloze(pw) => {
                    let end_x = cur_x + pw;
                    let _ = writeln!(
                        s,
                        "<line x1=\"{cur_x:.1}\" y1=\"{ul_y:.1}\" x2=\"{end_x:.1}\" y2=\"{ul_y:.1}\" stroke=\"{cloze_stroke}\" stroke-width=\"1.9\" stroke-linecap=\"round\"/>"
                    );
                }
                SegKind::RevealedCloze(seg, pw) => {
                    let end_x = cur_x + pw;
                    let _ = writeln!(
                        s,
                        "<line x1=\"{cur_x:.1}\" y1=\"{ul_y:.1}\" x2=\"{end_x:.1}\" y2=\"{ul_y:.1}\" stroke=\"{cloze_stroke}\" stroke-opacity=\"0.55\" stroke-width=\"1.4\" stroke-linecap=\"round\"/>"
                    );
                    let _ = writeln!(
                        s,
                        "<text x=\"{cur_x:.1}\" y=\"{:.1}\" fill=\"{cloze_stroke}\" font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"600\">{}</text>",
                        style.baseline_y, style.font_family, style.font_size, esc_xml(seg)
                    );
                }
                SegKind::Plain(seg) => {
                    let _ = writeln!(
                        s,
                        "<text x=\"{cur_x:.1}\" y=\"{:.1}\" fill=\"{}\"{fill_op_attr} font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\"{italic_attr}{strike_attr}>{}</text>",
                        style.baseline_y, style.fg, style.font_family, style.font_size, style.base_weight, esc_xml(seg)
                    );
                }
                SegKind::Styled(seg, sp) => {
                    if let Some(hc) = sp.style.highlight {
                        let _ = writeln!(
                            s,
                            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"{}\" fill-opacity=\"0.85\"/>",
                            cur_x - 1.5, box_y, adv + 3., box_h, hc.svg_hex()
                        );
                    } else if sp.style.code && !style.is_code_block {
                        let _ = writeln!(
                            s,
                            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"#f4f4f5\"/>",
                            cur_x - 1.5, box_y + 0.5, adv + 3., (box_h - 1.).max(10.)
                        );
                    }
                    let fg_col = sp.style.color.map(|c| c.svg_hex())
                        .or_else(|| sp.style.is_tag.then_some(style.accent))
                        .unwrap_or(style.fg);
                    let w_str = if sp.style.bold { "700" } else if sp.style.is_tag { "600" } else { style.base_weight };
                    let it_str = if style.base_italic || sp.style.italic { " font-style=\"italic\"" } else { "" };
                    let deco_str = if style.base_strike || sp.style.strikethrough {
                        " text-decoration=\"line-through\""
                    } else if sp.style.underline {
                        " text-decoration=\"underline\""
                    } else {
                        ""
                    };
                    let fam = if sp.style.code && !style.is_code_block { SVG_MONO_FONT } else { style.font_family };
                    let _ = writeln!(
                        s,
                        "<text x=\"{cur_x:.1}\" y=\"{:.1}\" fill=\"{fg_col}\"{fill_op_attr} font-family=\"{fam}\" font-size=\"{:.1}\" font-weight=\"{w_str}\"{it_str}{deco_str}>{}</text>",
                        style.baseline_y, style.font_size, esc_xml(seg)
                    );
                }
            }
            cur_x += adv;
        }
        return;
    }

    // Standard non-cloze path (compact single <text> with <tspan> children)
    let total_w = approx_text_w(slice, style.font_size);
    let left_x = match style.align {
        TableAlign::Left => style.x,
        TableAlign::Center => style.x - total_w * 0.5,
        TableAlign::Right => style.x - total_w,
    };
    for sp in &parsed.spans {
        let cs = sp.start.max(p_start);
        let ce = sp.end.min(p_end);
        if cs >= ce { continue; }
        if let Some(hc) = sp.style.highlight {
            let pw = approx_text_w(&parsed.plain[p_start..cs], style.font_size);
            let sw = approx_text_w(&parsed.plain[cs..ce], style.font_size);
            let _ = writeln!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"{}\" fill-opacity=\"0.85\"/>",
                left_x + pw - 2., style.line_top + 1., sw + 4., (style.line_h - 2.).max(10.), hc.svg_hex()
            );
        } else if sp.style.code && !style.is_code_block {
            let pw = approx_text_w(&parsed.plain[p_start..cs], style.font_size);
            let sw = approx_text_w(&parsed.plain[cs..ce], style.font_size);
            let _ = writeln!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"#f4f4f5\"/>",
                left_x + pw - 2., style.line_top + 2., sw + 4., (style.line_h - 4.).max(10.)
            );
        }
    }
    let anchor_attr = match style.align {
        TableAlign::Left => "",
        TableAlign::Center => " text-anchor=\"middle\"",
        TableAlign::Right => " text-anchor=\"end\"",
    };
    let _ = write!(
        s,
        "<text x=\"{:.1}\" y=\"{:.1}\"{anchor_attr} fill=\"{}\"{fill_op_attr} font-family=\"{}\" font-size=\"{:.1}\" font-weight=\"{}\"{italic_attr}{strike_attr}>",
        style.x, style.baseline_y, style.fg, style.font_family, style.font_size, style.base_weight
    );
    if parsed.spans.is_empty() {
        s.push_str(&esc_xml(slice));
    } else {
        let mut pos = p_start;
        for sp in &parsed.spans {
            let cs = sp.start.max(p_start);
            let ce = sp.end.min(p_end);
            if cs >= ce { continue; }
            if cs > pos {
                s.push_str(&esc_xml(&parsed.plain[pos..cs]));
            }
            let seg = &parsed.plain[cs..ce];
            let mut attrs = String::new();
            if sp.style.bold && style.base_weight != "700" && style.base_weight != "600" {
                attrs.push_str(" font-weight=\"700\"");
            }
            if sp.style.italic && !style.base_italic { attrs.push_str(" font-style=\"italic\""); }
            if sp.style.underline && !style.base_strike {
                attrs.push_str(" text-decoration=\"underline\"");
            } else if sp.style.strikethrough && !style.base_strike {
                attrs.push_str(" text-decoration=\"line-through\"");
            }
            if sp.style.code && !style.is_code_block {
                let _ = write!(attrs, " font-family=\"{SVG_MONO_FONT}\"");
            }
            if let Some(col) = sp.style.color {
                let _ = write!(attrs, " fill=\"{}\"", col.svg_hex());
            } else if sp.style.is_tag {
                let _ = write!(attrs, " fill=\"{}\" font-weight=\"600\"", style.accent);
            }
            if attrs.is_empty() {
                s.push_str(&esc_xml(seg));
            } else {
                let _ = write!(s, "<tspan{attrs}>{}</tspan>", esc_xml(seg));
            }
            pos = ce;
        }
        if pos < p_end {
            s.push_str(&esc_xml(&parsed.plain[pos..p_end]));
        }
    }
    s.push_str("</text>\n");
}

const PALETTE_RAINBOW: [&str; 6] = ["#4f46e5", "#0284c7", "#059669", "#d97706", "#e11d48", "#7c3aed"];
const PALETTE_MONO: [&str; 6] = ["#3f3f46", "#52525b", "#27272a", "#52525b", "#3f3f46", "#27272a"];
const PALETTE_OCEAN: [&str; 6] = ["#0369a1", "#0e7490", "#1d4ed8", "#0f766e", "#4338ca", "#0284c7"];
const PALETTE_FOREST: [&str; 6] = ["#15803d", "#0f766e", "#4d7c0f", "#047857", "#3f6212", "#059669"];
const PALETTE_SUNSET: [&str; 6] = ["#ea580c", "#e11d48", "#d97706", "#db2777", "#dc2626", "#c2410c"];

fn theme_hex(theme: ThemeKind, idx: usize) -> &'static str {
    let pal = match theme {
        ThemeKind::Rainbow => &PALETTE_RAINBOW,
        ThemeKind::Monochrome => &PALETTE_MONO,
        ThemeKind::Ocean => &PALETTE_OCEAN,
        ThemeKind::Forest => &PALETTE_FOREST,
        ThemeKind::Sunset => &PALETTE_SUNSET,
    };
    pal[idx % pal.len()]
}

fn priority_hex(p: u8) -> &'static str {
    match p {
        1 => "#e11d48",
        2 => "#d97706",
        _ => "#0284c7",
    }
}

/// Render `map` to a clean, self-contained SVG string with opaque background.
pub fn to_svg(map: &MindMap) -> String {
    to_svg_with_cloze(map, false, None)
}

/// Render `map` to a transparent-background SVG string (used for transparent PNG export).
pub fn to_svg_transparent(map: &MindMap) -> String {
    to_svg_with_cloze(map, true, None)
}

/// Render `map` to SVG respecting optional Cloze study state (WYSIWYG).
pub fn to_svg_with_cloze(map: &MindMap, transparent: bool, cloze: Option<&ClozeExport<'_>>) -> String {
    let layout = compute(map, &ApproxMeasure);
    to_svg_inner(map, &layout, transparent, cloze)
}

pub fn to_svg_with_layout(map: &MindMap, layout: &Layout) -> String {
    to_svg_inner(map, layout, false, None)
}

/// Export only a single branch or study card (`root_id` and its visible descendants) as standalone SVG.
pub fn to_svg_subtree(map: &MindMap, root_id: &str, transparent: bool) -> Option<String> {
    to_svg_subtree_with_cloze(map, root_id, transparent, None)
}

/// Export a single branch or study card as standalone SVG respecting optional Cloze study state (WYSIWYG).
pub fn to_svg_subtree_with_cloze(
    map: &MindMap,
    root_id: &str,
    transparent: bool,
    cloze: Option<&ClozeExport<'_>>,
) -> Option<String> {
    map.find(root_id)?;
    let layout = compute_from(map, Some(root_id), &ApproxMeasure);
    Some(to_svg_inner(map, &layout, transparent, cloze))
}

fn to_svg_inner(map: &MindMap, layout: &Layout, transparent: bool, cloze: Option<&ClozeExport<'_>>) -> String {
    let pad = 36.;
    let [min_x, min_y, max_x, max_y] = layout.bounds;
    let vb_x = min_x - pad;
    let vb_y = min_y - pad;
    let vb_w = ((max_x - min_x) + pad * 2.).max(120.);
    let vb_h = ((max_y - min_y) + pad * 2.).max(80.);

    let mut s = String::with_capacity(layout.nodes.len() * 380);
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{vb_x:.1} {vb_y:.1} {vb_w:.1} {vb_h:.1}\" width=\"{vb_w:.0}\" height=\"{vb_h:.0}\">"
    );
    if !transparent {
        let bg_hex = match map.canvas_bg {
            CanvasBg::Default => "#ffffff",
            CanvasBg::Gray => "#f8f9fa",
            CanvasBg::Blue => "#f5faff",
            CanvasBg::Warm => "#fffce8",
            CanvasBg::Bronze => "#fdf8f6",
        };
        let _ = writeln!(
            s,
            "<rect x=\"{vb_x:.1}\" y=\"{vb_y:.1}\" width=\"{vb_w:.1}\" height=\"{vb_h:.1}\" fill=\"{bg_hex}\"/>"
        );
    }

    // Matrix table frame + column & row dividers
    if let Some(mf) = &layout.matrix_frame {
        let [fx, fy, fw, fh] = mf.rect;
        if let Some(root) = layout.nodes.first() {
            let cx = root.cx();
            let _ = writeln!(s, "<line x1=\"{cx:.1}\" y1=\"{:.1}\" x2=\"{cx:.1}\" y2=\"{fy:.1}\" stroke=\"#d4d4d8\" stroke-width=\"1.5\"/>", root.bottom());
        }
        let _ = writeln!(s, "<rect x=\"{fx:.1}\" y=\"{fy:.1}\" width=\"{fw:.1}\" height=\"{fh:.1}\" rx=\"10\" fill=\"#ffffff\" fill-opacity=\"0.92\" stroke=\"#e4e4e7\" stroke-width=\"1\"/>");
        let _ = writeln!(s, "<path d=\"M{:.1} {fy:.1}H{:.1}V{:.1}H{:.1}A10 10 0 0 1 {fx:.1} {:.1}V{:.1}A10 10 0 0 1 {:.1} {fy:.1}Z\" fill=\"#f4f4f5\" fill-opacity=\"0.65\"/>", fx + 10., fx + mf.col0_w, fy + fh, fx + 10., fy + fh - 10., fy + 10., fx + 10.);
        let _ = writeln!(s, "<line x1=\"{:.1}\" y1=\"{fy:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#e4e4e7\" stroke-width=\"1\"/>", fx + mf.col0_w, fx + mf.col0_w, fy + fh);
        for &[x1, y1, x2, y2] in &layout.matrix_dividers {
            let _ = writeln!(s, "<line x1=\"{x1:.1}\" y1=\"{y1:.1}\" x2=\"{x2:.1}\" y2=\"{y2:.1}\" stroke=\"#e4e4e7\" stroke-width=\"1\"/>");
        }
        let _ = writeln!(s, "<rect x=\"{fx:.1}\" y=\"{fy:.1}\" width=\"{fw:.1}\" height=\"{fh:.1}\" rx=\"10\" fill=\"none\" stroke=\"#e4e4e7\" stroke-width=\"1\"/>");
    } else {
        for &[x1, y1, x2, y2] in &layout.matrix_dividers {
            let _ = writeln!(s, "<line x1=\"{x1:.1}\" y1=\"{y1:.1}\" x2=\"{x2:.1}\" y2=\"{y2:.1}\" stroke=\"#e4e4e7\" stroke-width=\"1\"/>");
        }
    }

    // 0. Boundaries + optional title pill
    for bd in &layout.boundaries {
        let accent = theme_hex(map.theme, bd.branch_index);
        let _ = writeln!(
            s,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"12\" fill=\"{accent}\" fill-opacity=\"0.06\" stroke=\"{accent}\" stroke-opacity=\"0.45\" stroke-width=\"1.4\" stroke-dasharray=\"5 4\"/>",
            bd.x, bd.y, bd.w, bd.h
        );
        if !bd.label.is_empty() {
            let [lx, ly, lw, lh] = bd.label_rect();
            let _ = writeln!(
                s,
                "<rect x=\"{lx:.1}\" y=\"{ly:.1}\" width=\"{lw:.1}\" height=\"{lh:.1}\" rx=\"10\" fill=\"#ffffff\" stroke=\"{accent}\" stroke-opacity=\"0.65\" stroke-width=\"1.2\"/>"
            );
            let parsed_bd = parse_inline_rich(&bd.label);
            let style = SvgLineStyle {
                x: lx + lw * 0.5,
                line_top: ly + 2.,
                baseline_y: ly + lh * 0.70,
                line_h: (lh - 4.).max(12.),
                font_size: 11.,
                font_family: SVG_UI_FONT,
                fg: accent,
                accent,
                pill_accent: accent,
                base_weight: "600",
                base_italic: false,
                base_strike: false,
                fill_opacity: None,
                align: TableAlign::Center,
                is_code_block: false,
            };
            let cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &bd.node_id, cloze_base: bd.cloze_base });
            emit_svg_rich_line(&mut s, &parsed_bd, 0, parsed_bd.plain.len(), &style, cref);
        }
    }

    // 1. Edges
    for e in &layout.edges {
        let color = theme_hex(map.theme, e.branch_index);
        let half_w = if e.depth == 1 { 1.2 } else { 0.8 };
        let width = half_w * 2.;
        let opacity = if e.depth == 1 { 0.85 } else { 0.55 };
        let is_underline = |id: &str| layout.node(id).is_some_and(|n| n.shape == NodeShape::Underline && n.depth > 0);
        let is_spine_rib = !e.tree_elbow && !e.brace && e.depth == 1 && (e.ctrl1[0] - e.ctrl2[0]).abs() < 1e-3 && (e.ctrl1[1] - e.ctrl2[1]).abs() < 1e-3;
        let d = if e.tree_elbow {
            format!("M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}", e.start[0], e.start[1], e.ctrl1[0], e.ctrl1[1], e.end[0], e.end[1])
        } else if e.brace {
            let bx = e.ctrl1[0];
            let dy = e.end[1] - e.start[1];
            let dir = if dy >= 0. { 1. } else { -1. };
            let r = (dy.abs() * 0.45)
                .min((bx - e.start[0]).abs() * 0.72)
                .min((e.end[0] - bx).abs() * 0.72)
                .min(14.);
            format!(
                "M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1} L {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
                e.start[0], e.start[1],
                e.start[0] + r * 0.9, e.start[1], bx, e.start[1], bx, e.start[1] + dir * r,
                bx, e.end[1] - dir * r,
                bx, e.end[1], bx + r * 0.9, e.end[1], e.end[0], e.end[1]
            )
        } else if is_spine_rib {
            let dx = e.end[0] - e.ctrl1[0];
            let dy = e.end[1] - e.ctrl1[1];
            let len = dx.hypot(dy);
            let end_pt = if len > 1e-3 && !is_underline(&e.to_id) {
                let (ux, uy) = (dx / len, dy / len);
                let pad = (half_w * (ux.abs() / uy.abs().max(0.25)) + 0.8).clamp(1.2, 5.0).min(len * 0.3);
                [e.end[0] + ux * pad, e.end[1] + uy * pad]
            } else {
                e.end
            };
            format!("M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}", e.start[0], e.start[1], e.ctrl1[0], e.ctrl1[1], end_pt[0], end_pt[1])
        } else {
            match map.edge_style {
                EdgeStyle::Bezier => format!(
                    "M {:.1} {:.1} C {:.1} {:.1}, {:.1} {:.1}, {:.1} {:.1}",
                    e.start[0], e.start[1], e.ctrl1[0], e.ctrl1[1], e.ctrl2[0], e.ctrl2[1], e.end[0], e.end[1]
                ),
                EdgeStyle::Orthogonal => {
                    let vertical = (e.ctrl1[0] - e.start[0]).abs() < 1e-3 && (e.ctrl1[1] - e.start[1]).abs() > 1.;
                    if vertical {
                        let mid_y = (e.start[1] + e.end[1]) * 0.5;
                        format!("M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}", e.start[0], e.start[1], e.start[0], mid_y, e.end[0], mid_y, e.end[0], e.end[1])
                    } else {
                        let mid_x = (e.start[0] + e.end[0]) * 0.5;
                        format!("M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}", e.start[0], e.start[1], mid_x, e.start[1], mid_x, e.end[1], e.end[0], e.end[1])
                    }
                }
                EdgeStyle::Straight => {
                    let vertical = (e.ctrl1[0] - e.start[0]).abs() < 1e-3 && (e.ctrl1[1] - e.start[1]).abs() > 1.;
                    let dx = e.end[0] - e.start[0];
                    let dy = e.end[1] - e.start[1];
                    let len = dx.hypot(dy);
                    let (s_pt, e_pt) = if len > 1e-3 {
                        let (ux, uy) = (dx / len, dy / len);
                        let slope = if vertical { ux.abs() / uy.abs().max(0.22) } else { uy.abs() / ux.abs().max(0.22) };
                        let pad = (half_w * slope + 0.8).clamp(1.2, 6.0).min(len * 0.3);
                        let s = if is_underline(&e.from_id) { e.start } else { [e.start[0] - ux * pad, e.start[1] - uy * pad] };
                        let t = if is_underline(&e.to_id) { e.end } else { [e.end[0] + ux * pad, e.end[1] + uy * pad] };
                        (s, t)
                    } else {
                        (e.start, e.end)
                    };
                    format!("M {:.1} {:.1} L {:.1} {:.1}", s_pt[0], s_pt[1], e_pt[0], e_pt[1])
                }
            }
        };
        let _ = writeln!(
            s,
            "<path d=\"{d}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width}\" stroke-opacity=\"{opacity}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        );
        if is_spine_rib {
            let _ = writeln!(s, "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"3.8\" fill=\"{color}\"/>", e.ctrl1[0], e.ctrl1[1]);
        }
    }

    // 2. Cross-branch relationships are emitted after nodes & callouts so curves/arrowheads are never occluded.

    // 3. Nodes
    for n in &layout.nodes {
        let met = node_metrics(n.depth);
        let accent = n.color.as_deref().unwrap_or_else(|| theme_hex(map.theme, n.branch_index));
        let (default_fill, stroke, sw, default_fg) = match n.depth {
            0 => (n.color.as_deref().unwrap_or("#171717"), n.color.as_deref().unwrap_or("#171717"), 1.0, "#fafafa"),
            1 => ("#ffffff", accent, 1.4, "#0a0a0a"),
            _ => ("#ffffff", if n.color.is_some() { accent } else { "#e5e5e5" }, 1.0, "#0a0a0a"),
        };
        let fill = n.fill_color.as_deref().unwrap_or(default_fill);
        let fg = n.text_color.as_deref().unwrap_or(default_fg);
        let rx = match n.shape {
            NodeShape::Pill => n.h * 0.5,
            NodeShape::Rounded => met.radius,
            NodeShape::Underline => 2.,
            NodeShape::Card => 10.,
        };
        if n.is_card() {
            let card_border = n.color.as_deref().unwrap_or("#d4d4d8");
            let hdr_fill = n.fill_color.as_deref().unwrap_or(if n.depth == 0 { "#27272a" } else { "#e8e8ec" });
            let body_fill = "#ffffff";
            let _ = writeln!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{rx:.1}\" fill=\"{body_fill}\" stroke=\"{card_border}\" stroke-width=\"1.2\"/>",
                n.x, n.y, n.w, n.h
            );
            if let Some([hx, hy, hw, hh]) = n.card_header_rect() {
                let _ = writeln!(
                    s,
                    "<rect x=\"{hx:.1}\" y=\"{hy:.1}\" width=\"{hw:.1}\" height=\"{hh:.1}\" rx=\"{rx:.1}\" fill=\"{hdr_fill}\"/>"
                );
                if !n.card_collapsed && n.h > hh + 1. {
                    let _ = writeln!(
                        s,
                        "<rect x=\"{hx:.1}\" y=\"{:.1}\" width=\"{hw:.1}\" height=\"{:.1}\" fill=\"{hdr_fill}\"/>",
                        hy + (hh - rx).max(0.), rx.min(hh)
                    );
                    let _ = writeln!(
                        s,
                        "<line x1=\"{hx:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"{card_border}\" stroke-width=\"0.9\"/>",
                        hy + hh, hx + hw, hy + hh
                    );
                }
            }
            if let Some([tx, ty, tw, th]) = n.card_toggle_rect() {
                let sym = if n.card_collapsed { "›" } else { "⌄" };
                let tcol = if n.depth == 0 { "#e4e4e7" } else { "#52525b" };
                let _ = writeln!(
                    s,
                    "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{tcol}\" font-family=\"-apple-system, sans-serif\" font-size=\"13\" font-weight=\"600\">{sym}</text>",
                    tx + tw * 0.5, ty + th * 0.76
                );
            }
        } else if n.shape == NodeShape::Underline && n.depth > 0 {
            let _ = writeln!(
                s,
                "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"{accent}\" stroke-width=\"2.2\" stroke-linecap=\"round\"/>",
                n.x, n.bottom() - 1.1, n.right(), n.bottom() - 1.1
            );
        } else {
            let _ = writeln!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{rx:.1}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"{sw}\"/>",
                n.x, n.y, n.w, n.h
            );
        }
        if let Some([ix, iy, iw, ih]) = n.image_rect()
            && let Some(im) = &n.image
        {
            let _ = writeln!(
                s,
                "<image href=\"{}\" x=\"{ix:.1}\" y=\"{iy:.1}\" width=\"{iw:.1}\" height=\"{ih:.1}\" preserveAspectRatio=\"xMidYMid meet\"/>",
                esc_xml(&im.data_url)
            );
        }
        if let Some([cx, cy, cw, ch]) = n.checkbox_rect() {
            let done = n.todo == Some(true);
            let cb_fill = if done { accent } else { "none" };
            let _ = writeln!(s, "<rect x=\"{cx:.1}\" y=\"{cy:.1}\" width=\"{cw:.1}\" height=\"{ch:.1}\" rx=\"3.5\" fill=\"{cb_fill}\" stroke=\"{accent}\" stroke-width=\"1.4\"/>");
            if done {
                let _ = writeln!(s, "<path d=\"M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}\" fill=\"none\" stroke=\"#ffffff\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                    cx + 3.2, cy + 7.2, cx + 5.8, cy + 9.8, cx + 10.8, cy + 4.4);
            }
        }
        let line_h = (n.font_size * LINE_HEIGHT_RATIO).ceil();
        let row_top = n.text_top();
        if let Some(p) = n.priority {
            let pcx = n.priority_x() + 8.;
            let pcy = row_top + line_h * 0.5;
            let pcol = priority_hex(p);
            let _ = writeln!(s, "<circle cx=\"{pcx:.1}\" cy=\"{pcy:.1}\" r=\"7.5\" fill=\"{pcol}\"/>");
            let _ = writeln!(s, "<text x=\"{pcx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"#ffffff\" font-family=\"-apple-system, sans-serif\" font-size=\"10\" font-weight=\"700\">{p}</text>", pcy + 3.5);
        }
        if let Some(num) = &n.number {
            let nx = n.number_x();
            let ny = row_top + n.font_size * 0.92;
            let _ = writeln!(
                s,
                "<text x=\"{nx:.1}\" y=\"{ny:.1}\" fill=\"{accent}\" font-family=\"-apple-system, BlinkMacSystemFont, 'PingFang SC', 'Segoe UI', sans-serif\" font-size=\"{:.1}\" font-weight=\"600\">{}</text>",
                n.font_size, esc_xml(num)
            );
        }
        let parsed = parse_inline_rich(&n.text);
        if let Some(ic) = &n.icon {
            let ix = n.icon_x();
            let iy = row_top + n.font_size * 0.92;
            let _ = writeln!(s, "<text x=\"{ix:.1}\" y=\"{iy:.1}\" font-size=\"{:.1}\">{}</text>", n.font_size, esc_xml(ic));
        }
        let start_y = row_top + n.font_size * 0.92;
        let base_weight = if n.bold { "600" } else { "400" };
        let done = n.todo == Some(true);
        let pill_accent = if n.depth == 0 { fg } else { accent };
        let tx = n.text_x();
        if parsed.plain.is_empty() {
            let _ = writeln!(
                s,
                "<text x=\"{tx:.1}\" y=\"{start_y:.1}\" fill=\"{fg}\" fill-opacity=\"0.45\" font-family=\"{SVG_UI_FONT}\" font-size=\"{:.1}\" font-weight=\"{base_weight}\">主题</text>",
                n.font_size
            );
        } else {
            let mut byte_off = 0usize;
            for (li, raw_line) in parsed.plain.split('\n').enumerate() {
                let p_start = byte_off;
                let p_end = p_start + raw_line.len();
                byte_off = p_end + 1;
                let ltop = row_top + (li as f32) * line_h;
                let ty = start_y + (li as f32) * line_h;
                let style = SvgLineStyle {
                    x: tx,
                    line_top: ltop,
                    baseline_y: ty,
                    line_h,
                    font_size: n.font_size,
                    font_family: SVG_UI_FONT,
                    fg,
                    accent,
                    pill_accent,
                    base_weight,
                    base_italic: n.italic,
                    base_strike: n.strikethrough || done,
                    fill_opacity: done.then_some(0.52),
                    align: TableAlign::Left,
                    is_code_block: false,
                };
                let cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &n.id, cloze_base: 0 });
                emit_svg_rich_line(&mut s, &parsed, p_start, p_end, &style, cref);
            }
        }
        if let Some([bx, by, bw, _]) = n.card_body_text_rect()
            && !n.card_body_lines.is_empty()
        {
            let blh = (CARD_BODY_FONT_SIZE * CARD_BODY_LINE_RATIO).ceil();
            let mut cur_y = by;
            for (li, bl) in n.card_body_lines.iter().enumerate() {
                if li > 0 {
                    cur_y += if matches!(bl.bullet, CardBulletKind::Heading(_)) {
                        CARD_LINE_GAP + 4.
                    } else if matches!(bl.bullet, CardBulletKind::Code)
                        && matches!(n.card_body_lines[li - 1].bullet, CardBulletKind::Code)
                    {
                        0.
                    } else {
                        CARD_LINE_GAP
                    };
                }
                let nest_x = bx + (bl.indent_level as f32) * CARD_INDENT_W;
                if bl.bullet == CardBulletKind::Divider {
                    let _ = writeln!(s, "<line x1=\"{nest_x:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#e4e4e7\" stroke-width=\"1\"/>", cur_y + 5., bx + bw, cur_y + 5.);
                    cur_y += 10.;
                    continue;
                }
                let (fs, is_bold, lh_this) = match bl.bullet {
                    CardBulletKind::Heading(1) => (15.0, true, (15.0 * 1.42_f32).ceil()),
                    CardBulletKind::Heading(2) => (14.0, true, (14.0 * 1.42_f32).ceil()),
                    CardBulletKind::Heading(_) => (13.2, true, (13.2 * 1.42_f32).ceil()),
                    CardBulletKind::Code => (11.5, false, (11.5 * 1.48_f32).ceil()),
                    _ => (CARD_BODY_FONT_SIZE, false, blh),
                };
                let indent = match bl.bullet {
                    CardBulletKind::Dot => {
                        let bcol = bl.bullet_color.map(|c| c.svg_hex()).unwrap_or("#18181b");
                        let _ = writeln!(s, "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"3.0\" fill=\"{bcol}\"/>", nest_x + 5., cur_y + lh_this * 0.48);
                        CARD_BULLET_W
                    }
                    CardBulletKind::Diamond => {
                        let cx_d = nest_x + 5.;
                        let cy_d = cur_y + lh_this * 0.48;
                        let _ = writeln!(
                            s,
                            "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#18181b\"/>",
                            cx_d, cy_d - 3.8, cx_d + 3.8, cy_d, cx_d, cy_d + 3.8, cx_d - 3.8, cy_d
                        );
                        CARD_BULLET_W
                    }
                    CardBulletKind::Ordered(num) => {
                        let _ = writeln!(
                            s,
                            "<text x=\"{nest_x:.1}\" y=\"{:.1}\" fill=\"#71717a\" font-family=\"-apple-system, sans-serif\" font-size=\"{fs:.1}\" font-weight=\"600\">{num}.</text>",
                            cur_y + fs * 0.94
                        );
                        20.
                    }
                    CardBulletKind::Todo(done) => {
                        let cby = cur_y + (lh_this - 11.) * 0.5;
                        let fill_cb = if done { "#059669" } else { "none" };
                        let strk_cb = if done { "#059669" } else { "#a1a1aa" };
                        let _ = writeln!(s, "<rect x=\"{nest_x:.1}\" y=\"{cby:.1}\" width=\"11\" height=\"11\" rx=\"2.5\" fill=\"{fill_cb}\" stroke=\"{strk_cb}\" stroke-width=\"1.2\"/>");
                        18.
                    }
                    CardBulletKind::Quote => {
                        let _ = writeln!(s, "<rect x=\"{nest_x:.1}\" y=\"{:.1}\" width=\"2.5\" height=\"{:.1}\" rx=\"1\" fill=\"#a1a1aa\"/>", cur_y + 1.5, (lh_this - 3.).max(10.));
                        12.
                    }
                    CardBulletKind::Code => {
                        let _ = writeln!(s, "<rect x=\"{nest_x:.1}\" y=\"{cur_y:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"3\" fill=\"#f4f4f5\"/>", (bx + bw - nest_x).max(40.), lh_this + 2.);
                        8.
                    }
                    CardBulletKind::None | CardBulletKind::Heading(_) | CardBulletKind::Divider => 0.,
                };
                let btx = nest_x + indent;
                let ty = cur_y + fs * 0.94;
                let base_fill = match bl.bullet {
                    CardBulletKind::Quote => "#52525b",
                    CardBulletKind::Todo(true) => "#71717a",
                    _ => "#18181b",
                };
                let font_fam = if bl.bullet == CardBulletKind::Code { SVG_MONO_FONT } else { SVG_UI_FONT };
                let style = SvgLineStyle {
                    x: btx,
                    line_top: cur_y,
                    baseline_y: ty,
                    line_h: lh_this,
                    font_size: fs,
                    font_family: font_fam,
                    fg: base_fill,
                    accent,
                    pill_accent: accent,
                    base_weight: if is_bold { "700" } else { "400" },
                    base_italic: false,
                    base_strike: bl.bullet == CardBulletKind::Todo(true),
                    fill_opacity: None,
                    align: TableAlign::Left,
                    is_code_block: bl.bullet == CardBulletKind::Code,
                };
                let cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &n.id, cloze_base: n.note_cloze_base });
                emit_svg_rich_line(&mut s, &bl.parsed, 0, bl.parsed.plain.len(), &style, cref);
                cur_y += lh_this + if bl.bullet == CardBulletKind::Code { 2. } else { 0. };
            }
        }
        if let Some([nx, ny, _, _]) = n.note_rect()
            && let Some(preview) = &n.note_preview
        {
            let nlh = (NOTE_FONT_SIZE * NOTE_LINE_HEIGHT_RATIO).ceil();
            let note_fill = if n.depth == 0 { "#e4e4e7" } else { "#71717a" };
            let parsed_note = parse_inline_rich(preview);
            let note_plain = if parsed_note.plain.is_empty() { preview.as_str() } else { parsed_note.plain.as_str() };
            let mut byte_off = 0usize;
            for (ni, nl) in note_plain.split('\n').enumerate() {
                let p_start = byte_off;
                let p_end = p_start + nl.len();
                byte_off = p_end + 1;
                let ltop = ny + (ni as f32) * nlh;
                let nty = ltop + NOTE_FONT_SIZE * 0.92;
                let style = SvgLineStyle {
                    x: nx,
                    line_top: ltop,
                    baseline_y: nty,
                    line_h: nlh,
                    font_size: NOTE_FONT_SIZE,
                    font_family: SVG_UI_FONT,
                    fg: note_fill,
                    accent,
                    pill_accent: if n.depth == 0 { fg } else { accent },
                    base_weight: "400",
                    base_italic: false,
                    base_strike: false,
                    fill_opacity: None,
                    align: TableAlign::Left,
                    is_code_block: false,
                };
                let cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &n.id, cloze_base: n.note_cloze_base });
                emit_svg_rich_line(&mut s, &parsed_note, p_start, p_end, &style, cref);
            }
        }
        if let Some([tx, ty, tw, th]) = n.table_rect()
            && let Some(tbl) = &n.table
        {
            let tbl_bg = if n.depth == 0 { "#262626" } else { "#ffffff" };
            let head_bg = if n.depth == 0 { "#3f3f46" } else { "#f5f5f5" };
            let grid_col = if n.depth == 0 { "#52525b" } else { "#e5e5e5" };
            let cell_fg = if n.depth == 0 { "#fafafa" } else { "#18181b" };
            let cell_bg_hex = |name: &str| match name {
                "light-gray" | "gray" => "#f4f4f5",
                "light-red" | "red" => "#fee2e2",
                "light-orange" | "orange" => "#ffedd5",
                "light-yellow" | "yellow" => "#fef9c3",
                "light-green" | "green" => "#dcfce7",
                "light-blue" | "blue" => "#dbeafe",
                "light-purple" | "purple" => "#f3e8ff",
                _ => head_bg,
            };
            let _ = writeln!(s, "<rect x=\"{tx:.1}\" y=\"{ty:.1}\" width=\"{tw:.1}\" height=\"{th:.1}\" rx=\"5\" fill=\"{tbl_bg}\" stroke=\"{grid_col}\" stroke-width=\"1\"/>");
            let cell_lh = (TABLE_FONT_SIZE * LINE_HEIGHT_RATIO).ceil();
            let mut cell_cloze_base = n.table_cloze_base;
            for (ri, row) in tbl.rows.iter().enumerate() {
                for (ci, cell) in row.iter().enumerate() {
                    if cell.is_covered() { continue; }
                    let this_cell_base = cell_cloze_base;
                    if cell.text.contains("{{") {
                        cell_cloze_base += inline_cloze_count(&cell.text);
                    }
                    let Some([rx, ry, rw, rh]) = tbl.cell_rect(ri, ci) else { continue };
                    let is_head = (tbl.header_row && ri == 0) || (tbl.header_col && ci == 0);
                    let fill_hex = cell.bg.as_deref().map(cell_bg_hex).unwrap_or(if is_head { head_bg } else { tbl_bg });
                    let _ = writeln!(
                        s,
                        "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{rw:.1}\" height=\"{rh:.1}\" fill=\"{fill_hex}\" stroke=\"{grid_col}\" stroke-width=\"0.8\"/>",
                        tx + rx, ty + ry
                    );
                    if cell.text.is_empty() { continue; }
                    let parsed = parse_inline_rich(&cell.text);
                    let plain = if parsed.plain.is_empty() { cell.text.as_str() } else { parsed.plain.as_str() };
                    let align = tbl.align_of(ci);
                    let text_x = match align {
                        TableAlign::Left => tx + rx + TABLE_CELL_PX,
                        TableAlign::Center => tx + rx + rw * 0.5,
                        TableAlign::Right => tx + rx + rw - TABLE_CELL_PX,
                    };
                    let lines_vec: Vec<&str> = plain.split('\n').collect();
                    let block_h = (lines_vec.len().max(1) as f32) * cell_lh;
                    let start_y = match cell.valign.unwrap_or_default() {
                        TableVAlign::Top => ty + ry + TABLE_CELL_PY,
                        TableVAlign::Middle => ty + ry + ((rh - block_h) * 0.5).max(TABLE_CELL_PY),
                        TableVAlign::Bottom => ty + ry + (rh - block_h - TABLE_CELL_PY).max(TABLE_CELL_PY),
                    };
                    let weight = if is_head { "600" } else { "400" };
                    let this_fg = if n.depth == 0 && cell.bg.is_some() { "#18181b" } else { cell_fg };
                    let cell_pill = if n.depth == 0 && !n.is_card() && cell.bg.is_none() { fg } else { accent };
                    let mut byte_off = 0usize;
                    for (li, line) in lines_vec.iter().enumerate() {
                        let p_start = byte_off;
                        let p_end = p_start + line.len();
                        byte_off = p_end + 1;
                        let ltop = start_y + (li as f32) * cell_lh;
                        let text_y = ltop + TABLE_FONT_SIZE * 0.9;
                        let style = SvgLineStyle {
                            x: text_x,
                            line_top: ltop,
                            baseline_y: text_y,
                            line_h: cell_lh,
                            font_size: TABLE_FONT_SIZE,
                            font_family: SVG_UI_FONT,
                            fg: this_fg,
                            accent,
                            pill_accent: cell_pill,
                            base_weight: weight,
                            base_italic: false,
                            base_strike: false,
                            fill_opacity: None,
                            align,
                            is_code_block: false,
                        };
                        let cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &n.id, cloze_base: this_cell_base });
                        emit_svg_rich_line(&mut s, &parsed, p_start, p_end, &style, cref);
                    }
                }
            }
        }
        if let Some([ix, iy, iw, ih]) = n.image_badge_rect() {
            let _ = writeln!(s, "<rect x=\"{ix:.1}\" y=\"{iy:.1}\" width=\"{iw:.1}\" height=\"{ih:.1}\" rx=\"4\" fill=\"{accent}\" fill-opacity=\"0.16\"/>");
            let _ = writeln!(s, "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{accent}\" font-size=\"9.5\">▣</text>", ix + iw * 0.5, iy + ih * 0.72);
        }
        if let Some([lx, ly, lw, lh]) = n.link_rect() {
            let _ = writeln!(s, "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"7\" fill=\"{accent}\" fill-opacity=\"0.16\"/>", lx + lw * 0.5, ly + lh * 0.5);
            let _ = writeln!(s, "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{accent}\" font-size=\"9.5\">↗</text>", lx + lw * 0.5, ly + lh * 0.72);
        }
        if let Some((done_n, total_n)) = n.todo_progress {
            let px_x = n.right() - met.pad_x - if n.has_note && n.note_preview.is_none() { 16. } else { 0. } - 34.;
            let py_y = row_top + (line_h - 16.) * 0.5;
            let _ = writeln!(s, "<rect x=\"{px_x:.1}\" y=\"{py_y:.1}\" width=\"32\" height=\"16\" rx=\"8\" fill=\"{accent}\" fill-opacity=\"0.14\"/>");
            let _ = writeln!(s, "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{accent}\" font-family=\"-apple-system, sans-serif\" font-size=\"9.5\" font-weight=\"600\">{done_n}/{total_n}</text>", px_x + 16., py_y + 11.2);
        }
        if !n.tags.is_empty() {
            let pill_h = TAG_ROW_H - 2.;
            let pill_y = n.bottom() - met.pad_y - n.attach_space() - pill_h;
            let mut tag_x = n.x + met.pad_x;
            for tag in &n.tags {
                let pw = (tag.chars().count() as f32 * 9. + 12.).max(26.);
                let _ = writeln!(s, "<rect x=\"{tag_x:.1}\" y=\"{pill_y:.1}\" width=\"{pw:.1}\" height=\"{pill_h:.1}\" rx=\"{:.1}\" fill=\"{accent}\" fill-opacity=\"0.14\"/>", pill_h * 0.5);
                let _ = writeln!(s, "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"{accent}\" font-family=\"-apple-system, sans-serif\" font-size=\"10\" font-weight=\"600\">{}</text>", tag_x + pw * 0.5, pill_y + pill_h * 0.72, esc_xml(tag));
                tag_x += pw + 4.;
            }
        }
        if !n.attachments.is_empty() && !(n.is_card() && n.card_collapsed) {
            for (pill, [px, py, pw, ph]) in n.attachment_rects() {
                let h = ph - 1.5;
                let _ = writeln!(s, "<rect x=\"{px:.1}\" y=\"{py:.1}\" width=\"{pw:.1}\" height=\"{h:.1}\" rx=\"5\" fill=\"#f4f4f5\" stroke=\"#d4d4d8\" stroke-width=\"1\"/>");
                let glyph = if pill.is_library_note { "📄" } else { "📎" };
                let _ = writeln!(s, "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"#52525b\" font-family=\"-apple-system, sans-serif\" font-size=\"10\" font-weight=\"500\">{glyph} {}</text>", px + 6., py + h * 0.72, esc_xml(&pill.label));
            }
        }
    }

    // 4. Summaries (symmetrical mirror of root/branch S-curves)
    for sm in &layout.summaries {
        let accent = theme_hex(map.theme, sm.branch_index);
        let depth = sm.brace_depth.max(16.);
        let ctrl_off = (depth * 0.48).max(16.);
        let sw = if depth >= 50. { 2.2 } else { 1.7 };
        if sm.vertical {
            let [x1, x2] = sm.span;
            let mx = (x1 + x2) * 0.5;
            let y = sm.anchor;
            let tip_y = y + depth;
            let _ = writeln!(
                s,
                "<path d=\"M {x1:.1} {y:.1} C {x1:.1} {:.1}, {mx:.1} {:.1}, {mx:.1} {tip_y:.1} M {x2:.1} {y:.1} C {x2:.1} {:.1}, {mx:.1} {:.1}, {mx:.1} {tip_y:.1}\" fill=\"none\" stroke=\"{accent}\" stroke-width=\"{sw:.1}\" stroke-linecap=\"round\"/>",
                y + ctrl_off, tip_y - ctrl_off, y + ctrl_off, tip_y - ctrl_off
            );
        } else {
            let [y1, y2] = sm.span;
            let my = (y1 + y2) * 0.5;
            let x = sm.anchor;
            let dir = if sm.side == Side::Right { 1. } else { -1. };
            let tip_x = x + dir * depth;
            let c1x = x + dir * ctrl_off;
            let c2x = tip_x - dir * ctrl_off;
            let _ = writeln!(
                s,
                "<path d=\"M {x:.1} {y1:.1} C {c1x:.1} {y1:.1}, {c2x:.1} {my:.1}, {tip_x:.1} {my:.1} M {x:.1} {y2:.1} C {c1x:.1} {y2:.1}, {c2x:.1} {my:.1}, {tip_x:.1} {my:.1}\" fill=\"none\" stroke=\"{accent}\" stroke-width=\"{sw:.1}\" stroke-linecap=\"round\"/>"
            );
        }
        if sm.brace_only { continue; }
        let [rx, ry, rw, rh] = sm.box_rect;
        let _ = writeln!(
            s,
            "<rect x=\"{rx:.1}\" y=\"{ry:.1}\" width=\"{rw:.1}\" height=\"{rh:.1}\" rx=\"6\" fill=\"{accent}\" fill-opacity=\"0.1\" stroke=\"{accent}\" stroke-opacity=\"0.55\" stroke-width=\"1.2\"/>"
        );
        let parsed_sm = parse_inline_rich(&sm.label);
        let sm_style = SvgLineStyle {
            x: rx + rw * 0.5,
            line_top: ry + (rh - 16.) * 0.5,
            baseline_y: ry + rh * 0.66,
            line_h: 16.,
            font_size: 12.,
            font_family: SVG_UI_FONT,
            fg: "#0a0a0a",
            accent,
            pill_accent: accent,
            base_weight: "500",
            base_italic: false,
            base_strike: false,
            fill_opacity: None,
            align: TableAlign::Center,
            is_code_block: false,
        };
        let sm_cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &sm.node_id, cloze_base: sm.cloze_base });
        emit_svg_rich_line(&mut s, &parsed_sm, 0, parsed_sm.plain.len(), &sm_style, sm_cref);
    }

    // 5. Callout speech bubbles
    for co in &layout.callouts {
        let accent = theme_hex(map.theme, co.branch_index);
        let _ = writeln!(
            s,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"8\" fill=\"#fffbeb\" stroke=\"{accent}\" stroke-opacity=\"0.65\" stroke-width=\"1.2\"/>",
            co.x, co.y, co.w, co.h
        );
        let _ = writeln!(
            s,
            "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#fffbeb\" stroke=\"{accent}\" stroke-opacity=\"0.65\" stroke-width=\"1\"/>",
            co.anchor[0] - 5., co.y + co.h, co.anchor[0] + 5., co.y + co.h, co.anchor[0], co.anchor[1] - 2.
        );
        let parsed_co = parse_inline_rich(&co.text);
        let co_style = SvgLineStyle {
            x: co.x + co.w * 0.5,
            line_top: co.y + (co.h - 15.) * 0.5,
            baseline_y: co.y + co.h * 0.68,
            line_h: 15.,
            font_size: 11.5,
            font_family: SVG_UI_FONT,
            fg: "#18181b",
            accent,
            pill_accent: accent,
            base_weight: "500",
            base_italic: false,
            base_strike: false,
            fill_opacity: None,
            align: TableAlign::Center,
            is_code_block: false,
        };
        let co_cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &co.node_id, cloze_base: co.cloze_base });
        emit_svg_rich_line(&mut s, &parsed_co, 0, parsed_co.plain.len(), &co_style, co_cref);
    }

    // Cross-branch relationships rendered on top of nodes with border-clipped anchors & obstacle avoidance
    for rel in &map.relationships {
        let Some(([ax, ay], [bx, by], ctrl)) = layout.relationship_geometry(rel) else { continue };
        let rcol = rel.color.as_deref().unwrap_or("#6366f1");
        let dash = if rel.dashed { " stroke-dasharray=\"5 4\"" } else { "" };
        let _ = writeln!(
            s,
            "<path d=\"M {ax:.1} {ay:.1} Q {:.1} {:.1}, {bx:.1} {by:.1}\" fill=\"none\" stroke=\"{rcol}\" stroke-width=\"1.6\"{dash} stroke-opacity=\"0.85\" stroke-linecap=\"round\"/>",
            ctrl[0], ctrl[1]
        );
        let mut emit_arrow = |tip: [f32; 2], from_ctrl: [f32; 2]| {
            let tx = tip[0] - from_ctrl[0];
            let ty = tip[1] - from_ctrl[1];
            let tlen = (tx * tx + ty * ty).sqrt().max(1.);
            let ux = tx / tlen;
            let uy = ty / tlen;
            let alen = 9.;
            let aw = 4.5;
            let p1 = [tip[0] - ux * alen + uy * aw, tip[1] - uy * alen - ux * aw];
            let p2 = [tip[0] - ux * alen - uy * aw, tip[1] - uy * alen + ux * aw];
            let _ = writeln!(
                s,
                "<path d=\"M {:.1} {:.1} L {:.1} {:.1} L {:.1} {:.1}\" fill=\"none\" stroke=\"{rcol}\" stroke-width=\"1.6\" stroke-opacity=\"0.85\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                p1[0], p1[1], tip[0], tip[1], p2[0], p2[1]
            );
        };
        emit_arrow([bx, by], ctrl);
        if rel.bidirectional {
            emit_arrow([ax, ay], ctrl);
        }
        if let Some(lbl) = rel.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            let mx = 0.25 * ax + 0.5 * ctrl[0] + 0.25 * bx;
            let my = 0.25 * ay + 0.5 * ctrl[1] + 0.25 * by;
            let clean_lbl = strip_inline_formatting(lbl);
            let pw = (approx_text_w(if clean_lbl.is_empty() { lbl } else { &clean_lbl }, 11.) + 18.).max(34.);
            let ph = 18.;
            let _ = writeln!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{pw:.1}\" height=\"{ph:.1}\" rx=\"9\" fill=\"#ffffff\" stroke=\"{rcol}\" stroke-width=\"1.1\" stroke-opacity=\"0.85\"/>",
                mx - pw * 0.5, my - ph * 0.5
            );
            let parsed_rel = parse_inline_rich(lbl);
            let rel_key = MindMap::rel_cloze_key(&rel.id);
            let style = SvgLineStyle {
                x: mx,
                line_top: my - ph * 0.5 + 1.,
                baseline_y: my + 3.8,
                line_h: ph - 2.,
                font_size: 11.,
                font_family: SVG_UI_FONT,
                fg: rcol,
                accent: rcol,
                pill_accent: rcol,
                base_weight: "500",
                base_italic: false,
                base_strike: false,
                fill_opacity: None,
                align: TableAlign::Center,
                is_code_block: false,
            };
            let rel_cref = cloze.map(|ce| SvgClozeRef { export: ce, owner_id: &rel_key, cloze_base: 0 });
            emit_svg_rich_line(&mut s, &parsed_rel, 0, parsed_rel.plain.len(), &style, rel_cref);
        }
    }

    s.push_str("</svg>\n");
    s
}

fn approx_text_w(s: &str, font_size: f32) -> f32 {
    s.chars().map(|ch| {
        let w = if unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1) >= 2 { 1.0 } else { 0.56 };
        w * font_size
    }).sum()
}

fn esc_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
