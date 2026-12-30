//! GTK-free half of the Switchyard GNOME app: the socket client, the state, the view models and
//! the form rules. Everything here is tested against a fake Core, without a display.

pub mod agent_kinds;
pub mod api_types;
pub mod asknotice;
pub mod attach;
pub mod aws;
pub mod boards;
// Calendar and held notifications
pub mod calendar;
pub mod circles;
pub mod client;
pub mod collisions;
pub mod connectors;
pub mod containers;
pub mod controller;
pub mod copies;
pub mod engine_switch;
pub mod error;
pub mod extensions;
pub mod forms;
pub mod grouping;
pub mod inputline;
pub mod itemactions;
pub mod jump;
pub mod limit_choice;
pub mod limits;
pub mod logs;
pub mod machine;
pub mod markdown;
pub mod modelusage;
pub mod otherhosts;
pub mod panel;
pub mod plainterm;
pub mod plan;
pub mod progress;
pub mod pulls;
pub mod questions;
pub mod ready;
pub mod search;
pub mod secret;
pub mod servers;
pub mod startplan;
pub mod state;
pub mod suggest;
pub mod switch_offers;
pub mod teach;
pub mod telemetry;
pub mod tell;
pub mod templates;
pub mod terminalhost;
/// Fake Core and sample data. Only for tests and screenshots; the shipped binary builds without it.
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod timeline;
pub mod toolfiles;
pub mod tunnels;
pub mod updates;
pub mod usage;
pub mod viewmodel;
pub mod viewstate;
pub mod workers;

pub use error::{RpcError, RpcResult};
pub use secret::Secret;
pub mod account;
pub mod branches;
pub mod bundles;
pub mod files_seen;
pub mod insight;
#[cfg(test)]
mod insight_words_tests;
pub mod routines;
pub mod running;
pub mod toolbox;
