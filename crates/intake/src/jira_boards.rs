//! Reading Jira boards through the Agile API, on the client and login of `JiraSource`, and the
//! rules of where a ticket stands and how it gets to "In Progress".

use crate::error::IntakeError;
use crate::jira::JiraSource;
use chrono::{DateTime, Utc};
use switchyard_proto::model::SourceItem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub id: i64,
    pub name: String,
    /// `scrum`, `kanban` or `simple`.
    pub kind: String,
    /// The key of the project the board belongs to; a board of a person has none.
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub status_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuration {
    pub name: String,
    pub kind: String,
    pub columns: Vec<Column>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub key: String,
    pub title: String,
    pub url: String,
    pub status_id: String,
    pub status: String,
    /// The key of the status category (`new`, `indeterminate`, `done`), in every language.
    pub category: String,
    pub type_label: String,
    pub priority: Option<String>,
    pub assignee: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl Ticket {
    /// The Inbox item of this ticket, as the search would make it, without its description.
    pub fn item(&self) -> SourceItem {
        todo!()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardTickets {
    /// The active sprints by name; `None` for a board without one.
    pub sprint: Option<String>,
    pub tickets: Vec<Ticket>,
    /// There are more than are answered.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub id: String,
    pub name: String,
    /// The key of the status category.
    pub category: String,
}

/// A move that Jira offers for a ticket now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    /// What `move_ticket` takes.
    pub id: String,
    pub name: String,
    pub to: Status,
    /// Jira wants a field filled that Switchyard does not fill.
    pub asks_for_fields: bool,
}

/// What gets a ticket to "In Progress".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    AlreadyThere,
    /// The id of the move to make.
    Move(String),
    /// Several moves would do: the owner has to name the status for the board.
    Choose,
    NoSuchMove,
    AsksForFields,
}

/// The tickets of each column, in the order of `columns`. A ticket whose status is in no column
/// is left out.
pub fn sorted_into(columns: &[Column], tickets: &[Ticket]) -> Vec<Vec<Ticket>> {
    let _ = (columns, tickets);
    todo!()
}

/// `wanted` is the id of the status the board names as "In Progress", if it names one.
pub fn move_to_progress(current: &Status, moves: &[Move], wanted: Option<&str>) -> Progress {
    let _ = (current, moves, wanted);
    todo!()
}

impl JiraSource {
    /// A page of the boards the login can see whose name matches `query`, and whether there are
    /// more.
    pub async fn boards(&self, query: &str) -> Result<(Vec<Board>, bool), IntakeError> {
        let _ = query;
        todo!()
    }

    pub async fn configuration(&self, board: i64) -> Result<Configuration, IntakeError> {
        let _ = board;
        todo!()
    }

    /// The tickets a board shows now: of its active sprints, or all of a board without sprints.
    pub async fn tickets(&self, board: i64) -> Result<BoardTickets, IntakeError> {
        let _ = board;
        todo!()
    }

    /// The statuses of the board's columns, as `(id, name)`, in the order of the columns.
    pub async fn statuses(&self, board: i64) -> Result<Vec<(String, String)>, IntakeError> {
        let _ = board;
        todo!()
    }

    /// Where the ticket stands now.
    pub async fn status_of(&self, key: &str) -> Result<Status, IntakeError> {
        let _ = key;
        todo!()
    }

    /// The moves that are possible for the ticket now.
    pub async fn moves(&self, key: &str) -> Result<Vec<Move>, IntakeError> {
        let _ = key;
        todo!()
    }

    /// Makes one of `moves`, once.
    pub async fn move_ticket(&self, key: &str, move_id: &str) -> Result<(), IntakeError> {
        let _ = (key, move_id);
        todo!()
    }
}
