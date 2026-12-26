//! Assets compiled into the binary: Lucide icons (ISC licensed).

use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// One embedded file by its path under `assets/` (on the web, a late one once it is here).
pub fn get(path: &str) -> Option<&'static [u8]> { FILES.iter().find(|(p, _)| *p == path).map(|(_, b)| *b).or_else(|| late().iter().find(|(p, _)| *p == path).map(|(_, b)| *b)) }

/// Every file here, embedded and late, by path.
pub fn all() -> impl Iterator<Item = (&'static str, &'static [u8])> { FILES.iter().copied().chain(late().iter().copied()) }

/// The web build's heavy files, which come after the first screen (build.rs `LATE`, `assets-late.bin`).
static LATE: std::sync::OnceLock<Vec<(&'static str, &'static [u8])>> = std::sync::OnceLock::new();
fn late() -> &'static [(&'static str, &'static [u8])] { LATE.get().map(Vec::as_slice).unwrap_or(&[]) }

/// A bundle's files, `[u32 name length][name][u32 length][bytes]…` little-endian (build.rs), or None if malformed.
#[cfg(target_family = "wasm")]
fn unbundle(bundle: Vec<u8>) -> Option<Vec<(&'static str, &'static [u8])>> {
    let bytes: &'static [u8] = Box::leak(bundle.into_boxed_slice());
    let (mut out, mut i) = (vec![], 0);
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    while i < bytes.len() {
        let n = u32_at(i)?;
        let name = bytes.get(i + 4..i + 4 + n).and_then(|b| std::str::from_utf8(b).ok())?;
        i += 4 + n;
        let len = u32_at(i)?;
        let b = bytes.get(i + 4..i + 4 + len)?;
        i += 4 + len;
        out.push((name, b));
    }
    Some(out)
}

/// Takes `assets-late.bin`; false if it is malformed or already here. The guides' pictures in it
/// (`guides/.assets/…`) go to core's `guides`.
#[cfg(target_family = "wasm")]
pub fn set_late(bundle: Vec<u8>) -> bool {
    let Some(mut out) = unbundle(bundle) else { return false };
    fdl_core::guides::set_pictures(out.iter().filter_map(|(n, b)| Some((n.strip_prefix("guides/")?, *b))).collect());
    out.retain(|(n, _)| !n.starts_with("guides/"));
    LATE.set(out).is_ok()
}

/// A file the web build fetches after the first frame, shared by whoever waits for it.
#[cfg(target_family = "wasm")]
pub type Late = futures::future::Shared<futures::future::LocalBoxFuture<'static, Result<(), String>>>;
#[cfg(target_family = "wasm")]
thread_local! { static LATE_BIN: std::cell::RefCell<Option<Late>> = const { std::cell::RefCell::new(None) }; }

/// `assets-late.bin` (build.rs `LATE`: boards' and math's fonts, cover pictures, the guides' pictures),
/// fetched once and taken in (`set_late`), after the first frame.
#[cfg(target_family = "wasm")]
pub fn late_assets() -> Late {
    use futures::FutureExt as _;
    LATE_BIN.with(|l| l.borrow_mut().get_or_insert_with(|| async {
        let url = crate::platform::asset_url("assets-late.bin");
        if set_late(crate::platform::fetch(&url).await?) { Ok(()) } else { Err(format!("{url}: malformed")) }
    }.boxed_local().shared()).clone())
}

/// Whether `assets-late.bin` came (fetched now if nothing asked for it yet).
#[cfg(target_family = "wasm")]
pub async fn late_ready() -> bool { late_assets().await.is_ok() }

/// What `guides.bin` says of the guides' pictures (build.rs `guides_bundle`): each by its path
/// from the library's top, with its pixel size when it is a picture.
#[cfg(target_family = "wasm")]
static GUIDE_PICTURES: std::sync::OnceLock<Vec<(&'static str, Option<(f32, f32)>)>> = std::sync::OnceLock::new();
#[cfg(target_family = "wasm")]
pub fn guide_pictures() -> &'static [(&'static str, Option<(f32, f32)>)] { GUIDE_PICTURES.get().map_or(&[], Vec::as_slice) }

/// Takes `guides.bin`, the guides' words (`guides/`, `guides-zh/`), for core's `guides`; false if
/// malformed. Their pictures come in assets-late.bin.
#[cfg(target_family = "wasm")]
pub fn set_guides(bundle: Vec<u8>) -> bool {
    let Some(out) = unbundle(bundle) else { return false };
    let take = |prefix: &str| out.iter().filter_map(|(n, b)| Some((n.strip_prefix(prefix)?, *b))).filter(|(n, _)| *n != ".late").collect::<Vec<_>>();
    fdl_core::guides::set_late(take("guides/"), take("guides-zh/"));
    let late = out.iter().find(|(n, _)| *n == "guides/.late").and_then(|(_, b)| std::str::from_utf8(b).ok()).unwrap_or("");
    let _ = GUIDE_PICTURES.set(late.lines().filter_map(|l| {
        let mut f = l.split('\t');
        let rel = f.next().filter(|r| !r.is_empty())?;
        let size = f.next().and_then(|w| w.parse().ok()).zip(f.next().and_then(|h| h.parse().ok()));
        Some((rel, size))
    }).collect());
    true
}

/// SVGs made while drawing (a board's text as outlines, an equation's pieces), by path.
static GENERATED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>> = std::sync::LazyLock::new(Default::default);

/// Keeps `svg` at a path under `prefix` named by its contents, for an `svg()` element to draw.
pub fn generated(prefix: &str, svg: String) -> SharedString {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    svg.hash(&mut h);
    let key = format!("{prefix}{:016x}.svg", h.finish());
    if let Ok(mut g) = GENERATED.lock() { g.entry(key.clone()).or_insert_with(|| svg.into_bytes()); }
    key.into()
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if let Some(svg) = GENERATED.lock().ok().and_then(|g| g.get(path).cloned()) { return Ok(Some(Cow::Owned(svg))) }
        if let Some(bytes) = get(path) { return Ok(Some(Cow::Borrowed(bytes))) }
        // GPUI Kit's bundled component assets (leaf-sheet's buttons and menus). On the web
        // they would come from a CDN; the web build serves its own.
        #[cfg(not(target_family = "wasm"))]
        return gpui_kit::assets::Assets.load(path);
        #[cfg(target_family = "wasm")]
        Ok(None)
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        let out: Vec<SharedString> = all().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(p.to_string())).collect();
        #[cfg(not(target_family = "wasm"))]
        let out = {
            let mut out = out;
            if let Ok(extra) = gpui_kit::assets::Assets.list(path) {
                for p in extra { if !out.contains(&p) { out.push(p) } }
            }
            out
        };
        Ok(out)
    }
}
