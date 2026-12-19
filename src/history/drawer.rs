//! 版本历史's drawer and the bar over a version being viewed, drawn from the window's
//! `HistoryView`; each button says what it does (`Act`) and the window does it.
use crate::design::HEADER_H;
use crate::input::TextField;
use crate::theme::{self, Theme};
use crate::ui::format_time;
use crate::design::{Button, ButtonSize, Popover, Segment, Segmented, menu as dmenu};
use fdl_core::versions::Version;
use gpui::{prelude::FluentBuilder, *};
use std::rc::Rc;
use super::{BANNER_H, DRAWER_W, HistoryView, Preview, Row, UNDO, cloud_commit, cloud_row, day_key, day_label, delta_text, hhmm, merged, spaced, writers_named};

/// What a button of the drawer or the bar asks for.
#[derive(Clone)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum Act {
    /// A version viewed in place of the page.
    Preview(String),
    /// An agent's round of cloud saves opened or closed (`round`), and `name` viewed.
    Round { round: Option<String>, name: String },
    /// The pencil: naming version `name`.
    Rename(String),
    Close,
    /// 全部 (false) or 已命名 (true).
    Named(bool),
    /// 显示改动.
    Marks,
    /// 返回当前.
    Back,
    /// 恢复到此版本.
    Restore,
    /// 保存当前版本.
    SaveNow,
    /// 另存副本.
    Copy,
    Delete,
    /// 撤回这一轮 (true) or 这次改动 (false), a cloud version's.
    UndoCloud(bool),
    /// 仍然撤回.
    UndoAnyway,
    /// A top-level folder's: a change picked, one of its files opened at it, 导出为 Git 仓库, 撤回 (a round
    /// or the change), 恢复到此版本 (asked first), 仍然撤回.
    SelectChange(String),
    OpenChangeFile { rel: String, commit: String },
    ExportGit,
    UndoFolder(bool),
    RestoreFolder,
    UndoFolderAnyway,
}

pub(crate) type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

pub(crate) fn ask(to: &OnAct, a: Act) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let to = to.clone();
    move |_, window, cx| to(a.clone(), window, cx)
}

/// The mode bar above the page while a snapshot is on screen.
pub(crate) fn banner(h: &HistoryView, p: &Preview, to: &OnAct) -> Option<AnyElement> {
    let v = h.versions.iter().find(|v| v.name == p.name);
    let cloud = cloud_commit(&p.name).and_then(|commit| h.cloud.iter().find(|c| c.commit == commit));
    let when = v.map_or_default(|v| format_time(v.ms / 1000));
    let title = if let Some(c) = cloud { crate::localized_format!("正在查看 {} 上 {} 的版本", "Viewing the version from {} on {}", c.device_name, format_time(c.time / 1000)) } else { match v.and_then(|v| v.label.clone()) {
        Some(label) => crate::localized_format!("正在查看「{}」· {}", "Viewing \u{201c}{}\u{201d} · {}", label, when),
        None => crate::localized_format!("正在查看 {} 的版本", "Viewing the version from {}", when),
    } };
    let (added, removed) = v.and_then(|v| h.delta.get(&v.name).copied()).unwrap_or((0, 0));
    let has_marks = h.versions.iter().position(|x| x.name == p.name).is_some_and(|i| i + 1 < h.versions.len());
    let on = h.marks && has_marks;
    Some(
        div().id("history-banner").flex_none().h(px(BANNER_H)).px(px(16.)).pr(px(DRAWER_W + 24.)).flex().items_center().gap(px(10.))
            .bg(theme::ca(crate::theme::craft::O50, 0.6))
            .border_b_1().border_color(Theme::line_divider())
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.)).text_color(Theme::text()).child(title))
            // A cloud version has no line counts against the one before it here.
            .when(cloud.is_none(), |d| d.child(div().flex_none().text_size(px(11.)).text_color(Theme::text_caption())
                .child({ let t = crate::localized_format!("+{} 行 −{} 行", "+{} −{} lines", added, removed); if crate::l10n::english() && added + removed == 1 { t.replace(" lines", " line") } else { t } })))
            .child(div().flex_1())
            .child(
                Button::ghost("history-marks").selected(on).disabled(!has_marks)
                    .when(has_marks, |d| d.on_click(ask(to, Act::Marks)))
                    .label(crate::l10n::tr("显示改动", "Show changes")),
            )
            .child(Button::outline("history-back").sized(ButtonSize::Tool).label(crate::l10n::tr("返回当前", "Back to now"))
                .on_click(ask(to, Act::Back)))
            .child(Button::primary("history-restore").sized(ButtonSize::Tool).label(crate::l10n::tr("恢复到此版本", "Restore this version"))
                .on_click(ask(to, Act::Restore)))
            .into_any_element(),
    )
}

/// The 版本历史 drawer: a floating card like the app's other panels (popover surface, 13pt text,
/// rows as menu rows). Header: title, count, 全部 / 已命名; then the versions by day; at the foot,
/// 保存当前版本 and, for the version being previewed, 另存副本 and 删除.
pub(crate) fn drawer(h: &HistoryView, renaming: Option<(String, Entity<TextField>)>, keeps: bool, to: &OnAct, window: &Window) -> AnyElement {
    let selected = h.selected.clone();
    let (locals, clouds) = merged(&h.versions, &h.cloud);
    let all = locals.len() + clouds.len();
    let visible: Vec<&Version> = locals.into_iter().filter(|v| !h.named_only || v.label.is_some()).collect();
    let mut rows: Vec<AnyElement> = vec![];
    let mut day: Option<(i64, u32, u32)> = None;
    // the snapshots kept here and (not under 已命名) the cloud's versions, newest first, strictly by time
    let mut listed: Vec<Row> = visible.into_iter().map(Row::Local).chain(clouds.into_iter().filter(|_| !h.named_only).map(Row::Cloud)).collect();
    listed.sort_by_key(|r| std::cmp::Reverse(r.ms()));
    // An agent's round saved several times in a row: one row, opened to show each.
    let round = |r: &Row| match r { Row::Cloud(c) => h.authors.get(&c.commit).and_then(|a| a.1.clone()), _ => None };
    let rounds: Vec<Option<String>> = listed.iter().map(round).collect();
    let run = |i: usize| (i..rounds.len()).take_while(|&j| rounds[j].is_some() && rounds[j] == rounds[i]).count();
    for (i, r) in listed.iter().enumerate() {
        let member = rounds[i].is_some() && i > 0 && rounds[i - 1] == rounds[i];
        if member && !rounds[i].as_ref().is_some_and(|b| h.expanded.contains(b)) { continue }
        let key = day_key(r.ms() / 1000);
        if day != Some(key) {
            day = Some(key);
            rows.push(
                div().flex_none().h(px(30.)).px(px(13.)).flex().items_end().pb(px(4.))
                    .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text_caption()).child(day_label(r.ms() / 1000)).into_any_element(),
            );
        }
        let v = match r {
            Row::Local(v) => *v,
            Row::Cloud(c) => {
                let name = r.name();
                let on = selected.as_deref() == Some(name.as_str());
                let who = h.authors.get(&c.commit).map(|a| writers_named(&a.0)).unwrap_or_else(|| if c.device_name == fdl_core::device::device().label() { crate::l10n::tr("你", "You").to_string() } else { crate::localized_format!("云端 · {}", "Cloud · {}", c.device_name).to_string() });
                // The newest of a round saved more than once heads it; the rest, opened, sit under it.
                let n = if member { 1 } else { run(i) };
                let head = rounds[i].clone().filter(|_| n > 1);
                let open = head.as_ref().is_some_and(|b| h.expanded.contains(b));
                let text = match &head { Some(_) => crate::localized_format!("{}的一轮 · {} 次保存", "{}’s round · {} saves", spaced(who.split(" · ").next().unwrap_or(&who)), n), None => who };
                let toggle = head.clone();
                rows.push(
                    cloud_row(("history-row", i), hhmm(c.time / 1000), text, on, member, head.is_some().then_some(open))
                        .on_click(ask(to, Act::Round { round: toggle, name }))
                        .into_any_element(),
                );
                continue;
            }
        };
        let name = v.name.clone();
        let on = selected.as_deref() == Some(name.as_str());
        let group = format!("hrow-{i}");
        let delta = delta_text(&name, &h.delta);
        let label = v.label.clone();
        let editing = renaming.as_ref().is_some_and(|(n, _)| n == &name);
        let field = renaming.as_ref().filter(|(n, _)| n == &name).map(|(_, f)| f.clone());
        let click_name = name.clone();
        rows.push(
            div().id(("history-row", i)).group(group.clone()).flex_none().mx(px(dmenu::PAD))
                .h(px(if label.is_some() { 48. } else { 36. })).px(px(8.))
                .flex().flex_row().items_center().gap(px(10.)).rounded(px(crate::design::G.menu_row_r))
                .when(on, |d| d.bg(crate::design::color::accent()))
                .when(!editing && !on, |d| d.hover(|s| s.bg(Theme::fill_hover())))
                .when(!editing, |d| d.cursor_default().on_click(ask(to, Act::Preview(click_name))))
                .when(editing, |d| d.bg(Theme::fill_hover()))
                .child(div().flex_none().w(px(40.)).text_size(px(13.)).text_color(crate::design::color::foreground())
                    .when(on, |d| d.font_weight(FontWeight::MEDIUM)).child(hhmm(v.ms / 1000)))
                .child(match field {
                    Some(field) => div().flex_1().min_w_0().child(field).into_any_element(),
                    None => div().flex_1().min_w_0().flex().flex_col().justify_center()
                        .when_some(label.clone(), |d, l| d.child(div().text_size(px(13.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text())
                            .overflow_hidden().whitespace_nowrap().text_ellipsis().child(l)))
                        .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption())
                            .overflow_hidden().whitespace_nowrap().text_ellipsis().child(crate::localized_format!("你 · {}", "You · {}", delta)))
                        .into_any_element(),
                })
                .when(!editing, |d| d.child(
                    Button::ghost(("history-rename", i)).sized(ButtonSize::Xs).icon("pen-line")
                        .invisible().group_hover(group.clone(), |s| s.visible())
                        .on_click(ask(to, Act::Rename(name))),
                ))
                .into_any_element(),
        );
    }
    let count = h.versions.iter().filter(|v| v.label.is_some()).count();
    let has_sel = selected.is_some();
    // 全部 / 已命名: a segmented control
    let tab = |id: &'static str, text: String, on: bool| Segment::new(id, text).selected(on);
    let header = div().flex_none().pt(px(14.)).pb(px(8.)).px(px(14.)).flex().flex_col().gap(px(10.))
        .child(div().flex().items_center().gap(px(8.))
            .child(div().flex_1().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).child(crate::l10n::tr("版本历史", "Version history")))
            .child(Button::ghost("history-close").sized(ButtonSize::Xs).icon("x").on_click(ask(to, Act::Close))))
        .child(Segmented::new("history-tabs")
            .child(tab("history-all", crate::localized_format!("全部 {}", "All {}", all), !h.named_only)
                .on_click(ask(to, Act::Named(false))))
            .child(tab("history-named", crate::localized_format!("已命名 {}", "Named {}", count), h.named_only)
                .on_click(ask(to, Act::Named(true)))));
    let empty = |title: &'static str, hint: &'static str| div().flex_1().flex().flex_col().items_center().justify_center().gap(px(6.)).px(px(28.)).pb(px(40.))
        .child(crate::ui::icon("restore", 28., Theme::text_placeholder()))
        .child(div().mt(px(4.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(Theme::text()).child(title))
        .child(div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::text_caption()).text_center().child(hint));
    let cloud_sel = selected.as_deref().is_some_and(|s| cloud_commit(s).is_some());
    let list = if listed.is_empty() {
        if h.versions.is_empty() {
            empty(crate::l10n::tr("还没有历史版本", "No versions yet"), crate::l10n::tr("编辑时每 5 分钟自动保存一份；保留的份数在 设置 › 编辑 里调。", "A version is kept every 5 minutes as you edit. How many are kept is in Settings › Editing."))
        } else {
            empty(crate::l10n::tr("还没有命名版本", "Nothing named yet"), crate::l10n::tr("把鼠标移到某一版上，点铅笔给它起个名字。", "Hover a version and click the pencil to name it."))
        }.into_any_element()
    } else {
        crate::design::scroll::make_room(div().id("history-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&h.list_scroll).flex().flex_col().pb(px(6.)), "history-list", dmenu::PAD).children(rows).child(crate::design::scroll::bar_corners("history-list", &h.list_scroll, 0., crate::design::scroll::WINDOW_R)).into_any_element()
    };
    let act = |id: &'static str, text: &'static str| Button::ghost(id).label(text);
    // A cloud version selected: undoing what it (or its agent's round) did to the page, later edits kept.
    let undo = UNDO && cloud_sel;
    let round = undo && selected.as_deref().and_then(cloud_commit).and_then(|commit| h.cloud.iter().find(|c| c.commit == commit))
        .and_then(|c| h.authors.get(&c.commit)).is_some_and(|a| a.1.is_some());
    let footer = div().flex_none().border_t_1().border_color(Theme::line_divider()).p(px(12.)).flex().items_center().gap(px(4.))
        .when(undo, |d| d
            .when(round, |d| d.child(Button::outline("history-undo-round").sized(ButtonSize::Tool).disabled(h.past.is_none()).label(crate::l10n::tr("撤回这一轮", "Undo this round"))
                .on_click(ask(to, Act::UndoCloud(true)))))
            .child(div().flex_1())
            .child(Button::outline("history-undo-change").sized(ButtonSize::Tool).label(crate::l10n::tr("撤回这次改动", "Undo this change")).disabled(h.past.is_none())
                .on_click(ask(to, Act::UndoCloud(false)))))
        .when(!undo && keeps, |d| d.child(Button::outline("history-snapshot").sized(ButtonSize::Tool).label(crate::l10n::tr("保存当前版本", "Save a version"))
            .on_click(ask(to, Act::SaveNow))))
        .when(!undo, |d| d.child(div().flex_1()))
        // these act on the version being previewed: shown only while there is one
        .when(has_sel && !cloud_sel, |d| d
            .child(act("history-copy", crate::l10n::tr("另存副本", "Save as copy")).on_click(ask(to, Act::Copy)))
            .child(Button::destructive("history-delete").sized(ButtonSize::Tool).label(crate::l10n::tr("删除", "Delete"))
                .on_click(ask(to, Act::Delete))));
    // Under the header and clear of the bars: the note pads its content by the status bar, which
    // an absolute child doesn't get (it covered half a phone's header, its foot on the home indicator).
    Popover::new("history-drawer").absolute().top(px(HEADER_H + 8. + f32::from(window.insets().safe_area.top))).right(px(8.))
        .bottom(px(8. + f32::from(window.insets().safe_area.bottom))).w(px(DRAWER_W))
        .flex().flex_col().overflow_hidden()
        .child(header)
        // A round edited again since is no failure: a notice (amber dot) with 仍然撤回; anything else, red.
        .children(h.error.clone().map(|e| div().flex_none().mx(px(14.)).mb(px(6.)).child(if h.blocked.is_some() {
            crate::design::Notice::new(crate::l10n::tr("之后对这几段的修改会丢掉，历史里还能找回", "Later edits to these blocks are dropped; they stay in the history")).title(e).plain()
                .action(Button::outline("history-undo-anyway").sized(ButtonSize::Tool).label(crate::l10n::tr("仍然撤回", "Undo anyway"))
                    .on_click(ask(to, Act::UndoAnyway)))
                .into_any_element()
        } else {
            div().text_size(px(12.)).line_height(px(18.)).text_color(Theme::danger()).child(e).into_any_element()
        })))
        .child(list)
        .child(footer)
        .into_any_element()
}
