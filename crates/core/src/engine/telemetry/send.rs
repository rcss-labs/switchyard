//! The one task that sends, every 60 seconds while the switch is on.

// The sender's task removes this.
#![allow(dead_code)]

use chrono::{DateTime, Utc};
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::STATE_OFF;

use crate::engine::Engine;

/// What the sender remembers: the last send and answer, the pace and the client.
#[derive(Default)]
pub(crate) struct SenderState {}

/// What a collector's answer means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// A `STATE_*` word.
    pub state: &'static str,
    /// The sentence of the spec's table.
    pub problem: Option<String>,
    /// How long the collector asked to wait.
    pub wait: Option<Duration>,
}

pub(crate) fn outcome(
    _status: u16,
    _retry_after: Option<&str>,
    _body: &str,
    _now: DateTime<Utc>,
) -> Outcome {
    // Not built yet.
    Outcome {
        state: STATE_OFF,
        problem: None,
        wait: None,
    }
}

/// The client for the collector: 10 seconds, no redirect, no proxy.
pub(crate) fn client() -> reqwest::Client {
    // Not built yet, and not used: this one has none of the three.
    reqwest::Client::new()
}

/// Sends while the switch is on. The recorder only knows what `emit_session` told it, so this
/// also has to tell it of the stored agents once, at the start.
pub(in crate::engine) async fn send_loop(_engine: Arc<Engine>) {
    // Not built yet.
}
