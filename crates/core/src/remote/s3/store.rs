//! Where a library lives in a bucket (docs/design/s3-sync.md §2): objects by
//! their git-style id, and one head per device, from which the branch's head
//! is chosen by depth. The object format is the cloud's
//! ([`object`](crate::remote::cloud::object)), so a library reads the same
//! whichever backend copied it.

use super::super::cloud::object::{self, Item, Kind};
use super::super::{Error, Result, Sha};
use super::client::{Client, Meta};
use serde::{Deserialize, Serialize};

/// The layout's version, in `v1/`: a later one moves to `v2/` beside it.
pub const LAYOUT: u32 = 1;

/// This device's claim on a branch: the commit it last pushed here and how far
/// along it is. Every device writes only its own, so no write is lost; the
/// branch's head is the deepest ([`Store::head`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub commit: Sha,
    #[serde(default)]
    pub parent: Option<Sha>,
    /// How many commits lead to this one; the branch's head is the deepest.
    #[serde(default)]
    pub depth: u64,
    /// Milliseconds since 1970 by the device's clock: for showing, never for ordering.
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub device_name: String,
}

pub struct Store {
    client: Client,
    prefix: String,
}

impl Store {
    pub fn new(client: Client, prefix: &str) -> Store { Store { client, prefix: prefix.trim_matches('/').to_string() } }

    pub fn client(&self) -> &Client { &self.client }

    /// `<prefix>/v1/<what>`.
    fn at(&self, what: &str) -> String {
        if self.prefix.is_empty() { format!("v{LAYOUT}/{what}") } else { format!("{}/v{LAYOUT}/{what}", self.prefix) }
    }

    fn sharded(&self, what: &str, sha: &str) -> Result<String> {
        if !object::is_sha(sha) { return Err(Error::Other(format!("{sha}: not an object id"))) }
        Ok(format!("{}/{}/{}", self.at(what), &sha[..2], sha))
    }

    pub fn object_key(&self, kind: Kind, sha: &str) -> Result<String> { self.sharded(&format!("objects/{}", kind.name()), sha) }

    /// A file past the chunk threshold: the list that names its pieces, under
    /// the whole file's id (the tree item keeps that id; sync compares it).
    fn chunked_key(&self, sha: &str) -> Result<String> { self.sharded("objects/chunked", sha) }

    pub fn get_object(&self, kind: Kind, sha: &str) -> Result<Option<Vec<u8>>> { self.client.get(&self.object_key(kind, sha)?) }

    pub fn put_object(&self, kind: Kind, sha: &str, bytes: &[u8]) -> Result<()> {
        self.client.put(&self.object_key(kind, sha)?, bytes)?;
        Ok(())
    }

    pub fn put_chunked(&self, sha: &str, list: &str) -> Result<()> {
        self.client.put(&self.chunked_key(sha)?, list.as_bytes())?;
        Ok(())
    }

    /// The chunk list a chunked file's blob id stands for.
    pub fn chunked(&self, sha: &str) -> Result<Option<String>> {
        match self.client.get(&self.chunked_key(sha)?)? { Some(b) => Ok(Some(String::from_utf8_lossy(&b).to_string())), None => Ok(None) }
    }

    /// The bytes of a file past the chunk threshold, a piece at a time.
    pub fn get_parts(&self, sha: &str, part: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<bool> {
        let chunked = self.chunked(sha)?;
        if let Some(list) = chunked {
            let bytes = self.get_object(Kind::Chunks, &list)?.ok_or_else(|| Error::NotFound(format!("chunk list {list}")))?;
            for c in object::Chunks::decode(&bytes)?.chunks {
                let piece = self.get_object(Kind::Blob, &c)?.ok_or_else(|| Error::NotFound(format!("chunk {c}")))?;
                part(&piece)?;
            }
            return Ok(true)
        }
        Ok(false)
    }

    /// This device's own commits, oldest kept: the depths are small objects of
    /// their own so a commit's id stays the format's.
    pub fn depth(&self, commit: &str) -> Result<u64> {
        self.client.get(&self.sharded("objects/depth", commit)?)?.map_or(Ok(0), |b| Ok(String::from_utf8_lossy(&b).trim().parse().unwrap_or(0)))
    }

    pub fn set_depth(&self, commit: &str, depth: u64) -> Result<()> {
        self.client.put(&self.sharded("objects/depth", commit)?, depth.to_string().as_bytes())?;
        Ok(())
    }

    /// A commit's object.
    pub fn commit(&self, sha: &str) -> Result<object::Commit> {
        let bytes = self.get_object(Kind::Commit, sha)?.ok_or_else(|| Error::NotFound(format!("commit {sha}")))?;
        object::Commit::decode(&bytes)
    }

    /// A tree's items.
    pub fn tree(&self, sha: &str) -> Result<Vec<Item>> {
        let bytes = self.get_object(Kind::Tree, sha)?.ok_or_else(|| Error::NotFound(format!("tree {sha}")))?;
        object::decode_tree(&bytes)
    }

    /// Every device's claim on `branch`, each read.
    pub fn heads(&self, branch: &str) -> Result<Vec<Head>> {
        let prefix = format!("{}/", self.branch_dir(branch));
        let mut out = vec![];
        let mut token = None;
        loop {
            let page = self.client.list(&prefix, token.as_deref())?;
            for (key, _, _) in &page.keys {
                if key == &prefix { continue }
                if let Some(bytes) = self.client.get(key)? {
                    match serde_json::from_slice::<Head>(&bytes) {
                        Ok(h) if !h.commit.is_empty() => out.push(h),
                        // A pointer from a build that wrote something else: ignored, as
                        // another device's (the head is the deepest of the rest).
                        _ => {}
                    }
                }
            }
            match page.next { Some(t) => token = Some(t), None => break }
        }
        Ok(out)
    }

    /// The branch's head: the deepest claim, the smallest commit among equals
    /// (so every device picks the same one). None before anything was pushed.
    pub fn head(&self, branch: &str) -> Result<Option<Head>> {
        Ok(self.heads(branch)?.into_iter().max_by(|a, b| a.depth.cmp(&b.depth).then_with(|| b.commit.cmp(&a.commit))))
    }

    /// This device's claim, replacing its own.
    pub fn set_head(&self, branch: &str, head: &Head) -> Result<()> {
        let key = format!("{}/{}.json", self.branch_dir(branch), safe(&head.device)?);
        let bytes = serde_json::to_vec_pretty(head).map_err(|e| Error::Other(e.to_string()))?;
        self.client.put(&key, &bytes)?;
        Ok(())
    }

    fn branch_dir(&self, branch: &str) -> String { format!("{}/{}", self.at("heads"), safe(branch).unwrap_or_else(|_| "branch".into())) }

    /// Whether the library's marker is there (a bucket used by another app, or
    /// by Quiet with another layout, is refused before anything is written).
    pub fn marker(&self) -> Result<Option<Vec<u8>>> { self.client.get(&self.at("format.json")) }

    pub fn write_marker(&self) -> Result<()> {
        if self.marker()?.is_some() { return Ok(()) }
        let body = format!("{{\"v\":{LAYOUT}}}");
        self.client.put(&self.at("format.json"), body.as_bytes())?;
        Ok(())
    }

    /// An object's size only, without reading it.
    pub fn meta(&self, kind: Kind, sha: &str) -> Result<Option<Meta>> { self.client.head(&self.object_key(kind, sha)?) }

    /// Every object under the library, by key (for cleaning up).
    pub fn keys(&self) -> Result<Vec<String>> {
        let mut out = vec![];
        let mut token = None;
        loop {
            let page = self.client.list(&format!("{}/", self.at("")), token.as_deref())?;
            out.extend(page.keys.into_iter().map(|(k, _, _)| k));
            match page.next { Some(t) => token = Some(t), None => break }
        }
        Ok(out)
    }
}

/// A branch or device name as a path part (the folder key, a UUID, is one).
fn safe(s: &str) -> Result<String> {
    let ok = !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if ok { Ok(s.to_string()) } else { Err(Error::Other(format!("{s}: not a name that can be used in the bucket"))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_paths() {
        assert!(safe("9f1c2c6e-1a2b-3c4d-5e6f-708192a3b4c5").is_ok());
        assert!(safe("a/b").is_err());
        assert!(safe("a b").is_err());
        assert!(safe("").is_err());
    }

    #[test]
    fn the_head_is_the_deepest() {
        let a = Head { commit: "aa".repeat(20), depth: 3, ..Default::default() };
        let b = Head { commit: "bb".repeat(20), depth: 2, ..Default::default() };
        let c = Head { commit: "cc".repeat(20), depth: 3, ..Default::default() };
        let pick = |v: Vec<Head>| v.into_iter().max_by(|a, b| a.depth.cmp(&b.depth).then_with(|| b.commit.cmp(&a.commit))).unwrap().commit;
        assert_eq!(pick(vec![b.clone(), a.clone()]), a.commit);
        // Equally deep: the smallest id, whichever order they come in.
        assert_eq!(pick(vec![a.clone(), c.clone()]), a.commit);
        assert_eq!(pick(vec![c, a.clone()]), a.commit);
    }
}
