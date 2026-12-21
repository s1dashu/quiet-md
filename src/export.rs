//! 下载为 › PDF / Markdown and 打印 of a page: the page as it is now (`Workspace::page_now`), laid
//! out on A4 by the system's web view for PDF and printing (`printing`), or written as Markdown
//! where the user picks after 导出 Markdown 设置 (`ExportMd`, a dialog of its own).

use crate::design::{Button, Dialog, scrim};
use crate::design::Pointer;
use crate::model::Document;
use crate::printing::{self, Job};
use crate::shell::Ask;
use crate::transfer::{file_name, radio, save_path};
use crate::ui::ToastKind;
use fdl_core::vfs::PathExt as _;
use gpui::*;
use std::path::PathBuf;

fn toast(window: AnyWindowHandle, kind: ToastKind, msg: &str, cx: &mut App) {
    crate::design::toast::show(window, crate::design::Toast::new(kind, msg.to_string()), cx);
}

fn done(window: AnyWindowHandle, busy: &'static str, cx: &mut App) {
    crate::design::toast::dismiss_where(window, |tone, t| tone == ToastKind::Info && t == busy, cx);
}

/// Printing and PDF need macOS, Windows or Linux: says so in `window` when not.
fn supported(window: AnyWindowHandle, cx: &mut App) -> bool {
    if !printing::SUPPORTED { toast(window, ToastKind::Error, crate::l10n::tr("打印和导出 PDF 需要 macOS 或 Windows", "Printing and PDF export need macOS or Windows"), cx); }
    printing::SUPPORTED
}

/// 下载为 › PDF: `doc` laid out on A4 by WebKit, saved where the user picks.
pub(crate) fn pdf(doc: Option<(Document, Vec<String>)>, window: &mut Window, cx: &mut App) {
    let h = window.window_handle();
    if !supported(h, cx) { return }
    let Some((doc, subs)) = doc else { return };
    let name = file_name(&doc);
    let view = crate::platform::handle_of(window);
    cx.spawn(async move |cx| {
        // What's missing (Linux: WebKitGTK) is said before the save panel, not after it.
        if let Err(e) = printing::ready(cx).await { cx.update(|cx| toast(h, ToastKind::Error, &e, cx)); return }
        let path = cx.update(|cx| save_path(&format!("{name}.pdf"), cx));
        let Some(mut path) = path.await else { return };
        // The save panel lets the name lose its `.pdf`; add it back, but never
        // replace a file the panel didn't ask about.
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            let mut p = path.into_os_string();
            p.push(".pdf");
            path = PathBuf::from(p);
            if path.fs_exists() {
                let msg = crate::localized_format!("已有同名文件：{}", "A file with this name already exists: {}", path.display());
                cx.update(|cx| toast(h, ToastKind::Error, &msg, cx));
                return;
            }
        }
        cx.update(|cx| toast(h, ToastKind::Info, crate::l10n::text("正在导出文档"), cx));
        let style = crate::themes::active();
        let html = crate::html::print_html(&doc, &crate::html::Options { sub_pages: &subs, style }, cx).await;
        // Never remove the previous export while WebKit or WebView2 can still fail (#730).
        let tmp = path.with_file_name(format!(".quiet-{}.pdf", uuid::Uuid::new_v4()));
        let res = printing::run(html, name, Job::Pdf(tmp.clone()), view, cx).await;
        let ok = matches!(res, Ok(true)) && fdl_core::vfs::read_head(&tmp, 5).is_ok_and(|head| head == b"%PDF-")
            && fdl_core::vfs::rename(&tmp, &path).is_ok();
        if !ok { let _ = fdl_core::vfs::remove_file(&tmp); }
        // A failure with its own message (no WebView2, no WebKitGTK) says it.
        let why = match res { Err(e) => e, _ => crate::l10n::text("导出失败，请重试").to_string() };
        cx.update(|cx| {
            done(h, crate::l10n::text("正在导出文档"), cx);
            if !ok { toast(h, ToastKind::Error, &why, cx); }
        });
    })
    .detach();
}

/// 打印: the system print panel over the same A4 layout as PDF.
pub(crate) fn print(doc: Option<(Document, Vec<String>)>, window: &mut Window, cx: &mut App) {
    let h = window.window_handle();
    if !supported(h, cx) { return }
    let Some((doc, subs)) = doc else { return };
    let name = file_name(&doc);
    let view = crate::platform::handle_of(window);
    cx.spawn(async move |cx| {
        if let Err(e) = printing::ready(cx).await { cx.update(|cx| toast(h, ToastKind::Error, &e, cx)); return }
        cx.update(|cx| toast(h, ToastKind::Info, crate::l10n::text("文档打印中"), cx));
        let html = crate::html::print_html(&doc, &crate::html::Options { sub_pages: &subs, style: crate::themes::active() }, cx).await;
        let res = printing::run(html, name, Job::Print, view, cx).await;
        cx.update(|cx| {
            done(h, crate::l10n::text("文档打印中"), cx);
            if let Err(e) = res { toast(h, ToastKind::Error, &e, cx); }
        });
    })
    .detach();
}

/// 导出 Markdown 设置: what goes with the page (its text only, or its pictures and attachments
/// too), then the .md where the user picks; 所有内容 copies local images into `<name>.assets`
/// beside it.
pub struct ExportMd {
    doc: Document,
    subs: Vec<String>,
    all: bool,
    library: PathBuf,
    /// The window's dialog keys (`Workspace::dialog_focus`), which this one holds while open.
    keys: FocusHandle,
}

impl EventEmitter<Ask> for ExportMd {}

impl ExportMd {
    pub fn new(doc: Document, subs: Vec<String>, all: bool, keys: FocusHandle) -> Self { ExportMd { doc, subs, all, keys, library: crate::store::Store::active_dir() } }

    /// 导出: written off the main thread once the user picked where, saying in the window how it went.
    pub fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (doc, subs, all, h) = (self.doc.clone(), self.subs.clone(), self.all, window.window_handle());
        let library = self.library.clone();
        let path = save_path(&format!("{}.md", file_name(&doc)), cx);
        cx.spawn(async move |_, cx| {
            let Some(path) = path.await else { return };
            let written = cx.background_executor().spawn(async move {
                crate::markdown::export_to(&doc, &path, &subs, all, &library, Some(fdl_core::table::block_markdown))
            }).await;
            let missing = *written.as_ref().unwrap_or(&0);
            if written.is_err() {
                cx.update(|cx| toast(h, ToastKind::Error, crate::l10n::text("导出失败，请重试"), cx));
            } else if missing > 0 {
                cx.update(|cx| toast(h, ToastKind::Error, &crate::localized_count!(missing, "已导出，{missing} 个图片或附件复制失败", "Exported; {missing} image or attachment failed to copy", "Exported; {missing} images or attachments failed to copy"), cx));
            }
        })
        .detach();
        cx.emit(Ask::Close);
    }
}

impl Render for ExportMd {
    /// A `Dialog`: its title, the options, the buttons on the right.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = self.all;
        let option = |id: &'static str, on: bool, label: &'static str, value: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .cursor_control()
                .child(radio(on))
                .child(div().ml(px(8.)).child(label))
                .on_click(cx.listener(move |e, _, _, cx| { e.all = value; cx.notify(); }))
        };
        let (this, this2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let dialog = Dialog::new("export-md")
            .keys_on(&self.keys, move |_, cx| { let _ = this.update(cx, |_, cx| cx.emit(Ask::Close)); },
                Some(move |window: &mut Window, cx: &mut App| { let _ = this2.update(cx, |e, cx| e.export(window, cx)); }))
            .relative()
            .w(px(720.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(crate::l10n::text("导出 Markdown 设置"))
            .closable(cx.listener(|_, _, _, cx| cx.emit(Ask::Close)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_y(px(12.))
                    .child(div().mr(px(40.)).text_color(crate::design::color::muted_foreground()).child(crate::l10n::text("内容范围")))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(24.))
                            .gap_y(px(12.))
                            .child(option("export-md-text", !all, crate::l10n::text("仅文本（不含图片和附件）"), false))
                            .child(option("export-md-all", all, crate::l10n::text("所有内容"), true)),
                    ),
            )
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::outline("export-md-cancel").label(crate::l10n::text("取消")).min_w(px(80.)).on_click(cx.listener(|_, _, _, cx| cx.emit(Ask::Close))))
                    .child(Button::primary("export-md-ok").label(crate::l10n::text("导出")).min_w(px(80.)).on_click(cx.listener(|e, _, window, cx| e.export(window, cx)))),
            );
        deferred(scrim().id("export-md-mask").on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| cx.emit(Ask::Close))).child(dialog)).with_priority(crate::design::layer::DIALOG)
    }
}
