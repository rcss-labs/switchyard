//! How far each agent is (docs/api.md, "Progress"): the lines of a row and the step lists of the
//! one agent that is shown. Every text is the agent's: plain text, never markup.

use crate::questions::finished_turn;
use crate::state::AppState;
use chrono::{DateTime, Utc};
use std::collections::BTreeSet;
use switchyard_proto::*;

/// Above this many steps the done ones of a list fold into one line.
pub const FOLD_ABOVE: usize = 12;

/// What a row shows besides its name and state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowProgress {
    /// The step in progress, else the last action.
    pub line: Option<String>,
    /// Since when it works on the present message.
    pub since: Option<DateTime<Utc>>,
    /// Done of total; only with a list.
    pub bar: Option<(u32, u32)>,
}

/// `None` for an agent that does not work: an ended one is never shown as running.
pub fn row(session: &Session) -> Option<RowProgress> {
    let progress = session.progress.as_ref()?;
    let running = session.state == SessionState::Running;
    let asks = session.state == SessionState::WaitingOnMe && !finished_turn(session);
    if !running && !asks {
        return None;
    }
    Some(RowProgress {
        // One that waits shows its question in place of the line.
        line: running
            .then(|| {
                progress
                    .current
                    .clone()
                    .or_else(|| progress.activity.clone())
            })
            .flatten(),
        since: progress.working_since.filter(|_| running),
        bar: (progress.has_list && progress.total > 0).then_some((progress.done, progress.total)),
    })
}

/// "<1 min", "18 min", "1 h 5 min".
pub fn elapsed(since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    match (now - since).num_minutes() {
        m if m < 1 => "<1 min".into(),
        m if m < 60 => format!("{m} min"),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListView {
    pub worker: String,
    /// The subagent's kind; `None` for the agent's own list.
    pub heading: Option<String>,
    pub steps: Vec<ProgressStep>,
    /// Done steps that are not shown.
    pub folded: usize,
    /// Steps of the list that Core does not send.
    pub more: usize,
}

/// The step lists of one agent, read when it is shown and again when its progress changed.
#[derive(Debug, Default)]
pub struct Steps {
    shown: Option<String>,
    read: Option<Progress>,
    lists: Vec<ProgressList>,
    unfolded: BTreeSet<String>,
    asked: u64,
    taken: u64,
    /// The agent does not work: no step of it is shown as running.
    over: bool,
}

impl Steps {
    /// The agent on screen now, as Core's session says it is. A ticket when its lists are to be
    /// asked for.
    pub fn watch(&mut self, session: Option<&Session>) -> Option<u64> {
        let id = session.map(|s| s.id.clone());
        let progress = session.and_then(|s| s.progress.clone());
        self.over = session.and_then(row).is_none();
        if id == self.shown {
            // The time of the last action changes all the time and changes no list.
            let same = |p: &Option<Progress>| {
                p.as_ref()
                    .map(|p| (p.done, p.total, p.current.clone(), p.has_list))
            };
            if same(&progress) == same(&self.read) {
                return None;
            }
        } else {
            self.shown = id;
            self.lists.clear();
            self.unfolded.clear();
            // Answers for the agent before are not taken.
            self.taken = self.asked;
        }
        self.read = progress;
        self.shown.as_ref()?;
        self.read.as_ref()?;
        self.asked += 1;
        Some(self.asked)
    }

    /// The answer of `sessions.progress`; a failed read keeps what was read before.
    pub fn answered(&mut self, ticket: u64, lists: Option<SessionProgress>) {
        let Some(lists) = lists else {
            return;
        };
        if ticket > self.taken {
            self.taken = ticket;
            self.lists = lists.lists;
        }
    }

    /// Shows the done steps of one list again.
    pub fn unfold(&mut self, worker: &str) {
        self.unfolded.insert(worker.to_string());
    }

    /// The lists of the agent `watch` named; `total` is its session's count of the main list.
    pub fn lists(&self, total: u32) -> Vec<ListView> {
        self.lists
            .iter()
            .filter(|list| !list.steps.is_empty())
            .map(|list| {
                let main = list.worker == "main";
                let done = list
                    .steps
                    .iter()
                    .filter(|s| s.state == StepState::Done)
                    .count();
                let fold = list.steps.len() > FOLD_ABOVE
                    && done > 0
                    && !self.unfolded.contains(&list.worker);
                ListView {
                    worker: list.worker.clone(),
                    heading: (!main)
                        .then(|| list.role.clone().unwrap_or_else(|| "Subagent".into())),
                    steps: list
                        .steps
                        .iter()
                        .filter(|s| !fold || s.state != StepState::Done)
                        .cloned()
                        .map(|mut step| {
                            if self.over && step.state == StepState::InProgress {
                                step.state = StepState::Pending;
                            }
                            step
                        })
                        .collect(),
                    folded: if fold { done } else { 0 },
                    more: if main {
                        (total as usize).saturating_sub(list.steps.len())
                    } else {
                        0
                    },
                }
            })
            .collect()
    }
}

/// "No agent keeps a step list": the setting is off and no running agent has one.
pub fn off_hint(state: &AppState) -> bool {
    let switched_off = state.settings.as_ref().is_some_and(|s| !s.step_lists);
    let mut running = state
        .agents
        .values()
        .filter(|s| s.state == SessionState::Running)
        .peekable();
    state.has(CAPABILITY_PROGRESS)
        && switched_off
        && running.peek().is_some()
        && running.all(|s| !s.progress.as_ref().is_some_and(|p| p.has_list))
}

#[cfg(test)]
mod tests;
