//! The system pasteboard beyond what GPUI reads.

/// Devtools stand-in for the pasteboard: scripted tests
/// must not touch the shared system clipboard.
#[derive(Clone, Default)]
pub struct FakeClipboard {
    pub html: Option<String>,
    pub text: String,
    pub images: Vec<gpui::Image>,
    pub files: Vec<std::path::PathBuf>,
}

pub static FAKE_CLIPBOARD: std::sync::Mutex<Option<FakeClipboard>> = std::sync::Mutex::new(None);

/// The HTML other apps copied beside the text, `item` as read from the
/// clipboard. macOS: the `public.html` flavor of the general pasteboard
/// (gpui reads only plain text and images there).
#[cfg(target_os = "macos")]
pub fn clipboard_html(_item: Option<&gpui::ClipboardItem>) -> Option<String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    const TYPE: &str = "public.html";
    unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        let ty: *mut Object = msg_send![class!(NSString), alloc];
        let ty: *mut Object = msg_send![ty,
            initWithBytes: TYPE.as_ptr()
            length: TYPE.len()
            encoding: 4usize]; // NSUTF8StringEncoding
        let s: *mut Object = msg_send![pb, stringForType: ty];
        let _: () = msg_send![ty, release];
        if s.is_null() {
            return None;
        }
        let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
        (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

/// Windows: `HTML Format` (CF_HTML), the page after its header; Linux: the `text/html`
/// target (X11 and Wayland). The vendored gpui reads them with the text.
#[cfg(not(target_os = "macos"))]
pub fn clipboard_html(item: Option<&gpui::ClipboardItem>) -> Option<String> {
    let html = item?.entries().iter().find_map(|e| match e {
        gpui::ClipboardEntry::String(s) => s.html.as_deref(),
        _ => None,
    })?;
    Some(fdl_core::clip_html::cf_html_page(html)).filter(|h| !h.trim().is_empty())
}

/// Our copy for the clipboard: the text, the blocks as DocxXML for pasting
/// back here and as HTML for Word, browsers and online documents (Feishu
/// pastes the HTML): CF_HTML on Windows, a page elsewhere (`public.html`,
/// `text/html`). A copy of pictures alone is the picture itself instead of
/// HTML: chat inputs (豆包, WorkBuddy) paste images, not HTML, and Feishu's
/// chat input takes an HTML picture as nothing. Not with text: WeChat would
/// send the picture and drop the text.
pub fn copied(text: String, xml: String, blocks: &[fdl_core::model::Block]) -> gpui::ClipboardItem {
    use fdl_core::clip_html::{blocks_to_html, cf_html, html_page};
    let dir = crate::store::Store::active_dir();
    let s = gpui::ClipboardString::new(text).with_json_metadata(xml);
    if let Some((bytes, mime)) = fdl_core::clip_html::picture_only(blocks, &dir) {
        let format = match mime { "image/png" => gpui::ImageFormat::Png, "image/jpeg" => gpui::ImageFormat::Jpeg, "image/gif" => gpui::ImageFormat::Gif, "image/webp" => gpui::ImageFormat::Webp, _ => gpui::ImageFormat::Bmp };
        let entries = vec![gpui::ClipboardEntry::String(s), gpui::ClipboardEntry::Image(gpui::Image::from_bytes(format, bytes))];
        return gpui::ClipboardItem { entries };
    }
    let html = blocks_to_html(blocks, &dir);
    let html = if cfg!(target_os = "windows") { cf_html(&html) } else { html_page(&html) };
    let entries = vec![gpui::ClipboardEntry::String(s.with_html(html))];
    gpui::ClipboardItem { entries }
}

/// Native file copies can also contain a rendered Finder icon. Read the
/// URLs independently of GPUI's image fallback and legacy filenames flavor.
#[cfg(target_os = "macos")]
pub fn clipboard_files() -> Vec<std::path::PathBuf> {
    use objc::{class, msg_send, sel, sel_impl};
    unsafe {
        let pb: *mut objc::runtime::Object = msg_send![class!(NSPasteboard), generalPasteboard];
        files_from_pasteboard(pb)
    }
}

#[cfg(target_os = "macos")]
unsafe fn files_from_pasteboard(pb: *mut objc::runtime::Object) -> Vec<std::path::PathBuf> {
    use objc::runtime::{BOOL, Object, YES};
    use objc::{class, msg_send, sel, sel_impl};
    unsafe {
        let classes: *mut Object = msg_send![class!(NSArray), arrayWithObject: class!(NSURL)];
        let urls: *mut Object = msg_send![pb, readObjectsForClasses: classes options: std::ptr::null_mut::<Object>()];
        let count: usize = msg_send![urls, count];
        let mut paths = Vec::new();
        for i in 0..count {
            let url: *mut Object = msg_send![urls, objectAtIndex: i];
            let local: BOOL = msg_send![url, isFileURL];
            if local != YES { continue; }
            let path: *mut Object = msg_send![url, path];
            let s: *const std::os::raw::c_char = msg_send![path, UTF8String];
            if !s.is_null() { paths.push(std::path::PathBuf::from(std::ffi::CStr::from_ptr(s).to_string_lossy().into_owned())); }
        }
        paths
    }
}

#[cfg(not(target_os = "macos"))]
pub fn clipboard_files() -> Vec<std::path::PathBuf> { Vec::new() }

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use objc::runtime::{BOOL, Object, YES};
    use objc::{class, msg_send, sel, sel_impl};

    #[test]
    fn native_file_urls_survive_an_icon_fallback() {
        objc::rc::autoreleasepool(|| unsafe {
            // A private pasteboard: never read or change the user's clipboard.
            let pb: *mut Object = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
            let item: *mut Object = msg_send![class!(NSPasteboardItem), new];
            let ns = crate::printing::native::ns_string;
            let ok: BOOL = msg_send![item, setString: ns("file:///tmp/%E8%A7%86%E9%A2%91%20clip.mp4") forType: ns("public.file-url")];
            assert_eq!(ok, YES);
            let ok: BOOL = msg_send![item, setString: ns("Finder icon fallback") forType: ns("public.utf8-plain-text")];
            assert_eq!(ok, YES);
            let icon = include_bytes!("../assets/branding/app-icon-dev.png");
            let data: *mut Object = msg_send![class!(NSData), dataWithBytes: icon.as_ptr() length: icon.len()];
            let ok: BOOL = msg_send![item, setData: data forType: ns("public.png")];
            assert_eq!(ok, YES);
            let items: *mut Object = msg_send![class!(NSArray), arrayWithObject: item];
            let ok: BOOL = msg_send![pb, writeObjects: items];
            assert_eq!(ok, YES);
            assert_eq!(super::files_from_pasteboard(pb), vec![std::path::PathBuf::from("/tmp/视频 clip.mp4")]);
            let _: () = msg_send![item, release];
            let _: () = msg_send![pb, releaseGlobally];
        });
    }
}
