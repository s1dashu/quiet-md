//! A 数据表 file's calls answered where SQLite is (integrations/codex/PANEL.md, "数据表"): the
//! panel's `sqlite_remote` asks a server for these, and the new web client's page asks its library
//! Worker (webapp/packages/table, `Backend.table`), which answers them here with SQLite in wasm.
//! A base travels as `table::wire` JSON. Reads: `load`, `stamp` (decimal, `-` when absent), `is`
//! (`1` / `0`), `text`, `notes` (the 笔记 cells' paths, JSON). Changes: `save` (`base`: the stamp
//! the client read, `*` row by row whatever is there; a stale one is 409 with the stamp now, nothing
//! written), `create` (never over a file), `rewrite` (JSON `{ old: new }`), `replace` (`from`, `to`).
//! A change answers its count; the stamp after it is the reply's `stamp`.

use super::{sqlite, wire};
use std::path::Path;

/// What a call answered: the body, and after a change its count and the file's stamp.
#[derive(Debug, Default, PartialEq)]
pub struct Reply { pub body: Vec<u8>, pub count: Option<usize>, pub stamp: Option<String> }

/// `sqlite::stamp` as the protocol writes it.
pub fn stamp_text(path: &Path) -> String { sqlite::stamp(path).map_or_else(|| "-".to_string(), |s| s.to_string()) }

fn is_file(path: &Path) -> bool { crate::vfs::metadata(path).is_ok_and(|m| m.is_file()) }

/// Answer `op` on the file `path` (`q`: the query's pairs; `body`: what was sent): the status and
/// what to say on failure (404 no file, 400 a bad request, 409 a stale stamp, 500 the rest).
pub fn call(op: &str, path: &Path, q: &[(&str, &str)], body: &[u8]) -> Result<Reply, (u16, String)> {
    let arg = |k: &str| q.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let failed = |e: anyhow::Error| (500u16, format!("{e:#}"));
    let need = || if is_file(path) { Ok(()) } else { Err((404u16, format!("{}: no such file", path.display()))) };
    let body_of = |b: Vec<u8>| Ok(Reply { body: b, ..Default::default() });
    let done = |n: usize| Ok(Reply { body: vec![], count: Some(n), stamp: Some(stamp_text(path)) });
    match op {
        "load" => { need()?; let (base, dirty) = sqlite::load_marked(path).map_err(failed)?; body_of(wire::encode(&base, &dirty)) }
        "stamp" => { need()?; body_of(stamp_text(path).into_bytes()) }
        "is" => body_of(if sqlite::is_table_file(path) { b"1".to_vec() } else { b"0".to_vec() }),
        "text" => { need()?; body_of(sqlite::all_text(path).map_err(failed)?.into_bytes()) }
        "notes" => {
            need()?;
            let seen = std::cell::RefCell::new(std::collections::BTreeSet::new());
            sqlite::rewrite_notes(path, |h| { seen.borrow_mut().insert(h.to_string()); None }).map_err(failed)?;
            body_of(serde_json::to_vec(&seen.into_inner()).unwrap_or_default())
        }
        "save" => {
            let (base, dirty) = wire::decode(body).map_err(|e| (400, format!("{e:#}")))?;
            need()?;
            let seen = arg("base").unwrap_or("*");
            if seen != "*" && seen != stamp_text(path) { return Err((409, stamp_text(path))) }
            sqlite::save(path, &base, &dirty).map_err(failed)?;
            done(0)
        }
        "create" => {
            let (base, _) = wire::decode(body).map_err(|e| (400, format!("{e:#}")))?;
            sqlite::create(path, &base).map_err(failed)?;
            done(0)
        }
        "rewrite" => {
            let map: std::collections::HashMap<String, String> = serde_json::from_slice(body).map_err(|e| (400, format!("map: {e}")))?;
            need()?;
            let n = sqlite::rewrite_notes(path, |h| map.get(h).cloned()).map_err(failed)?;
            done(n)
        }
        "replace" => {
            let from = arg("from").ok_or((400, "from: missing".to_string()))?;
            need()?;
            let n = sqlite::replace_text(path, from, arg("to").unwrap_or("")).map_err(failed)?;
            done(n)
        }
        _ => Err((404, format!("{op}: no such call"))),
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use crate::table::{Doc, field, sample};

    #[test]
    fn the_calls() {
        let dir = crate::vfs::TestDir::new("serve");
        let path = dir.join("书.sqlite");
        let doc = Doc::new(sample::demo(field::now()));
        assert_eq!(call("load", &path, &[], &[]).unwrap_err().0, 404);
        assert_eq!(call("is", &path, &[], &[]).unwrap().body, b"0");
        let made = call("create", &path, &[], &wire::encode(&doc.base, &Default::default())).unwrap();
        assert_eq!(made.stamp.as_deref(), Some(stamp_text(&path).as_str()));
        assert_eq!(call("is", &path, &[], &[]).unwrap().body, b"1");
        assert!(call("create", &path, &[], &wire::encode(&doc.base, &Default::default())).is_err());
        let (back, _) = wire::decode(&call("load", &path, &[], &[]).unwrap().body).unwrap();
        assert_eq!(back.tables.len(), doc.base.tables.len());
        // a cell changed over the stamp read; then over a stale one: 409 and nothing written
        let seen = String::from_utf8(call("stamp", &path, &[], &[]).unwrap().body).unwrap();
        let mut d = Doc::new(back);
        let (t, r, f) = (d.base.tables[0].id, d.base.tables[0].records[0].id, d.base.tables[0].fields[0].id);
        d.set_cells(t, vec![(r, f, crate::table::Value::Text("改过".into()))]);
        let saved = call("save", &path, &[("base", &seen)], &wire::encode(&d.base, &d.dirty)).unwrap();
        assert_ne!(saved.stamp.as_deref(), Some(seen.as_str()));
        assert_eq!(call("save", &path, &[("base", &seen)], &wire::encode(&d.base, &d.dirty)).unwrap_err().0, 409);
        assert!(String::from_utf8(call("text", &path, &[], &[]).unwrap().body).unwrap().contains("改过"));
        assert_eq!(call("replace", &path, &[("from", "改过"), ("to", "又改")], &[]).unwrap().count, Some(1));
        assert_eq!(call("nope", &path, &[], &[]).unwrap_err().0, 404);
    }
}
