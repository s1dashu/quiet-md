//! 版本历史: a drawer on the right while the page itself shows the chosen
//! snapshot in place, read-only — the Google Docs / 飞书 shape. The drawer is
//! the index (grouped by day, with the size of each change); the page is the
//! preview; 显示改动 tints the blocks that version added or rewrote.
//!
//! Nothing here writes the previewed text back: the editor is put in reading
//! mode (`Editor::set_preview`) and `flush` refuses while a preview is up.

 
use fdl_core::editor::core::Core;
use crate::input::TextField;
use crate::theme::Theme;
use crate::ui::format_date;
use crate::design::menu as dmenu;
use fdl_core::versions::Version;
use fdl_core::object_model::FileVersion;
use gpui::{prelude::FluentBuilder, *};
use std::collections::{HashMap, HashSet};

/// The folder's history the drawer reads who made each cloud version from, and undoes with (`history_ops`).
mod drawer;
pub(crate) use drawer::{Act, OnAct, banner, drawer};
mod versions;
pub(crate) use versions::{CloudReads, Versions};
#[cfg(not(target_family = "wasm"))]
pub(crate) use drawer::ask;

#[cfg(not(target_family = "wasm"))]
pub type Past = std::sync::Arc<fdl_core::history_ops::Hist>;
#[cfg(target_family = "wasm")]
pub type Past = ();

/// 撤回这一轮 / 撤回这次改动 are offered: the desktop, where the folder's history is read here.
pub(crate) const UNDO: bool = cfg!(not(any(target_family = "wasm", mobile)));

/// The drawer sits inside the note, flush with its right edge.
pub const DRAWER_W: f32 = 300.;
pub const BANNER_H: f32 = 40.;

pub struct HistoryView {
    pub id: String,
    pub versions: Vec<Version>,
    pub selected: Option<String>,
    /// 显示改动: tint the blocks this version added or rewrote.
    pub marks: bool,
    /// 仅看命名版本.
    pub named_only: bool,
    /// `+lines −lines` per snapshot, against the one before it.
    pub delta: HashMap<String, (usize, usize)>,
    pub error: Option<String>,
    pub list_scroll: ScrollHandle,
    /// The file's versions in the cloud (cloud sync), newest first, once read; `cloud_from`: its
    /// top-level folder and path there, while it syncs.
    pub cloud: Vec<FileVersion>,
    pub cloud_from: Option<(String, String)>,
    /// The folder's history, once read: who made each cloud version, and what undoing goes by.
    pub past: Option<Past>,
    /// Cloud version's commit → (who, the agent's round it was part of for this file).
    pub authors: HashMap<String, (String, Option<String>)>,
    /// Rounds shown version by version.
    pub expanded: HashSet<String>,
    /// An undo that met later edits: (the round's, the commit) — 仍然撤回 does it anyway.
    pub blocked: Option<(bool, String)>,
    /// The folder's own history instead of a page's (a top-level folder's 版本历史): `history_folder`.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub folder: Option<Folder>,
    /// The cloud version to show once the list is read, by commit (a folder's change, one of its files opened).
    pub pending: Option<String>,
}

/// A top-level folder's 版本历史: its changes newest first, each with who made it and the files it touched.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub struct Folder {
    pub key: String,
    pub root: std::path::PathBuf,
    pub name: String,
    /// Read yet (the list is empty until then).
    pub read: bool,
    pub changes: Vec<FolderChange>,
    /// The change shown, by commit.
    pub selected: Option<String>,
    /// Working in the background (undo, restore, export): its buttons wait.
    pub busy: bool,
}

#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub struct FolderChange { pub index: usize, pub commit: String, pub ms: u64, pub who: String, pub round: Option<String>, pub files: Vec<String> }

/// What a cloud version is called in `selected` (local snapshots go by their file name).
pub(crate) const CLOUD: &str = "cloud:";

/// The commit of a cloud version (by commit: two commits can hold the same contents).
pub(crate) fn cloud_commit(name: &str) -> Option<&str> { name.strip_prefix(CLOUD) }

/// A row of the drawer: a snapshot kept here, or a version in the cloud.
#[derive(Clone, Copy)]
pub(crate) enum Row<'a> { Local(&'a Version), Cloud(&'a FileVersion) }
impl Row<'_> {
    pub(crate) fn ms(&self) -> u64 { match self { Row::Local(v) => v.ms, Row::Cloud(v) => v.time } }
    pub(crate) fn name(&self) -> String { match self { Row::Local(v) => v.name.clone(), Row::Cloud(v) => format!("{CLOUD}{}", v.commit) } }
}

/// The editor state before the preview began — document, caret, selection and
/// undo stack — so 返回当前 is exact.
pub struct Preview {
    pub core: Core,
    pub reading: bool,
    pub name: String,
}

pub struct VersionRename {
    pub name: String,
    pub field: Entity<TextField>,
    pub(crate) _subs: Vec<Subscription>,
}


pub(crate) fn day_key(secs: u64) -> (i64, u32, u32) {
    let (y, m, d, _, _) = crate::time::civil(secs);
    (y, m, d)
}

pub(crate) fn day_label(secs: u64) -> SharedString {
    let now = crate::time::now();
    let day = day_key(secs);
    if day == day_key(now) {
        crate::l10n::tr("今天", "Today").into()
    } else if day == day_key(now.saturating_sub(86_400)) {
        crate::l10n::tr("昨天", "Yesterday").into()
    } else {
        format_date(secs).into()
    }
}

pub(crate) fn hhmm(secs: u64) -> String {
    let (_, _, _, h, mi) = crate::time::civil(secs);
    format!("{h:02}:{mi:02}")
}

/// `+12 行 −3 行`, or the note that this is the earliest snapshot.
pub(crate) fn delta_text(name: &str, delta: &HashMap<String, (usize, usize)>) -> String {
    let text = match delta.get(name).copied() {
        None => crate::l10n::tr("最早的一份", "Earliest").to_string(),
        // Same line count, different text (a rewrite inside one line): the
        // version exists, it just cannot be summarised in lines.
        Some((0, 0)) => crate::l10n::tr("与上一份同行数", "Same length").to_string(),
        Some((a, 0)) => crate::localized_format!("+{} 行", "+{} lines", a),
        Some((0, r)) => crate::localized_format!("−{} 行", "−{} lines", r),
        Some((a, r)) => crate::localized_format!("+{} 行 −{} 行", "+{} −{} lines", a, r),
    };
    // one line, not "1 lines" (English only: Chinese has no plural)
    match delta.get(name).copied() { Some((a, r)) if crate::l10n::english() && a.max(r) == 1 && a + r <= 1 => text.replace(" lines", " line"), _ => text }
}

/// The page's snapshots kept here and its cloud versions as one timeline: a save that is in both (a
/// snapshot as long as a cloud version made within 10 s of it) is listed once — as the cloud's, which
/// says who made it, unless the snapshot was named, which keeps the name.
pub(crate) fn same_save(v: &Version, c: &FileVersion) -> bool { v.size == c.size && v.ms.abs_diff(c.time) <= 10_000 }

pub(crate) fn merged<'a>(versions: &'a [Version], cloud: &'a [FileVersion]) -> (Vec<&'a Version>, Vec<&'a FileVersion>) {
    let same = same_save;
    let locals: Vec<&Version> = versions.iter().filter(|v| v.label.is_some() || !cloud.iter().any(|c| same(v, c))).collect();
    let clouds = cloud.iter().filter(|c| !versions.iter().any(|v| v.label.is_some() && same(v, c))).collect();
    (locals, clouds)
}

/// A cloud version's row in the 版本历史 drawer: its time, then who (a round's head says how many saves and
/// has a chevron, `Some(open)`), lit when selected; `member`: one save of an opened round, under its head.
pub(crate) fn cloud_row(id: impl Into<ElementId>, time: String, text: String, on: bool, member: bool, chevron: Option<bool>) -> Stateful<Div> {
    div().id(id).flex_none().mx(px(dmenu::PAD)).h(px(36.)).px(px(8.)).when(member, |d| d.pl(px(24.)))
        .flex().flex_row().items_center().gap(px(10.)).rounded(px(crate::design::G.menu_row_r))
        .when(on, |d| d.bg(crate::design::color::accent()))
        .when(!on, |d| d.hover(|s| s.bg(Theme::fill_hover())))
        .cursor_default()
        .child(div().flex_none().w(px(40.)).text_size(px(13.)).text_color(crate::design::color::foreground()).when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(time))
        .child(div().flex_1().min_w_0().flex().items_center().gap(px(6.)).text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption())
            .child(crate::design::icon("cloud", 12., Theme::text_caption()))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text)))
        .when_some(chevron, |d, open| d.child(crate::design::icon(if open { "chevron-down" } else { "chevron-right" }, 12., Theme::text_caption())))
}

/// A folder's change in its 版本历史 drawer: the time, who, and the file it touched or how many.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn change_row(id: impl Into<ElementId>, time: String, who: String, what: String, on: bool) -> Stateful<Div> {
    div().id(id).flex_none().mx(px(dmenu::PAD)).h(px(48.)).px(px(8.))
        .flex().flex_row().items_center().gap(px(10.)).rounded(px(crate::design::G.menu_row_r))
        .when(on, |d| d.bg(crate::design::color::accent()))
        .when(!on, |d| d.hover(|s| s.bg(Theme::fill_hover())))
        .cursor_default()
        .child(div().flex_none().w(px(40.)).text_size(px(13.)).text_color(crate::design::color::foreground()).when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(time))
        .child(div().flex_1().min_w_0().flex().flex_col().justify_center()
            .child(div().text_size(px(13.)).line_height(px(20.)).text_color(Theme::text()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(who))
            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(what)))
}

/// A file of the change selected, under its row (a click opens that page at the change).
#[cfg(not(target_family = "wasm"))]
pub(crate) fn change_file_row(id: impl Into<ElementId>, path: &str) -> Stateful<Div> {
    div().id(id).flex_none().mx(px(dmenu::PAD)).h(px(30.)).pl(px(58.)).pr(px(8.))
        .flex().items_center().gap(px(6.)).rounded(px(crate::design::G.menu_row_r)).hover(|s| s.bg(Theme::fill_hover())).cursor_default()
        .child(crate::design::icon("file-text", 12., Theme::text_caption()))
        .child(div().min_w_0().text_size(px(12.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(path.trim_end_matches(".xml").to_string()))
}

/// Who made a cloud version as the drawer names them: the writers a commit records (in Chinese, as
/// `provenance` words them) in the interface's language, an agent by its own name, the device after.
/// A name set into Chinese text: a space on each side that meets a Latin letter or digit
/// (「Claude Code 的一轮」, 「命令行的一轮」); as it is in other languages.
pub(crate) fn spaced(name: &str) -> String {
    if crate::l10n::english() { return name.to_string() }
    let latin = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    format!("{}{name}{}", if latin(name.chars().next()) { " " } else { "" }, if latin(name.chars().last()) { " " } else { "" })
}

/// `who` (as `history_ops::who_of` words it) for a commit this computer made: without the device,
/// which every row would repeat; 你 when the device was all it said. By name as well as id: a cloud
/// session kept apart (`QUIET_CLOUD_HOME`) has an id of its own on the same computer.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn here(c: &fdl_core::git_export::Commit, who: String) -> String {
    let d = fdl_core::device::device();
    if c.device != d.id && c.device_name != d.label() { return who }
    match who.rsplit_once(" · ") { Some((ws, _)) => ws.to_string(), None => "你".into() }
}

pub(crate) fn writers_named(who: &str) -> String {
    let word = |w: &str| match w {
        "你" => crate::l10n::tr("你", "You").to_string(),
        "命令行" => crate::l10n::tr("命令行", "Command line").to_string(),
        "同步" => crate::l10n::tr("同步", "Sync").to_string(),
        "另一个程序" | "其他程序" => crate::l10n::tr("其他程序", "Another app").to_string(),
        w => w.to_string(),
    };
    match who.split_once(" · ") {
        Some((ws, device)) => format!("{} · {device}", ws.split('、').map(word).collect::<Vec<_>>().join(crate::l10n::tr("、", ", "))),
        None => who.split('、').map(word).collect::<Vec<_>>().join(crate::l10n::tr("、", ", ")),
    }
}
