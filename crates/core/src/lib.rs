//! Switchyard Core: the daemon behind the JSON-RPC socket (see `docs/api.md`).
//!
//! Phase one provides the server, dispatch, event bus, admin tokens and the remote-host link.
//! Business logic sits behind the [`api::Api`] trait; until the other crates are integrated the
//! binary uses [`api::NotIntegrated`].

pub mod admin;
pub mod api;
pub mod bus;
pub mod call;
pub mod dispatch;
pub mod paths;
pub mod remote;
pub mod server;
