//! Switchyard Runner: transport and daemon for driving a remote host.
//!
//! The transport (line framing, bidirectional JSON-RPC peer, secure sockets, SSH argv,
//! reconnecting link supervisor) lives here so Core can reuse it. See `docs/remote.md`.

pub mod agents;
pub mod bridge;
pub mod link;
pub use switchyard_proto::linkkey;
pub mod ops;
pub mod peer;
pub mod programs;
pub mod secure_socket;
pub mod server;
pub mod ssh;
pub mod tools;
pub mod wire;

/// Version of the Core <-> Runner link protocol.
pub const LINK_PROTOCOL: u32 = 1;

/// Methods a remote `yard` may call through the Runner. Everything else is refused
/// by the Runner and, independently, by Core.
pub const AGENT_METHODS: &[&str] = &[
    "hook.check",
    "hook.event",
    "hook.permission",
    "creds.aws",
    "creds.git",
];
