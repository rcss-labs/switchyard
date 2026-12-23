//! Search of the Claude Code and Codex conversations on this computer (`search.*`). See
//! "Search old work" in `docs/api.md`.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::AgentKind;

/// A piece of a line; `mark` for a searched word. The pieces in order are the line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSpan {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mark: bool,
}

/// `search.query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// All of them must occur.
    pub words: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub agent: Option<AgentKind>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    #[serde(default)]
    pub until: Option<DateTime<Utc>>,
    /// Also in commands and output.
    #[serde(default)]
    pub in_output: bool,
    #[serde(default)]
    pub offset: u32,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    /// Names the conversation for `search.conversation` and `search.continue`.
    pub key: String,
    pub agent: AgentKind,
    pub host: String,
    pub title: String,
    /// The last part of the folder.
    pub project: String,
    pub folder: String,
    /// When the conversation last went on.
    pub at: DateTime<Utc>,
    /// The message of the match, for `around`.
    pub message: u32,
    /// Two lines around the match.
    pub lines: Vec<Vec<TextSpan>>,
    /// The original is gone: it can be read, not continued.
    #[serde(default)]
    pub gone: bool,
    #[serde(default)]
    pub folder_exists: bool,
    /// The agent of Switchyard that has this conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchStatus {
    pub indexing: bool,
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub conversations: u64,
    pub index_bytes: u64,
    /// The projects of the index, for the filter. Only in the answer of `search.status`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    /// Those with all words in one message first, then the newest.
    pub hits: Vec<SearchHit>,
    /// Another page follows.
    #[serde(default)]
    pub more: bool,
    /// Computers that were not searched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_searched: Vec<String>,
    pub status: SearchStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Owner,
    Agent,
    Command,
    Output,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationMessage {
    /// Its place in the conversation, from 0.
    pub n: u32,
    pub kind: MessageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    pub text: Vec<TextSpan>,
    /// The text was longer than the index keeps.
    #[serde(default)]
    pub cut: bool,
}

/// `search.conversation`: a page of a conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchConversation {
    pub key: String,
    #[serde(default)]
    pub words: String,
    /// Show commands and output too.
    #[serde(default)]
    pub in_output: bool,
    /// The page with this message in it; `from` is ignored.
    #[serde(default)]
    pub around: Option<u32>,
    #[serde(default)]
    pub from: Option<u32>,
    #[serde(default)]
    pub count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationView {
    pub key: String,
    pub agent: AgentKind,
    pub title: String,
    pub project: String,
    pub folder: String,
    #[serde(default)]
    pub gone: bool,
    #[serde(default)]
    pub folder_exists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The `n` of every message with a searched word, for "next match".
    #[serde(default)]
    pub matches: Vec<u32>,
    pub messages: Vec<ConversationMessage>,
    /// Messages before and after this page exist.
    #[serde(default)]
    pub earlier: bool,
    #[serde(default)]
    pub later: bool,
}

/// `search.continue`: an agent that goes on with the conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchContinue {
    pub key: String,
    /// Instead of the folder of the conversation, when that one is gone.
    #[serde(default)]
    pub folder: Option<String>,
}
