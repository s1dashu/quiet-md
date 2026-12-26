//! Pictures kept beside the sheet: an `images` folder of content-addressed files, with the
//! decoded ones ready to draw.

use std::collections::HashMap;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{Image, ImageFormat};

/// The largest picture kept, in bytes.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// Which picture format these bytes hold, from their first few bytes.
pub fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::Webp)
    } else if bytes.starts_with(b"BM") {
        Some(ImageFormat::Bmp)
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Some(ImageFormat::Tiff)
    } else {
        None
    }
}

fn digest(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

/// A file name the store made: a hex digest, a dot, and a known extension. Anything else is
/// refused, so a table file can't name its way out of the pictures folder.
fn valid_key(key: &str) -> bool {
    let Some((hash, ext)) = key.split_once('.') else {
        return false;
    };
    hash.len() == 16
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && matches!(ext, "png" | "jpg" | "webp" | "gif" | "bmp" | "tiff" | "ico" | "pnm")
}

/// The pictures the tables show, kept as files in an `images` folder beside the preferences.
/// The same picture in several cells is kept once, under a digest of its bytes.
pub struct MediaStore {
    #[cfg(not(target_arch = "wasm32"))]
    dir: Option<PathBuf>,
    /// Decoded pictures by key. `None` for a key whose file is gone or unreadable, so it isn't
    /// looked for again every frame.
    items: HashMap<String, Option<Arc<Image>>>,
}

impl MediaStore {
    /// A store keeping its files in an `images` folder under `base`, or only in memory when
    /// there is nowhere on disk to keep them.
    pub fn new(base: Option<&Path>) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let dir = base.map(|b| b.join("images"));
        #[cfg(target_arch = "wasm32")]
        let _ = base;
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            dir,
            items: HashMap::new(),
        }
    }

    /// The picture for `key`, once it has been loaded or saved.
    pub fn get(&self, key: &str) -> Option<Arc<Image>> {
        self.items.get(key).and_then(Clone::clone)
    }

    /// Reads the files for these keys that aren't loaded yet.
    pub fn load_all(&mut self, keys: impl IntoIterator<Item = String>) {
        for key in keys {
            if self.items.contains_key(&key) {
                continue;
            }
            self.items.insert(key.clone(), self.read(&key));
        }
    }

    fn read(&self, key: &str) -> Option<Arc<Image>> {
        if !valid_key(key) {
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = std::fs::read(self.dir.as_ref()?.join(key)).ok()?;
        #[cfg(target_arch = "wasm32")]
        let bytes: Vec<u8> = return_none()?;
        let format = sniff(&bytes)?;
        Some(Arc::new(Image {
            format,
            id: digest(&bytes),
            bytes,
        }))
    }

    /// Keeps a picture and returns the key tables name it by.
    pub fn save(&mut self, bytes: &[u8], _name: &str) -> Result<String, String> {
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err("Image is too large.".into());
        }
        let Some(format) = sniff(bytes) else {
            return Err("That file isn’t an image Tables can read.".into());
        };
        let key = format!("{:016x}.{}", digest(bytes), format.extension());
        if !self.items.contains_key(&key) {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(dir) = &self.dir {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                let path = dir.join(&key);
                if !path.exists() {
                    let tmp = dir.join(format!(".{key}.tmp"));
                    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
                    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
                }
            }
            self.items.insert(
                key.clone(),
                Some(Arc::new(Image {
                    format,
                    id: digest(bytes),
                    bytes: bytes.to_vec(),
                })),
            );
        }
        Ok(key)
    }
}

#[cfg(target_arch = "wasm32")]
fn return_none<T>() -> Option<T> {
    None
}
