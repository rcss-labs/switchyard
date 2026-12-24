//! The words and the order of "Branches of all agents". Every text is from outside: plain.

use crate::copies::visible;
use crate::state::AppState;
use crate::viewmodel::{agent_title, relative_time, state_label};
use chrono::{DateTime, Utc};
use switchyard_proto::*;

/// Which heading the rows are ordered by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    NeedsYou,
    Agent,
    Branch,
    Behind,
    LastCommit,
}

impl Sort {
    pub const ALL: [Sort; 5] = [
        Sort::NeedsYou,
        Sort::Agent,
        Sort::Branch,
        Sort::Behind,
        Sort::LastCommit,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Sort::NeedsYou => "Needs you",
            Sort::Agent => "Agent",
            Sort::Branch => "Branch",
            Sort::Behind => "Behind",
            Sort::LastCommit => "Last commit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoView {
    /// What `branches.fetch` takes.
    pub repo: String,
    pub host: Option<String>,
    pub title: String,
    pub fetched: String,
    pub fetching: bool,
    pub error: Option<String>,
    pub rows: Vec<BranchView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchView {
    pub session_id: String,
    pub agent: String,
    pub state: &'static str,
    pub branch: String,
    /// Against the base branch; the fixed places of a row, with the next two.
    pub base: String,
    pub behind: bool,
    pub pushed: String,
    pub unpushed: bool,
    pub uncommitted: String,
    /// What to watch for, each said in the warning colour.
    pub warnings: Vec<String>,
    pub commit: Option<String>,
    pub pull: Option<String>,
    /// The name to copy, as it is.
    pub copy: Option<String>,
    pub needs_you: bool,
}

impl BranchView {
    pub fn facts(&self) -> String {
        let places = [&self.base, &self.pushed, &self.uncommitted];
        let all = places.into_iter().chain(&self.warnings);
        let said: Vec<&str> = all.map(String::as_str).filter(|w| !w.is_empty()).collect();
        said.join("; ")
    }
}

fn needs_you(row: &BranchRow) -> bool {
    row.behind.is_some_and(|n| n > 0)
        || row.unpushed.is_some_and(|n| n > 0)
        || row.in_progress.is_some()
        || (!row.has_remote && row.branch.is_some())
}

/// A row of a worktree that did not answer has nothing but its agent.
fn silent(row: &BranchRow) -> bool {
    row.branch.is_none() && row.head.is_none() && row.changed.is_none() && row.ahead.is_none()
}

fn name_of(state: &AppState, id: &str) -> String {
    match state.agents.get(id) {
        Some(session) => visible(&agent_title(session, state)),
        None => "an agent that was removed".into(),
    }
}

/// Against the base, not pushed, uncommitted, and what to watch for.
fn places(
    state: &AppState,
    row: &BranchRow,
    base: Option<&str>,
) -> (String, String, String, Vec<String>) {
    if silent(row) {
        return ("not known".into(), String::new(), String::new(), vec![]);
    }
    let base = base.map(|b| format!(" {}", visible(b))).unwrap_or_default();
    let against = base.as_str();
    let ahead_behind = match (row.ahead, row.behind) {
        (Some(ahead), Some(behind)) => format!("{ahead} ahead, {behind} behind{against}"),
        (Some(ahead), None) => format!("{ahead} ahead, behind{against}: not known"),
        (None, Some(behind)) => format!("ahead: not known, {behind} behind{against}"),
        (None, None) if against.is_empty() => "ahead and behind: not known".into(),
        (None, None) => format!("ahead and behind{against}: not known"),
    };
    let pushed = match row.unpushed {
        _ if !row.has_remote => "not pushed at all".into(),
        Some(0) => "all pushed".into(),
        Some(n) => format!("{n} not pushed"),
        None => "not pushed: not known".into(),
    };
    let uncommitted = match (row.changed, row.untracked) {
        (Some(0), Some(0)) => "nothing uncommitted".into(),
        (Some(changed), Some(new)) => format!("{changed} changed, {new} new"),
        (Some(changed), None) => format!("{changed} changed, new files: not known"),
        (None, Some(new)) => format!("changed files: not known, {new} new"),
        (None, None) => "changes: not known".into(),
    };
    let mut facts = vec![];
    facts.extend(row.in_progress.as_deref().map(visible));
    if !row.same_branch_as.is_empty() {
        let names: Vec<String> = row
            .same_branch_as
            .iter()
            .map(|id| name_of(state, id))
            .collect();
        facts.push(format!("same branch as {}", names.join(", ")));
    }
    if let Some(id) = &row.merged_by {
        facts.push(format!(
            "already merged by the pull request of {}",
            name_of(state, id)
        ));
    }
    (ahead_behind, pushed, uncommitted, facts)
}

fn pull_words(pull: &BranchPull) -> String {
    let state = match pull.state {
        PullState::Open => "open",
        PullState::Draft => "a draft",
        PullState::Merged => "merged",
        PullState::Closed => "closed",
    };
    format!("#{} {state}", pull.number)
}

fn row_view(
    state: &AppState,
    row: &BranchRow,
    base: Option<&str>,
    now: DateTime<Utc>,
) -> BranchView {
    let branch = match (&row.branch, &row.head) {
        (Some(branch), _) => visible(branch),
        (None, Some(head)) => format!("no branch, at {}", visible(head)),
        (None, None) => "branch: not known".into(),
    };
    let (base, pushed, uncommitted, warnings) = places(state, row, base);
    BranchView {
        session_id: row.session_id.clone(),
        agent: name_of(state, &row.session_id),
        state: state
            .agents
            .get(&row.session_id)
            .map_or("", |s| state_label(s.state)),
        branch,
        base,
        behind: row.behind.is_some_and(|n| n > 0),
        pushed,
        unpushed: !silent(row) && (row.unpushed.is_some_and(|n| n > 0) || !row.has_remote),
        uncommitted,
        warnings,
        commit: row.last_commit.as_ref().map(|c| {
            format!(
                "{} \u{b7} {}",
                visible(&c.subject),
                relative_time(c.at, now)
            )
        }),
        pull: row.pull.as_ref().map(pull_words),
        copy: row.branch.clone(),
        needs_you: needs_you(row),
    }
}

/// What the screen says when it has no rows. An empty answer before Core has read anything is not
/// "no branch".
pub fn nothing(state: &AppState) -> Option<&'static str> {
    let part = &state.insight.branches;
    match &part.value {
        None if part.error.is_some() => None,
        Some(list) if !list.repos.is_empty() => None,
        Some(list) if !list.reading => Some("No agent has a branch."),
        _ => Some("Reading the branches\u{2026}"),
    }
}

/// The repositories by name, each with its rows in the order of `sort`.
pub fn view(state: &AppState, now: DateTime<Utc>, sort: Sort) -> Vec<RepoView> {
    let Some(branches) = &state.insight.branches.value else {
        return vec![];
    };
    let mut repos: Vec<&RepoBranches> = branches.repos.iter().collect();
    repos.sort_by_key(|r| (r.name.to_lowercase(), r.host.clone()));
    repos
        .into_iter()
        .map(|repo| {
            let mut rows: Vec<(&BranchRow, BranchView)> = repo
                .rows
                .iter()
                .map(|r| (r, row_view(state, r, repo.base.as_deref(), now)))
                .collect();
            rows.sort_by_cached_key(|(row, view)| {
                let first = match sort {
                    Sort::NeedsYou => (i64::from(!view.needs_you), String::new()),
                    Sort::Agent => (0, view.agent.to_lowercase()),
                    Sort::Branch => (0, view.branch.to_lowercase()),
                    // The most behind first; not known last.
                    Sort::Behind => (-row.behind.map_or(-1, i64::from), String::new()),
                    Sort::LastCommit => (
                        -row.last_commit.as_ref().map_or(0, |c| c.at.timestamp()),
                        String::new(),
                    ),
                };
                (first, view.agent.to_lowercase())
            });
            let name = visible(&repo.name);
            let problem = state
                .insight
                .fetch_problems
                .get(&(repo.repo.clone(), repo.host.clone()));
            RepoView {
                repo: repo.repo.clone(),
                host: repo.host.clone(),
                title: match &repo.host {
                    Some(host) => format!("{name} on {}", visible(host)),
                    None => name,
                },
                fetched: match repo.fetched_at {
                    Some(at) => format!("Remote as of the last fetch, {}.", relative_time(at, now)),
                    None => "The remote was never fetched here.".into(),
                },
                fetching: repo.fetching
                    || state
                        .insight
                        .is_fetching(&(repo.repo.clone(), repo.host.clone())),
                error: problem
                    .cloned()
                    .or_else(|| repo.error.as_deref().map(visible)),
                rows: rows.into_iter().map(|r| r.1).collect(),
            }
        })
        .collect()
}
