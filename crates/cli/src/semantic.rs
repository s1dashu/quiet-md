//! 语义搜索实验 (branch exp/gemini-embedding): `quiet index --semantic` brings each top-level
//! folder's index up to date and `quiet search --semantic "…"` ranks blocks, pictures and files by
//! cosine, as the app's 搜索 does (`fdl_core::semantic`); kept for evaluating in bulk.

use std::{path::Path, sync::{Mutex, atomic::AtomicBool}, time::Instant};

use fdl_core::semantic::{self as sem, Query};
use serde_json::{Value, json};

use crate::{blocks, fail::{R, fail}, session::Session};

fn key() -> R<String> { sem::key().ok_or_else(|| fail("no_key", "no Gemini API key").hint("set GEMINI_API_KEY, or keep it in the keychain as quiet-gemini-api-key")) }

impl Session {
    fn open_tops(&self) -> Vec<String> { self.tops.folders.iter().filter(|r| r.store.is_some()).map(|r| r.key.clone()).collect() }

    pub(crate) fn semantic_index(&mut self, a: &Value) -> R<Value> {
        // --dry-run: what would be sent, nothing sent.
        let key = if a.get("dry_run").and_then(Value::as_bool) == Some(true) { String::new() } else { key()? };
        let start = Instant::now();
        let mut all = sem::Report::default();
        let mut dirs = vec![];
        for top in self.open_tops() {
            let root = self.top_dir(&top);
            let r = sem::index_library(&root, &key, &sem::Progress::default(), &AtomicBool::new(false)).map_err(|e| fail("api", e))?;
            dirs.push(sem::dir_for(&self.lib(&top)?.library_id()).to_string_lossy().into_owned());
            all.text_chunks += r.text_chunks; all.media += r.media; all.embedded += r.embedded; all.reused += r.reused; all.skipped.extend(r.skipped);
            all.calls += r.calls; all.retries += r.retries; all.tokens_text += r.tokens_text; all.tokens_media += r.tokens_media; all.cost_usd += r.cost_usd;
        }
        Ok(json!({ "model": sem::MODEL, "dim": sem::DIM, "text_chunks": all.text_chunks, "images": all.media, "embedded": all.embedded, "reused": all.reused,
            "skipped_images": all.skipped, "calls": all.calls, "retries": all.retries, "tokens": { "text": all.tokens_text, "image": all.tokens_media },
            "cost_usd": (all.cost_usd * 1e6).round() / 1e6, "seconds": (start.elapsed().as_secs_f64() * 100.).round() / 100., "stored_in": dirs }))
    }

    pub(crate) fn semantic_search(&mut self, a: &Value) -> R<Value> {
        let key = key()?;
        let usage = Mutex::new(sem::Usage::default());
        let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        let only = a.get("kind").and_then(Value::as_str);
        let t0 = Instant::now();
        let q = a.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let qv = match a.get("like").and_then(Value::as_str) {
            Some(f) => sem::embed_query(&key, Query::File(Path::new(f)), &usage),
            None if q.is_empty() => return Err(fail("bad_args", "empty query")),
            None => sem::embed_query(&key, Query::Words(&q), &usage),
        }.map_err(|e| fail("api", e))?;
        let embed_ms = t0.elapsed().as_millis();
        let t1 = Instant::now();
        let mut libs = vec![];
        for top in self.open_tops() {
            if let Some(l) = sem::load(&sem::dir_for(&self.lib(&top)?.library_id())) { libs.push((top, l)); }
        }
        let total: usize = libs.iter().map(|(_, l)| l.items.len()).sum();
        if total == 0 { return Err(fail("no_index", "nothing indexed yet").hint("run `quiet index --semantic` first")); }
        let hits: Vec<Value> = sem::nearest(&libs, &qv, limit, only).into_iter().map(|(s, top, it)| {
            let mut h = json!({ "score": (s * 1000.).round() / 1000., "kind": it.kind, "path": self.full_path(top, &it.rel), "title": it.title, "text": blocks::clip(&it.text, 160) });
            if let Some(r) = &it.at { h["ref"] = json!(r); }
            if let Some(f) = &it.file { h["file"] = json!(f); }
            h
        }).collect();
        let rank_ms = t1.elapsed().as_secs_f64() * 1000.;
        Ok(json!({ "model": sem::MODEL, "searched": total, "embed_ms": embed_ms, "rank_ms": (rank_ms * 100.).round() / 100., "cost_usd": usage.into_inner().unwrap_or_else(|e| e.into_inner()).usd(), "results": hits }))
    }
}
