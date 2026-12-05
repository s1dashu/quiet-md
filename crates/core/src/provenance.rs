//! Who is writing (docs/design/agent-safety-net.md §1): the app, the `quiet`
//! CLI on its own or inside an agent (Claude Code, Codex …), an MCP client, a
//! script, a sync, or a program we cannot name. Each process says once who it
//! is (`set_actor`); writes in between `begin_batch` and the guard's drop are
//! one batch, the unit the timeline groups and a rollback undoes. Nothing here
//! is threaded through `Store`'s methods: the library asks `current()` when it
//! writes, so every write path carries it without a new argument.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    /// Quiet itself, a person typing.
    #[default]
    App,
    /// The `quiet` command line tool (possibly inside an agent: see `Actor::name`).
    Cli,
    /// An MCP client through `quiet mcp`.
    Mcp,
    /// A `quiet run` script.
    Script,
    /// Cloud or GitHub sync bringing another device's change.
    Sync,
    /// A file changed on disk by a program we cannot name.
    External,
}

impl ActorKind {
    /// Not a person in Quiet: what 只读 for agents (`Guard::AgentReadOnly`) holds back.
    pub fn is_agent(self) -> bool { matches!(self, ActorKind::Cli | ActorKind::Mcp | ActorKind::Script | ActorKind::External) }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    /// Who it is, as a person would say it: "Claude Code", "Codex", "Cursor",
    /// a device's name for the app or a sync; empty when unknown.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// More to tell it apart, e.g. the MCP client's version or the script's first line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Actor {
    pub fn new(kind: ActorKind, name: impl Into<String>) -> Actor { Actor { kind, name: name.into(), detail: None } }
    pub fn app() -> Actor { Actor::new(ActorKind::App, crate::store::device().name) }
    pub fn external() -> Actor { Actor::new(ActorKind::External, "") }

    /// The `quiet` CLI, named after the agent it runs in when the environment
    /// says (`QUIET_ACTOR` first: an agent or script that names itself).
    pub fn cli(kind: ActorKind) -> Actor {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let name = env("QUIET_ACTOR").or_else(|| agent_from_env(&|k| env(k)).map(str::to_string)).unwrap_or_default();
        Actor::new(kind, name)
    }

    /// "Claude Code", or "命令行" / "MCP" / "脚本" … when there is no name (the
    /// app translates the kind words; `label` is for logs and the CLI).
    pub fn label(&self) -> String {
        if !self.name.is_empty() { return self.name.clone() }
        match self.kind { ActorKind::App => "Quiet", ActorKind::Cli => "quiet CLI", ActorKind::Mcp => "MCP", ActorKind::Script => "quiet run", ActorKind::Sync => "Sync", ActorKind::External => "another program" }.into()
    }
}

/// Which agent a process runs in, from the variables each sets for the tools
/// it starts. Order matters only where two could both be present.
pub fn agent_from_env(get: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    const KNOWN: &[(&str, &str)] = &[
        ("CLAUDECODE", "Claude Code"), ("CLAUDE_CODE_ENTRYPOINT", "Claude Code"),
        ("CODEX_SANDBOX", "Codex"), ("CODEX_HOME", "Codex"), ("CODEX_MANAGED_BY_NPM", "Codex"),
        ("CURSOR_TRACE_ID", "Cursor"), ("CURSOR_AGENT", "Cursor"),
        ("GEMINI_CLI", "Gemini CLI"),
        ("WINDSURF_SESSION_ID", "Windsurf"),
        ("AIDER_MODEL", "Aider"),
        ("OPENCODE", "opencode"),
        ("GOOSE_PROVIDER", "Goose"),
        ("CLINE_TASK_ID", "Cline"),
        ("ZED_TERM", "Zed"),
    ];
    KNOWN.iter().find(|(k, _)| get(k).is_some()).map(|(_, n)| *n)
}

struct State { actor: Actor, batch: Option<String> }
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// This process's actor from now on (the CLI and MCP say so at start; the app
/// is `Actor::app()` without saying).
pub fn set_actor(actor: Actor) {
    let mut s = STATE.lock().unwrap();
    let batch = s.as_ref().and_then(|s| s.batch.clone());
    *s = Some(State { actor, batch });
}

/// Who writes now, and in which batch: the open batch, or a fresh one for this
/// write alone.
pub fn current() -> (Actor, String) {
    let s = STATE.lock().unwrap();
    let actor = s.as_ref().map(|s| s.actor.clone()).unwrap_or_else(Actor::app);
    let batch = s.as_ref().and_then(|s| s.batch.clone()).unwrap_or_else(new_batch);
    (actor, batch)
}

pub fn actor() -> Actor { current().0 }

/// The open batch's id, if one is open.
pub fn batch() -> Option<String> { STATE.lock().unwrap().as_ref().and_then(|s| s.batch.clone()) }

pub fn new_batch() -> String { uuid::Uuid::new_v4().to_string() }

/// Writes until the returned guard drops are one batch (a CLI command, a
/// script, a sync, an import). Nested calls join the outer batch.
#[must_use]
pub fn begin_batch() -> BatchGuard { begin_batch_as(None) }

/// `begin_batch` with an id of the caller's (a rollback names the batch it is).
#[must_use]
pub fn begin_batch_as(id: Option<String>) -> BatchGuard {
    let mut s = STATE.lock().unwrap();
    let st = s.get_or_insert_with(|| State { actor: Actor::app(), batch: None });
    if st.batch.is_some() { return BatchGuard { owner: false } }
    st.batch = Some(id.unwrap_or_else(new_batch));
    BatchGuard { owner: true }
}

pub struct BatchGuard { owner: bool }
impl BatchGuard {
    /// The batch's id while it is open.
    pub fn id(&self) -> Option<String> { batch() }
}
impl Drop for BatchGuard {
    fn drop(&mut self) {
        if self.owner { if let Some(s) = STATE.lock().unwrap().as_mut() { s.batch = None; } }
    }
}

/// Run `f` as `actor` (the app writing a rollback, a sync writing a download),
/// then put the process's actor back.
pub fn as_actor<T>(actor: Actor, f: impl FnOnce() -> T) -> T {
    let before = STATE.lock().unwrap().as_ref().map(|s| s.actor.clone());
    set_actor(actor);
    let out = f();
    match before { Some(a) => set_actor(a), None => *STATE.lock().unwrap() = None }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_told_apart_by_their_environment() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(agent_from_env(&env(&[("CLAUDECODE", "1")])), Some("Claude Code"));
        assert_eq!(agent_from_env(&env(&[("CODEX_SANDBOX", "seatbelt")])), Some("Codex"));
        assert_eq!(agent_from_env(&env(&[("CURSOR_TRACE_ID", "x")])), Some("Cursor"));
        assert_eq!(agent_from_env(&env(&[("HOME", "/h")])), None);
        assert!(ActorKind::Cli.is_agent() && ActorKind::External.is_agent() && !ActorKind::App.is_agent() && !ActorKind::Sync.is_agent());
    }

    #[test]
    fn a_batch_holds_until_its_guard_drops_and_nests_into_the_outer_one() {
        let _g = TEST_LOCK.lock().unwrap();
        assert!(batch().is_none());
        let outer = begin_batch();
        let id = outer.id().unwrap();
        { let inner = begin_batch(); assert_eq!(inner.id().as_deref(), Some(id.as_str())); }
        assert_eq!(current().1, id, "the inner guard leaves the outer batch open");
        drop(outer);
        assert!(batch().is_none());
        let (a, b) = (current().1, current().1);
        assert_ne!(a, b, "each write outside a batch is a batch of its own");
    }

    #[test]
    fn as_actor_puts_the_actor_back() {
        let _g = TEST_LOCK.lock().unwrap();
        set_actor(Actor::new(ActorKind::Cli, "Codex"));
        let inside = as_actor(Actor::new(ActorKind::Sync, "Mac"), actor);
        assert_eq!(inside.kind, ActorKind::Sync);
        assert_eq!(actor(), Actor::new(ActorKind::Cli, "Codex"));
        *STATE.lock().unwrap() = None;
    }

    static TEST_LOCK: Mutex<()> = Mutex::new(());
}
