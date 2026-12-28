//! Obsidian's Excalidraw notes (`*.excalidraw.md`) as an official `.excalidraw`
//! scene. The plugin keeps the drawing in a `## Drawing` fence (`json`, or
//! `compressed-json`: LZ-String's base64) and its pictures in `## Embedded
//! Files` as `fileId: [[attachment.png]]` — a scene whose `files` are empty and
//! whose image elements are `status: pending` until those links are resolved.
//! What comes out here is what `whiteboard::Board::from_file` reads, so the
//! boards an import makes are the same as the ones a standalone file makes.

use base64::Engine;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// An Obsidian Excalidraw drawing note, not just a Markdown page that happens
/// to mention Excalidraw. The plugin's front matter and section are both there.
pub fn is_drawing(text: &str) -> bool {
    (text.contains("excalidraw-plugin:") || text.contains("# Excalidraw Data")) && text.contains("## Drawing")
}

/// The start of each line that is exactly `heading` (trailing blanks ignored).
fn headings(text: &str, heading: &str) -> Vec<usize> {
    let mut out = vec![];
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_end() == heading { out.push(at); }
        at += line.len();
    }
    out
}

/// The `## Drawing` fence: its line's start, whether its payload is compressed,
/// and the payload. A `## Drawing` line whose next non-blank line is not a fence
/// (a text element can say it) is skipped.
fn drawing_block(text: &str) -> Option<(usize, bool, String)> {
    for at in headings(text, "## Drawing") {
        let after = &text[at + "## Drawing".len()..];
        let mut lines = after.lines();
        let compressed = loop {
            let Some(line) = lines.next() else { break None };
            let line = line.trim();
            if line.is_empty() { continue }
            if line.eq_ignore_ascii_case("```compressed-json") { break Some(true) }
            if line.eq_ignore_ascii_case("```json") { break Some(false) }
            break None;
        };
        let Some(compressed) = compressed else { continue };
        let mut payload = String::new();
        for line in lines.by_ref() {
            if line.trim_start().starts_with("```") { break }
            payload.push_str(line);
            payload.push('\n');
        }
        if payload.trim().is_empty() { continue }
        return Some((at, compressed, payload));
    }
    None
}

/// `## Embedded Files` before `drawing` (the last such heading): file id → the
/// wiki link to the picture. The section ends at the `%%` the plugin writes
/// before `## Drawing`.
fn embedded(text: &str, drawing: usize) -> Vec<(String, String)> {
    let Some(at) = headings(text, "## Embedded Files").into_iter().rfind(|&at| at < drawing) else { return vec![] };
    let after = &text[at + "## Embedded Files".len()..];
    let end = [after.find("%%"), after.find("## Drawing")].into_iter().flatten().min().unwrap_or(after.len());
    let mut out = vec![];
    for line in after[..end].lines() {
        let Some((id, link)) = line.trim().split_once(':') else { continue };
        let id = id.trim();
        if id.len() < 8 || !id.bytes().all(|b| b.is_ascii_hexdigit()) { continue }
        let link = link.trim().trim_start_matches('!');
        let link = link.strip_prefix("[[").and_then(|s| s.strip_suffix("]]")).unwrap_or(link);
        let link = link.split('|').next().unwrap_or(link).trim();
        if !link.is_empty() { out.push((id.to_string(), link.to_string())); }
    }
    out
}

/// Where the vault keeps its attachments: the folder beside the note, the one
/// `.obsidian/app.json` names, the vault itself, and its immediate folders
/// (a vault that keeps every picture under `Attachment/` is the common case).
fn vault_of(dir: &Path) -> &Path { dir.ancestors().find(|p| p.join(".obsidian").is_dir()).unwrap_or(dir) }

fn attachment(link: &str, dir: &Path) -> Option<PathBuf> {
    let vault = vault_of(dir);
    let mut folders = vec![dir.to_path_buf(), crate::markdown::Attach::of(vault).folder(dir), vault.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(vault) {
        folders.extend(entries.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()));
    }
    let rel = Path::new(link);
    let base = rel.file_name().map(Path::new);
    for folder in folders {
        for candidate in [Some(rel), base].into_iter().flatten() {
            let path = if candidate.is_absolute() { candidate.to_path_buf() } else { folder.join(candidate) };
            if path.is_file() { return Some(path) }
        }
    }
    None
}

fn mime_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase().as_str() {
        "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif",
        "webp" => "image/webp", "svg" => "image/svg+xml", "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

/// A scene's JSON text as the scene it holds: an object with `type: excalidraw`
/// and an `elements` list (the plugin also wraps it in a JSON string).
fn parse_scene(raw: &str) -> Option<Value> {
    let scene: Value = serde_json::from_str(raw.trim()).ok()?;
    let scene = match scene { Value::String(s) => serde_json::from_str(&s).ok()?, v => v };
    let obj = scene.as_object()?;
    (obj.get("type").and_then(Value::as_str) == Some("excalidraw") && obj.get("elements").is_some_and(Value::is_array)).then_some(scene)
}

/// A native `.excalidraw` file's text: an Excalidraw scene, not some other JSON.
pub fn is_scene_file(text: &str) -> bool { parse_scene(text).is_some() }

/// The official scene JSON in `text`. `dir` is the note's folder; pictures are
/// looked up there and in its vault. `None` for a note with no usable drawing.
pub fn scene_json(text: &str, dir: &Path) -> Option<String> {
    if !is_drawing(text) { return None }
    let (drawing, compressed, payload) = drawing_block(text)?;
    let raw = if compressed {
        let compact: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        lz_string::Decoder::new().decode_base64(&compact).ok()?
    } else { payload };
    let scene = parse_scene(&raw)?;
    let Value::Object(mut src) = scene else { return None };

    let mut files = src.get("files").and_then(Value::as_object).cloned().unwrap_or_default();
    let now = crate::time::now() as i64;
    for (id, link) in embedded(text, drawing) {
        if files.contains_key(&id) { continue }
        let Some(path) = attachment(&link, dir) else { continue };
        let Ok(bytes) = crate::vfs::read_bounded(&path, 64 * 1024 * 1024) else { continue };
        let mime = mime_of(&path);
        let data_url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
        files.insert(id, json!({ "mimeType": mime, "dataURL": data_url, "created": now, "lastRetrieved": now }));
    }

    let mut elements = src.remove("elements")?;
    if let Some(list) = elements.as_array_mut() {
        for e in list.iter_mut() {
            if e.get("type").and_then(Value::as_str) == Some("image")
                && e.get("fileId").and_then(Value::as_str).is_some_and(|id| files.contains_key(id))
                && let Some(o) = e.as_object_mut() {
                o.insert("status".into(), json!("saved"));
            }
        }
    }
    let mut out = Map::new();
    out.insert("type".into(), json!("excalidraw"));
    out.insert("version".into(), src.get("version").cloned().unwrap_or(json!(2)));
    out.insert("source".into(), src.get("source").cloned().unwrap_or_else(|| json!("https://excalidraw.com")));
    out.insert("elements".into(), elements);
    out.insert("appState".into(), src.get("appState").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({})));
    out.insert("files".into(), Value::Object(files));
    serde_json::to_string(&Value::Object(out)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A one-pixel PNG, and LZ-String's base64 of a tiny scene with one rectangle.
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/x8AAwMCAO+/lZ8AAAAASUVORK5CYII=";
    const COMPRESSED: &str = "N4IgLgngDgpiBcIYA8DGBDANgSwCYCd0B3EAGhADcZ8BnbAewDsEAmcm+gV31TkQAswYKDXgB6MSgw4CxAHSp6AWzJJMMJTEZgaCANqhIsBCHwxUYdIwDm61XhP4AjCAC+AXXLooUAMqWwPmBXcgAzbHVdeGDXIA";
    const ID: &str = "b85a444d1eef78760d752a0acb5882ac83e6b43f";

    fn vault() -> PathBuf {
        let dir = crate::vfs::temp_dir().join(format!("obsidian-excalidraw-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("Excalidraw")).unwrap();
        std::fs::create_dir_all(dir.join("Attachment")).unwrap();
        std::fs::create_dir_all(dir.join(".obsidian")).unwrap();
        std::fs::write(dir.join(".obsidian/app.json"), r#"{"attachmentFolderPath":"Attachment"}"#).unwrap();
        std::fs::write(dir.join("Attachment/pixel.png"), base64::engine::general_purpose::STANDARD.decode(PNG).unwrap()).unwrap();
        dir
    }

    fn note(fence: &str) -> String {
        format!("---\nexcalidraw-plugin: parsed\n---\n# Excalidraw Data\n\n## Embedded Files\n{ID}: [[pixel.png]]\n\n%%\n## Drawing\n{fence}\n")
    }

    fn check(dir: &Path, text: &str, expected: usize) {
        assert!(is_drawing(text));
        let json = scene_json(text, &dir.join("Excalidraw")).expect("a scene");
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "excalidraw");
        assert_eq!(v["elements"].as_array().unwrap().len(), expected);
        let file = &v["files"][ID];
        assert_eq!(file["mimeType"], "image/png");
        assert!(file["dataURL"].as_str().unwrap().starts_with("data:image/png;base64,"));
        for e in v["elements"].as_array().unwrap() {
            if e["type"] == "image" { assert_eq!(e["status"], "saved"); }
        }
    }

    #[test]
    fn a_json_note_embeds_its_picture() {
        let dir = vault();
        let scene = format!(r#"{{"type":"excalidraw","version":2,"elements":[{{"type":"image","id":"i1","fileId":"{ID}","status":"pending"}}],"appState":{{}},"files":{{}}}}"#);
        check(&dir, &note(&format!("```json\n{scene}\n```")), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_compressed_note_decompresses() {
        let dir = vault();
        check(&dir, &note(&format!("```compressed-json\n{COMPRESSED}\n```")), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plain_markdown_page_is_not_a_drawing() {
        assert!(!is_drawing("# Just a note\n\n## Drawing ideas\n"));
    }

    #[test]
    fn a_text_element_saying_drawing_does_not_hide_the_fence() {
        let dir = vault();
        let scene = format!(r#"{{"type":"excalidraw","version":2,"elements":[{{"type":"image","id":"i1","fileId":"{ID}","status":"pending"}}],"appState":{{}},"files":{{}}}}"#);
        let text = format!("---\nexcalidraw-plugin: parsed\n---\n# Excalidraw Data\n\n## Text Elements\n## Drawing\n\n## Embedded Files\n{ID}: [[pixel.png]]\n\n%%\n## Drawing\n```json\n{scene}\n```\n");
        check(&dir, &text, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn native_scene_text_is_validated() {
        assert!(is_scene_file(r#"{"type":"excalidraw","elements":[]}"#));
        assert!(is_scene_file(r#""{\"type\":\"excalidraw\",\"elements\":[]}""#));
        assert!(!is_scene_file(r#"{"type":"other","elements":[]}"#));
        assert!(!is_scene_file(r#"{"type":"excalidraw","elements":{}}"#));
        assert!(!is_scene_file("not json"));
    }
}
