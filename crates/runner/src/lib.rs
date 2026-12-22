//! Switchyard Runner: transport and daemon for driving a remote host.
//!
//! The transport (line framing, bidirectional JSON-RPC peer, secure sockets, SSH argv,
//! reconnecting link supervisor) lives here so Core can reuse it. See `docs/remote.md`.

pub mod agents;
pub mod bridge;
pub mod caller;
pub mod check;
pub mod codexlook;
pub mod gitrec;
pub mod host;
pub mod link;
pub use switchyard_proto::linkkey;
pub mod ops;
pub mod peer;
pub mod procinfo;
pub mod programs;
pub mod runs;
pub mod secure_socket;
pub mod server;
pub mod ssh;
pub mod tools;
pub mod usage;
pub mod wire;

/// Version of the Core <-> Runner link protocol. Version 1 started agents in tmux; neither side
/// speaks it any more, and each says that the other needs an update.
pub const LINK_PROTOCOL: u32 = 2;

/// Methods a remote `yard` may call through the Runner. Everything else is refused
/// by the Runner and, independently, by Core.
pub const AGENT_METHODS: &[&str] = &[
    "hook.check",
    "hook.event",
    "hook.permission",
    "creds.aws",
    "creds.git",
];

/// What `yard run --host` reports and the Runner relays up the link, in addition to
/// [`AGENT_METHODS`]. They never travel through the agent sockets.
pub const RUN_METHODS: &[&str] = &["runs.started", "runs.exited", "runs.adopt"];

/// Everything Core's link handler may be called with from a Runner.
pub fn is_link_method(method: &str) -> bool {
    AGENT_METHODS.contains(&method) || RUN_METHODS.contains(&method)
}
