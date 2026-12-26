//! Held notifications (`docs/api.md`, "Calendar and held notifications").

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The answer of `hold.get`, `hold.start` and `hold.release`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub on: bool,
    /// Only while on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<HoldReason>,
    /// Only while on: every hold has an end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
    /// Notices kept for the summary.
    pub held: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    Meeting,
    Manual,
}

/// `hold.start`: 1 to 240 minutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldStartParams {
    pub minutes: u32,
}
