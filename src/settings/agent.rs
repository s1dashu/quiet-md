//! 设置 › Agent: the skill's install line, a prompt for the agent, the CLI, and where a page an agent opens shows.
use crate::settings::view::SettingsView;
use crate::design::{Button, color, geo};
use crate::l10n::tr;
use crate::ui::ToastKind;
use gpui::{prelude::FluentBuilder, *};
#[cfg(target_os = "macos")]
use crate::design::ButtonSize;
use crate::agent_connect::{SKILL_ADD, part, prompt};
#[cfg(target_os = "macos")]
use crate::agent_connect::bundled_cli;
#[cfg(target_os = "macos")]
use crate::agent_connect::install_link;
#[cfg(target_os = "macos")]
use crate::agent_connect::linked;
#[cfg(target_os = "macos")]
use crate::agent_connect::prefetch_panel_web;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use crate::agent_connect::small;

/// Text in the monospace face on the muted fill, with its copy button.
fn code(id: &'static str, text: String, cx: &mut Context<SettingsView>) -> Div { snippet(id, text, true, cx) }

/// `code` for a sentence: the interface's own face.
fn prose(id: &'static str, text: String, cx: &mut Context<SettingsView>) -> Div { snippet(id, text, false, cx) }

fn snippet(id: &'static str, text: String, mono: bool, cx: &mut Context<SettingsView>) -> Div {
    let g = geo();
    let copied = text.clone();
    div().w_full().flex().items_start().gap(px(8.)).pl(px(12.)).pr(px(4.)).py(px(4.)).rounded(px(g.field_r)).bg(color::muted())
        .child(div().flex_1().min_w_0().py(px(4.)).when(mono, |d| d.font_family(crate::theme::MONO_FONT).text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.6))).when(!mono, |d| d.text_size(px(g.text)).line_height(px(g.text * 1.5))).text_color(color::foreground()).child(text))
        .child(Button::ghost(id).icon("copy").on_click(cx.listener(move |w, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            w.show_toast_kind(ToastKind::Success, tr("已复制", "Copied"), cx);
        })))
}

/// 设置 › Agent › 打开文档时显示在: the words of each choice.
fn on_label(on: crate::show_aside::On) -> &'static str {
    use crate::show_aside::On;
    match on { On::Other => tr("另一块屏幕", "Another screen"), On::Here => tr("当前屏幕", "This screen"), On::Behind => tr("只在后台切换", "Switch in the background") }
}

/// 设置 › Agent: the skill's install line, a prompt for the agent, the CLI.
pub(crate) fn page(cx: &mut Context<SettingsView>) -> AnyElement {
    let skill = part(tr("安装 Skill", "Install the skill"), Some(tr("推荐", "Recommended")), tr("把这行粘贴给你的 Agent，它会自己装好，之后就知道怎么用 Quiet。", "Paste this line to your agent. It installs itself and learns how to use Quiet."), vec![
        code("copy-skill", SKILL_ADD.into(), cx).into_any_element(),
    ]);
    let ask = part(tr("让 Agent 帮你安装", "Let your agent set it up"), None, tr("或者把这句话发给你的 Agent。", "Or copy this to your agent."), vec![
        prose("copy-prompt", prompt(), cx).into_any_element(),
    ]);
    // The platform's line: macOS installs the link from here.
    #[cfg(target_os = "macos")]
    let platform = {
        let done = linked();
        Some(div().flex().items_center().gap(px(10.))
            .child(Button::outline("install-cli").sized(ButtonSize::Sm).label(if done { tr("已安装", "Installed") } else { tr("安装命令行工具", "Install Command") }).disabled(done || bundled_cli().is_none())
                .on_click(cx.listener(|w, _, _, cx| match install_link() {
                    Ok(_) => { w.show_toast_kind(ToastKind::Success, tr("已安装到 ~/.local/bin", "Installed in ~/.local/bin"), cx); cx.notify(); prefetch_panel_web(); }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("安装失败", "Install failed")).description(e.to_string()), cx),
                })))
            .child(small(tr("装到 ~/.local/bin，不需要管理员密码", "Goes in ~/.local/bin, no password needed")))
            .into_any_element())
    };
    #[cfg(target_os = "windows")]
    let platform = Some(small(tr("安装程序已把 quiet 加入 PATH，新开的终端里就能用。", "The installer puts quiet on your PATH; open a new terminal to use it.")).into_any_element());
    #[cfg(target_os = "linux")]
    let platform = Some(small(tr("quiet 在安装包的 bin 文件夹里，和 Quiet 放在一起。", "quiet is in the package's bin folder, beside Quiet.")).into_any_element());
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let platform: Option<AnyElement> = None;
    let cli_body = platform.into_iter().chain([code("copy-cli", tr("quiet ls\nquiet read 文件夹/文档\nquiet help", "quiet ls\nquiet read Folder/Note\nquiet help").into(), cx).into_any_element()]).collect();
    let cli = part("CLI", None, tr("Skill 配套的命令行工具：在终端里用 quiet 命令列出、读写、搜索文档和数据库。", "The command the skill uses: list, read, write and search documents and databases with quiet."), cli_body);
    // Where a page an agent opens shows (`show_aside`): seen, without taking the keyboard (2026-12-18).
    let now = crate::show_aside::On::from_pref(&crate::prefs::prefs().agent_open_on);
    let choice = crate::design::Segmented::new("agent-open-on").children(crate::show_aside::On::ALL.into_iter().enumerate().map(|(i, on)| {
        crate::design::Segment::new(("agent-open-on", i), on_label(on)).selected(on == now)
            .on_click(cx.listener(move |w, _, _, cx| w.set_pref(|p| p.agent_open_on = on.pref().into(), cx)))
    }));
    let open_on = part(tr("打开文档时显示在", "Show opened documents on"), None, tr("Agent 打开文档给你看时，Quiet 的窗口显示在哪里。窗口会出现在前面，但不会抢走键盘，你正在别的应用里打的字不受影响；只有你让 Agent 切到 Quiet 时才会切过来。", "Where Quiet's window shows when an agent opens a document for you. It comes up in front but doesn't take the keyboard, so what you're typing in another app stays there; Quiet comes forward only when you ask your agent to switch to it."), vec![
        div().child(choice).into_any_element(),
    ]);
    let card = |id: &'static str, part: AnyElement| crate::design::Card::new(id).w_full().overflow_hidden().child(part).into_any_element();
    div().w_full().flex().flex_col().gap(px(geo().section_gap))
        .child(card("agents-skill", skill)).child(card("agents-ask", ask)).child(card("agents-cli", cli))
        .when(cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux")), |d| d.child(card("agents-open-on", open_on)))
        .into_any_element()
}
