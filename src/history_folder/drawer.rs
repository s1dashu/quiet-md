//! A top-level folder's 版本历史 drawer (`history_folder`): its changes by day, a change's files,
//! 撤回 and 恢复到此版本; drawn from the window's `HistoryView`, acting through `history::Act`.
use crate::design::HEADER_H;
use crate::design::{Button, ButtonSize, Popover, menu as dmenu};
use crate::history::{Act, Folder, HistoryView, OnAct, DRAWER_W, ask, change_file_row, change_row, day_key, day_label, hhmm};
use crate::theme::Theme;
use gpui::{prelude::FluentBuilder, *};

pub(crate) fn drawer(h: &HistoryView, f: &Folder, to: &OnAct, window: &Window) -> AnyElement {
    let ready = h.past.is_some() && !f.busy;
    let mut rows: Vec<AnyElement> = vec![];
    let mut day = None;
    for (i, c) in f.changes.iter().enumerate() {
        let key = day_key(c.ms / 1000);
        if day != Some(key) {
            day = Some(key);
            rows.push(div().flex_none().h(px(30.)).px(px(13.)).flex().items_end().pb(px(4.))
                .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text_caption()).child(day_label(c.ms / 1000)).into_any_element());
        }
        let on = f.selected.as_deref() == Some(c.commit.as_str());
        let what = match c.files.as_slice() {
            [one] => one.rsplit('/').next().unwrap_or(one).trim_end_matches(".xml").to_string(),
            many => crate::localized_format!("改了 {} 个文件", "Changed {} files", many.len()).to_string(),
        };
        let commit = c.commit.clone();
        rows.push(change_row(("folder-history-row", i), hhmm(c.ms / 1000), c.who.clone(), what, on)
            .on_click(ask(to, Act::SelectChange(commit))).into_any_element());
        // the change selected: its files, each opening that page at this change
        if on && !c.files.is_empty() {
            for (j, file) in c.files.iter().enumerate() {
                let (rel, commit) = (file.clone(), c.commit.clone());
                rows.push(change_file_row(("folder-history-file", i * 1000 + j), file)
                    .on_click(ask(to, Act::OpenChangeFile { rel, commit })).into_any_element());
            }
        }
    }
    let header = div().flex_none().pt(px(14.)).pb(px(8.)).px(px(14.)).flex().items_center().gap(px(8.))
        .child(div().flex_1().min_w_0().flex().flex_col()
            .child(div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(crate::l10n::tr("版本历史", "Version history")))
            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).overflow_hidden().whitespace_nowrap().text_ellipsis().child(f.name.clone())))
        .child(Button::ghost("history-close").sized(ButtonSize::Xs).icon("x").on_click(ask(to, Act::Close)));
    let list = if rows.is_empty() {
        div().flex_1().flex().items_center().justify_center().px(px(28.)).pb(px(40.)).text_size(px(12.)).text_color(Theme::text_caption())
            .child(if f.read { crate::l10n::tr("还没有历史版本", "No versions yet") } else { crate::l10n::tr("正在打开…", "Opening…") }).into_any_element()
    } else {
        crate::design::scroll::make_room(div().id("history-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&h.list_scroll).flex().flex_col().pb(px(6.)), "history-list", dmenu::PAD)
            .children(rows).child(crate::design::scroll::bar_corners("history-list", &h.list_scroll, 0., crate::design::scroll::WINDOW_R)).into_any_element()
    };
    let selected = f.changes.iter().find(|c| Some(&c.commit) == f.selected.as_ref());
    let round = selected.is_some_and(|c| c.round.is_some());
    let footer = div().flex_none().border_t_1().border_color(Theme::line_divider()).p(px(12.)).flex().items_center().gap(px(4.))
        .when(selected.is_none(), |d| d.child(Button::outline("history-export-git").sized(ButtonSize::Tool).disabled(!ready).label(crate::l10n::tr("导出为 Git 仓库", "Export as Git repository"))
            .on_click(ask(to, Act::ExportGit))))
        .when(selected.is_some(), |d| d
            .child(Button::outline("history-undo").sized(ButtonSize::Tool).disabled(!ready)
                .label(if round { crate::l10n::tr("撤回这一轮", "Undo this round") } else { crate::l10n::tr("撤回这次改动", "Undo this change") })
                .on_click(ask(to, Act::UndoFolder(round))))
            .child(div().flex_1())
            .child(Button::outline("history-restore-folder").sized(ButtonSize::Tool).disabled(!ready).label(crate::l10n::tr("恢复到此版本", "Restore this version"))
                .on_click(ask(to, Act::RestoreFolder))));
    Popover::new("history-drawer").absolute().top(px(HEADER_H + 8. + f32::from(window.insets().safe_area.top))).right(px(8.))
        .bottom(px(8. + f32::from(window.insets().safe_area.bottom))).w(px(DRAWER_W))
        .flex().flex_col().overflow_hidden()
        .child(header)
        // A round edited again since is no failure: a notice (amber dot) with 仍然撤回; anything else, red.
        .children(h.error.clone().map(|e| div().flex_none().mx(px(14.)).mb(px(6.)).child(if h.blocked.is_some() {
            crate::design::Notice::new(crate::l10n::tr("之后对这几段的修改会丢掉，历史里还能找回", "Later edits to these blocks are dropped; they stay in the history")).title(e).plain()
                .action(Button::outline("history-undo-anyway").sized(ButtonSize::Tool).label(crate::l10n::tr("仍然撤回", "Undo anyway"))
                    .on_click(ask(to, Act::UndoFolderAnyway)))
                .into_any_element()
        } else {
            div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::danger()).child(e).into_any_element()
        })))
        .child(list)
        .child(footer)
        .into_any_element()
}
