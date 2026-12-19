//! Small things everyone needs: time, natural order, paths, the app's own folders and links, the
//! file system (`vfs`, whose backend the web build gives), and which agent is writing. Item by item.

pub mod app_dirs { pub use crate::app_dirs::{cache, data_local, library_key, local_data_dir}; }
pub mod app_url { pub use crate::app_url::{Connection, Target, background, host, in_background, server_base}; }
pub mod device { pub use crate::device::set_device_name; }
pub mod natural { pub use crate::natural::{cmp, set_language}; }
pub mod paths { pub use crate::paths::percent_decode; }
pub mod provenance { pub use crate::provenance::{Actor, ActorKind, set_actor}; }
pub mod time { pub use crate::time::{civil, local_to_unix, now, now_ms}; }
pub mod vfs {
    pub use crate::vfs::{PathExt, TestDir, create_dir_all, file_times, made_time, metadata, plain, read, read_bounded, read_dir, read_to_string, remove_dir_all, remove_file, rename, set_modified, unjournaled, write};
    /// The web build's backend: what it holds in memory and loads, and what was written.
    #[cfg(target_family = "wasm")]
    pub use crate::vfs::{backing_key, evict, journal, seed, seed_backed, set_head_loader, set_loader, take_journal};
}
