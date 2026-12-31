//! Jira boards (`boards.*`): the boards the owner chose, their tickets, and the tickets sent
//! from them to an agent. See `docs/api.md`, "Jira boards".

use crate::model::WorkspaceSuggestion;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// In `capabilities` of `system.ping`: Core has `boards.*`, the event `boards_changed` and the
/// setting `jira_boards`.
pub const CAPABILITY_JIRA_BOARDS: &str = "jira_boards";

/// In `capabilities` of `system.ping`: Core has `boards.move`.
pub const CAPABILITY_BOARD_MOVES: &str = "board_moves";

/// `BoardSend.problem` when the owner has to say which status "In Progress" is; apps then offer
/// a button to that setting.
pub const PROBLEM_CHOOSE_IN_PROGRESS: &str = "Choose what In Progress means for this board";

/// One entry of `Settings.jira_boards`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JiraBoardChoice {
    /// Jira's number of the board.
    pub id: u64,
    pub name: String,
    /// The status id that "In Progress" means here. Absent: found by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_progress: Option<String>,
}

/// One board that the login can see, in the answer of `boards.available`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardInfo {
    pub id: u64,
    pub name: String,
    /// Jira's word: `scrum`, `kanban` or `simple`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// The answer of `boards.available`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardsAvailable {
    pub boards: Vec<BoardInfo>,
    /// There are more boards than these; a `query` narrows them.
    pub more: bool,
}

/// One status of a board, in the answer of `boards.statuses`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardStatus {
    pub id: String,
    pub name: String,
}

/// One ticket of a board. All its texts are from outside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardTicket {
    pub key: String,
    pub title: String,
    /// The ticket in Jira.
    pub url: String,
    /// The name of its status.
    pub status: String,
    pub type_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// The account of the assignee: two people can have one name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee_id: Option<String>,
    /// The agent of this ticket, from a board or from the Inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// One column of a board, as Jira has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardColumn {
    pub name: String,
    pub status_ids: Vec<String>,
    pub tickets: Vec<BoardTicket>,
}

/// Where the sending of a ticket is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendStep {
    Repository,
    Move,
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendState {
    Running,
    /// Only at `repository`: the owner has to choose it.
    NeedsYou,
    /// `problem` says why; `boards.retry` begins again at this step.
    Failed,
    /// The agent `session_id` has the ticket.
    Started,
}

/// A ticket that was sent to an agent: the answer of `boards.send` and `boards.retry`, and an
/// entry of the column "Send to Agent".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSend {
    pub key: String,
    pub title: String,
    pub step: SendStep,
    pub state: SendState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// With `needs_you`: what the choice of a repository starts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<WorkspaceSuggestion>,
}

/// One chosen board: an entry of `boards.list` and the answer of `boards.refresh`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardView {
    pub id: u64,
    pub name: String,
    /// `scrum`, `kanban` or `simple`; empty before the first read.
    pub kind: String,
    /// The names of the active sprints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprint: Option<String>,
    /// The account of the login, as in `assignee_id`; absent when Jira did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub me: Option<String>,
    pub columns: Vec<BoardColumn>,
    pub sends: Vec<BoardSend>,
    /// Absent before the first read that worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<DateTime<Utc>>,
    /// Why the last read failed; the columns are then the older ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The board has more tickets than are shown.
    pub more: bool,
}

/// `boards.available`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvailableBoards {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

/// `boards.refresh` and `boards.statuses`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardId {
    pub id: u64,
}

/// `boards.send`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendTicket {
    pub board_id: u64,
    pub key: String,
    /// The owner's choice, after `needs_you` or before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
}

/// `boards.retry` and `boards.remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardKey {
    pub board_id: u64,
    pub key: String,
}

/// `boards.move`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveTicket {
    pub board_id: u64,
    pub key: String,
    /// The ids of the statuses that would do: those of a column, or the one the owner chose.
    pub to: Vec<String>,
}

/// The answer of `boards.move`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketMoved {
    pub moved: bool,
    /// When it was not moved: the statuses it can go to, of which the owner chooses one.
    pub choose: Vec<BoardStatus>,
}
