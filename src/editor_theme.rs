pub use crate::theme::{craft, c, ca, rgbaf, ta, TITLE, MONO_FONT, BlockMetrics};
pub use crate::theme::{ui_family, DOC_UI_FONT};
pub use crate::themes::doc_len;
/// The active theme's resolved style (themes.rs).
pub fn style() -> &'static crate::themes::Style { crate::themes::active() }
/// Body text at 外观 › 正文字号 (`themes::doc_len`), like every type metric below.
pub fn body_size() -> f32 { doc_len(style().num("page.size")) }
/// 外观 › 行高 / 段间距 (#591) on top of the theme's (`themes::body_line_for`, `block_gap_for`).
pub fn body_line() -> f32 {
    let size = body_size();
    // a card's few lines need more air than a page's
    let line = if crate::themes::on_card() { (size * 1.6).round() } else { doc_len(style().num("page.line")) };
    crate::themes::body_line_for(size, line)
}
pub fn block_gap() -> f32 { if crate::themes::on_card() { return 6. } crate::themes::block_gap_for(style().num("p.gap"), body_size()) }
fn h(level: u8) -> u8 { level.clamp(1, 9) }
pub fn heading_metrics(level: u8) -> BlockMetrics {
    let (s, l) = (style(), h(level));
    // on a card: a step or two over the text, close to it
    if crate::themes::on_card() {
        let size = (body_size() * [1.28, 1.18, 1.1].get(l as usize - 1).copied().unwrap_or(1.)).round();
        return BlockMetrics { size, line_height: (size * 1.5).round(), mt: 8., mb: 4. }
    }
    BlockMetrics { size: doc_len(s.num(&format!("h{l}.size"))), line_height: doc_len(s.num(&format!("h{l}.line"))), mt: s.num(&format!("h{l}.mt")), mb: s.num(&format!("h{l}.mb")) }
}
pub fn heading_weight(level: u8) -> gpui::FontWeight { gpui::FontWeight(style().num(&format!("h{}.weight", h(level)))) }
pub fn heading_font(level: u8) -> &'static str { crate::themes::doc_font(&format!("h{}.font", h(level))) }
pub fn heading_color(level: u8) -> Option<gpui::Hsla> { style().color(&format!("h{}.color", h(level))) }
/// The page title; 外观 › 标题 小 brings it down to a first heading's size (#558).
pub fn title() -> BlockMetrics {
    let s = style();
    let (mut size, mut line) = (s.num("title.size"), s.num("title.line"));
    if crate::prefs::title_mode() == 1 { (size, line) = (size.min(s.num("h1.size")), line.min(s.num("h1.line"))); }
    BlockMetrics { size: doc_len(size), line_height: doc_len(line), mt: 0., mb: 0. }
}
/// Document text's family: 外观 › 文档字体 when the reader picked one, else the
/// theme's. UI fonts stay the system's.
pub fn body_font() -> &'static str { crate::themes::doc_font("page.font") }
/// The page title's family.
pub fn title_font() -> &'static str { crate::themes::doc_font("title.font") }
pub use crate::themes::tokens::{Theme, TOKENS, base_color};
fn hue(name: &str) -> &str { name.strip_prefix("light-").or_else(|| name.strip_prefix("medium-")).unwrap_or(name) }
pub fn text_color(name: &str) -> Option<gpui::Hsla> { style().palette("color", name).or_else(|| if crate::prefs::feishu() { crate::feishu_theme::text_color(name) } else { crate::theme::text_color(name) }) }
pub fn bg_color(name: &str) -> Option<gpui::Hsla> { style().palette("highlight", name).or_else(|| if crate::prefs::feishu() { crate::feishu_theme::bg_color(name) } else { crate::theme::bg_color(name) }) }
pub fn block_bg(name: &str) -> Option<gpui::Hsla> { style().palette("background", name).or_else(|| if crate::prefs::feishu() { crate::feishu_theme::block_bg(name) } else { crate::theme::block_bg(name) }) }
pub fn bg_swatch(name: &str) -> Option<gpui::Hsla> { if crate::prefs::feishu() { crate::feishu_theme::bg_swatch(name) } else { crate::theme::bg_swatch(name) } }
pub fn callout_bg(name: &str) -> Option<gpui::Hsla> { style().palette("callout", name).or_else(|| if crate::prefs::feishu() { crate::feishu_theme::callout_bg(name) } else { crate::theme::callout_bg(name) }) }
pub fn callout_border(name: &str) -> Option<gpui::Hsla> { style().palette("border", hue(name)).or_else(|| if crate::prefs::feishu() { crate::feishu_theme::callout_border(name) } else { crate::theme::callout_border(name) }) }
pub fn callout_border_swatch(name: &str) -> Option<gpui::Hsla> { if crate::prefs::feishu() { crate::feishu_theme::callout_border_swatch(name) } else { crate::theme::callout_border_swatch(name) } }

pub fn mono_font() -> &'static str { crate::themes::doc_font("pre.font") }

impl Theme {
    pub fn icon() -> gpui::Hsla { if crate::theme::dark() { Self::text_code() } else { crate::theme::Theme::icon() } }
}
