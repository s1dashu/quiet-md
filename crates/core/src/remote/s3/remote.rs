//! A bucket as sync's remote (docs/design/s3-sync.md): the object store read
//! and moved forward a commit at a time, behind the same [`SyncRemote`] the
//! other backends implement, so [`engine::sync`](super::super::engine::sync)
//! merges and pushes exactly as it does with GitHub or the cloud.

use super::super::cloud::object::{self, Item, Kind};
use super::super::{Change, Entry, Error, Result, Sent, Sha, Status, SyncRemote};
use super::store::{Head, Store};
use std::sync::Mutex;

pub struct S3Remote {
    store: Store,
    /// This device, as its head pointer and its commits name it (FORMAT 6's id).
    device: String,
    device_name: String,
    /// The commit the last push made, for a push whose answer was lost.
    tried: Mutex<Option<Sha>>,
}

impl S3Remote {
    pub fn new(store: Store, device: impl Into<String>, device_name: impl Into<String>) -> S3Remote {
        S3Remote { store, device: device.into(), device_name: device_name.into(), tried: Mutex::new(None) }
    }

    pub fn store(&self) -> &Store { &self.store }

    fn commit_of(&self, sha: &str) -> Result<object::Commit> { self.store.commit(sha) }

    /// The root tree of a commit (None: nothing pushed yet).
    fn tree_of(&self, commit: Option<&str>) -> Result<Option<Sha>> {
        match commit { Some(c) => Ok(Some(self.commit_of(c)?.tree)), None => Ok(None) }
    }

    /// A tree's items, from the store.
    fn fetch(&self, sha: &str) -> Result<Vec<Item>> { self.store.tree(sha) }

    fn blob_of(&self, sha: &str, part: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
        if let Some(body) = self.store.get_object(Kind::Blob, sha)? { return part(&body) }
        // Past the chunk threshold it is pieces and a list, not one blob.
        if self.store.get_parts(sha, part)? { return Ok(()) }
        Err(Error::NotFound(format!("blob {sha}")))
    }

    fn commit_with(&self, branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str, sent: Option<&dyn Fn(Sent)>) -> Result<Sha> {
        *self.tried.lock().unwrap_or_else(|e| e.into_inner()) = None;
        // The branch moved since this round read it: pull again (the engine does).
        let current = self.store.head(branch)?;
        if current.as_ref().map(|h| h.commit.as_str()) != parent { return Err(Error::Rejected) }
        self.store.write_marker()?;
        let fetch = |sha: &str| -> Result<Vec<Item>> { self.fetch(sha) };
        let parent_tree = self.tree_of(parent)?;
        let mut node = object::Node::open(parent_tree.as_deref(), &fetch)?;
        let total_files = changes.iter().filter(|(_, b)| b.is_some()).count() as u64;
        let total_bytes: u64 = changes.iter().filter_map(|(_, b)| b.as_ref()).map(|b| b.len() as u64).sum();
        let (mut files, mut bytes) = (0u64, 0u64);
        for (path, body) in changes {
            match body {
                None => node.set(path, None, &fetch)?,
                Some(body) => {
                    let name = path.rsplit('/').next().unwrap_or(path);
                    let (item, objects) = object::file_objects(name, body);
                    for (sha, kind, data) in objects { self.store.put_object(kind, &sha, &data)? }
                    if let Some(list) = &item.chunks { self.store.put_chunked(&item.sha, list)? }
                    node.set(path, Some(item), &fetch)?;
                    files += 1;
                    bytes += body.len() as u64;
                    if let Some(f) = sent { f(Sent { files: (files, total_files), bytes: (bytes, total_bytes) }) }
                }
            }
        }
        // The trees the new root needs, bottom-up.
        let mut trees = vec![];
        let tree = node.write(&mut trees);
        for (sha, bytes) in trees { self.store.put_object(Kind::Tree, &sha, &bytes)? }
        let depth = match parent { Some(p) => self.store.depth(p)? + 1, None => 1 };
        let commit = object::Commit {
            v: object::OBJECT_VERSION,
            tree,
            parent: parent.map(String::from),
            device: self.device.clone(),
            device_name: self.device_name.clone(),
            time: crate::time::now_ms(),
            message: message.to_string(),
            enc: "none".into(),
            format: crate::store::FORMAT,
            app: format!("{}/{}", env!("CARGO_PKG_VERSION"), std::env::consts::OS),
        };
        let body = commit.encode();
        let sha = object::object_sha(Kind::Commit, &body);
        *self.tried.lock().unwrap_or_else(|e| e.into_inner()) = Some(sha.clone());
        self.store.put_object(Kind::Commit, &sha, &body)?;
        self.store.set_depth(&sha, depth)?;
        self.store.set_head(branch, &Head {
            commit: sha.clone(),
            parent: parent.map(String::from),
            depth,
            time: commit.time,
            device: self.device.clone(),
            device_name: self.device_name.clone(),
        })?;
        Ok(sha)
    }
}

impl SyncRemote for S3Remote {
    fn head(&self, branch: &str) -> Result<Option<Sha>> {
        Ok(self.store.head(branch)?.map(|h| h.commit))
    }

    fn changed(&self, from: &str, to: &str) -> Result<Vec<Change>> {
        let (a, b) = (self.tree_of(Some(from))?, self.tree_of(Some(to))?);
        let mut found = vec![];
        object::diff(a.as_deref(), b.as_deref(), "", &|sha| self.fetch(sha), &mut found)?;
        Ok(found.into_iter().map(|(path, before, after)| {
            let status = match (&before, &after) {
                (None, Some(_)) => Status::Added,
                (Some(_), None) => Status::Removed,
                _ => Status::Modified,
            };
            Change { path, status, sha: after.map(|i| i.sha), previous: None }
        }).collect())
    }

    fn tree(&self, commit: &str) -> Result<Vec<Entry>> {
        let root = self.tree_of(Some(commit))?;
        let mut found = vec![];
        if let Some(root) = &root { object::walk(root, "", &|sha| self.fetch(sha), &mut found)? }
        Ok(found.into_iter().map(|(path, item)| Entry { path, sha: item.sha, size: item.size.unwrap_or(0) }).collect())
    }

    fn blob(&self, sha: &str) -> Result<Vec<u8>> {
        let mut out = vec![];
        self.blob_of(sha, &mut |piece| { out.extend_from_slice(piece); Ok(()) })?;
        Ok(out)
    }

    fn blob_parts(&self, sha: &str, part: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> { self.blob_of(sha, part) }

    fn snapshot(&self, commit: &str) -> Result<Vec<(String, Vec<u8>)>> {
        self.tree(commit)?.into_iter().map(|e| Ok((e.path, self.blob(&e.sha)?))).collect()
    }

    fn commit(&self, branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str) -> Result<Sha> {
        self.commit_with(branch, parent, changes, message, None)
    }

    fn commit_sent(&self, branch: &str, parent: Option<&str>, changes: &[(String, Option<Vec<u8>>)], message: &str, sent: &dyn Fn(Sent)) -> Result<Sha> {
        self.commit_with(branch, parent, changes, message, Some(sent))
    }

    fn tried(&self) -> Option<Sha> { self.tried.lock().unwrap_or_else(|e| e.into_inner()).clone() }

    fn messages(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let mut out = vec![];
        let mut at = Some(to.to_string());
        while let Some(c) = at {
            if c == from { break }
            let commit = self.commit_of(&c)?;
            out.push(commit.message.clone());
            at = commit.parent;
            if out.len() > 10_000 { break }
        }
        Ok(out)
    }

    fn descends(&self, head: &str, commit: &str, since: Option<&str>) -> Result<bool> {
        let mut at = Some(head.to_string());
        let mut steps = 0usize;
        while let Some(c) = at {
            if c == commit { return Ok(true) }
            if Some(c.as_str()) == since { return Ok(false) }
            at = self.commit_of(&c).ok().and_then(|x| x.parent);
            steps += 1;
            if steps > 100_000 { break }
        }
        Ok(false)
    }
}
