//! 语义搜索实验 (branch exp/gemini-embedding, not for main as it is): `quiet index --semantic`
//! sends every document's text, a few blocks at a time, and its pictures to Gemini Embedding 2
//! and keeps the vectors on this computer, outside the library (they are made again from the
//! library, so they never sync); `quiet search --semantic "…"` ranks blocks and pictures by cosine.
//! The key: `GEMINI_API_KEY`, else the keychain's `quiet-gemini-api-key`.

use std::{collections::HashMap, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};

use base64::Engine;
use fdl_core::model::BlockKind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{blocks, fail::{R, fail}, session::Session};

const MODEL: &str = "gemini-embedding-2";
/// Matryoshka: 768 of the 3072 dimensions, renormalised by the API (MTEB 67.99 against 68.17 at 1536).
const DIM: usize = 768;
/// A chunk: one block, or the small blocks under one heading together, up to about this many characters.
const CHUNK: usize = 1200;
/// Paid tier, USD per million tokens (ai.google.dev/gemini-api/docs/pricing, 2026-12-10).
const TEXT_USD: f64 = 0.20;
const IMAGE_USD: f64 = 0.45;

#[derive(Serialize, Deserialize, Clone)]
struct Item {
    /// `text` or `image`.
    kind: String,
    /// The document (or, for a picture no document shows, its folder), its top-level folder first.
    path: String,
    title: String,
    /// The block's ref: the chunk's first block, the image block.
    at: Option<String>,
    /// The chunk's text, the picture's caption or file name.
    text: String,
    /// The picture on disk.
    file: Option<String>,
    /// What was embedded: a later index embeds only what changed.
    hash: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Index { model: String, dim: usize, items: Vec<Item> }

/// What one top-level folder's index is: its items, then the vectors in the same order.
struct Loaded { items: Vec<Item>, vecs: Vec<f32> }

fn dir_for(lib_id: &str) -> PathBuf {
    let base = std::env::var_os("QUIET_SEMANTIC_DIR").map(PathBuf::from).unwrap_or_else(|| fdl_core::store::local_data_dir().join("semantic"));
    base.join(if lib_id.is_empty() { "default" } else { lib_id })
}

fn load(dir: &Path) -> Option<Loaded> {
    let ix: Index = serde_json::from_slice(&std::fs::read(dir.join("index.json")).ok()?).ok()?;
    if ix.model != MODEL || ix.dim != DIM { return None; }
    let raw = std::fs::read(dir.join("vectors.f32")).ok()?;
    let vecs: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    (vecs.len() == ix.items.len() * DIM).then_some(Loaded { items: ix.items, vecs })
}

fn save(dir: &Path, items: &[Item], vecs: &[f32]) -> R<()> {
    std::fs::create_dir_all(dir).map_err(|e| fail("io", e.to_string()))?;
    let ix = Index { model: MODEL.into(), dim: DIM, items: items.to_vec() };
    std::fs::write(dir.join("index.json"), serde_json::to_vec(&ix).unwrap_or_default()).map_err(|e| fail("io", e.to_string()))?;
    let mut raw = Vec::with_capacity(vecs.len() * 4);
    for v in vecs { raw.extend_from_slice(&v.to_le_bytes()); }
    std::fs::write(dir.join("vectors.f32"), raw).map_err(|e| fail("io", e.to_string()))
}

fn key() -> R<String> {
    if let Ok(k) = std::env::var("GEMINI_API_KEY") && !k.trim().is_empty() { return Ok(k.trim().to_string()); }
    let out = std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", "quiet-gemini-api-key", "-w"]).output();
    match out { Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()), _ => Err(fail("no_key", "no Gemini API key").hint("set GEMINI_API_KEY, or keep it in the keychain as quiet-gemini-api-key")) }
}

#[derive(Default)]
struct Usage { text: u64, image: u64, calls: u64, retries: u64 }

impl Usage {
    fn usd(&self) -> f64 { self.text as f64 / 1e6 * TEXT_USD + self.image as f64 / 1e6 * IMAGE_USD }
}

/// One `batchEmbedContents` call: each entry of `contents` (its parts) gets a vector. Retried on 429 and 5xx.
fn embed(agent: &ureq::Agent, key: &str, contents: &[Vec<Value>], usage: &Mutex<Usage>) -> R<Vec<Vec<f32>>> {
    let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{MODEL}:batchEmbedContents");
    let reqs: Vec<Value> = contents.iter().map(|parts| json!({ "model": format!("models/{MODEL}"), "content": { "parts": parts }, "outputDimensionality": DIM })).collect();
    let body = serde_json::to_vec(&json!({ "requests": reqs })).unwrap_or_default();
    let mut wait = 2;
    for attempt in 0..8 {
        pace(contents.len());
        let res = agent.post(&url).header("x-goog-api-key", key).header("content-type", "application/json").send(&body[..]);
        let (status, text) = match res {
            Ok(mut r) => (r.status().as_u16(), r.body_mut().with_config().limit(256 << 20).read_to_string().unwrap_or_default()),
            Err(e) => (0, e.to_string()),
        };
        if status == 200 {
            let v: Value = serde_json::from_str(&text).map_err(|e| fail("api", format!("bad answer: {e}")))?;
            let mut u = usage.lock().unwrap_or_else(|e| e.into_inner());
            u.calls += 1;
            // Tokens by modality when the answer says (usageMetadata.promptTokenDetails), else all as text.
            let meta = &v["usageMetadata"];
            let details = meta["promptTokenDetails"].as_array().cloned().unwrap_or_default();
            if details.is_empty() { u.text += meta["promptTokenCount"].as_u64().unwrap_or(0); }
            for d in details {
                let n = d["tokenCount"].as_u64().unwrap_or(0);
                if d["modality"].as_str() == Some("TEXT") { u.text += n } else { u.image += n }
            }
            let out: Vec<Vec<f32>> = v["embeddings"].as_array().map(|l| l.iter().map(|e| e["values"].as_array().map(|x| x.iter().map(|f| f.as_f64().unwrap_or(0.) as f32).collect()).unwrap_or_default()).collect()).unwrap_or_default();
            if out.len() != contents.len() || out.iter().any(|v| v.len() != DIM) { return Err(fail("api", format!("{} vectors for {} inputs", out.len(), contents.len()))); }
            return Ok(out);
        }
        let again = status == 0 || status == 429 || status >= 500;
        if !again || attempt == 7 { return Err(fail("api", format!("Gemini answered {status}: {}", text.chars().take(400).collect::<String>()))); }
        let mut u = usage.lock().unwrap_or_else(|e| e.into_inner());
        // The first refusal, for the report: which quota it was.
        if u.retries == 0 && std::env::var_os("QUIET_SEMANTIC_VERBOSE").is_some() { eprintln!("quiet: Gemini answered {status}, waiting: {}", text.chars().take(600).collect::<String>()); }
        u.retries += 1;
        drop(u);
        std::thread::sleep(Duration::from_secs(wait));
        wait = (wait * 2).min(60);
    }
    unreachable!()
}

/// Each input of a batch counts as one request (the free tier: 100 a minute), so calls wait their
/// turn here: at most `QUIET_SEMANTIC_RPM` inputs (default 90) in any minute, across the threads.
static SENT: Mutex<Vec<(Instant, usize)>> = Mutex::new(Vec::new());
fn pace(n: usize) {
    let rpm: usize = std::env::var("QUIET_SEMANTIC_RPM").ok().and_then(|v| v.parse().ok()).unwrap_or(90);
    loop {
        let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
        sent.retain(|(t, _)| t.elapsed() < Duration::from_secs(60));
        let used: usize = sent.iter().map(|(_, k)| k).sum();
        if used + n <= rpm || sent.is_empty() { sent.push((Instant::now(), n)); return; }
        let wait = Duration::from_secs(60).saturating_sub(sent[0].0.elapsed()) + Duration::from_millis(50);
        drop(sent);
        std::thread::sleep(wait);
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(300))).build().into()
}

fn hash(s: &[u8]) -> String { sha1_smol::Sha1::from(s).digest().to_string() }

fn mime(p: &Path) -> Option<&'static str> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() { "png" => Some("image/png"), "jpg" | "jpeg" => Some("image/jpeg"), _ => None }
}

const PICTURE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "heic", "bmp", "tif", "tiff", "svg"];

/// Pictures kept in the folders' `.assets` / `.attachments`, recursively.
fn asset_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if name == ".quiet" || name == ".git" || name == "node_modules" { continue; }
            asset_files(&p, out);
        } else if p.components().any(|c| matches!(c.as_os_str().to_str(), Some(".assets" | ".attachments" | "assets"))) && p.extension().and_then(|x| x.to_str()).is_some_and(|x| PICTURE.contains(&x.to_ascii_lowercase().as_str())) {
            out.push(p);
        }
    }
}

impl Session {
    /// The items one top-level folder has now, the pictures as (item, file) to read.
    fn semantic_items(&mut self, top: &str) -> R<Vec<(Item, Option<PathBuf>)>> {
        let root = self.top_dir(top);
        let ids: Vec<(String, String)> = self.entries.iter().filter(|e| e.top == top && e.meta.folder.is_none() && !e.meta.local()).map(|e| (e.id.clone(), e.meta.rel.clone())).collect();
        let mut out = vec![];
        let mut seen: std::collections::HashSet<PathBuf> = Default::default();
        for (id, rel) in ids {
            let Ok(i) = self.doc(&id) else { continue };
            let (path, title) = (self.docs[i].path.clone(), self.docs[i].title.clone());
            let doc_dir = root.join(&rel).parent().map(Path::to_path_buf).unwrap_or_else(|| root.clone());
            let all = blocks::items(&self.docs[i].doc);
            let mut trail: Vec<(u8, String)> = vec![];
            let (mut buf, mut first): (String, Option<String>) = (String::new(), None);
            let flush = |buf: &mut String, first: &mut Option<String>, trail: &[(u8, String)], out: &mut Vec<(Item, Option<PathBuf>)>| {
                if buf.trim().is_empty() { buf.clear(); *first = None; return; }
                let heads = trail.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" › ");
                let body = if heads.is_empty() { buf.trim().to_string() } else { format!("{heads}\n{}", buf.trim()) };
                let text = format!("title: {title} | text: {body}");
                out.push((Item { kind: "text".into(), path: path.clone(), title: title.clone(), at: first.take(), hash: hash(text.as_bytes()), text: body, file: None }, None));
                buf.clear();
            };
            for it in &all {
                match &it.block.kind {
                    BlockKind::Quote | BlockKind::Callout { .. } | BlockKind::Grid | BlockKind::Column { .. } => continue,
                    BlockKind::Image { src, caption, .. } => {
                        let file = fdl_core::store::image_path_in(&root, src).filter(|p| p.is_file())
                            .or_else(|| { let p = doc_dir.join(src); p.is_file().then_some(p) })
                            .or_else(|| { let p = root.join(src.trim_start_matches("./")); p.is_file().then_some(p) });
                        let Some(file) = file else { continue };
                        seen.insert(file.clone());
                        let label = caption.clone().filter(|c| !c.trim().is_empty()).unwrap_or_else(|| file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                        out.push((Item { kind: "image".into(), path: path.clone(), title: title.clone(), at: Some(blocks::pin(it)), text: label, file: Some(file.to_string_lossy().into_owned()), hash: String::new() }, Some(file)));
                        continue;
                    }
                    _ => {}
                }
                let t = blocks::text_of(it.block);
                if let Some(level) = blocks::heading_level(it.block) {
                    flush(&mut buf, &mut first, &trail, &mut out);
                    trail.retain(|(l, _)| *l < level);
                    trail.push((level, t.trim().to_string()));
                    continue;
                }
                if t.trim().is_empty() { continue; }
                if !buf.is_empty() && buf.chars().count() + t.chars().count() > CHUNK { flush(&mut buf, &mut first, &trail, &mut out); }
                if first.is_none() { first = Some(blocks::pin(it)); }
                buf.push_str(&t);
                buf.push('\n');
            }
            flush(&mut buf, &mut first, &trail, &mut out);
        }
        // Pictures no document shows.
        let mut files = vec![];
        asset_files(&root, &mut files);
        files.sort();
        for f in files {
            if seen.contains(&f) { continue; }
            let rel = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().into_owned();
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            out.push((Item { kind: "image".into(), path: self.full_path(top, &rel), title: name.clone(), at: None, text: name, file: Some(f.to_string_lossy().into_owned()), hash: String::new() }, Some(f)));
        }
        Ok(out)
    }

    pub(crate) fn semantic_index(&mut self, _a: &Value) -> R<Value> {
        let start = Instant::now();
        let key = key()?;
        let agent = agent();
        let usage = Mutex::new(Usage::default());
        let tops: Vec<String> = self.tops.folders.iter().filter(|r| r.store.is_some()).map(|r| r.key.clone()).collect();
        let (mut n_text, mut n_image, mut fresh, mut kept, mut skipped) = (0, 0, 0, 0, vec![]);
        let mut dirs = vec![];
        for top in tops {
            let lib_id = self.lib(&top)?.library_id();
            let dir = dir_for(&lib_id);
            let old = load(&dir);
            let mut cache: HashMap<String, Vec<f32>> = HashMap::new();
            if let Some(o) = &old { for (n, it) in o.items.iter().enumerate() { cache.insert(it.hash.clone(), o.vecs[n * DIM..(n + 1) * DIM].to_vec()); } }
            let mut items = vec![];
            // What to send: (index in items, parts).
            let mut text_jobs: Vec<(usize, Vec<Value>)> = vec![];
            let mut image_jobs: Vec<(usize, Vec<Value>)> = vec![];
            for (mut it, file) in self.semantic_items(&top)? {
                let n = items.len();
                match file {
                    Some(f) => {
                        let Some(m) = mime(&f) else { skipped.push(it.file.clone().unwrap_or_default()); continue };
                        let Ok(bytes) = std::fs::read(&f) else { continue };
                        it.hash = hash(&bytes);
                        n_image += 1;
                        if !cache.contains_key(&it.hash) { image_jobs.push((n, vec![json!({ "inline_data": { "mime_type": m, "data": base64::engine::general_purpose::STANDARD.encode(&bytes) } })])); }
                    }
                    None => {
                        n_text += 1;
                        if !cache.contains_key(&it.hash) { text_jobs.push((n, vec![json!({ "text": format!("title: {} | text: {}", it.title, it.text) })])); }
                    }
                }
                items.push(it);
            }
            fresh += text_jobs.len() + image_jobs.len();
            kept += items.len() - text_jobs.len() - image_jobs.len();
            // Text 50 to a call, pictures 3 (inline, base64), four calls at a time.
            let mut batches: Vec<&[(usize, Vec<Value>)]> = text_jobs.chunks(30).collect();
            batches.extend(image_jobs.chunks(3));
            let got: Mutex<HashMap<usize, Vec<f32>>> = Mutex::new(HashMap::new());
            let err: Mutex<Option<crate::fail::Fail>> = Mutex::new(None);
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..4 {
                    s.spawn(|| loop {
                        let b = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if b >= batches.len() || err.lock().unwrap_or_else(|e| e.into_inner()).is_some() { break; }
                        let parts: Vec<Vec<Value>> = batches[b].iter().map(|(_, p)| p.clone()).collect();
                        match embed(&agent, &key, &parts, &usage) {
                            Ok(vs) => { let mut g = got.lock().unwrap_or_else(|e| e.into_inner()); for ((n, _), v) in batches[b].iter().zip(vs) { g.insert(*n, v); } }
                            Err(e) => { *err.lock().unwrap_or_else(|e| e.into_inner()) = Some(e); break; }
                        }
                    });
                }
            });
            if let Some(e) = err.into_inner().unwrap_or_else(|e| e.into_inner()) { return Err(e); }
            let got = got.into_inner().unwrap_or_else(|e| e.into_inner());
            let mut vecs = Vec::with_capacity(items.len() * DIM);
            for (n, it) in items.iter().enumerate() {
                match got.get(&n).or_else(|| cache.get(&it.hash)) { Some(v) => vecs.extend_from_slice(v), None => return Err(fail("api", format!("no vector for {}", it.path))) }
            }
            save(&dir, &items, &vecs)?;
            dirs.push(dir.to_string_lossy().into_owned());
        }
        let u = usage.into_inner().unwrap_or_else(|e| e.into_inner());
        Ok(json!({ "model": MODEL, "dim": DIM, "text_chunks": n_text, "images": n_image, "embedded": fresh, "reused": kept,
            "skipped_images": skipped, "calls": u.calls, "retries": u.retries, "tokens": { "text": u.text, "image": u.image },
            "cost_usd": (u.usd() * 1e6).round() / 1e6, "seconds": (start.elapsed().as_secs_f64() * 100.).round() / 100., "stored_in": dirs }))
    }

    pub(crate) fn semantic_search(&mut self, a: &Value) -> R<Value> {
        let key = key()?;
        let agent = agent();
        let usage = Mutex::new(Usage::default());
        let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        let only = a.get("kind").and_then(Value::as_str).map(str::to_string);
        let t0 = Instant::now();
        // The query: words, or a picture (`--like FILE`: pictures like it).
        let parts = match a.get("like").and_then(Value::as_str) {
            Some(f) => {
                let p = PathBuf::from(f);
                let m = mime(&p).ok_or_else(|| fail("bad_args", "--like takes a PNG or JPEG"))?;
                let bytes = std::fs::read(&p).map_err(|e| fail("not_found", format!("{f}: {e}")))?;
                vec![json!({ "inline_data": { "mime_type": m, "data": base64::engine::general_purpose::STANDARD.encode(&bytes) } })]
            }
            None => {
                let q = a.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string();
                if q.is_empty() { return Err(fail("bad_args", "empty query")); }
                // Retrieval wants the task prefix; QUIET_SEMANTIC_PLAIN=1 sends the words alone (the experiment's comparison).
                vec![json!({ "text": if std::env::var_os("QUIET_SEMANTIC_PLAIN").is_some() { q } else { format!("task: search result | query: {q}") } })]
            }
        };
        let qv = embed(&agent, &key, &[parts], &usage)?.remove(0);
        let embed_ms = t0.elapsed().as_millis();
        let t1 = Instant::now();
        let tops: Vec<String> = self.tops.folders.iter().filter(|r| r.store.is_some()).map(|r| r.key.clone()).collect();
        let mut scored: Vec<(f32, Item)> = vec![];
        let mut total = 0;
        for top in tops {
            let lib_id = self.lib(&top)?.library_id();
            let Some(ix) = load(&dir_for(&lib_id)) else { continue };
            total += ix.items.len();
            for (n, it) in ix.items.into_iter().enumerate() {
                if only.as_deref().is_some_and(|k| k != it.kind) { continue; }
                let v = &ix.vecs[n * DIM..(n + 1) * DIM];
                let s: f32 = v.iter().zip(&qv).map(|(a, b)| a * b).sum();
                scored.push((s, it));
            }
        }
        if total == 0 { return Err(fail("no_index", "nothing indexed yet").hint("run `quiet index --semantic` first")); }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let rank_ms = t1.elapsed().as_secs_f64() * 1000.;
        let hits: Vec<Value> = scored.into_iter().take(limit).map(|(s, it)| {
            let mut h = json!({ "score": (s * 1000.).round() / 1000., "kind": it.kind, "path": it.path, "title": it.title, "text": blocks::clip(&it.text, 160) });
            if let Some(r) = it.at { h["ref"] = json!(r); }
            if let Some(f) = it.file { h["file"] = json!(f); }
            h
        }).collect();
        let u = usage.into_inner().unwrap_or_else(|e| e.into_inner());
        Ok(json!({ "model": MODEL, "searched": total, "embed_ms": embed_ms, "rank_ms": (rank_ms * 100.).round() / 100., "cost_usd": u.usd(), "results": hits }))
    }
}
