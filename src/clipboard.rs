//! The system pasteboard beyond what GPUI reads.

/// Devtools stand-in for the pasteboard: scripted tests
/// must not touch the shared system clipboard.
#[derive(Clone, Default)]
pub struct FakeClipboard {
    pub html: Option<String>,
    pub text: String,
    pub images: Vec<gpui::Image>,
}

pub static FAKE_CLIPBOARD: std::sync::Mutex<Option<FakeClipboard>> = std::sync::Mutex::new(None);

/// Plain text onto the clipboard, or a script's stand-in for it (devtools `clip`).
pub fn write_text(text: String, cx: &mut gpui::App) {
    match FAKE_CLIPBOARD.lock().unwrap().as_mut() {
        Some(f) => *f = FakeClipboard { text, ..Default::default() },
        None => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
    }
}

/// The HTML other apps copied beside the text, `item` as read from the
/// clipboard. macOS: the `public.html` flavor of the general pasteboard, or
/// the older `Apple HTML pasteboard type` some apps still write (gpui reads
/// only plain text and images there).
#[cfg(target_os = "macos")]
pub fn clipboard_html(_item: Option<&gpui::ClipboardItem>) -> Option<String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        ["public.html", "Apple HTML pasteboard type"].into_iter().find_map(|t| {
            let ty: *mut Object = msg_send![class!(NSString), alloc];
            let ty: *mut Object = msg_send![ty,
                initWithBytes: t.as_ptr()
                length: t.len()
                encoding: 4usize]; // NSUTF8StringEncoding
            let s: *mut Object = msg_send![pb, stringForType: ty];
            let _: () = msg_send![ty, release];
            if s.is_null() {
                return None;
            }
            let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
            (!p.is_null()).then(|| std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()).filter(|h| !h.trim().is_empty())
        })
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

/// The page the copied HTML came from, when the browser says (#626): Windows' CF_HTML header's
/// `SourceURL`, Chrome's `org.chromium.source-url` on macOS. Pictures copied with it are fetched
/// with it as the Referer, as the browser did (sites that refuse other people's pages, WordPress
/// ones among them, answer 404 without).
#[cfg(target_os = "macos")]
pub fn clipboard_source_url(_item: Option<&gpui::ClipboardItem>) -> Option<String> {
    use objc::runtime::Object;
    use objc::{class, msg_send, sel, sel_impl};
    let t = "org.chromium.source-url";
    unsafe {
        let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
        let ty: *mut Object = msg_send![class!(NSString), alloc];
        let ty: *mut Object = msg_send![ty, initWithBytes: t.as_ptr() length: t.len() encoding: 4usize];
        let s: *mut Object = msg_send![pb, stringForType: ty];
        let _: () = msg_send![ty, release];
        if s.is_null() { return None }
        let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
        if p.is_null() { return None }
        web_page(&std::ffi::CStr::from_ptr(p).to_string_lossy())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn clipboard_source_url(item: Option<&gpui::ClipboardItem>) -> Option<String> {
    let html = item?.entries().iter().find_map(|e| match e {
        gpui::ClipboardEntry::String(s) => s.html.as_deref(),
        _ => None,
    })?;
    fdl_core::clip_html::cf_html_source(html).as_deref().and_then(web_page)
}

/// An `http(s)` address, trimmed.
fn web_page(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('\0');
    (s.starts_with("http://") || s.starts_with("https://")).then(|| s.to_string())
}

/// Our copy for the clipboard: the text, the blocks as DocxXML for pasting
/// back here and as HTML for Word, browsers and online documents (Feishu
/// pastes the HTML): CF_HTML on Windows, a page elsewhere (`public.html`,
/// `text/html`). A copy of pictures alone is the picture itself instead of
/// HTML: chat inputs (豆包, WorkBuddy) paste images, not HTML, and Feishu's
/// chat input takes an HTML picture as nothing. Not with text: WeChat would
/// send the picture and drop the text.
pub fn copied(text: String, xml: String, blocks: &[fdl_core::model::Block]) -> gpui::ClipboardItem {
    copied_in(text, xml, blocks, &crate::store::Store::active_dir())
}

/// [`copied`] with an explicit library root, for tests and callers with a known base directory.
pub(crate) fn copied_in(text: String, xml: String, blocks: &[fdl_core::model::Block], dir: &std::path::Path) -> gpui::ClipboardItem {
    use fdl_core::clip_html::{blocks_to_html, cf_html, html_page};
    let s = gpui::ClipboardString::new(text).with_json_metadata(xml);
    if let Some((bytes, mime)) = fdl_core::clip_html::picture_only(blocks, dir) {
        let (format, bytes) = match mime {
            "image/png" => (gpui::ImageFormat::Png, bytes),
            "image/jpeg" => (gpui::ImageFormat::Jpeg, bytes),
            "image/gif" => (gpui::ImageFormat::Gif, bytes),
            // WebP is not accepted by many paste targets (macOS WeChat/Word/Preview); transcode to PNG (#774).
            "image/webp" => match webp_to_png(&bytes) {
                Some(png) => (gpui::ImageFormat::Png, png),
                None => (gpui::ImageFormat::Webp, bytes),
            },
            _ => (gpui::ImageFormat::Bmp, bytes),
        };
        let entries = vec![gpui::ClipboardEntry::String(s), gpui::ClipboardEntry::Image(gpui::Image::from_bytes(format, bytes))];
        return gpui::ClipboardItem { entries };
    }
    let html = blocks_to_html(blocks, dir);
    let html = if cfg!(target_os = "windows") { cf_html(&html) } else { html_page(&html) };
    let entries = vec![gpui::ClipboardEntry::String(s.with_html(html))];
    gpui::ClipboardItem { entries }
}

fn webp_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP).ok()?;
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fdl_core::model::{Block, BlockKind, RichText};

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        let mut buf = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png).unwrap();
        buf
    }

    fn tiny_webp() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 255, 0, 255]));
        let mut buf = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::WebP).unwrap();
        buf
    }

    fn img_block(src: &str) -> Block {
        Block::new(
            BlockKind::Image { src: src.into(), src_kind: "src".into(), width: None, height: None, share: None, caption: None, crop: None },
            RichText::default(),
        )
    }

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("quiet-clip-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &std::path::Path { &self.0 }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn copied_single_image_includes_png_and_internal_xml() {
        let tmp = TempDir::new("png");
        let assets = tmp.path().join(".assets");
        std::fs::create_dir_all(&assets).unwrap();
        let png = tiny_png();
        std::fs::write(assets.join("a.png"), &png).unwrap();

        let item = copied_in(String::new(), "<document><image src=\".assets/a.png\"/></document>".into(), &[img_block(".assets/a.png")], tmp.path());
        assert_eq!(item.entries().len(), 2);
        match &item.entries()[0] {
            gpui::ClipboardEntry::String(s) => {
                assert_eq!(s.metadata_json::<String>().as_deref(), Some("<document><image src=\".assets/a.png\"/></document>"));
                assert!(s.html.is_none());
            }
            _ => panic!("expected String entry first"),
        }
        match &item.entries()[1] {
            gpui::ClipboardEntry::Image(img) => {
                assert_eq!(img.format, gpui::ImageFormat::Png);
                assert_eq!(img.bytes(), png.as_slice());
            }
            _ => panic!("expected Image entry second"),
        }
    }

    #[test]
    fn copied_webp_transcodes_to_png_and_data_uri_works() {
        use base64::Engine;
        let tmp = TempDir::new("webp");
        let assets = tmp.path().join(".assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join("b.webp"), tiny_webp()).unwrap();

        let item = copied_in(String::new(), "<document/>".into(), &[img_block(".assets/b.webp")], tmp.path());
        assert!(matches!(&item.entries()[1], gpui::ClipboardEntry::Image(img) if img.format == gpui::ImageFormat::Png && img.bytes().starts_with(b"\x89PNG")));

        let data_uri = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(tiny_png()));
        let item = copied_in(String::new(), "<document/>".into(), &[img_block(&data_uri)], tmp.path());
        assert!(matches!(&item.entries()[1], gpui::ClipboardEntry::Image(img) if img.format == gpui::ImageFormat::Png));
    }

    /// A picture from the web is copied as the picture already downloaded, not as HTML naming its
    /// address (#849: WPS fetched it forever); its DocxXML keeps the address.
    #[test]
    fn copied_web_picture_is_its_downloaded_copy() {
        let tmp = TempDir::new("web");
        let remote = tmp.path().join("remote");
        let url = "https://example.com/sun.png";
        let local = crate::editor::image::with_local_copies(&[img_block(url)], &remote);
        assert!(matches!(&local[0].kind, BlockKind::Image { src, .. } if src == url), "nothing downloaded: the address stays");
        std::fs::create_dir_all(&remote).unwrap();
        let png = tiny_png();
        std::fs::write(remote.join(crate::editor::image::remote_name(url)), &png).unwrap();
        let local = crate::editor::image::with_local_copies(&[img_block(url)], &remote);
        let item = copied_in(String::new(), "<document/>".into(), &local, tmp.path());
        assert!(matches!(&item.entries()[1], gpui::ClipboardEntry::Image(img) if img.bytes() == png.as_slice()));
    }

    /// A photo past the 10 MB an HTML picture inlines is still copied as the picture (#849).
    #[test]
    fn copied_big_photo_is_still_the_picture() {
        let tmp = TempDir::new("big");
        let assets = tmp.path().join(".assets");
        std::fs::create_dir_all(&assets).unwrap();
        let mut png = tiny_png();
        png.resize(12 * 1024 * 1024, 0);
        std::fs::write(assets.join("big.png"), &png).unwrap();
        let item = copied_in(String::new(), "<document/>".into(), &[img_block(".assets/big.png")], tmp.path());
        assert!(matches!(&item.entries()[1], gpui::ClipboardEntry::Image(img) if img.bytes().len() == png.len()));
    }

    #[test]
    fn copied_image_with_text_keeps_html_only() {
        let tmp = TempDir::new("text");
        let assets = tmp.path().join(".assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join("c.png"), tiny_png()).unwrap();

        let item = copied_in("hello".into(), "<document/>".into(), &[Block::text("hello"), img_block(".assets/c.png")], tmp.path());
        assert_eq!(item.entries().len(), 1);
        assert!(matches!(&item.entries()[0], gpui::ClipboardEntry::String(s) if s.html.is_some()));
    }
}
