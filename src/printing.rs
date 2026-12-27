//! 下载为 → PDF and 打印 on A4. macOS: the exported HTML page loads in an
//! off-screen WKWebView, then goes through an `NSPrintOperation` — saved
//! straight to a file for PDF, or behind the system print panel for 打印.
//! Windows: the same page in a hidden WebView2, then `PrintToPdf`, or the
//! system print dialog followed by WebView2's `Print` to the chosen printer.
//! Linux: the same page in the system's WebKitGTK, in a helper of its own (`webkit`).

use gpui::*;
use std::path::PathBuf;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::time::Duration;

pub const SUPPORTED: bool = cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux"));

#[cfg(target_os = "linux")]
pub mod webkit;
#[cfg(target_os = "macos")]
mod pdf_links;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod anchors;
#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
mod linux_links;

pub enum Job {
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows", target_os = "linux")), allow(dead_code))] // No backend elsewhere.
    Pdf(PathBuf),
    Print,
}

// A photo-heavy page can be hundreds of MB. Stream the page-number style into
// the temporary file without constructing a second copy on the UI thread (#730).
#[cfg(any(target_os = "windows", test))]
fn write_webview_page(mut file: impl std::io::Write, html: &str, numbers: bool) -> std::io::Result<()> {
    if numbers && let Some(at) = html.find("</head>") {
        file.write_all(&html.as_bytes()[..at])?;
        file.write_all(b"<style>@page{@bottom-center{content:counter(page);font:9pt sans-serif;color:#737373}}</style>")?;
        file.write_all(&html.as_bytes()[at..])
    } else { file.write_all(html.as_bytes()) }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn printing_keeps_embedded_images_intact_with_page_numbers() {
    let html = "<head>笔记</head><img src='data:image/png;base64,dGVzdA=='>";
    for numbers in [false, true] {
        let mut out = vec![];
        write_webview_page(&mut out, html, numbers).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text.contains("counter(page)"), numbers);
        assert!(text.starts_with("<head>笔记") && text.ends_with(&html[html.find("</head>").unwrap()..]));
        if !numbers { assert_eq!(text, html); }
    }
}

/// Lays out `html` and runs the job; `Ok(false)` when the user cancelled
/// the print panel. With 编辑 › 页码 on, each page has its number at the bottom centre (#689).
pub async fn run(html: String, title: String, job: Job, parent: usize, cx: &mut AsyncApp) -> Result<bool, String> {
    let numbers = crate::prefs::prefs().page_numbers;
    #[cfg(target_os = "macos")]
    {
        native::run(html, title, job, numbers, parent, cx).await
    }
    #[cfg(target_os = "windows")]
    {
        webview2::run(html, title, job, numbers, parent, cx).await
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (title, parent); // GTK names the print job after the page's <title>; the dialog has no parent of ours.
        let pdf = match job { Job::Pdf(p) => Some(p), Job::Print => None };
        cx.background_executor().spawn(async move { webkit::run(&html, pdf.as_deref(), numbers) }).await
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (html, title, job, numbers, parent, cx);
        Err(crate::l10n::tr("打印和导出 PDF 需要 macOS 或 Windows", "Printing and PDF export need macOS or Windows").into())
    }
}

/// Whether this system can print: Err with what's missing (Linux: WebKitGTK, asked of a helper).
pub async fn ready(cx: &mut AsyncApp) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    { cx.background_executor().spawn(async { webkit::check() }).await }
    #[cfg(not(target_os = "linux"))]
    { let _ = cx; Ok(()) }
}

#[cfg(target_os = "macos")]
pub(crate) mod native {
    use super::*;
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use objc::declare::ClassDecl;
    use objc::runtime::{BOOL, Class, NO, Object, Sel, YES};
    use objc::{class, msg_send, sel, sel_impl};

    #[link(name = "WebKit", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSPrintJobSavingURL: *mut Object;
        static NSPrintSaveJob: *mut Object;
    }

    #[link(name = "PDFKit", kind = "framework")]
    unsafe extern "C" {}

    type Cg = *mut std::ffi::c_void;
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPDFContextCreateWithURL(url: *mut Object, media_box: *const CGRect, info: *mut Object) -> Cg;
        fn CGPDFContextBeginPage(c: Cg, info: *mut Object);
        fn CGPDFContextEndPage(c: Cg);
        fn CGPDFContextClose(c: Cg);
        fn CGPDFContextSetURLForRect(c: Cg, url: *mut Object, rect: CGRect);
        fn CGContextDrawPDFPage(c: Cg, page: Cg);
        fn CGContextRelease(c: Cg);
    }

    /// `src` written to `dst` with each page's number in its bottom margin: WebKit leaves the margins empty
    /// and knows no `@page` boxes. The pages are drawn as they are, their links made again.
    #[cfg(test)]
    pub(super) fn number_pages(src: &std::path::Path, dst: &std::path::Path) -> Option<usize> {
        finish_pdf(src, dst, true, &Default::default())
    }

    fn finish_pdf(src: &std::path::Path, dst: &std::path::Path, numbers: bool, anchors: &pdf_links::Anchors) -> Option<usize> {
        unsafe {
            let pool: *mut Object = msg_send![class!(NSAutoreleasePool), new];
            let url = |p: &std::path::Path| -> *mut Object { msg_send![class!(NSURL), fileURLWithPath: ns_string(&p.to_string_lossy())] };
            let doc: *mut Object = msg_send![class!(PDFDocument), alloc];
            let doc: *mut Object = msg_send![doc, initWithURL: url(src)];
            let pages: usize = if doc.is_null() { 0 } else { msg_send![doc, pageCount] };
            let missing = pdf_links::missing(doc, pages, anchors);
            if !numbers && pages > 0 {
                // Preserve the original text mapping and annotations. Drawing
                // a second copy of a page can change its extracted CJK text.
                let ok = if missing.iter().all(Vec::is_empty) { std::fs::copy(src, dst).is_ok() }
                    else { pdf_links::save(doc, &missing, url(dst)) };
                let _: () = msg_send![doc, release];
                let _: () = msg_send![pool, drain];
                return ok.then_some(pages)
            }
            let c = if pages == 0 { std::ptr::null_mut() } else { CGPDFContextCreateWithURL(url(dst), std::ptr::null(), std::ptr::null_mut()) };
            if !c.is_null() {
                let font: *mut Object = msg_send![class!(NSFont), systemFontOfSize: 9f64];
                let ink: *mut Object = msg_send![class!(NSColor), colorWithCalibratedWhite: 0.45f64 alpha: 1f64];
                let look: *mut Object = msg_send![class!(NSMutableDictionary), dictionary];
                let _: () = msg_send![look, setObject: font forKey: ns_string("NSFont")];
                let _: () = msg_send![look, setObject: ink forKey: ns_string("NSColor")];
                let graphics: *mut Object = msg_send![class!(NSGraphicsContext), graphicsContextWithCGContext: c flipped: NO];
                for (i, add) in missing.iter().enumerate() {
                    let page: *mut Object = msg_send![doc, pageAtIndex: i];
                    let sheet: CGRect = msg_send![page, boundsForBox: 0isize]; // kPDFDisplayBoxMediaBox
                    let data: *mut Object = msg_send![class!(NSData), dataWithBytes: &sheet as *const CGRect length: std::mem::size_of::<CGRect>()];
                    let info: *mut Object = msg_send![class!(NSDictionary), dictionaryWithObject: data forKey: ns_string("MediaBox")];
                    CGPDFContextBeginPage(c, info);
                    let drawn: Cg = msg_send![page, pageRef];
                    CGContextDrawPDFPage(c, drawn);
                    let notes: *mut Object = msg_send![page, annotations];
                    let n: usize = msg_send![notes, count];
                    for k in 0..n {
                        let note: *mut Object = msg_send![notes, objectAtIndex: k];
                        let link = pdf_links::link(note);
                        let at: CGRect = msg_send![note, bounds];
                        if !link.is_null() { CGPDFContextSetURLForRect(c, link, at) }
                    }
                    for &(at, url) in add { CGPDFContextSetURLForRect(c, url, at); }
                    let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
                    let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: graphics];
                    let text = ns_string(&(i + 1).to_string());
                    let size: CGSize = msg_send![text, sizeWithAttributes: look];
                    let at = CGPoint::new(sheet.origin.x + (sheet.size.width - size.width) / 2., sheet.origin.y + (MARGIN_Y - size.height) / 2.);
                    let _: () = msg_send![text, drawAtPoint: at withAttributes: look];
                    let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
                    CGPDFContextEndPage(c);
                }
                CGPDFContextClose(c);
                CGContextRelease(c);
            }
            if !doc.is_null() { let _: () = msg_send![doc, release]; }
            let _: () = msg_send![pool, drain];
            (!c.is_null()).then_some(pages)
        }
    }

    /// A4 in points, and the page margins.
    const PAPER: (f64, f64) = (595.28, 841.89);
    const MARGIN_X: f64 = 48.;
    const MARGIN_Y: f64 = 40.;
    /// CSS px per point when printing (96 dpi on 72 dpi paper).
    const PX_PER_PT: f64 = 96. / 72.;
    const LOAD_TIMEOUT: Duration = Duration::from_secs(20);

    /// AppKit calls the sheet's own delegate on the main thread. Two windows can export at once.
    extern "C" fn did_run(delegate: &mut Object, _: Sel, _op: *mut Object, success: BOOL, _ctx: *mut std::ffi::c_void) {
        unsafe { delegate.set_ivar("result", if success == YES { 1u8 } else { 2u8 }) }
    }

    fn delegate_class() -> &'static Class {
        if let Some(c) = Class::get("FDLPrintJobDelegate") {
            return c;
        }
        let mut decl = ClassDecl::new("FDLPrintJobDelegate", class!(NSObject)).expect("FDLPrintJobDelegate");
        decl.add_ivar::<u8>("result");
        unsafe {
            decl.add_method(
                sel!(printOperationDidRun:success:contextInfo:),
                did_run as extern "C" fn(&mut Object, Sel, *mut Object, BOOL, *mut std::ffi::c_void),
            );
        }
        decl.register()
    }

    pub(crate) unsafe fn ns_string(s: &str) -> *mut Object {
        unsafe {
            let o: *mut Object = msg_send![class!(NSString), alloc];
            let o: *mut Object = msg_send![o, initWithBytes: s.as_ptr() length: s.len() encoding: 4usize];
            msg_send![o, autorelease]
        }
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
        CGRect::new(&CGPoint::new(x, y), &CGSize::new(w, h))
    }

    /// A WKWebView `width` points wide in a window far off screen (never
    /// shown), loading `html`: (window, web view). `setup` gets its
    /// configuration first.
    pub(crate) fn offscreen(width: f64, html: &str, setup: impl FnOnce(*mut Object)) -> (*mut Object, *mut Object) {
        unsafe {
            let holder: *mut Object = msg_send![class!(NSWindow), alloc];
            let holder: *mut Object = msg_send![holder,
                initWithContentRect: rect(-20000., -20000., width, 1000.)
                styleMask: 0usize
                backing: 2usize
                defer: NO];
            let _: () = msg_send![holder, setReleasedWhenClosed: NO];
            let conf: *mut Object = msg_send![class!(WKWebViewConfiguration), new];
            setup(conf);
            let web: *mut Object = msg_send![class!(WKWebView), alloc];
            let web: *mut Object = msg_send![web, initWithFrame: rect(0., 0., width, 1000.) configuration: conf];
            let _: () = msg_send![conf, release];
            let _: () = msg_send![holder, setContentView: web];
            let nil: *mut Object = std::ptr::null_mut();
            let _: *mut Object = msg_send![web, loadHTMLString: ns_string(html) baseURL: nil];
            (holder, web)
        }
    }

    /// Releases what `offscreen` made.
    pub(crate) fn close(holder: *mut Object, web: *mut Object) {
        unsafe {
            let _: () = msg_send![holder, setContentView: std::ptr::null_mut::<Object>()];
            let _: () = msg_send![web, release];
            let _: () = msg_send![holder, close];
            let _: () = msg_send![holder, release];
        }
    }

    /// With `numbers` the pages are laid out into a PDF beside the rest of the temporary files first,
    /// numbered, then saved where asked or printed from there.
    pub async fn run(html: String, title: String, job: Job, numbers: bool, ns_view: usize, cx: &mut AsyncApp) -> Result<bool, String> {
        let links = matches!(job, Job::Pdf(_)) && html.contains("<a href=");
        if !numbers && !links { return lay_out(html, title, job, ns_view, cx).await }
        let (html, anchors) = if links {
            cx.background_executor().spawn(async move {
                let anchors = pdf_links::Anchors::read(&html);
                (html, anchors)
            }).await
        } else { (html, Default::default()) };
        let print = matches!(job, Job::Print);
        let fail = || crate::l10n::text(if print { "打印失败，请重试" } else { "导出失败，请重试" }).to_string();
        let id = uuid::Uuid::new_v4();
        let temp = |s: &str| fdl_core::vfs::temp_dir().join(format!("quiet-md-print-{id}-{s}.pdf"));
        let (bare, numbered) = (temp("bare"), temp("numbered"));
        let to = match &job { Job::Pdf(path) => path.clone(), Job::Print => numbered.clone() };
        let res = match lay_out(html, title.clone(), Job::Pdf(bare.clone()), ns_view, cx).await {
            Ok(true) => {
                let (src, dst) = (bare.clone(), to.clone());
                let pages = cx.background_executor().spawn(async move { finish_pdf(&src, &dst, numbers, &anchors) }).await;
                if pages.is_none() { Err(fail()) } else if print { print_pdf(&to, &title, ns_view, cx).await } else { Ok(true) }
            }
            other => other,
        };
        for p in [bare, numbered] { let _ = std::fs::remove_file(p); }
        res
    }

    async fn lay_out(html: String, title: String, job: Job, ns_view: usize, cx: &mut AsyncApp) -> Result<bool, String> {
        let width_px = (PAPER.0 - 2. * MARGIN_X) * PX_PER_PT;
        let (holder, web) = offscreen(width_px, &html, |_| {});
        drop(html); // WebKit has its own copy while it paginates.
        let cleanup = move || close(holder, web);
        let started = web_time::Instant::now();
        loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let loading: BOOL = unsafe { msg_send![web, isLoading] };
            if loading == NO {
                break;
            }
            if started.elapsed() > LOAD_TIMEOUT {
                cleanup();
                return Err(crate::l10n::text("打印超时，请稍后重试").into());
            }
        }
        // Let images decode and the page settle before it is paginated.
        cx.background_executor().timer(Duration::from_millis(300)).await;
        let ok;
        let print = matches!(job, Job::Print);
        unsafe {
            let shared: *mut Object = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            let info: *mut Object = msg_send![shared, copy];
            let _: () = msg_send![info, setPaperSize: CGSize::new(PAPER.0, PAPER.1)];
            let _: () = msg_send![info, setOrientation: 0isize];
            let _: () = msg_send![info, setLeftMargin: MARGIN_X];
            let _: () = msg_send![info, setRightMargin: MARGIN_X];
            let _: () = msg_send![info, setTopMargin: MARGIN_Y];
            let _: () = msg_send![info, setBottomMargin: MARGIN_Y];
            let _: () = msg_send![info, setHorizontalPagination: 1usize]; // NSPrintingPaginationModeFit
            let _: () = msg_send![info, setVerticalPagination: 0usize]; // automatic
            let _: () = msg_send![info, setHorizontallyCentered: NO];
            let _: () = msg_send![info, setVerticallyCentered: NO];
            if let Job::Pdf(path) = &job {
                let _: () = msg_send![info, setJobDisposition: NSPrintSaveJob];
                let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&path.to_string_lossy())];
                let dict: *mut Object = msg_send![info, dictionary];
                let _: () = msg_send![dict, setObject: url forKey: NSPrintJobSavingURL];
            }
            let op: *mut Object = msg_send![web, printOperationWithPrintInfo: info];
            let _: () = msg_send![info, release];
            let _: () = msg_send![op, setShowsPrintPanel: if print { YES } else { NO }];
            let _: () = msg_send![op, setShowsProgressPanel: NO];
            let _: () = msg_send![op, setJobTitle: ns_string(&title)];
            // WebKit paginates its print view at this frame's width.
            let view: *mut Object = msg_send![op, view];
            let _: () = msg_send![view, setFrame: rect(0., 0., width_px, 1000.)];
            let parent = if print && ns_view != 0 { msg_send![ns_view as *mut Object, window] } else { holder };
            ok = operate(op, parent, !print, cx).await;
        }
        cleanup();
        Ok(ok)
    }

    /// The system print panel over a finished PDF of A4 pages.
    async fn print_pdf(path: &std::path::Path, title: &str, ns_view: usize, cx: &mut AsyncApp) -> Result<bool, String> {
        let ok;
        unsafe {
            let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&path.to_string_lossy())];
            let doc: *mut Object = msg_send![class!(PDFDocument), alloc];
            let doc: *mut Object = msg_send![doc, initWithURL: url];
            if doc.is_null() || ns_view == 0 {
                if !doc.is_null() { let _: () = msg_send![doc, release]; }
                return Err(crate::l10n::text("打印失败，请重试").into());
            }
            let shared: *mut Object = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            let info: *mut Object = msg_send![shared, copy];
            let _: () = msg_send![info, setPaperSize: CGSize::new(PAPER.0, PAPER.1)];
            let _: () = msg_send![info, setOrientation: 0isize];
            let _: () = msg_send![info, setLeftMargin: 0f64];
            let _: () = msg_send![info, setRightMargin: 0f64];
            let _: () = msg_send![info, setTopMargin: 0f64];
            let _: () = msg_send![info, setBottomMargin: 0f64];
            // kPDFPrintPageScaleDownToFit: other paper picked in the panel takes the whole page.
            let op: *mut Object = msg_send![doc, printOperationForPrintInfo: info scalingMode: 2isize autoRotate: YES];
            let _: () = msg_send![info, release];
            if op.is_null() {
                let _: () = msg_send![doc, release];
                return Err(crate::l10n::text("打印失败，请重试").into());
            }
            let _: () = msg_send![op, setShowsPrintPanel: YES];
            let _: () = msg_send![op, setShowsProgressPanel: NO];
            let _: () = msg_send![op, setJobTitle: ns_string(title)];
            ok = operate(op, msg_send![ns_view as *mut Object, window], false, cx).await;
            let _: () = msg_send![doc, release];
        }
        Ok(ok)
    }

    /// Runs `op` as a sheet of `parent` until it is done or cancelled.
    async unsafe fn operate(op: *mut Object, parent: *mut Object, saving: bool, cx: &mut AsyncApp) -> bool {
        if op.is_null() || parent.is_null() { return false }
        unsafe {
            // AppKit does not retain this delegate. Keep it alive with the
            // operation even if a timed-out PDF finishes after we return.
            unsafe extern "C" {
                fn objc_setAssociatedObject(object: *mut Object, key: *const u8, value: *mut Object, policy: usize);
            }
            static DELEGATE: u8 = 0;
            let delegate: *mut Object = msg_send![delegate_class(), new];
            objc_setAssociatedObject(op, &DELEGATE, delegate, 1); // OBJC_ASSOCIATION_RETAIN_NONATOMIC
            let _: () = msg_send![op,
                runOperationModalForWindow: parent
                delegate: delegate
                didRunSelector: sel!(printOperationDidRun:success:contextInfo:)
                contextInfo: std::ptr::null_mut::<std::ffi::c_void>()];
            let started = web_time::Instant::now();
            let keep = delegate as usize;
            let result = loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let status = (*(keep as *mut Object)).get_ivar::<u8>("result");
                if *status != 0 { break *status }
                // Match the WebView2 and WebKitGTK PDF deadline. A person
                // choosing a printer can leave the panel open indefinitely.
                if saving && started.elapsed() >= Duration::from_secs(120) { break 2 }
            };
            let _: () = msg_send![keep as *mut Object, release];
            result == 1
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{CGContextRelease, CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreateWithURL, CGPDFContextEndPage, CGPDFContextSetURLForRect, MARGIN_Y, PAPER, ns_string, number_pages, rect};
        use core_graphics::geometry::CGRect;
        use objc::runtime::Object;
        use objc::{class, msg_send, sel, sel_impl};

        fn pdf(path: &std::path::Path) -> *mut Object {
            unsafe {
                let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&path.to_string_lossy())];
                let doc: *mut Object = msg_send![class!(PDFDocument), alloc];
                msg_send![doc, initWithURL: url]
            }
        }
        fn words(page: *mut Object) -> String {
            unsafe {
                let s: *mut Object = msg_send![page, string];
                let c: *const std::ffi::c_char = msg_send![s, UTF8String];
                std::ffi::CStr::from_ptr(c).to_string_lossy().trim().to_string()
            }
        }

        #[test]
        fn every_page_gets_its_number_and_keeps_its_size_and_links() {
            let dir = std::env::temp_dir().join(format!("quiet-number-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (bare, numbered) = (dir.join("页 a.pdf"), dir.join("页 b.pdf"));
            let sheet = rect(0., 0., PAPER.0, PAPER.1);
            unsafe {
                let url = |s: &str| -> *mut Object { msg_send![class!(NSURL), URLWithString: ns_string(s)] };
                let file: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&bare.to_string_lossy())];
                let c = CGPDFContextCreateWithURL(file, &sheet, std::ptr::null_mut());
                for i in 0..12 {
                    CGPDFContextBeginPage(c, std::ptr::null_mut());
                    if i == 1 { CGPDFContextSetURLForRect(c, url("https://example.com/a"), rect(50., 600., 80., 20.)); }
                    CGPDFContextEndPage(c);
                }
                CGPDFContextClose(c);
                CGContextRelease(c);
                assert_eq!(number_pages(&bare, &numbered), Some(12));
                let doc = pdf(&numbered);
                let n: usize = msg_send![doc, pageCount];
                assert_eq!(n, 12);
                for i in 0..n {
                    let page: *mut Object = msg_send![doc, pageAtIndex: i];
                    assert_eq!(words(page), (i + 1).to_string());
                    let b: CGRect = msg_send![page, boundsForBox: 0isize];
                    assert!((b.size.width - PAPER.0).abs() < 0.5 && (b.size.height - PAPER.1).abs() < 0.5, "{b:?}");
                    // in the bottom margin, in the middle
                    let at: CGRect = msg_send![page, characterBoundsAtIndex: 0usize];
                    assert!(at.origin.y > 8. && at.origin.y + at.size.height < MARGIN_Y && (at.origin.x - PAPER.0 / 2.).abs() < 12., "{at:?}");
                }
                let second: *mut Object = msg_send![doc, pageAtIndex: 1usize];
                let notes: *mut Object = msg_send![second, annotations];
                let links: usize = msg_send![notes, count];
                assert_eq!(links, 1);
                let _: () = msg_send![doc, release];
            }
            assert_eq!(number_pages(&dir.join("none.pdf"), &dir.join("c.pdf")), None);
            std::fs::remove_dir_all(dir).unwrap();
        }

        /// Sheets of different sizes each keep theirs, the number in the middle of its own; a file that is there is written over.
        #[test]
        fn sheets_of_any_size_are_numbered() {
            let dir = std::env::temp_dir().join(format!("quiet-number-sizes-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (bare, numbered) = (dir.join("a.pdf"), dir.join("b.pdf"));
            let sheets = [(PAPER.1, PAPER.0), (612., 792.), (300., 400.)];
            unsafe {
                let file: *mut Object = msg_send![class!(NSURL), fileURLWithPath: ns_string(&bare.to_string_lossy())];
                let c = CGPDFContextCreateWithURL(file, std::ptr::null(), std::ptr::null_mut());
                for (w, h) in sheets {
                    let sheet = rect(0., 0., w, h);
                    let data: *mut Object = msg_send![class!(NSData), dataWithBytes: &sheet as *const CGRect length: std::mem::size_of::<CGRect>()];
                    let info: *mut Object = msg_send![class!(NSDictionary), dictionaryWithObject: data forKey: ns_string("MediaBox")];
                    CGPDFContextBeginPage(c, info);
                    CGPDFContextEndPage(c);
                }
                CGPDFContextClose(c);
                CGContextRelease(c);
                std::fs::write(&numbered, "an older export").unwrap();
                assert_eq!(number_pages(&bare, &numbered), Some(3));
                let doc = pdf(&numbered);
                for (i, (w, h)) in sheets.into_iter().enumerate() {
                    let page: *mut Object = msg_send![doc, pageAtIndex: i];
                    assert_eq!(words(page), (i + 1).to_string());
                    let b: CGRect = msg_send![page, boundsForBox: 0isize];
                    assert!((b.size.width - w).abs() < 0.5 && (b.size.height - h).abs() < 0.5, "{b:?}");
                    let at: CGRect = msg_send![page, characterBoundsAtIndex: 0usize];
                    assert!((at.origin.x + at.size.width / 2. - w / 2.).abs() < 6., "{at:?} in {w}");
                }
                let _: () = msg_send![doc, release];
            }
            // not a PDF: nothing is made of it
            std::fs::write(&bare, "words").unwrap();
            assert_eq!(number_pages(&bare, &dir.join("c.pdf")), None);
            assert!(!dir.join("c.pdf").exists());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) mod webview2 {
    use super::*;
    use std::cell::RefCell;
    use std::fmt::Write as _;
    use std::rc::Rc;
    use web_time::Instant;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{
        CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler,
        PrintCompletedHandler, PrintToPdfCompletedHandler,
    };
    use windows::Win32::Foundation::{GlobalFree, HWND, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::UI::Controls::Dialogs::*;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
    use windows::core::{HSTRING, Interface, PCWSTR, w};

    /// A4 and the page margins in inches: the same 595.28 × 841.89 pt page and
    /// 48 / 40 pt margins as macOS.
    const PAPER: (f64, f64) = (595.28 / 72., 841.89 / 72.);
    const MARGIN_X: f64 = 48. / 72.;
    const MARGIN_Y: f64 = 40. / 72.;
    const LOAD_TIMEOUT: Duration = Duration::from_secs(20);

    pub(crate) type Slot<T> = Rc<RefCell<Option<T>>>;

    /// Waits on the UI thread (whose message loop delivers WebView2's
    /// callbacks) until a callback fills `slot`.
    pub(crate) async fn wait<T>(slot: &Slot<T>, limit: Option<Duration>, cx: &mut AsyncApp) -> Option<T> {
        let started = Instant::now();
        loop {
            if let Some(v) = slot.borrow_mut().take() {
                return Some(v);
            }
            if limit.is_some_and(|l| started.elapsed() > l) {
                return None;
            }
            cx.background_executor().timer(Duration::from_millis(30)).await;
        }
    }

    /// What the print dialog chose.
    struct Choice {
        printer: String,
        copies: i32,
        collate: bool,
        gray: bool,
        duplex: COREWEBVIEW2_PRINT_DUPLEX,
        /// "1-3,5", empty for all pages.
        pages: String,
    }

    /// The system print dialog; `None` when cancelled.
    fn ask_printer(owner: HWND) -> Result<Option<Choice>, String> {
        let mut ranges = [PRINTPAGERANGE::default(); 16];
        let mut pd = PRINTDLGEXW {
            lStructSize: std::mem::size_of::<PRINTDLGEXW>() as u32,
            hwndOwner: owner,
            Flags: PD_NOSELECTION | PD_NOCURRENTPAGE | PD_USEDEVMODECOPIESANDCOLLATE,
            nMaxPageRanges: ranges.len() as u32,
            lpPageRanges: ranges.as_mut_ptr(),
            nMinPage: 1,
            nMaxPage: 9999,
            nCopies: 1,
            nStartPage: START_PAGE_GENERAL,
            ..Default::default()
        };
        let shown = unsafe { PrintDlgExW(&mut pd) };
        let read = |pd: &PRINTDLGEXW| unsafe {
            let mut c = Choice { printer: String::new(), copies: 1, collate: true, gray: false, duplex: COREWEBVIEW2_PRINT_DUPLEX_DEFAULT, pages: String::new() };
            let names = GlobalLock(pd.hDevNames) as *const DEVNAMES;
            if !names.is_null() {
                let s = (names as *const u16).add((*names).wDeviceOffset as usize);
                c.printer = PCWSTR(s).to_string().unwrap_or_default();
                let _ = GlobalUnlock(pd.hDevNames);
            }
            let mode = GlobalLock(pd.hDevMode) as *const DEVMODEW;
            if !mode.is_null() {
                let m = &*mode;
                if m.dmFields.contains(DM_COPIES) {
                    c.copies = (m.Anonymous1.Anonymous1.dmCopies as i32).max(1);
                }
                if m.dmFields.contains(DM_COLLATE) {
                    c.collate = m.dmCollate == DMCOLLATE_TRUE;
                }
                if m.dmFields.contains(DM_COLOR) {
                    c.gray = m.dmColor == DMCOLOR_MONOCHROME;
                }
                if m.dmFields.contains(DM_DUPLEX) {
                    c.duplex = match m.dmDuplex {
                        DMDUP_SIMPLEX => COREWEBVIEW2_PRINT_DUPLEX_ONE_SIDED,
                        DMDUP_VERTICAL => COREWEBVIEW2_PRINT_DUPLEX_TWO_SIDED_LONG_EDGE,
                        DMDUP_HORIZONTAL => COREWEBVIEW2_PRINT_DUPLEX_TWO_SIDED_SHORT_EDGE,
                        _ => COREWEBVIEW2_PRINT_DUPLEX_DEFAULT,
                    };
                }
                let _ = GlobalUnlock(pd.hDevMode);
            }
            if pd.Flags.contains(PD_PAGENUMS) {
                for r in &ranges[..pd.nPageRanges as usize] {
                    let sep = if c.pages.is_empty() { "" } else { "," };
                    let _ = if r.nFromPage == r.nToPage { write!(c.pages, "{sep}{}", r.nFromPage) } else { write!(c.pages, "{sep}{}-{}", r.nFromPage, r.nToPage) };
                }
            }
            c
        };
        let choice = (shown.is_ok() && pd.dwResultAction == PD_RESULT_PRINT).then(|| read(&pd));
        unsafe {
            for h in [pd.hDevMode, pd.hDevNames] {
                if !h.is_invalid() {
                    let _ = GlobalFree(Some(h));
                }
            }
        }
        shown.map_err(|_| crate::l10n::text("打印失败，请重试").to_string())?;
        Ok(choice)
    }

    /// `path` as a file:// URL; WebView2's NavigateToString stops at 2 MB,
    /// less than a page with a few embedded images.
    pub(crate) fn file_url(path: &std::path::Path) -> String {
        let mut url = String::from("file:///");
        for b in path.to_string_lossy().replace('\\', "/").bytes() {
            if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) {
                url.push(b as char);
            } else {
                let _ = write!(url, "%{b:02X}");
            }
        }
        url
    }

    pub async fn run(html: String, title: String, job: Job, numbers: bool, parent: usize, cx: &mut AsyncApp) -> Result<bool, String> {
        let _ = title; // WebView2 names the print job after the page's <title>.
        let owner = HWND(parent as *mut std::ffi::c_void);
        let print = matches!(job, Job::Print);
        let fail = || crate::l10n::text(if print { "打印失败，请重试" } else { "导出失败，请重试" }).to_string();
        // Ask first, so cancelling never starts a browser process.
        let choice = match job {
            Job::Print => match ask_printer(owner)? {
                Some(c) => Some(c),
                None => return Ok(false),
            },
            Job::Pdf(_) => None,
        };
        let page = fdl_core::vfs::temp_dir().join(format!("quiet-md-print-{}.html", uuid::Uuid::new_v4()));
        let path = page.clone();
        cx.background_executor().spawn(async move {
            let file = std::fs::File::create_new(&path)?;
            let result = write_webview_page(file, &html, numbers);
            if result.is_err() { let _ = std::fs::remove_file(&path); }
            result
        }).await.map_err(|_| fail())?;
        let host = unsafe {
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), PCWSTR::null(), WS_POPUP, -20000, -20000, 800, 1000, (parent != 0).then_some(owner), None, None, None)
        };
        let Ok(host) = host else {
            let _ = std::fs::remove_file(&page);
            return Err(fail());
        };
        let res = print_in(host, &page, job, choice, cx).await;
        unsafe {
            let _ = DestroyWindow(host);
        }
        let _ = std::fs::remove_file(&page);
        res.map_err(|e| e.unwrap_or_else(fail))
    }

    /// `Err(None)` is a plain failure, `Err(Some(_))` one with its own message.
    async fn print_in(host: HWND, page: &std::path::Path, job: Job, choice: Option<Choice>, cx: &mut AsyncApp) -> Result<bool, Option<String>> {
        let (env, controller) = controller(host, cx).await?;
        let res = print_with(&env, &controller, page, job, choice, cx).await;
        unsafe {
            let _ = controller.Close();
        }
        res
    }

    /// A WebView2 environment and a controller hosted in `host`. `Err` as
    /// for `print_in`.
    pub(crate) async fn controller(host: HWND, cx: &mut AsyncApp) -> Result<(ICoreWebView2Environment, ICoreWebView2Controller), Option<String>> {
        // The profile can't live next to the exe (Program Files is read-only).
        let data = fdl_core::app_dirs::data_local().unwrap_or_else(fdl_core::vfs::temp_dir).join("quiet.md").join("WebView2");
        let env_slot: Slot<windows::core::Result<ICoreWebView2Environment>> = Rc::default();
        let s = env_slot.clone();
        let made = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &HSTRING::from(data.as_os_str()),
                None::<&ICoreWebView2EnvironmentOptions>,
                &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
                    *s.borrow_mut() = Some(hr.and_then(|_| env.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))));
                    Ok(())
                })),
            )
        };
        let missing = || Some(crate::l10n::text("需要 Microsoft Edge WebView2 运行时").to_string());
        made.map_err(|_| missing())?;
        let env = wait(&env_slot, Some(LOAD_TIMEOUT), cx).await.ok_or(None)?.map_err(|_| missing())?;

        let ctl_slot: Slot<windows::core::Result<ICoreWebView2Controller>> = Rc::default();
        let s = ctl_slot.clone();
        unsafe {
            env.CreateCoreWebView2Controller(
                host,
                &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, c| {
                    *s.borrow_mut() = Some(hr.and_then(|_| c.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_POINTER))));
                    Ok(())
                })),
            )
            .map_err(|_| None)?;
        }
        let controller = wait(&ctl_slot, Some(LOAD_TIMEOUT), cx).await.ok_or(None)?.map_err(|_| None)?;
        Ok((env, controller))
    }

    async fn print_with(
        env: &ICoreWebView2Environment,
        controller: &ICoreWebView2Controller,
        page: &std::path::Path,
        job: Job,
        choice: Option<Choice>,
        cx: &mut AsyncApp,
    ) -> Result<bool, Option<String>> {
        let web = unsafe {
            let _ = controller.SetBounds(RECT { left: 0, top: 0, right: 800, bottom: 1000 });
            let _ = controller.SetIsVisible(true);
            controller.CoreWebView2().map_err(|_| None)?
        };
        let nav_slot: Slot<bool> = Rc::default();
        let s = nav_slot.clone();
        let mut token = 0i64;
        unsafe {
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    let mut ok = windows::core::BOOL(0);
                    if let Some(a) = args {
                        let _ = a.IsSuccess(&mut ok);
                    }
                    *s.borrow_mut() = Some(ok.as_bool());
                    Ok(())
                })),
                &mut token,
            )
            .map_err(|_| None)?;
            web.Navigate(&HSTRING::from(file_url(page))).map_err(|_| None)?;
        }
        match wait(&nav_slot, Some(LOAD_TIMEOUT), cx).await {
            Some(true) => {}
            Some(false) => return Err(None),
            None => return Err(Some(crate::l10n::text("打印超时，请稍后重试").to_string())),
        }
        // Let images decode and the page settle before it is paginated.
        cx.background_executor().timer(Duration::from_millis(300)).await;

        let settings = unsafe {
            let env6: ICoreWebView2Environment6 = env.cast().map_err(|_| None)?;
            let p = env6.CreatePrintSettings().map_err(|_| None)?;
            let _ = p.SetOrientation(COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT);
            let _ = p.SetPageWidth(PAPER.0);
            let _ = p.SetPageHeight(PAPER.1);
            let _ = p.SetMarginLeft(MARGIN_X);
            let _ = p.SetMarginRight(MARGIN_X);
            let _ = p.SetMarginTop(MARGIN_Y);
            let _ = p.SetMarginBottom(MARGIN_Y);
            let _ = p.SetScaleFactor(1.);
            let _ = p.SetShouldPrintBackgrounds(true);
            let _ = p.SetShouldPrintHeaderAndFooter(false);
            p
        };
        match job {
            Job::Pdf(path) => {
                let done: Slot<bool> = Rc::default();
                let s = done.clone();
                unsafe {
                    let web7: ICoreWebView2_7 = web.cast().map_err(|_| None)?;
                    web7.PrintToPdf(
                        &HSTRING::from(path.as_os_str()),
                        &settings,
                        &PrintToPdfCompletedHandler::create(Box::new(move |hr, ok| {
                            *s.borrow_mut() = Some(hr.is_ok() && ok);
                            Ok(())
                        })),
                    )
                    .map_err(|_| None)?;
                }
                wait(&done, Some(Duration::from_secs(120)), cx).await
                    .ok_or_else(|| Some(crate::l10n::text("打印超时，请稍后重试").to_string()))
            }
            Job::Print => {
                let c = choice.ok_or(None)?;
                let done: Slot<bool> = Rc::default();
                let s = done.clone();
                unsafe {
                    let p2: ICoreWebView2PrintSettings2 = settings.cast().map_err(|_| None)?;
                    let _ = p2.SetMediaSize(COREWEBVIEW2_PRINT_MEDIA_SIZE_CUSTOM);
                    let _ = p2.SetPrinterName(&HSTRING::from(c.printer.as_str()));
                    let _ = p2.SetCopies(c.copies);
                    let _ = p2.SetCollation(if c.collate { COREWEBVIEW2_PRINT_COLLATION_COLLATED } else { COREWEBVIEW2_PRINT_COLLATION_UNCOLLATED });
                    let _ = p2.SetColorMode(if c.gray { COREWEBVIEW2_PRINT_COLOR_MODE_GRAYSCALE } else { COREWEBVIEW2_PRINT_COLOR_MODE_COLOR });
                    let _ = p2.SetDuplex(c.duplex);
                    if !c.pages.is_empty() {
                        let _ = p2.SetPageRanges(&HSTRING::from(c.pages.as_str()));
                    }
                    let web16: ICoreWebView2_16 = web.cast().map_err(|_| None)?;
                    web16
                        .Print(
                            &settings,
                            &PrintCompletedHandler::create(Box::new(move |hr, status| {
                                *s.borrow_mut() = Some(hr.is_ok() && status == COREWEBVIEW2_PRINT_STATUS_SUCCEEDED);
                                Ok(())
                            })),
                        )
                        .map_err(|_| None)?;
                }
                // The user has already closed the printer dialog. Only the driver is pending.
                match wait(&done, Some(Duration::from_secs(120)), cx).await {
                    Some(true) => Ok(true),
                    Some(false) => Err(None),
                    None => Err(Some(crate::l10n::text("打印超时，请稍后重试").to_string())),
                }
            }
        }
    }
}
