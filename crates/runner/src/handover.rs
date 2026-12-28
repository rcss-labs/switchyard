//! Handing an agent's conversation to another engine: what is read of each engine's
//! conversation, and the history file written beside the agent's work.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use switchyard_conversation::Who;
use switchyard_proto::AgentKind;

/// One engine whose conversations are asked for, the earlier ones first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineAsk {
    pub agent: AgentKind,
    pub conversations: Vec<String>,
    /// Only fills `since_first`: the conversations are always read whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
}

/// The history file that was written, and the parts of it that the first message quotes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverWritten {
    pub path: String,
    /// How many entries the file has.
    pub count: u32,
    /// What could not be read, in sentences for the owner.
    #[serde(default)]
    pub gaps: Vec<String>,
    /// The first message of the owner.
    #[serde(default)]
    pub first: Option<Numbered>,
    /// The newest entries, oldest first.
    #[serde(default)]
    pub latest: Vec<Numbered>,
    /// The number of the first entry after `EngineAsk::since`.
    #[serde(default)]
    pub since_first: Option<u32>,
}

/// An entry with its number in the history file. `cut`: the text here is not all of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Numbered {
    pub n: u32,
    pub who: Who,
    pub agent: AgentKind,
    pub text: String,
    #[serde(default)]
    pub cut: bool,
}
