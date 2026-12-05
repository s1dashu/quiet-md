//! The change log (docs/design/agent-safety-net.md §1): one line per write,
//! appended under `.quiet/journal/<device>/<YYYY-MM>.jsonl`, saying who wrote
//! (`provenance::Actor`), in which batch, what (`Op`), to which document, and
//! the snapshot taken of what it replaced: the timeline reads it, a rollback
//! follows `before` back. Each device writes only its own files, as with
//! `.quiet/meta/<device>/`, so a synced folder never merges two writers' lines;
//! the log travels with the folder (a folder is self-contained). Older builds
//! do not read it: no FORMAT bump.

use crate::provenance::{Actor, ActorKind};
use crate::vfs::PathExt as _;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Lines older than this go when a month's file is left behind (days).
pub const KEEP_DAYS: u64 = 90;
/// Ceiling for one library's log; the oldest months go first.
pub const BUDGET: u64 = 20 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// A document's text written.
    Save,
    Create,
    Rename,
    Move,
    Trash,
    Untrash,
    /// Put back to a version (history's 恢复, `quiet restore`).
    Restore,
    /// A batch undone (`rollback.rs`): `undoes` names it.
    Rollback,
    /// A 数据库 file written.
    Table,
    /// 保护 changed (`Guard`).
    Protect,
    /// Two sides merged while the document was being edited.
    Merge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// When (milliseconds since the epoch).
    pub t: u64,
    pub batch: String,
    pub actor: Actor,
    pub op: Op,
    /// The document or folder's id; empty for a batch-wide line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Its path in the folder after the write (before it, for a trash).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// The path before a rename or move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The snapshot (`versions`) holding what this write replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// The file's revision after the write (`rev_of`, 12 hex digits of SHA-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Lines added and removed by a save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    /// For a rollback: the batch it undoes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<String>,
    /// Free text: a 保护 level, a merge's conflicts …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Entry {
    /// A line for `op` on `id` at `path` by whoever writes now (`provenance::current`).
    pub fn now(op: Op, id: &str, path: &str) -> Entry {
        let (actor, batch) = crate::provenance::current();
        Entry { t: crate::time::now_ms(), batch, actor, op, id: id.into(), path: path.into(), from: None, before: None, after: None, lines: None, undoes: None, note: None }
    }
    pub fn before(mut self, v: Option<String>) -> Self { self.before = v; self }
    pub fn after(mut self, rev: Option<String>) -> Self { self.after = rev; self }
    pub fn from(mut self, p: Option<String>) -> Self { self.from = p; self }
    pub fn lines(mut self, l: Option<(usize, usize)>) -> Self { self.lines = l; self }
    pub fn note(mut self, n: impl Into<String>) -> Self { self.note = Some(n.into()); self }
    pub fn undoes(mut self, b: impl Into<String>) -> Self { self.undoes = Some(b.into()); self }
}

/// 12 hex digits of SHA-1 of a file's bytes: the revision `--expect-rev` and the log speak of.
pub fn rev_of(bytes: &[u8]) -> String { sha1_smol::Sha1::from(bytes).digest().to_string()[..12].to_string() }

fn dir(quiet_dir: &Path) -> PathBuf { quiet_dir.join("journal") }

/// `YYYY-MM` of a moment in UTC.
fn month(ms: u64) -> String {
    let (y, m, _) = civil((ms / 86_400_000) as i64);
    format!("{y:04}-{m:02}")
}

/// Days since 1970-01-01 to (year, month, day), proleptic Gregorian.
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Append `e` to this device's file for its month. A failure to log never
/// fails the write it describes; the caller logs a warning.
pub fn append(quiet_dir: &Path, e: &Entry) -> Result<()> {
    let device = crate::store::device().id;
    let d = dir(quiet_dir).join(&device);
    crate::vfs::create_dir_all(&d)?;
    let mut line = serde_json::to_vec(e)?;
    line.push(b'\n');
    let mut f = crate::vfs::OpenOptions::new().create(true).append(true).open(d.join(format!("{}.jsonl", month(e.t))))?;
    f.write_all(&line)?;
    Ok(())
}

/// Append several lines at once (one batch's).
pub fn append_all(quiet_dir: &Path, es: &[Entry]) -> Result<()> {
    for e in es { append(quiet_dir, e)?; }
    Ok(())
}

/// What `read` keeps.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    /// Only lines at or after this moment (ms).
    pub since: Option<u64>,
    pub until: Option<u64>,
    pub kinds: Vec<ActorKind>,
    /// Only actors whose name contains this (any case).
    pub name: Option<String>,
    pub batch: Option<String>,
    /// Only lines about these ids.
    pub ids: Vec<String>,
    /// Only lines whose path starts with this folder (`工作/`).
    pub under: Option<String>,
}

impl Filter {
    fn keeps(&self, e: &Entry) -> bool {
        self.since.is_none_or(|s| e.t >= s) && self.until.is_none_or(|u| e.t <= u)
            && (self.kinds.is_empty() || self.kinds.contains(&e.actor.kind))
            && self.name.as_ref().is_none_or(|n| e.actor.label().to_lowercase().contains(&n.to_lowercase()))
            && self.batch.as_ref().is_none_or(|b| &e.batch == b || b.len() >= 4 && e.batch.starts_with(b.as_str()))
            && (self.ids.is_empty() || self.ids.contains(&e.id))
            && self.under.as_ref().is_none_or(|u| { let u = u.trim_end_matches('/'); u.is_empty() || e.path == u || e.path.starts_with(&format!("{u}/")) || e.from.as_ref().is_some_and(|f| f.starts_with(&format!("{u}/"))) })
    }
}

/// Every line of every device that `f` keeps, oldest first. A line that does
/// not parse (a newer build's, a torn tail) is skipped.
pub fn read(quiet_dir: &Path, f: &Filter) -> Vec<Entry> {
    let since_month = f.since.map(month);
    let mut out = vec![];
    let Ok(devices) = crate::vfs::read_dir(dir(quiet_dir)) else { return out };
    for d in devices.flatten() {
        let Ok(files) = crate::vfs::read_dir(d.path()) else { continue };
        for file in files.flatten() {
            let name = file.file_name().to_string_lossy().to_string();
            let Some(m) = name.strip_suffix(".jsonl") else { continue };
            if since_month.as_ref().is_some_and(|s| m < s.as_str()) { continue }
            let Ok(text) = crate::vfs::read_to_string(file.path()) else { continue };
            out.extend(text.lines().filter_map(|l| serde_json::from_str::<Entry>(l).ok()).filter(|e| f.keeps(e)));
        }
    }
    out.sort_by_key(|e| e.t);
    out
}

/// A batch as the timeline shows it: who, when it began and ended, its lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub id: String,
    pub actor: Actor,
    pub first: u64,
    pub last: u64,
    pub entries: Vec<Entry>,
}

impl Batch {
    /// The documents it touched, each once, in the order first touched.
    pub fn ids(&self) -> Vec<&str> {
        let mut seen = vec![];
        for e in &self.entries { if !e.id.is_empty() && !seen.contains(&e.id.as_str()) { seen.push(e.id.as_str()); } }
        seen
    }
    /// Already undone by a later rollback in `all`?
    pub fn undone_in(&self, all: &[Batch]) -> Option<String> {
        all.iter().find(|b| b.entries.iter().any(|e| e.op == Op::Rollback && e.undoes.as_deref() == Some(self.id.as_str()))).map(|b| b.id.clone())
    }
}

/// `read`'s lines grouped by batch, newest batch first.
pub fn batches(quiet_dir: &Path, f: &Filter) -> Vec<Batch> {
    let mut by: BTreeMap<String, Batch> = BTreeMap::new();
    for e in read(quiet_dir, f) {
        let b = by.entry(e.batch.clone()).or_insert_with(|| Batch { id: e.batch.clone(), actor: e.actor.clone(), first: e.t, last: e.t, entries: vec![] });
        b.first = b.first.min(e.t);
        b.last = b.last.max(e.t);
        b.entries.push(e);
    }
    let mut v: Vec<Batch> = by.into_values().collect();
    v.sort_by(|a, b| b.last.cmp(&a.last));
    v
}

/// The snapshots the log still needs (each line's `before` within `KEEP_DAYS`):
/// version trimming leaves them alone so a rollback can still find them.
pub fn needed(quiet_dir: &Path, id: &str) -> Vec<String> {
    let since = crate::time::now_ms().saturating_sub(KEEP_DAYS * 86_400_000);
    read(quiet_dir, &Filter { since: Some(since), ids: vec![id.to_string()], ..Default::default() }).into_iter().filter_map(|e| e.before).collect()
}

/// Drop months older than `KEEP_DAYS`, then the oldest until the log fits `BUDGET`.
pub fn trim(quiet_dir: &Path) {
    let cutoff = month(crate::time::now_ms().saturating_sub(KEEP_DAYS * 86_400_000));
    let mut files: Vec<(String, PathBuf, u64)> = vec![];
    let Ok(devices) = crate::vfs::read_dir(dir(quiet_dir)) else { return };
    for d in devices.flatten() {
        let Ok(fs) = crate::vfs::read_dir(d.path()) else { continue };
        for f in fs.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            let Some(m) = name.strip_suffix(".jsonl") else { continue };
            let size = f.path().fs_metadata().map(|m| m.len()).unwrap_or(0);
            files.push((m.to_string(), f.path(), size));
        }
    }
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.2).sum();
    for (m, p, size) in files {
        if m < cutoff || total > BUDGET { if crate::vfs::remove_file(&p).is_ok() { total -= size; } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quiet-journal-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn line(t: u64, batch: &str, kind: ActorKind, name: &str, op: Op, id: &str, path: &str) -> Entry {
        Entry { t, batch: batch.into(), actor: Actor::new(kind, name), op, id: id.into(), path: path.into(), from: None, before: Some(format!("{t:013}-00000000.md")), after: None, lines: Some((1, 0)), undoes: None, note: None }
    }

    #[test]
    fn lines_group_into_batches_newest_first_and_filters_keep_what_they_say() {
        let q = tmp("batches");
        let now = crate::time::now_ms();
        append_all(&q, &[
            line(now - 3000, "b1", ActorKind::Cli, "Claude Code", Op::Save, "a", "工作/周报.md"),
            line(now - 2900, "b1", ActorKind::Cli, "Claude Code", Op::Create, "b", "工作/新建.md"),
            line(now - 1000, "b2", ActorKind::External, "", Op::Save, "c", "日记/今天.md"),
        ]).unwrap();
        let all = batches(&q, &Filter::default());
        assert_eq!(all.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["b2", "b1"]);
        assert_eq!(all[1].ids(), ["a", "b"]);
        assert_eq!(batches(&q, &Filter { name: Some("claude".into()), ..Default::default() }).len(), 1);
        assert_eq!(batches(&q, &Filter { under: Some("日记".into()), ..Default::default() })[0].id, "b2");
        assert_eq!(batches(&q, &Filter { kinds: vec![ActorKind::External], ..Default::default() })[0].id, "b2");
        assert_eq!(read(&q, &Filter { ids: vec!["a".into()], ..Default::default() }).len(), 1);
        assert_eq!(needed(&q, "a").len(), 1);
    }

    #[test]
    fn a_rollback_marks_the_batch_it_undoes_and_torn_lines_are_skipped() {
        let q = tmp("rollback");
        let now = crate::time::now_ms();
        append(&q, &line(now - 100, "b1", ActorKind::Mcp, "Cursor", Op::Save, "a", "a.md")).unwrap();
        let mut r = line(now, "r1", ActorKind::App, "Mac", Op::Rollback, "", "");
        r.undoes = Some("b1".into());
        append(&q, &r).unwrap();
        let f = std::fs::read_dir(q.join("journal")).unwrap().next().unwrap().unwrap().path();
        let file = std::fs::read_dir(&f).unwrap().next().unwrap().unwrap().path();
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{\"t\":1,\"torn").unwrap();
        let all = batches(&q, &Filter::default());
        assert_eq!(all.len(), 2);
        let b1 = all.iter().find(|b| b.id == "b1").unwrap();
        assert_eq!(b1.undone_in(&all).as_deref(), Some("r1"));
    }

    #[test]
    fn months_are_named_in_utc_and_old_ones_are_trimmed() {
        assert_eq!(month(0), "1970-01");
        assert_eq!(month(1_796_515_200_000), "2026-12");
        let q = tmp("trim");
        let d = q.join("journal").join("dev");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("2001-01.jsonl"), "x\n").unwrap();
        append(&q, &line(crate::time::now_ms(), "b", ActorKind::App, "", Op::Save, "a", "a.md")).unwrap();
        trim(&q);
        assert!(!d.join("2001-01.jsonl").exists());
        assert_eq!(read(&q, &Filter::default()).len(), 1);
    }
}
