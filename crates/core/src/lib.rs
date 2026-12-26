//! Switchyard Core: the daemon behind the JSON-RPC socket (see `docs/api.md`).
//!
//! The server, dispatch, event bus and the links to other hosts are here; what the calls do sits
//! behind the [`api::Api`] trait, in [`engine`].

pub mod api;
pub mod app;
pub mod bus;
pub mod call;
pub mod config;
pub mod dispatch;
pub mod engine;
pub mod paths;
pub mod peer;
pub mod remote;
pub mod server;
