//! Shared wire types for Switchyard Core's JSON-RPC API.
//!
//! This crate is the contract between the daemon, the `yard` CLI, the runner and
//! (mirrored by hand) the SwiftUI and Qt clients. See `docs/api.md`.
//! Field names are snake_case on the wire; enums are snake_case strings.

pub mod clock;
pub mod insight;
pub mod linkkey;
pub mod model;
pub mod oldtmux;
pub mod process;
pub mod rpc;
pub mod sweep;

pub use insight::*;
pub use model::*;
pub use rpc::*;
