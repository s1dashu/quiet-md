//! What the sync runtime tells the interface (cloud-sync.md §7): one
//! [`CloudStatus`], replaced whole whenever something changes. The runtime
//! (desktop `src/cloud/runtime.rs`, the CLI) writes it; Settings › Sync, the
//! sidebar's icons and `quiet sync status --json` only read it. Plain data,
//! so the interface can be built against made-up states.

use super::api::{Library, Session, SignInMethod, Usage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudStatus {
    pub account: AccountState,
    /// The account's space; None until known (or signed out).
    pub usage: Option<Usage>,
    /// This device's top-level folders, synced or not, in the sidebar's order.
    pub folders: Vec<FolderSync>,
    /// Libraries in the cloud with no folder on this device (offered for download).
    pub elsewhere: Vec<Library>,
    /// Folders here not syncing yet that are one of the account's cloud folders (folder key → library,
    /// [`super::local::pair`]): shown once, as the folder here, and left out of `elsewhere`.
    #[serde(default)]
    pub paired: std::collections::BTreeMap<String, String>,
    /// Each folder's conflict records still to decide, on their files as they are now (folder key →
    /// [`super::conflict::pending`]): 设置 › 同步 › 待确认的改动 lists them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub pending: std::collections::BTreeMap<String, Vec<super::conflict::Pending>>,
    /// Where the account is signed in (signed in, desktop only; the web client links to the account page).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Session>,
    /// Why the last sign-in didn't go through (signed out); [`super::api::CLOSED_BETA`] for an account not on the beta's list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_error: Option<String>,
    /// Libraries removed from the cloud in the last 30 days, restorable.
    #[serde(default)]
    pub deleted: Vec<super::api::DeletedLibrary>,
    /// The account's latest export, if any.
    #[serde(default)]
    pub export: Option<super::api::Export>,
    /// The ways to sign in to the account (signed in), Google first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sign_ins: Vec<SignInMethod>,
    /// A way to sign in being added (`google`, `apple`): its page or sheet is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adding: Option<String>,
    /// A server of the person's own this device syncs with (cloud-self-host.md); None: Quiet's service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<OwnServer>,
    /// Setting one up or adding a device to it, while it happens (desktop).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<Setup>,
    /// Servers of one's own this device was connected to and isn't now ([`super::local::known_servers`]),
    /// offered back by name with 重新连接.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<String>,
    /// 管理空间, once asked for (desktop).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceView>,
    /// The recovery code being entered for a folder still end-to-end encrypted (cloud-e2ee-removal.md).
    #[serde(default, skip_serializing_if = "E2ee::is_off")]
    pub e2ee: E2ee,
    /// 设置 › 同步's 云同步 switch is off (12-14, [`super::local::switched_off`]; signed out and not signing
    /// in or setting a server up): the page is the switch alone, no folder syncs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync_off: bool,
}

/// What is left of end-to-end encryption (cloud-e2ee-removal.md): a folder still encrypted that no device
/// here holds the keys for asks for the recovery code in its 需要处理 row, and the dialog that takes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2ee {
    /// 输入恢复码 under way: its dialog waits with a spinner.
    #[serde(default)]
    pub recovering: bool,
    /// Why the last code didn't open the keys (mistyped, another account's), for its dialog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recover_error: Option<String>,
}

impl E2ee {
    pub fn is_off(&self) -> bool { !self.recovering && self.recover_error.is_none() }
}

/// Where the account's space goes: None while it is being asked; `busy`, the folder whose
/// history is being cleared or that is being deleted for good.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceView {
    #[serde(default)]
    pub space: Option<super::api::Space>,
    #[serde(default)]
    pub busy: Option<String>,
    /// The folder whose list is open, and what it shows (docs/design/cloud-space.md).
    #[serde(default)]
    pub open: Option<SpaceOpen>,
    /// What this device found unused in each of its folders (检查未使用资源): library id → the folder's key and the
    /// files (named as in its asset folder) with their sizes. Not on the web.
    #[serde(default)]
    pub unused: std::collections::BTreeMap<String, (String, Vec<(String, u64)>)>,
}

/// One folder's list in 云端空间: which, of what kind and in what order; the rows asked so far and how many
/// there are; whether every row is wanted (查看全部) or the first few; and, for a folder on this device, which
/// documents use each listed file (path → their paths) and where the folder is (pictures show from there).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceOpen {
    pub library: String,
    #[serde(default)]
    pub list: super::api::SpaceList,
    #[serde(default)]
    pub kind: Option<super::api::SpaceType>,
    #[serde(default)]
    pub sort: super::api::SpaceSort,
    #[serde(default)]
    pub items: Vec<super::api::SpaceFile>,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub loading: bool,
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub users: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub root: Option<String>,
    /// The listed files this device has (their paths).
    #[serde(default)]
    pub here: std::collections::BTreeSet<String>,
    /// The service has no lists yet ([`super::api::unsupported`]): the folder says so instead.
    #[serde(default)]
    pub unsupported: bool,
}

/// The person's own server: its address and what it says of itself (once reached).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnServer {
    pub base: String,
    #[serde(default)]
    pub info: Option<super::api::ServerInfo>,
    /// This device kept the Cloudflare token the server was deployed with (desktop): 找回 needs no new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cloudflare: bool,
    /// Bringing the server to this version of Quiet is under way (desktop).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub upgrading: bool,
}

/// A step of connecting to or setting up a server of one's own that the Sync page shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Setup {
    /// A server of one's own picked on the Sync page, none connected yet: connect to one or deploy one.
    Choose,
    /// A connection link that came from outside (a QR code scanned, a `quietmd://` link): connect to
    /// its server? Asked, never done on its own.
    Offer { link: String },
    /// Cloudflare's token page is open: waiting for the token copied there (the app takes it from the
    /// clipboard when it comes back to the front, or it is pasted). `china`: this computer seems to be in
    /// mainland China, where workers.dev can't be reached, so a domain of one's own is asked for.
    Token { china: bool, #[serde(default, skip_serializing_if = "Option::is_none")] recover: Option<String> },
    /// A server's address pasted alone, no key with it ([`super::local::address_only`]): what is
    /// missing and where to get it — 添加设备 on a device that's connected, else a new key made with the
    /// Cloudflare account it runs on (at once when this device kept that account's token: `cloudflare`).
    Address { base: String, #[serde(default)] cloudflare: bool },
    /// Deploying to Cloudflare: the step under way ([`super::deploy::Step`] as its index), of `of`.
    Deploying { step: usize, of: usize },
    /// Connecting with a link (pairing).
    Connecting,
    /// What didn't work, in the person's words.
    Failed { message: String },
    /// Just deployed (or a key made again with Cloudflare): the server's link, to keep — another device
    /// connects with it — copied or saved to a file; this device is connected already.
    Keep { link: String, app_link: String },
    /// A link to add a device with (a one-time code, or the new key after 更换密钥), and until when it works.
    Link { link: String, app_link: String, expires: Option<u64>, key: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AccountState {
    #[default]
    SignedOut,
    /// The browser is open on Google's page; Cancel goes back to SignedOut.
    SigningIn,
    SignedIn { email: String, name: String, picture: Option<String> },
    /// The sign-in was revoked or ran out: folders keep working here and catch up after signing in again.
    Expired { email: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSync {
    /// The top-level folder's key (`store`), and its name as shown.
    pub key: String,
    pub name: String,
    /// The library it syncs with; None when sync is off for it.
    pub library: Option<String>,
    pub state: SyncState,
    /// Conflict records waiting for the person ([`super::conflict`]).
    pub conflicts: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SyncState {
    /// Sync is off for this folder.
    #[default]
    Off,
    /// Up to date as of `at` (milliseconds since 1970).
    Synced { at: u64 },
    /// Moving files; `done` of `total` files (bytes for one large file: see `bytes`).
    Syncing { phase: Phase, done: u64, total: u64, bytes: Option<(u64, u64)> },
    /// No network: edits stay here and go up when it's back.
    Offline,
    /// The person paused a first upload or download.
    Paused { done: u64, total: u64 },
    /// Sync stopped until the person does something.
    Attention(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase { Checking, Uploading, Downloading, FirstUpload, FirstDownload, /** The folder's cloud copy made plaintext from end-to-end encrypted, by commits (cloud-e2ee-removal.md). */ #[serde(alias = "encrypting")] Converting }

/// Why a folder needs the person, each with one sentence and one button in the interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Reason {
    /// The account's space is used up: new edits stay on this device.
    QuotaFull,
    /// Files past the size limit, not uploaded (path, size).
    TooLarge { files: Vec<(String, u64)> },
    /// Names this system can't write, not downloaded.
    BadNames { files: Vec<String> },
    /// Files whose download failed (gone from the service, refused here, failing again and again):
    /// left out, the rest synced; tried again now and then (`engine::State::missing`).
    Missing { files: Vec<(String, crate::remote::engine::Why)> },
    /// Sign in again.
    SignIn,
    /// Update Quiet.
    Upgrade,
    /// First sync with files on both sides: download into a new folder, or put the two together.
    FirstChoice,
    /// The folder's library was removed in the cloud (restorable for 30 days).
    LibraryGone,
    /// This folder also syncs with GitHub: one or the other.
    OtherSync,
    /// A phone or tablet holds only the cloud's folders: this one is only on this device (left by an
    /// older build): upload it, or take it off the list (its files stay in the Files app).
    LocalOnly,
    /// An end-to-end encrypted folder this device has no keys for: pair it with a device that has
    /// them, or enter the recovery key.
    Locked,
    /// The folder can't be read or written here.
    Local { message: String },
    /// Anything else, with the service's words.
    Other { message: String },
}
