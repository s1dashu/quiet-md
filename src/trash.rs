//! 回收站 page and the confirmation dialogs (删除, 恢复, 彻底删除).
//! Deleted pages wait in the library's `trash/` for the 自动删除 days (1–30, the
//! header's dropdown); each row is a
//! deleted page together with the child pages that went with it.

 
use crate::store::TrashEntry;
pub(crate) use crate::ui::{list_header_text, row_hover, row_line};
use crate::theme::Theme;
use gpui::*;

mod page;
pub(crate) use page::{TrashAsk, TrashPage};

pub const TRASH_MENU_W: f32 = crate::design::menu_w::SM;

pub(crate) struct ListedTrash { pub(crate) lists: Vec<(String, Vec<TrashEntry>)>, pub(crate) warnings: Vec<String> }
pub(crate) struct PurgedTrash { pub(crate) errors: Vec<String> }

/// 自动删除's choices; 自定义 steps through the days between them.
pub(crate) const DAY_CHOICES: [u64; 5] = [1, 3, 7, 14, 30];

/// A row's icon, the sidebar's for what it was: a folder's glyph, a file's
/// (Markdown, 画板, 数据表), else the page's emoji or the page glyph.
#[derive(Debug, PartialEq)]
pub(crate) enum RowIcon<'a> { Emoji(&'a str), Glyph(&'static str) }

pub(crate) fn row_icon(t: &TrashEntry) -> RowIcon<'_> {
    match &t.icon {
        _ if t.meta.folder.is_some() => RowIcon::Glyph("folder"),
        _ if t.meta.named_by_file() => RowIcon::Glyph(crate::search::file_glyph(&t.meta)),
        Some(e) => RowIcon::Emoji(e),
        None => RowIcon::Glyph("doc"),
    }
}

/// 剩余时间: whole days left before the automatic 彻底删除.
pub(crate) fn remaining(deleted: u64, days: u64) -> String {
    let end = deleted + days * 86_400;
    let left = end.saturating_sub(crate::time::now());
    if left < 86_400 { crate::l10n::text("即将彻底删除").into() } else { crate::localized_count!(left.div_ceil(86_400), "{} 天", "{} day", "{} days", left.div_ceil(86_400)) }
}

/// Centred empty-state illustration and caption.
/// An illustration in the app's look: `illus/dark/…` beside `illus/…` holds the dark one (light greys
/// mirrored to deep ones), so a white bin doesn't glow on a dark page.
pub(crate) fn illus_for(path: &'static str) -> SharedString {
    if crate::theme::dark() && let Some(name) = path.strip_prefix("illus/") {
        let dark = format!("illus/dark/{name}");
        if crate::assets::get(&dark).is_some() { return dark.into() }
    }
    path.into()
}

pub(crate) fn empty_state(illus: &'static str, text: &'static str) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .pb(px(64.))
        .child(img(illus_for(illus)).size(px(120.)))
        .child(div().mt(px(16.)).text_size(px(13.)).line_height(px(20.)).text_color(Theme::text_caption()).child(text))
}

#[cfg(test)]
mod tests {
    use super::{RowIcon, TrashEntry, row_icon};
    use crate::doc_kind::DocKind;
    use crate::store::Meta;

    fn entry(meta: Meta, icon: Option<&str>) -> TrashEntry {
        TrashEntry { id: "x".into(), title: "t".into(), icon: icon.map(Into::into), deleted: 0, parent: None, meta }
    }

    #[test]
    fn rows_show_what_they_were() {
        let folder = Meta { folder: Some("夹".into()), ..Default::default() };
        assert_eq!(row_icon(&entry(folder, None)), RowIcon::Glyph("folder"));
        assert_eq!(row_icon(&entry(Meta::default(), None)), RowIcon::Glyph("doc"));
        assert_eq!(row_icon(&entry(Meta::default(), Some("🌱"))), RowIcon::Emoji("🌱"));
        assert_eq!(row_icon(&entry(Meta { markdown: true, ..Default::default() }, None)), RowIcon::Glyph("doc-md"));
        assert_eq!(row_icon(&entry(Meta { kind: DocKind::Board, ..Default::default() }, None)), RowIcon::Glyph("board"));
        assert_eq!(row_icon(&entry(Meta { kind: DocKind::Table, ..Default::default() }, None)), RowIcon::Glyph("doc-table"));
    }
}
