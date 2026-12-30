//! Shared wire types for Switchyard Core's JSON-RPC API.
//!
//! This crate is the contract between the daemon, the `yard` CLI, the runner and
//! (mirrored by hand) the SwiftUI and Qt clients. See `docs/api.md`.
//! Field names are snake_case on the wire; enums are snake_case strings.

pub mod account;
pub mod attach;
pub mod boards;
pub mod branches;
pub mod bundle;
pub mod calendar;
pub mod clock;
pub mod copies;
pub mod databases;
pub mod files_seen;
pub mod hold;
pub mod insight;
pub mod kinds;
pub mod launcher;
pub mod linkkey;
pub mod logs;
pub mod model;
pub mod oldtmux;
pub mod plan;
pub mod process;
pub mod progress;
pub mod pulls;
pub mod ready;
pub mod routines;
pub mod rpc;
pub mod running;
pub mod search;
pub mod servers;
pub mod sweep;
pub mod switch;
pub mod teach;
pub mod telemetry;
pub mod timeline;
pub mod toolbox;
pub mod tunnels;
pub mod watch;

pub use account::*;
pub use attach::*;
pub use boards::*;
pub use branches::*;
pub use bundle::*;
pub use calendar::*;
pub use copies::*;
// Not `Limits`, which `watch` has too, and not `validate`: both are read as `databases::…`.
pub use databases::{
    default_port, hides, is_database, pem_certificates, Access, AccessReport, AwsLogin, CaPrint,
    Tls, TlsInput, AUTH_AWS_SSO, DATABASE_PROTOCOLS, DEFAULT_ROWS, DEFAULT_SECONDS, DETAIL_BUILD,
    DETAIL_CPU, KEY_TYPE_X509_CA, MAX_CA, MAX_HIDE, MAX_ROWS, MAX_SECONDS, OUTCOME_AWS_LOGIN,
    OUTCOME_NO_TLS, PROBLEM_AWS_LOGIN, PROBLEM_CAN_WRITE, PROBLEM_NO_TLS, PROTOCOL_MONGODB,
    PROTOCOL_POSTGRES, TLS_CA, TLS_NONE, TLS_PINNED, TLS_PUBLIC, TRUST_AUTHORITY, TRUST_NONE,
};
pub use files_seen::*;
pub use hold::*;
pub use insight::*;
pub use kinds::*;
pub use launcher::*;
pub use logs::*;
pub use model::*;
pub use plan::*;
pub use progress::*;
pub use pulls::*;
pub use ready::*;
pub use routines::*;
pub use rpc::*;
pub use running::*;
pub use search::*;
pub use servers::*;
pub use switch::*;
pub use teach::*;
pub use telemetry::*;
pub use timeline::*;
pub use toolbox::*;
pub use tunnels::*;
pub use watch::*;
