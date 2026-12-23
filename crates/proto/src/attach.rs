//! Pictures and files for an agent (`CreateSession.attachments`, `sessions.attach`). See
//! "Attachments" in `docs/api.md`.

use serde::{Deserialize, Serialize};

use crate::rpc::Step;

/// `sessions.attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachFiles {
    pub id: String,
    /// Absolute paths on Core's computer.
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Image,
    Text,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachedFile {
    pub name: String,
    /// Where the agent finds it, on its computer.
    pub path: String,
    pub bytes: u64,
    pub kind: AttachmentKind,
}

/// Result of `sessions.attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attached {
    pub files: Vec<AttachedFile>,
    /// What the app types into the agent's terminal; it has no Return.
    #[serde(rename = "type")]
    pub steps: Vec<Step>,
}

/// `error.data` of -32602 for a file that is not taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachRefused {
    pub path: String,
    pub reason: String,
}
