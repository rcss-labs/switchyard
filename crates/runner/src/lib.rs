//! Switchyard Runner: transport and daemon for driving a remote host.
//!
//! The transport (line framing, bidirectional JSON-RPC peer, secure sockets, SSH argv,
//! reconnecting link supervisor) lives here so Core can reuse it. See `docs/remote.md`.

pub mod ask;
mod attachments;
pub use attachments::PART as ATTACHMENT_PART;
pub mod bridge;
mod bundles;
pub mod caller;
pub mod check;
mod check_opencode;
pub mod codex_config;
pub mod link;
pub mod logs;
pub use switchyard_proto::linkkey;
pub mod handover;
pub mod limits;
pub mod ops;
pub mod peer;
pub mod programs;
pub mod runs;
pub mod secure_socket;
pub mod server;
pub mod ssh;
pub mod tools;
pub mod usage;
pub mod wire;
pub mod workers;

/// Version of the Core <-> Runner link protocol. Version 1 started agents in tmux, version 2 in a
/// sandbox; neither side speaks them any more, and each says that the other needs an update.
pub const LINK_PROTOCOL: u32 = 3;

/// What a `yard` on a remote host asks Core through the Runner.
pub const AGENT_METHODS: &[&str] = &[
    "hook.event",
    "hook.answer",
    "hook.status_line",
    "plan.report",
    "plan.step",
    "plan.show",
    "agents.open",
    "agents.list",
    "creds.aws",
    "creds.git",
    "servers.list",
    "servers.secret",
    "servers.host_key",
    "servers.result",
];

/// What `yard run --host` reports and the Runner relays up the link.
pub const RUN_METHODS: &[&str] = &["runs.started", "runs.exited", "runs.adopt"];

/// Everything Core answers a Runner.
pub fn is_link_method(method: &str) -> bool {
    AGENT_METHODS.contains(&method) || RUN_METHODS.contains(&method)
}
