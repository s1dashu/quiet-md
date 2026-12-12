//! Third-party S3-compatible storage as a sync remote (docs/design/s3-sync.md).
//!
//! A bucket is a content-addressed object store plus one head pointer per
//! device; [`S3Remote`] is that behind [`SyncRemote`](super::SyncRemote), so
//! the engine's pull → three-way merge → push runs here exactly as with the
//! other backends. Every device writes only its own pointer, so no write is
//! lost when two push at once: the branch's head is the deepest claim, and a
//! push whose parent is no longer the head is refused ([`Error::Rejected`])
//! for the engine to pull and retry.
//!
//! The HTTP side is [`client`] (signed with [`sig`]), the layout [`store`],
//! and [`fake`] a bucket in memory for tests and for building the interface
//! before a server exists.

pub mod client;
pub mod config;
pub mod fake;
pub mod local;
pub mod remote;
pub mod sig;
pub mod store;

#[cfg(test)]
mod tests;

pub use client::{Client, Condition, Meta, Page};
pub use config::{Addressing, Connection, Endpoint, Limits};
pub use fake::FakeBucket;
pub use local::{Config, Home, Link};
pub use remote::S3Remote;
pub use sig::Credentials;
pub use store::{Head, Store, LAYOUT};
