//! Jira boards (docs/api.md, "Jira boards"): what the page says and which tickets stand where.
//! Every text of a ticket is from outside and is shown as plain text.

use crate::state::AppState;
use crate::viewmodel::{relative_time, safe_link_url};
use crate::RpcError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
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

/// Whose tickets a board shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssigneeFilter {
    #[default]
    Everyone,
    Mine,
    Unassigned,
    /// The name is kept to list someone who has no ticket on the board now.
    Person {
        id: Option<String>,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssigneeOption {
    pub filter: AssigneeFilter,
    pub label: String,
}

const NAME_LIMIT: usize = 100;

/// A name from outside on one line, not endless.
fn name_of(ticket: &BoardTicket) -> String {
    let words: Vec<&str> = ticket
        .assignee
        .as_deref()
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ").chars().take(NAME_LIMIT).collect()
}

fn id_of(ticket: &BoardTicket) -> Option<&str> {
    ticket.assignee_id.as_deref().filter(|id| !id.is_empty())
}

fn is_assigned(ticket: &BoardTicket) -> bool {
    id_of(ticket).is_some() || !name_of(ticket).is_empty()
}

fn matches(view: &BoardView, chosen: &AssigneeFilter, ticket: &BoardTicket) -> bool {
    match chosen {
        AssigneeFilter::Everyone => true,
        AssigneeFilter::Mine => view.me.is_none() || id_of(ticket) == view.me.as_deref(),
        AssigneeFilter::Unassigned => !is_assigned(ticket),
        AssigneeFilter::Person { id: Some(id), .. } => id_of(ticket) == Some(id),
        AssigneeFilter::Person { id: None, name } => {
            id_of(ticket).is_none() && name_of(ticket) == *name
        }
    }
}

/// "Assigned to me" means everyone while Core does not say who "me" is.
fn effective<'a>(view: &BoardView, chosen: &'a AssigneeFilter) -> &'a AssigneeFilter {
    match chosen {
        AssigneeFilter::Mine if view.me.is_none() => &AssigneeFilter::Everyone,
        other => other,
    }
}

fn every_ticket(view: &BoardView) -> impl Iterator<Item = &BoardTicket> {
    view.columns.iter().flat_map(|column| &column.tickets)
}

/// What the control lists: the fixed choices, then everyone with a ticket on this board and the
/// chosen person, by name.
pub fn assignee_options(view: &BoardView, chosen: &AssigneeFilter) -> Vec<AssigneeOption> {
    let option = |filter, label: &str| AssigneeOption {
        filter,
        label: label.into(),
    };
    let person = |id: Option<&str>, name: String| {
        let label = if name.is_empty() {
            "No name".into()
        } else {
            name.clone()
        };
        let id = id.map(str::to_string);
        AssigneeOption {
            filter: AssigneeFilter::Person { id, name },
            label,
        }
    };
    let mut people: Vec<AssigneeOption> = Vec::new();
    for ticket in every_ticket(view).filter(|t| is_assigned(t)) {
        if !people.iter().any(|p| matches(view, &p.filter, ticket)) {
            people.push(person(id_of(ticket), name_of(ticket)));
        }
    }
    if let AssigneeFilter::Person { id, name } = chosen {
        if !every_ticket(view).any(|t| matches(view, chosen, t)) {
            people.push(person(id.as_deref(), name.clone()));
        }
    }
    people.sort_by_cached_key(|p| p.label.to_lowercase());

    let mut options = vec![option(AssigneeFilter::Everyone, "Everyone")];
    if view.me.is_some() {
        options.push(option(AssigneeFilter::Mine, "Assigned to me"));
    }
    options.push(option(AssigneeFilter::Unassigned, "Unassigned"));
    options.append(&mut people);
    options
}

/// Where the choice stands in `options`. A person is found by account, whatever the name is now.
pub fn selected_option(
    view: &BoardView,
    options: &[AssigneeOption],
    chosen: &AssigneeFilter,
) -> usize {
    let chosen = effective(view, chosen);
    options
        .iter()
        .position(|option| match (&option.filter, chosen) {
            (
                AssigneeFilter::Person { id: Some(a), .. },
                AssigneeFilter::Person { id: Some(b), .. },
            ) => a == b,
            (listed, chosen) => listed == chosen,
        })
        .unwrap_or(0)
}

/// The tickets of a column that the filter leaves.
pub fn filtered_tickets<'a>(
    view: &'a BoardView,
    column: &'a BoardColumn,
    chosen: &AssigneeFilter,
) -> Vec<&'a BoardTicket> {
    let mut shown = tickets(view, column);
    shown.retain(|ticket| matches(view, chosen, ticket));
    shown
}

/// "Showing X of Y tickets", while a filter is on.
pub fn shown_words(view: &BoardView, chosen: &AssigneeFilter) -> Option<String> {
    if *effective(view, chosen) == AssigneeFilter::Everyone {
        return None;
    }
    let columns = view.columns.iter();
    let shown: usize = columns
        .clone()
        .map(|c| filtered_tickets(view, c, chosen).len())
        .sum();
    let all: usize = columns.map(|c| tickets(view, c).len()).sum();
    Some(format!("Showing {shown} of {all} tickets"))
}

pub fn assignee_spoken(label: &str) -> String {
    format!("Assignee: {label}")
}

/// A ticket on its way to another column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moving {
    /// The statuses asked for: they say in which column the card stands meanwhile.
    pub to: Vec<String>,
    /// Core asks which of several statuses it is to be.
    pub asking: bool,
}

/// The tickets on their way, by board and key.
pub type Moves = BTreeMap<(u64, String), Moving>;

fn column_of(view: &BoardView, key: &str) -> Option<usize> {
    view.columns
        .iter()
        .position(|column| column.tickets.iter().any(|t| t.key == key))
}

/// Puts the ticket at the end of the column that has one of these statuses, unless it is there.
pub fn move_in(view: &mut BoardView, key: &str, to: &[String]) {
    let target = view
        .columns
        .iter()
        .position(|column| column.status_ids.iter().any(|id| to.contains(id)));
    let (Some(from), Some(target)) = (column_of(view, key), target) else {
        return;
    };
    if from != target {
        let tickets = &mut view.columns[from].tickets;
        if let Some(at) = tickets.iter().position(|t| t.key == key) {
            let ticket = tickets.remove(at);
            view.columns[target].tickets.push(ticket);
        }
    }
}

/// The board as the page shows it: the tickets on their way stand in their new column.
pub fn placed<'a>(view: &'a BoardView, moves: &Moves) -> Cow<'a, BoardView> {
    let mut shown = Cow::Borrowed(view);
    for ((board, key), moving) in moves {
        if *board == view.id {
            move_in(shown.to_mut(), key, &moving.to);
        }
    }
    shown
}

/// The columns a ticket can be moved to.
pub fn move_targets<'a>(view: &'a BoardView, key: &str) -> Vec<&'a BoardColumn> {
    let Some(from) = column_of(view, key) else {
        return Vec::new();
    };
    view.columns
        .iter()
        .enumerate()
        .filter(|(at, column)| *at != from && !column.status_ids.is_empty())
        .map(|(_, column)| column)
        .collect()
}

/// Core's own sentence: a refused move is a conflict, but nothing was "already decided".
pub fn move_problem(error: &RpcError) -> String {
    match error {
        RpcError::Rpc { message, .. } => message.clone(),
        other => other.user_message(),
    }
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
