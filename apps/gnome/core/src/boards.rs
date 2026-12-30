//! Jira boards (docs/api.md, "Jira boards"): what the page says and which tickets stand where.
//! Every text of a ticket is from outside and is shown as plain text.

use crate::state::AppState;
use crate::viewmodel::{relative_time, safe_link_url};
use chrono::{DateTime, Utc};
use switchyard_proto::*;

pub const NOT_NAMED: &str = "Find it by itself";
pub const DROP_HERE: &str = "Drop a ticket here";
pub const MORE: &str = "This board has more tickets than are shown here.";

/// The page exists only for a Core with boards and an owner who chose one.
pub fn supported(state: &AppState) -> bool {
    state.has(CAPABILITY_JIRA_BOARDS)
        && state
            .settings
            .as_ref()
            .is_some_and(|s| !s.jira_boards.is_empty())
}

/// What the column "Send to Agent" holds. A started ticket stands in its real column.
pub fn waiting(view: &BoardView) -> impl Iterator<Item = &BoardSend> {
    view.sends.iter().filter(|s| s.state != SendState::Started)
}

/// The tickets of a column that are not in "Send to Agent".
pub fn tickets<'a>(view: &'a BoardView, column: &'a BoardColumn) -> Vec<&'a BoardTicket> {
    column
        .tickets
        .iter()
        .filter(|t| !waiting(view).any(|s| s.key == t.key))
        .collect()
}

/// The line of a ticket in "Send to Agent".
pub fn send_line(send: &BoardSend) -> String {
    match (send.state, send.step) {
        (SendState::NeedsYou, _) => "Choose a repository".into(),
        (SendState::Failed, _) => send.problem.clone().unwrap_or_else(|| "It failed.".into()),
        (SendState::Started, _) => "The agent has it".into(),
        (SendState::Running, SendStep::Repository) => "Looking for the repository\u{2026}".into(),
        (SendState::Running, SendStep::Move) => "Moving to In Progress\u{2026}".into(),
        (SendState::Running, SendStep::Start) => "Starting the agent\u{2026}".into(),
    }
}

pub fn asks_in_progress(send: &BoardSend) -> bool {
    send.problem.as_deref() == Some(PROBLEM_CHOOSE_IN_PROGRESS)
}

/// "Bug · High · Bo Example".
pub fn facts(ticket: &BoardTicket) -> String {
    [
        Some(ticket.type_label.as_str()),
        ticket.priority.as_deref(),
        ticket.assignee.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" \u{b7} ")
}

pub fn read_words(read_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    match read_at {
        Some(at) => format!("read {}", relative_time(at, now)),
        None => "not read yet".into(),
    }
}

/// The ticket's address, when it is one the app may open.
pub fn link<'a>(ticket: &'a BoardTicket, settings: Option<&Settings>) -> Option<&'a str> {
    let base = settings.map_or("", |s| s.jira_base_url.as_str());
    safe_link_url(&ticket.url, Some(SourceKind::Jira), base).then_some(ticket.url.as_str())
}
