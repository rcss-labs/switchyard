//! The jump field: what is found in it, in what order, and what Return takes. The same rules as the
//! Mac app's (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 5).

use crate::questions::screen::open_questions;
use crate::questions::AskKind;
use crate::state::AppState;
use crate::viewmodel::{agent_title, readable_id, shown_key};
use chrono::{DateTime, Utc};
use switchyard_proto::{Session, SessionState, WorkspaceKind};

/// The most entries of one group.
const PER_GROUP: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JumpGroup {
    Agents,
    Inbox,
    Do,
    Settings,
}

impl JumpGroup {
    pub fn title(self) -> &'static str {
        match self {
            JumpGroup::Agents => "Agents",
            JumpGroup::Inbox => "Inbox",
            JumpGroup::Do => "Do",
            JumpGroup::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JumpAction {
    Agent(String),
    Inbox(String),
    NewAgent {
        task: String,
    },
    /// `key`: of the question that was listed, so that Yes never goes to another.
    AnswerYes {
        session_id: String,
        key: String,
    },
    Questions,
    RefreshInbox,
    CheckUpdates,
    Finish(String),
    /// The name of a settings page.
    Settings(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpEntry {
    pub id: String,
    pub group: JumpGroup,
    pub title: String,
    pub detail: String,
    /// What a Yes would allow, shown below the title.
    pub command: Option<String>,
    pub action: JumpAction,
    /// What the typed words are looked for in, in lower case.
    words: String,
    asks: bool,
    latest: DateTime<Utc>,
}

/// What the field shows for what is typed in it. `recent` are the agents looked at, the last first;
/// `settings` the pages of the settings as (name, title).
pub fn results(
    state: &AppState,
    query: &str,
    recent: &[String],
    settings: &[(&str, &str)],
    can_type: impl Fn(&str) -> bool,
) -> Vec<JumpEntry> {
    vec![]
}

/// What Return takes when nothing was chosen: the first entry that is not "New agent".
pub fn preferred(results: &[JumpEntry]) -> Option<usize> {
    None
}

#[cfg(test)]
mod tests;
