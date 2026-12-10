//! 语义搜索实验 (branch exp/gemini-embedding, docs/design/semantic-search-gemini-2026-12-10.md):
//! a library's text, a few blocks at a time, and its pictures, PDFs, audio and video go to Gemini
//! Embedding 2; the vectors stay on this computer, outside the library (they are made again from
//! it, so they never sync). The app's 搜索 and `quiet search --semantic` rank them by cosine.
//! The key: `GEMINI_API_KEY`, else the keychain's `quiet-gemini-api-key` (macOS).

use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}}, time::{Duration, Instant, UNIX_EPOCH}};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{block_ref, model::BlockKind, store::Store};

pub const MODEL: &str = "gemini-embedding-2";
/// Matryoshka: 768 of the 3072 dimensions, renormalised by the API (MTEB 67.99 against 68.17 at 1536).
pub const DIM: usize = 768;
/// A chunk: one block, or the small blocks under one heading together, up to about this many characters.
const CHUNK: usize = 1200;
/// Paid tier, USD per million tokens (ai.google.dev/gemini-api/docs/pricing, 2026-12-10).
const TEXT_USD: f64 = 0.20;
const MEDIA_USD: f64 = 0.45;
/// Sent inline (base64), a request stays under the API's 20 MB.
const MAX_FILE: u64 = 14 << 20;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Item {
    /// `text`, `image`, `pdf`, `audio` or `video`.
    pub kind: String,
    /// The document it is in (a picture in a document too); None for a file no document shows.
    pub doc: Option<String>,
    /// The document's path in its top-level folder, or the file's.
    pub rel: String,
    pub title: String,
    /// The block: the chunk's first, the image block (`block_ref::items` positions).
    #[serde(default)]
    pub block: Vec<usize>,
    /// The same as a CLI ref (`#3.1~k7f2`).
    pub at: Option<String>,
    /// The chunk's text (its headings first), the picture's caption or file name.
    pub text: String,
    /// A chunk's headings, ` › ` between them (the start of `text`).
    pub heads: String,
    /// The file on disk, for a picture or other file.
    pub file: Option<String>,
    /// What was embedded: unchanged content is not sent again.
    pub hash: String,
    /// The document's modification time or the file's size and time: an unchanged one is not even read.
    #[serde(default)]
    pub stamp: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Index { model: String, dim: usize, items: Vec<Item> }

/// One library's index: its items, then the vectors in the same order.
#[derive(Default, Clone)]
pub struct Loaded { pub items: Vec<Item>, pub vecs: Vec<f32> }

impl Loaded {
    pub fn vec(&self, n: usize) -> &[f32] { &self.vecs[n * DIM..(n + 1) * DIM] }
}

pub fn dir_for(lib_id: &str) -> PathBuf {
    let base = std::env::var_os("QUIET_SEMANTIC_DIR").map(PathBuf::from).unwrap_or_else(|| crate::store::local_data_dir().join("semantic"));
    base.join(if lib_id.is_empty() { "default" } else { lib_id })
}

pub fn load(dir: &Path) -> Option<Loaded> {
    let ix: Index = serde_json::from_slice(&std::fs::read(dir.join("index.json")).ok()?).ok()?;
    if ix.model != MODEL || ix.dim != DIM { return None; }
    let raw = std::fs::read(dir.join("vectors.f32")).ok()?;
    let vecs: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    (vecs.len() == ix.items.len() * DIM).then_some(Loaded { items: ix.items, vecs })
}

fn save(dir: &Path, l: &Loaded) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ix = Index { model: MODEL.into(), dim: DIM, items: l.items.clone() };
    let tmp = dir.join("index.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&ix).unwrap_or_default()).map_err(|e| e.to_string())?;
    let mut raw = Vec::with_capacity(l.vecs.len() * 4);
    for v in &l.vecs { raw.extend_from_slice(&v.to_le_bytes()); }
    std::fs::write(dir.join("vectors.f32"), raw).map_err(|e| e.to_string())?;
    std::fs::rename(tmp, dir.join("index.json")).map_err(|e| e.to_string())
}

/// The API key, when there is one.
pub fn key() -> Option<String> {
    if let Ok(k) = std::env::var("GEMINI_API_KEY") && !k.trim().is_empty() { return Some(k.trim().to_string()); }
    if !cfg!(target_os = "macos") { return None; }
    let o = std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", "quiet-gemini-api-key", "-w"]).output().ok()?;
    let k = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !k.is_empty()).then_some(k)
}

/// Tokens sent, by kind, and calls made.
#[derive(Default, Debug, Clone, Copy)]
pub struct Usage { pub text: u64, pub media: u64, pub calls: u64, pub retries: u64 }

impl Usage {
    pub fn usd(&self) -> f64 { self.text as f64 / 1e6 * TEXT_USD + self.media as f64 / 1e6 * MEDIA_USD }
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
    ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(10))).timeout_global(Some(Duration::from_secs(300))).build().into()
}

/// Why a call gave no vectors: `Refused` (a 4xx other than 429: this input will never go) or anything else.
#[derive(Debug)]
pub enum Fail { Refused(String), Other(String) }
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { match self { Fail::Refused(s) | Fail::Other(s) => f.write_str(s) } }
}

/// One `batchEmbedContents` call: each entry of `contents` (its parts) gets a vector. 429 and 5xx are
/// retried `tries` times; `stop` ends the waiting.
pub fn embed(key: &str, contents: &[Vec<Value>], usage: &Mutex<Usage>, tries: usize, stop: Option<&AtomicBool>) -> Result<Vec<Vec<f32>>, Fail> {
    thread_local! { static AGENT: ureq::Agent = agent(); }
    let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{MODEL}:batchEmbedContents");
    let reqs: Vec<Value> = contents.iter().map(|parts| json!({ "model": format!("models/{MODEL}"), "content": { "parts": parts }, "outputDimensionality": DIM })).collect();
    let body = serde_json::to_vec(&json!({ "requests": reqs })).unwrap_or_default();
    let mut wait = 2;
    for attempt in 0..tries.max(1) {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) { return Err(Fail::Other("stopped".into())); }
        if tries > 1 { pace(contents.len()); }
        let res = AGENT.with(|a| a.post(&url).header("x-goog-api-key", key).header("content-type", "application/json").send(&body[..]));
        let (status, text) = match res {
            Ok(mut r) => (r.status().as_u16(), r.body_mut().with_config().limit(256 << 20).read_to_string().unwrap_or_default()),
            Err(e) => (0, e.to_string()),
        };
        if status == 200 {
            let v: Value = serde_json::from_str(&text).map_err(|e| Fail::Other(format!("bad answer: {e}")))?;
            let mut u = usage.lock().unwrap_or_else(|e| e.into_inner());
            u.calls += 1;
            let meta = &v["usageMetadata"];
            let details = meta["promptTokenDetails"].as_array().cloned().unwrap_or_default();
            if details.is_empty() { u.text += meta["promptTokenCount"].as_u64().unwrap_or(0); }
            for d in details {
                let n = d["tokenCount"].as_u64().unwrap_or(0);
                if d["modality"].as_str() == Some("TEXT") { u.text += n } else { u.media += n }
            }
            let out: Vec<Vec<f32>> = v["embeddings"].as_array().map(|l| l.iter().map(|e| e["values"].as_array().map(|x| x.iter().map(|f| f.as_f64().unwrap_or(0.) as f32).collect()).unwrap_or_default()).collect()).unwrap_or_default();
            if out.len() != contents.len() || out.iter().any(|v| v.len() != DIM) { return Err(Fail::Other(format!("{} vectors for {} inputs", out.len(), contents.len()))); }
            return Ok(out);
        }
        let msg = format!("Gemini answered {status}: {}", text.chars().take(400).collect::<String>());
        if (400..500).contains(&status) && status != 429 { return Err(Fail::Refused(msg)); }
        if attempt + 1 >= tries { return Err(Fail::Other(msg)); }
        {
            let mut u = usage.lock().unwrap_or_else(|e| e.into_inner());
            if u.retries == 0 && std::env::var_os("QUIET_SEMANTIC_VERBOSE").is_some() { eprintln!("quiet: {msg}"); }
            u.retries += 1;
        }
        std::thread::sleep(Duration::from_secs(wait));
        wait = (wait * 2).min(60);
    }
    Err(Fail::Other("no tries".into()))
}

pub fn hash(s: &[u8]) -> String { sha1_smol::Sha1::from(s).digest().to_string() }

/// What Gemini takes of a file, by its extension: the kind and MIME type.
pub fn media_kind(p: &Path) -> Option<(&'static str, &'static str)> {
    Some(match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => ("image", "image/png"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "pdf" => ("pdf", "application/pdf"),
        "mp3" => ("audio", "audio/mpeg"),
        "wav" => ("audio", "audio/wav"),
        "mp4" => ("video", "video/mp4"),
        "mov" => ("video", "video/quicktime"),
        _ => return None,
    })
}

/// Pictures and other files Gemini may take, the library's folders through, its own images
/// folders (`.assets`, `.attachments`) too; other hidden folders, `.quiet` and the like, not.
fn media_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if (name.starts_with('.') && name != ".assets" && name != ".attachments") || name == "node_modules" { continue; }
            media_files(&p, out);
        } else if !name.starts_with('.') && (media_kind(&p).is_some() || p.extension().and_then(|x| x.to_str()).is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "gif" | "webp" | "heic" | "bmp" | "tif" | "tiff" | "svg"))) {
            out.push(p);
        }
    }
}

fn file_stamp(p: &Path) -> String {
    let m = std::fs::metadata(p).ok();
    let t = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
    format!("f:{}:{t}", m.map_or(0, |m| m.len()))
}

/// A document's chunks and images now.
fn doc_items(store: &Store, root: &Path, id: &str, rel: &str, title: &str, stamp: &str, out: &mut Vec<Item>, seen: &mut std::collections::HashSet<PathBuf>) {
    let Ok(doc) = store.load(id) else { return };
    let doc_dir = store.file_path(id).and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| root.to_path_buf());
    let all = block_ref::items(&doc);
    let mut trail: Vec<(u8, String)> = vec![];
    let (mut buf, mut first): (String, Option<(Vec<usize>, String)>) = (String::new(), None);
    let flush = |buf: &mut String, first: &mut Option<(Vec<usize>, String)>, trail: &[(u8, String)], out: &mut Vec<Item>| {
        let f = first.take();
        if buf.trim().is_empty() { buf.clear(); return; }
        let heads = trail.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" › ");
        let body = if heads.is_empty() { buf.trim().to_string() } else { format!("{heads}\n{}", buf.trim()) };
        let (path, at) = f.map_or((vec![], None), |(p, a)| (p, Some(a)));
        out.push(Item { kind: "text".into(), doc: Some(id.into()), rel: rel.into(), title: title.into(), block: path, at, hash: hash(format!("title: {title} | text: {body}").as_bytes()), text: body, heads, file: None, stamp: stamp.into() });
        buf.clear();
    };
    for it in &all {
        match &it.block.kind {
            BlockKind::Quote | BlockKind::Callout { .. } | BlockKind::Grid | BlockKind::Column { .. } => continue,
            BlockKind::Image { src, caption, .. } => {
                let file = crate::store::image_path_in(root, src).filter(|p| p.is_file())
                    .or_else(|| { let p = doc_dir.join(src); p.is_file().then_some(p) })
                    .or_else(|| { let p = root.join(src.trim_start_matches("./")); p.is_file().then_some(p) });
                let Some(file) = file else { continue };
                seen.insert(file.clone());
                let label = caption.clone().filter(|c| !c.trim().is_empty()).unwrap_or_else(|| file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                out.push(Item { kind: "image".into(), doc: Some(id.into()), rel: rel.into(), title: title.into(), block: it.path.clone(), at: Some(block_ref::pin(it)), text: label, file: Some(file.to_string_lossy().into_owned()), hash: String::new(), stamp: stamp.into(), ..Default::default() });
                continue;
            }
            _ => {}
        }
        let t = block_ref::text_of(it.block);
        if let BlockKind::Heading { level, .. } = it.block.kind {
            flush(&mut buf, &mut first, &trail, out);
            trail.retain(|(l, _)| *l < level);
            trail.push((level, t.trim().to_string()));
            continue;
        }
        if t.trim().is_empty() { continue; }
        if !buf.is_empty() && buf.chars().count() + t.chars().count() > CHUNK { flush(&mut buf, &mut first, &trail, out); }
        if first.is_none() { first = Some((it.path.clone(), block_ref::pin(it))); }
        buf.push_str(&t);
        buf.push('\n');
    }
    flush(&mut buf, &mut first, &trail, out);
}

/// What one indexing pass did.
#[derive(Default, Debug, Clone, Serialize)]
pub struct Report {
    pub text_chunks: usize,
    pub media: usize,
    /// Embedded in this pass; the rest were unchanged.
    pub embedded: usize,
    pub reused: usize,
    /// Files Gemini doesn't take (GIF, WebP, HEIC, too large) or refused (a PDF of more than 6 pages…).
    pub skipped: Vec<String>,
    pub calls: u64,
    pub retries: u64,
    pub tokens_text: u64,
    pub tokens_media: u64,
    pub cost_usd: f64,
    pub seconds: f64,
}

/// Progress of a pass, for 搜索's 「语义索引 N/M」: items ready, items in all.
#[derive(Default)]
pub struct Progress { pub done: AtomicUsize, pub total: AtomicUsize }

/// Bring the index of the library at `root` up to date: only documents and files that changed are
/// read, only content not embedded before is sent. Saved as it goes (every 100 vectors), so a pass
/// stopped (`stop`) or failing keeps what it got.
pub fn index_library(root: &Path, key: &str, progress: &Progress, stop: &AtomicBool) -> Result<Report, String> {
    let start = Instant::now();
    let mut store = Store::open_for_tools(root.to_path_buf()).map_err(|e| e.to_string())?;
    let dir = dir_for(&store.library_id());
    let old = load(&dir).unwrap_or_default();
    // Unchanged documents and files (same stamp) keep their items and vectors as they are.
    let mut by_stamp: HashMap<(String, String), Vec<usize>> = HashMap::new();
    let mut by_hash: HashMap<String, usize> = HashMap::new();
    for (n, it) in old.items.iter().enumerate() {
        by_stamp.entry((it.doc.clone().unwrap_or_else(|| it.rel.clone()), it.stamp.clone())).or_default().push(n);
        by_hash.insert(it.hash.clone(), n);
    }
    let entries = store.list();
    let mut items: Vec<Item> = vec![];
    let mut vecs: Vec<Option<Vec<f32>>> = vec![];
    let mut seen: std::collections::HashSet<PathBuf> = Default::default();
    let mut rep = Report::default();
    for e in entries.iter().filter(|e| e.meta.folder.is_none() && !e.meta.local()) {
        let stamp = format!("d2:{}", e.meta.modified);
        if !e.meta.modified.eq(&0) && let Some(ns) = by_stamp.get(&(e.id.clone(), stamp.clone())) {
            for &n in ns {
                if let Some(f) = &old.items[n].file { seen.insert(PathBuf::from(f)); }
                items.push(old.items[n].clone());
                vecs.push(Some(old.vec(n).to_vec()));
            }
            continue;
        }
        let mut fresh = vec![];
        doc_items(&store, root, &e.id, &e.meta.rel, &e.title, &stamp, &mut fresh, &mut seen);
        for it in fresh { vecs.push(None); items.push(it); }
    }
    let mut files = vec![];
    media_files(root, &mut files);
    files.sort();
    for f in files {
        if seen.contains(&f) { continue; }
        let rel = f.strip_prefix(root).unwrap_or(&f).to_string_lossy().into_owned();
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some((kind, _)) = media_kind(&f) else { rep.skipped.push(rel); continue };
        let stamp = file_stamp(&f);
        if let Some(ns) = by_stamp.get(&(rel.clone(), stamp.clone())) && let Some(&n) = ns.first() {
            items.push(old.items[n].clone());
            vecs.push(Some(old.vec(n).to_vec()));
            continue;
        }
        items.push(Item { kind: kind.into(), doc: None, rel, title: name.clone(), block: vec![], at: None, text: name, file: Some(f.to_string_lossy().into_owned()), hash: String::new(), stamp, ..Default::default() });
        vecs.push(None);
    }
    // Pictures in documents: their stamp is the document's; a picture's vector goes by its bytes.
    let mut text_jobs: Vec<(usize, Vec<Value>)> = vec![];
    let mut media_jobs: Vec<(usize, Vec<Value>)> = vec![];
    let mut drop_items = vec![];
    for (n, it) in items.iter_mut().enumerate() {
        if it.kind == "text" { rep.text_chunks += 1 } else { rep.media += 1 }
        if vecs[n].is_some() { continue; }
        if it.kind == "text" {
            if let Some(&o) = by_hash.get(&it.hash) { vecs[n] = Some(old.vec(o).to_vec()); continue; }
            text_jobs.push((n, vec![json!({ "text": format!("title: {} | text: {}", it.title, it.text) })]));
            continue;
        }
        let f = PathBuf::from(it.file.clone().unwrap_or_default());
        let Some((_, mime)) = media_kind(&f) else { rep.skipped.push(it.rel.clone()); drop_items.push(n); continue };
        if std::fs::metadata(&f).map_or(true, |m| m.len() > MAX_FILE) { rep.skipped.push(f.to_string_lossy().into_owned()); drop_items.push(n); continue; }
        let Ok(bytes) = std::fs::read(&f) else { drop_items.push(n); continue };
        it.hash = hash(&bytes);
        if let Some(&o) = by_hash.get(&it.hash) { vecs[n] = Some(old.vec(o).to_vec()); continue; }
        media_jobs.push((n, vec![json!({ "inline_data": { "mime_type": mime, "data": base64::engine::general_purpose::STANDARD.encode(&bytes) } })]));
    }
    rep.embedded = text_jobs.len() + media_jobs.len();
    // A dry run (no key): what would be sent, nothing sent.
    if key.is_empty() {
        if std::env::var_os("QUIET_SEMANTIC_VERBOSE").is_some() { for (n, _) in text_jobs.iter().chain(&media_jobs) { eprintln!("would send {} {} {:?}", items[*n].kind, items[*n].rel, items[*n].at); } }
        rep.reused = items.len() - drop_items.len() - rep.embedded;
        return Ok(rep);
    }
    progress.total.store(items.len() - drop_items.len(), Ordering::Relaxed);
    progress.done.store(items.len() - drop_items.len() - rep.embedded, Ordering::Relaxed);
    // Text 30 to a call, pictures 3, other files alone (a refused PDF must not take others with it); four calls at a time.
    let mut batches: Vec<Vec<(usize, Vec<Value>)>> = text_jobs.chunks(30).map(<[_]>::to_vec).collect();
    let (pics, others): (Vec<_>, Vec<_>) = media_jobs.into_iter().partition(|(n, _)| items[*n].kind == "image");
    batches.extend(pics.chunks(3).map(<[_]>::to_vec));
    batches.extend(others.into_iter().map(|j| vec![j]));
    let usage = Mutex::new(Usage::default());
    let got: Mutex<HashMap<usize, Vec<f32>>> = Mutex::new(HashMap::new());
    let refused: Mutex<Vec<usize>> = Mutex::new(vec![]);
    let err: Mutex<Option<String>> = Mutex::new(None);
    let next = AtomicUsize::new(0);
    let snapshot = |got: &HashMap<usize, Vec<f32>>, refused: &[usize]| -> Loaded {
        let mut l = Loaded::default();
        for (n, it) in items.iter().enumerate() {
            if drop_items.contains(&n) || refused.contains(&n) { continue; }
            if let Some(v) = vecs[n].as_ref().or_else(|| got.get(&n)) { l.items.push(it.clone()); l.vecs.extend_from_slice(v); }
        }
        l
    };
    let saved_at = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let b = next.fetch_add(1, Ordering::Relaxed);
                if b >= batches.len() || stop.load(Ordering::Relaxed) || err.lock().unwrap_or_else(|e| e.into_inner()).is_some() { break; }
                let parts: Vec<Vec<Value>> = batches[b].iter().map(|(_, p)| p.clone()).collect();
                match embed(key, &parts, &usage, 8, Some(stop)) {
                    Ok(vs) => {
                        let mut g = got.lock().unwrap_or_else(|e| e.into_inner());
                        for ((n, _), v) in batches[b].iter().zip(vs) { g.insert(*n, v); }
                        progress.done.fetch_add(batches[b].len(), Ordering::Relaxed);
                        if g.len() >= saved_at.load(Ordering::Relaxed) + 100 {
                            saved_at.store(g.len(), Ordering::Relaxed);
                            let _ = save(&dir, &snapshot(&g, &refused.lock().unwrap_or_else(|e| e.into_inner())));
                        }
                    }
                    Err(Fail::Refused(m)) => {
                        let mut r = refused.lock().unwrap_or_else(|e| e.into_inner());
                        r.extend(batches[b].iter().map(|(n, _)| *n));
                        if std::env::var_os("QUIET_SEMANTIC_VERBOSE").is_some() { eprintln!("quiet: refused {}: {m}", batches[b].iter().map(|(n, _)| items[*n].rel.as_str()).collect::<Vec<_>>().join(", ")); }
                    }
                    Err(Fail::Other(m)) => { *err.lock().unwrap_or_else(|e| e.into_inner()) = Some(m); break; }
                }
            });
        }
    });
    let got = got.into_inner().unwrap_or_else(|e| e.into_inner());
    let refused = refused.into_inner().unwrap_or_else(|e| e.into_inner());
    for &n in &refused { rep.skipped.push(items[n].file.clone().unwrap_or_else(|| items[n].rel.clone())); }
    let l = snapshot(&got, &refused);
    save(&dir, &l)?;
    let u = usage.into_inner().unwrap_or_else(|e| e.into_inner());
    rep.reused = l.items.len().saturating_sub(got.len());
    rep.embedded = got.len();
    (rep.calls, rep.retries, rep.tokens_text, rep.tokens_media) = (u.calls, u.retries, u.text, u.media);
    rep.cost_usd = (u.usd() * 1e6).round() / 1e6;
    rep.seconds = (start.elapsed().as_secs_f64() * 100.).round() / 100.;
    if let Some(e) = err.into_inner().unwrap_or_else(|e| e.into_inner()) { return Err(e); }
    Ok(rep)
}

/// What a query is: words (`task: search result` prefixed, as retrieval wants) or a file.
pub enum Query<'a> { Words(&'a str), File(&'a Path) }

/// The query's vector, one call (no retries: a search doesn't wait).
pub fn embed_query(key: &str, q: Query, usage: &Mutex<Usage>) -> Result<Vec<f32>, String> {
    let parts = match q {
        Query::Words(w) => vec![json!({ "text": if std::env::var_os("QUIET_SEMANTIC_PLAIN").is_some() { w.to_string() } else { format!("task: search result | query: {w}") } })],
        Query::File(p) => {
            let (_, mime) = media_kind(p).ok_or("not a file Gemini takes")?;
            let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
            vec![json!({ "inline_data": { "mime_type": mime, "data": base64::engine::general_purpose::STANDARD.encode(&bytes) } })]
        }
    };
    embed(key, &[parts], usage, 2, None).map(|mut v| v.remove(0)).map_err(|e| e.to_string())
}

/// The `k` items nearest `q` among `libs` (each index with what to call its library), of kind `only` when given.
pub fn nearest<'a, L>(libs: &'a [(L, Loaded)], q: &[f32], k: usize, only: Option<&str>) -> Vec<(f32, &'a L, &'a Item)> {
    let mut scored: Vec<(f32, &L, &Item)> = vec![];
    for (lib, l) in libs {
        for (n, it) in l.items.iter().enumerate() {
            if only.is_some_and(|o| o != it.kind) { continue; }
            scored.push((l.vec(n).iter().zip(q).map(|(a, b)| a * b).sum(), lib, it));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.truncate(k);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chunks follow headings and blocks; a second pass with nothing changed reads and sends nothing.
    #[test]
    fn chunks_and_stamps() {
        let dir = std::env::temp_dir().join(format!("quiet-semantic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("A")).unwrap();
        std::fs::write(dir.join("A/Note.md"), "# Top\n\nFirst paragraph.\n\n## Sub\n\nSecond one.\n").unwrap();
        let mut store = Store::open_for_tools(dir.clone()).unwrap();
        let e = store.list().into_iter().find(|e| e.meta.folder.is_none()).unwrap();
        let (mut out, mut seen) = (vec![], Default::default());
        doc_items(&store, &dir, &e.id, &e.meta.rel, &e.title, "d:1", &mut out, &mut seen);
        let texts: Vec<&str> = out.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, ["Top\nFirst paragraph.", "Top › Sub\nSecond one."]);
        assert!(out.iter().all(|i| i.at.is_some() && !i.block.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
