//! The jump field: what is found in it, in what order, and what Return takes. The same rules as the
//! Mac app's (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 5).

use crate::agent_kinds::{self, Answers};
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
    /// The new agent sheet with this template chosen.
    NewFromTemplate(String),
    /// `key`: of the question that was listed, so that Yes never goes to another.
    AnswerYes {
        session_id: String,
        key: String,
    },
    Questions,
    RefreshInbox,
    CheckUpdates,
    SearchOldWork,
    Branches,
    /// The plan screen.
    Plan,
    Timeline,
    Logs,
    Finish(String),
    /// The name of a settings page.
    Settings(String),
    /// "What agents should know" of the project at this path.
    Teach(String),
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
    let typed = query.trim();
    let questions = open_questions(state);
    let agents = state.agents.values().map(|s| {
        let asks = questions.iter().any(|q| q.session_id == s.id);
        agent_entry(state, s, asks)
    });
    let new_agent = entry(
        "new",
        JumpGroup::Do,
        match typed {
            "" => "New agent".to_string(),
            task => format!("New agent: \u{201c}{task}\u{201d}"),
        },
        JumpAction::NewAgent {
            task: typed.to_string(),
        },
    );
    let mut acts = vec![];
    if !typed.is_empty() {
        for question in &questions {
            let Some(session) = state.agents.get(&question.session_id) else {
                continue;
            };
            let ask = &question.ask;
            // A waiting hook or the agent's server takes a permission; anything else is typed.
            let answers = agent_kinds::answers(agent_kinds::kind_of(session));
            let by_hook =
                matches!(answers, Answers::Hook | Answers::Api) && ask.kind == AskKind::Permission;
            // A permission whose parts are known only gets its Yes in the terminal.
            let yes_or_no = (ask.kind == AskKind::Permission && !ask.incomplete)
                || (ask.kind == AskKind::Message && ask.yes_no);
            if answers == Answers::Unknown
                || !yes_or_no
                || !state.answers_supported
                || !(by_hook || can_type(&session.id))
            {
                continue;
            }
            let mut yes = entry(
                &format!("yes-{}", question.id()),
                JumpGroup::Do,
                format!("Answer Yes to {}", agent_title(session, state)),
                JumpAction::AnswerYes {
                    session_id: session.id.clone(),
                    key: ask.key.clone(),
                },
            );
            yes.detail = shown_key(session, state).unwrap_or_default();
            yes.command = ask.detail.clone().or_else(|| ask.text.clone());
            yes.command.get_or_insert_with(|| ask.title.clone());
            yes.words = format!("{} {}", yes.title, yes.detail).to_lowercase();
            yes.latest = question.since;
            acts.push(yes);
        }
    }
    let mut act = |id: &str, title: &str, action| {
        acts.push(entry(id, JumpGroup::Do, title.to_string(), action));
    };
    if !questions.is_empty() || !typed.is_empty() {
        act("questions", "Questions", JumpAction::Questions);
    }
    act("refresh", "Refresh Inbox", JumpAction::RefreshInbox);
    if !typed.is_empty() {
        for session in state.agents.values() {
            if session.state != SessionState::Done
                && session.workspace_kind != WorkspaceKind::Scratch
            {
                act(
                    &format!("finish-{}", session.id),
                    &format!("Finish {}", agent_title(session, state)),
                    JumpAction::Finish(session.id.clone()),
                );
            }
        }
    }
    if crate::search::supported(&state.capabilities) {
        act("search", "Search old work", JumpAction::SearchOldWork);
    }
    if state.has(switchyard_proto::CAPABILITY_BRANCHES) {
        act("branches", "Branches of all agents", JumpAction::Branches);
    }
    if crate::plan::supported(&state.capabilities) {
        act("plan", "Plan", JumpAction::Plan);
    }
    if crate::timeline::supported(&state.capabilities) {
        act("timeline", "Timeline", JumpAction::Timeline);
    }
    if crate::logs::supported(&state.capabilities) {
        act("logs", "Logs", JumpAction::Logs);
    }
    act("updates", "Check for updates", JumpAction::CheckUpdates);

    if typed.is_empty() {
        // Those that ask, then the last used.
        let all: Vec<JumpEntry> = agents.collect();
        let mut shown: Vec<JumpEntry> = all.iter().filter(|e| e.asks).cloned().collect();
        shown.sort_by_key(|e| std::cmp::Reverse(e.latest));
        shown.extend(recent.iter().filter_map(|id| {
            all.iter()
                .find(|e| !e.asks && e.action == JumpAction::Agent(id.clone()))
                .cloned()
        }));
        shown.truncate(PER_GROUP);
        shown.push(new_agent);
        shown.extend(acts);
        return shown;
    }

    let mut candidates: Vec<JumpEntry> = agents.collect();
    candidates.extend(state.inbox.iter().filter(|i| !i.dismissed).map(|item| {
        let mut found = entry(
            &format!("inbox-{}", item.id),
            JumpGroup::Inbox,
            item.title.clone(),
            JumpAction::Inbox(item.id.clone()),
        );
        found.detail = readable_id(item);
        found.words = format!("{} {} {:?}", item.title, found.detail, item.source).to_lowercase();
        found.latest = item.updated_at;
        found
    }));
    candidates.extend(acts);
    for template in state
        .templates
        .loaded()
        .into_iter()
        .flat_map(|list| list.iter())
    {
        candidates.push(entry(
            &format!("template-{}", template.id),
            JumpGroup::Do,
            format!("New agent: {}", template.name),
            JumpAction::NewFromTemplate(template.id.clone()),
        ));
    }
    for path in crate::teach::projects(state) {
        let title = crate::grouping::project_title(state, &path);
        candidates.push(entry(
            &format!("teach-{path}"),
            JumpGroup::Do,
            format!("What agents should know: {title}"),
            JumpAction::Teach(path),
        ));
    }
    candidates.extend(settings.iter().map(|(name, title)| {
        let mut page = entry(
            &format!("settings-{name}"),
            JumpGroup::Settings,
            title.to_string(),
            JumpAction::Settings(name.to_string()),
        );
        page.words = format!("settings {title}").to_lowercase();
        page
    }));

    let words: Vec<String> = typed
        .to_lowercase()
        .split_whitespace()
        .map(Into::into)
        .collect();
    candidates.retain(|e| words.iter().all(|w| e.words.contains(w.as_str())));
    candidates.sort_by_cached_key(|e| {
        let middle = words.iter().any(|w| !starts_a_word(w, &e.words));
        (
            e.group,
            middle,
            !e.asks,
            std::cmp::Reverse(e.latest),
            e.title.to_lowercase(),
        )
    });
    let mut shown: Vec<JumpEntry> = vec![];
    for group in [
        JumpGroup::Agents,
        JumpGroup::Inbox,
        JumpGroup::Do,
        JumpGroup::Settings,
    ] {
        // "New agent" is always offered, after whatever matches: a word typed for something else
        // never starts an agent.
        let most = PER_GROUP - usize::from(group == JumpGroup::Do);
        shown.extend(
            candidates
                .iter()
                .filter(|e| e.group == group)
                .take(most)
                .cloned(),
        );
        if group == JumpGroup::Do {
            shown.push(new_agent.clone());
        }
    }
    shown
}

fn entry(id: &str, group: JumpGroup, title: String, action: JumpAction) -> JumpEntry {
    JumpEntry {
        id: id.to_string(),
        group,
        words: title.to_lowercase(),
        title,
        detail: String::new(),
        command: None,
        action,
        asks: false,
        latest: DateTime::default(),
    }
}

fn agent_entry(state: &AppState, session: &Session, asks: bool) -> JumpEntry {
    let name = agent_title(session, state);
    let key = shown_key(session, state);
    let folder = session
        .repo_path
        .as_deref()
        .and_then(|path| path.trim_end_matches('/').rsplit('/').next())
        .map(str::to_string);
    let item = session
        .source_item_id
        .as_ref()
        .and_then(|id| state.inbox.iter().find(|i| &i.id == id));
    let words = [
        Some(name.clone()),
        key.clone(),
        folder.clone(),
        session.branch.clone(),
        item.map(|i| i.title.clone()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();
    let mut found = entry(
        &format!("agent-{}", session.id),
        JumpGroup::Agents,
        name,
        JumpAction::Agent(session.id.clone()),
    );
    found.detail = [key, folder]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    found.words = words;
    found.asks = asks;
    found.latest = session.last_event_at.unwrap_or(session.created_at);
    found
}

fn starts_a_word(typed: &str, text: &str) -> bool {
    text.match_indices(typed).any(|(at, _)| {
        text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric())
    })
}

/// What Return takes when nothing was chosen: the first entry that is not "New agent".
pub fn preferred(results: &[JumpEntry]) -> Option<usize> {
    results
        .iter()
        .position(|e| !matches!(e.action, JumpAction::NewAgent { .. }))
        .or((!results.is_empty()).then_some(0))
}

#[cfg(test)]
mod tests;
