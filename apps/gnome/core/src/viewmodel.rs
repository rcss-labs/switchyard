//! Pure view logic: labels, grouping, banners, filters and number formatting.
//! The UI says "agent", never "session" (design 0); every user-facing string lives here or in the views.

use crate::agent_kinds::{self, Kind};
use crate::api_types::Credential;
use crate::connectors::clean_server;
use crate::grouping::{sections, Grouping};
use crate::questions::finished_turn;
use crate::state::{AppState, Programs};
use chrono::{DateTime, Utc};
use switchyard_proto::*;

pub fn state_label(state: SessionState) -> &'static str {
    match state {
        SessionState::Preparing => "Preparing",
        SessionState::WaitingOnMe => "Waiting on me",
        SessionState::Review => "Review",
        SessionState::Done => "Done",
        SessionState::Failed => "Failed",
        _ => "Running",
    }
}

pub fn waiting_reason_label(reason: WaitingReason) -> &'static str {
    match reason {
        WaitingReason::Question => "Finished, your turn",
        WaitingReason::Terminal => "Asks something in its terminal",
        WaitingReason::Interrupted => "Stopped in the middle of its work",
    }
}

/// The name Core gave the kind.
pub fn agent_kind_label(kind: impl Into<Kind>) -> &'static str {
    agent_kinds::name(kind.into())
}

pub fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Jira => "Jira",
        SourceKind::Github => "GitHub",
        SourceKind::Slack => "Slack",
        SourceKind::Yumdrake => "Yumdrake",
        SourceKind::Aws => "AWS",
    }
}

pub fn workspace_kind_label(kind: WorkspaceKind) -> &'static str {
    match kind {
        WorkspaceKind::Worktree => "Repo and worktree",
        WorkspaceKind::Folder => "Existing folder",
        WorkspaceKind::Scratch => "Scratch folder",
    }
}

pub fn host_status_label(status: HostStatus) -> &'static str {
    match status {
        HostStatus::Connected => "Connected",
        HostStatus::Connecting => "Connecting",
        HostStatus::Disconnected => "Disconnected",
        HostStatus::NeedsUpdate => "Update Switchyard on this computer",
    }
}

/// What to tell the owner under a host that needs an update. Core sends the command; nothing is
/// built here, so that every app says the same.
pub fn host_update_text(host: &Host) -> Option<String> {
    let command = host.update_command.as_deref().filter(|c| !c.is_empty())?;
    Some(format!("Run this on this computer:\n{command}"))
}

/// The stores a credential can be given here: what Core calls each and what the owner reads.
pub const CREDENTIAL_STORES: [(&str, &str); 4] = [
    ("secret_service", "GNOME Keyring"),
    ("aws_secrets_manager", "AWS Secrets Manager"),
    ("one_password", "1Password"),
    ("aws_role", "AWS role"),
];

/// The name of a store, also of one that is only shown because a stored credential has it.
pub fn credential_store_label(kind: &str) -> String {
    if let Some((_, label)) = CREDENTIAL_STORES.iter().find(|(k, _)| *k == kind) {
        return label.to_string();
    }
    match kind {
        "keychain" => "Keychain",
        "kwallet" => "KDE Wallet",
        "env" => "Environment",
        other => other,
    }
    .to_string()
}

/// What a credential's reference is, per store.
pub fn reference_title(kind: &str) -> &'static str {
    match kind {
        "secret_service" | "keychain" | "kwallet" => "Item name (empty: the credential's name)",
        "aws_secrets_manager" => "Secret name or ARN (name#key picks one key)",
        "one_password" => "op:// path",
        "aws_role" => "Role ARN",
        _ => "Reference",
    }
}

/// Store and environment variable of a credential, as one line.
pub fn credential_line(credential: &Credential) -> String {
    let store = credential_store_label(&credential.kind);
    match &credential.env_var {
        Some(variable) => format!("{store} - {variable}"),
        None => store,
    }
}

pub fn rule_scope_label(scope: RuleScope) -> &'static str {
    match scope {
        RuleScope::Global => "Global",
        RuleScope::Repo => "Repository",
        RuleScope::Folder => "Folder",
    }
}

/// Sidebar groups, in display order (design 12.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    WaitingOnMe,
    Running,
    Review,
    Failed,
    Done,
}

impl Group {
    pub const ALL: [Group; 5] = [
        Group::WaitingOnMe,
        Group::Running,
        Group::Review,
        Group::Failed,
        Group::Done,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Group::WaitingOnMe => "Waiting on me",
            Group::Running => "Running",
            Group::Review => "Review",
            Group::Failed => "Failed",
            Group::Done => "Done",
        }
    }
}

/// Failed agents get their own group, shown only while there is one.
pub fn group_of(state: SessionState) -> Group {
    match state {
        SessionState::WaitingOnMe => Group::WaitingOnMe,
        SessionState::Review => Group::Review,
        SessionState::Failed => Group::Failed,
        SessionState::Done => Group::Done,
        _ => Group::Running,
    }
}

/// The short key shown first in an agent's header: the ticket id when there is one.
pub fn agent_key(session: &Session, state: &AppState) -> String {
    linked_item(session, state)
        .map(readable_id)
        .unwrap_or_else(|| session.id.chars().take(8).collect())
}

/// The ticket or pull request of an agent, or its Slack channel, as lists show it. None without one.
pub fn shown_key(session: &Session, state: &AppState) -> Option<String> {
    linked_item(session, state).map(readable_id)
}

/// The agent's name as lists show it. Slack's ids at its start, which nobody reads, are left out.
pub fn agent_title(session: &Session, state: &AppState) -> String {
    let rest = linked_item(session, state)
        .filter(|item| item.source == SourceKind::Slack)
        .and_then(|item| session.name.strip_prefix(&item.external_id))
        .map(|rest| rest.trim_start_matches([' ', ':', '·', '-']))
        .filter(|rest| !rest.is_empty());
    rest.unwrap_or(&session.name).to_string()
}

fn linked_item<'a>(session: &Session, state: &'a AppState) -> Option<&'a SourceItem> {
    let id = session.source_item_id.as_ref()?;
    state.inbox.iter().find(|i| &i.id == id)
}

/// What names an item for a person: a ticket, pull request or run by its number; a Slack message has
/// only ids that nobody reads, so by its channel.
pub fn readable_id(item: &SourceItem) -> String {
    match item.source {
        SourceKind::Jira | SourceKind::Github => return item.external_id.clone(),
        // `HOST[:PORT]/USER/NUMBER`: only the number means anything to a person.
        SourceKind::Yumdrake => {
            let number = item.external_id.rsplit('/').next().unwrap_or_default();
            return format!("#{number}");
        }
        SourceKind::Slack => {}
        // The id holds an account number, and nothing a person knows the item by.
        SourceKind::Aws => return source_kind_label(item.source).into(),
    }
    item.detail
        .iter()
        .flat_map(|detail| &detail.facts)
        .find(|fact| fact.label == "Channel")
        .map_or_else(|| "Slack".into(), |fact| fact.text.clone())
}

/// "Jira DEMO-142", "Slack #platform", "Slack".
pub fn item_name(item: &SourceItem) -> String {
    let kind = source_kind_label(item.source);
    match readable_id(item) {
        id if id == kind => id,
        id => format!("{kind} {id}"),
    }
}

/// "Manual" for a blank agent, else the linked item's title.
pub fn source_label(session: &Session, state: &AppState) -> String {
    match &session.source_item_id {
        None => "Manual".into(),
        Some(_) => linked_item(session, state)
            .map(item_name)
            .unwrap_or_else(|| "Linked item".into()),
    }
}

pub fn source_url(session: &Session, state: &AppState) -> Option<String> {
    let id = session.source_item_id.as_ref()?;
    state
        .inbox
        .iter()
        .find(|i| &i.id == id)
        .map(|i| i.url.clone())
}

pub fn matches_search(session: &Session, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    [
        Some(session.name.as_str()),
        Some(session.id.as_str()),
        session.branch.as_deref(),
        session.source_item_id.as_deref(),
        Some(agent_kind_label(agent_kinds::kind_of(session))),
        Some(session.host.as_str()),
    ]
    .into_iter()
    .flatten()
    .any(|field| field.to_lowercase().contains(&query))
}

/// As `matches_search`, and an agent of a Yumdrake run by its number, which its name need not hold.
pub fn matches_agent(session: &Session, state: &AppState, search: &str) -> bool {
    let run = linked_item(session, state).filter(|i| i.source == SourceKind::Yumdrake);
    matches_search(session, search) || run.is_some_and(|i| readable_id(i).contains(search.trim()))
}

/// The sidebar list: only groups that have agents, newest first inside a group.
pub fn sidebar_groups<'a>(state: &'a AppState, search: &str) -> Vec<(Group, Vec<&'a Session>)> {
    Group::ALL
        .iter()
        .filter_map(|&group| {
            let mut agents: Vec<&Session> = state
                .agents
                .values()
                .filter(|s| group_of(s.state) == group && matches_agent(s, state, search))
                .collect();
            // Newest first; finished turns below those that ask.
            agents.sort_by_key(|s| (finished_turn(s), std::cmp::Reverse(s.created_at)));
            (!agents.is_empty()).then_some((group, agents))
        })
        .collect()
}

/// Done or failed, and a Core that can take it off the list.
pub fn can_remove(state: &AppState, session: &Session) -> bool {
    state.remove_supported != Some(false)
        && matches!(session.state, SessionState::Done | SessionState::Failed)
}

/// The agents of the Done group as the sidebar shows them now (the search narrows it).
pub fn finished_agent_ids(state: &AppState, search: &str) -> Vec<String> {
    sidebar_groups(state, search)
        .into_iter()
        .filter(|(group, _)| *group == Group::Done)
        .flat_map(|(_, agents)| agents.into_iter().map(|s| s.id.clone()))
        .collect()
}

/// Which agent to show after `removed` went off the list while `selected` was open: the next one
/// below in the sidebar, else the one above. None when nothing is left.
pub fn next_after_removal(
    state: &AppState,
    grouping: Grouping,
    selected: &str,
    removed: &[String],
) -> Option<String> {
    let order: Vec<&str> = sections(state, "", grouping)
        .into_iter()
        .flat_map(|section| section.agents.into_iter().map(|s| s.id.as_str()))
        .collect();
    let index = order.iter().position(|id| *id == selected)?;
    let kept = |id: &str| !removed.iter().any(|r| r == id);
    order[index + 1..]
        .iter()
        .find(|id| kept(id))
        .or_else(|| order[..index].iter().rev().find(|id| kept(id)))
        .map(|id| id.to_string())
}

/// The words of the one confirmation. Names are plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalPrompt {
    pub title: String,
    pub message: String,
    pub button: String,
}

/// `folder_exists` says whether the folder of a local session is still on this computer.
pub fn removal_prompt(
    sessions: &[&Session],
    folder_exists: &dyn Fn(&Session) -> bool,
) -> RemovalPrompt {
    let folders: Vec<&Session> = sessions
        .iter()
        .copied()
        .filter(|s| !s.path.is_empty() && (s.host != LOCAL_HOST || folder_exists(s)))
        .collect();
    if let [only] = sessions {
        let mut message = "Its files are not deleted.".to_string();
        if let Some(folder) = folders.first() {
            if folder.host == LOCAL_HOST {
                message.push_str(&format!(" The folder stays at {}.", folder.path));
            } else {
                message.push_str(&format!(
                    " The folder stays on {} at {}.",
                    folder.host, folder.path
                ));
            }
        }
        return RemovalPrompt {
            title: format!("Remove \"{}\" from the list?", only.name),
            message,
            button: "Remove from list".into(),
        };
    }
    let mut message = "Their files are not deleted.".to_string();
    match folders.as_slice() {
        [] => {}
        [one] => message.push_str(&format!(" The folder stays at {}.", one.path)),
        many => message.push_str(&format!(" The {} folders stay where they are.", many.len())),
    }
    RemovalPrompt {
        title: format!("Remove {} finished agents from the list?", sessions.len()),
        message,
        button: format!("Remove {} from list", sessions.len()),
    }
}

pub fn group_count(state: &AppState, group: Group) -> usize {
    state
        .agents
        .values()
        .filter(|s| group_of(s.state) == group)
        .count()
}

/// The single banner row of an agent, only when it needs something (design 12.1).
#[derive(Debug, Clone, PartialEq)]
pub enum Banner {
    /// Switchyard cannot see what the agent does; Core says it.
    Blind(String),
    Question,
    Failed,
    Preparing,
    Review {
        pr_url: String,
    },
    /// The run ended in the middle of a turn (the app quit, the connection dropped): the agent waits
    /// for Continue, because a command may have run halfway and the owner decides.
    Interrupted,
    /// The agent asks something in its own terminal (a permission, a question, a login): answered
    /// there. Names the program as the owner knows it.
    AskingInTerminal {
        agent: &'static str,
    },
}

/// The names of other agents as one plain line: at most three, then how many more.
fn names_line(names: &[String]) -> String {
    let names: Vec<String> = names
        .iter()
        .map(|n| crate::suggest::plain_line(n))
        .filter(|n| !n.is_empty())
        .collect();
    let mut shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 3 {
        shown.push_str(&format!(" and {} more", names.len() - 3));
    }
    shown
}

/// The same for a new agent whose folder others already have. Nothing is blocked.
pub fn session_other_agents_line(names: &[String]) -> Option<String> {
    let list = names_line(names);
    if list.is_empty() {
        return None;
    }
    let lead = if names.len() == 1 {
        "Another agent works in this folder too"
    } else {
        "Other agents work in this folder too"
    };
    Some(format!("{lead}: {list}"))
}

/// Who opened an agent that no app opened: its agent by name, or another program.
pub fn opened_by_line(session: &Session) -> Option<String> {
    let opened = session.opened_by.as_ref()?;
    match &opened.agent {
        Some(name) => {
            let name = crate::suggest::plain_line(name);
            (!name.is_empty()).then(|| format!("Opened by the agent {name}"))
        }
        None => Some("Not opened in the app".to_string()),
    }
}

/// The lines under the page of an agent: what its kind does without asking, then who opened it.
pub fn agent_notes(session: &Session) -> Option<String> {
    let lines: Vec<String> = agent_kinds::asks_less(agent_kinds::kind_of(session))
        .into_iter()
        .chain(opened_by_line(session))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub fn banner_for(session: &Session) -> Option<Banner> {
    let asking = || Banner::AskingInTerminal {
        agent: agent_kind_label(agent_kinds::kind_of(session)),
    };
    if session.waiting_reason == Some(WaitingReason::Interrupted) {
        return Some(Banner::Interrupted);
    }
    // Core's reason for a session that goes on, as written. A finished one keeps the reason of an old failure.
    if let Some(reason) = session.failure_reason.as_deref().filter(|_| {
        matches!(
            session.state,
            SessionState::Running | SessionState::WaitingOnMe
        )
    }) {
        return Some(Banner::Blind(reason.into()));
    }
    match session.waiting_reason {
        Some(WaitingReason::Question) => return Some(Banner::Question),
        Some(WaitingReason::Terminal) => return Some(asking()),
        _ => {}
    }
    match session.state {
        SessionState::WaitingOnMe => Some(asking()),
        SessionState::Failed => Some(Banner::Failed),
        SessionState::Preparing => Some(Banner::Preparing),
        SessionState::Review => session
            .pr_url
            .clone()
            .map(|pr_url| Banner::Review { pr_url }),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InboxFilter {
    pub source: Option<SourceKind>,
    pub unseen_only: bool,
    pub show_dismissed: bool,
}

pub fn filter_inbox<'a>(
    items: &'a [SourceItem],
    filter: &InboxFilter,
    search: &str,
) -> Vec<&'a SourceItem> {
    let query = search.trim().to_lowercase();
    let mut list: Vec<&SourceItem> = items
        .iter()
        .filter(|i| filter.source.is_none_or(|s| i.source == s))
        .filter(|i| !filter.unseen_only || !i.seen)
        .filter(|i| filter.show_dismissed || !i.dismissed)
        .filter(|i| {
            query.is_empty()
                || i.title.to_lowercase().contains(&query)
                || i.external_id.to_lowercase().contains(&query)
                || readable_id(i).to_lowercase().contains(&query)
        })
        .collect();
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    list
}

/// What "Dismiss all" acts on: those of the shown items that are not dismissed yet.
pub fn dismissable_ids(shown: &[&SourceItem]) -> Vec<String> {
    shown
        .iter()
        .filter(|i| !i.dismissed)
        .map(|i| i.id.clone())
        .collect()
}

/// Heading and text of the question before `count` items are dismissed.
pub fn dismiss_all_question(count: usize) -> (String, &'static str) {
    let items = if count == 1 { "item" } else { "items" };
    (
        format!("Dismiss {count} {items}?"),
        "Only the items shown now are dismissed. You can still see them with Show dismissed.",
    )
}

pub fn format_tokens(count: u64) -> String {
    match count {
        0..=999 => count.to_string(),
        1_000..=999_999 => format!("{:.1}k", count as f64 / 1_000.0),
        _ => format!("{:.1}M", count as f64 / 1_000_000.0),
    }
}

/// Said over figures that stay on screen after the newest request failed.
pub fn stale_message(reason: &str) -> String {
    format!("These figures are old: Switchyard Core could not be asked again. {reason}")
}

pub fn format_cost(usd: f64) -> String {
    format!("${usd:.2}")
}

/// "cost unknown for a and b", or None when every model is priced.
pub fn unpriced_note(unpriced: &[String]) -> Option<String> {
    match unpriced {
        [] => None,
        [one] => Some(format!("cost unknown for {one}")),
        [rest @ .., last] => Some(format!("cost unknown for {} and {last}", rest.join(", "))),
    }
}

/// Cost text for one agent. Zero tokens priced as $0.00 would be a lie when the model has no price,
/// so a used-but-zero-cost agent shows the unpriced note instead.
pub fn agent_cost_label(usage: &TokenUsage, unpriced: &[String]) -> String {
    let used = usage.input_tokens
        + usage.output_tokens
        + usage.cache_read_tokens
        + usage.cache_write_tokens;
    match unpriced_note(unpriced) {
        Some(note) if used > 0 && usage.estimated_cost_usd == 0.0 => note,
        _ => format_cost(usage.estimated_cost_usd),
    }
}

/// Cost text for the day's total.
pub fn total_cost_label(total: &TokenUsage, unpriced: &[String]) -> String {
    match unpriced_note(unpriced) {
        Some(note) if total.estimated_cost_usd == 0.0 => note,
        Some(note) => format!("{}, {note}", format_cost(total.estimated_cost_usd)),
        None => format_cost(total.estimated_cost_usd),
    }
}

pub fn total_tokens(usage: &TokenUsage) -> u64 {
    usage.input_tokens + usage.output_tokens
}

pub fn relative_time(then: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let seconds = (now - then).num_seconds();
    if seconds < 45 {
        "just now".into()
    } else if seconds < 90 * 60 {
        format!("{} min ago", ((seconds + 30) / 60).max(1))
    } else if seconds < 36 * 3600 {
        format!("{} h ago", (seconds + 1800) / 3600)
    } else {
        format!("{} d ago", (seconds + 43_200) / 86_400)
    }
}

/// Preview of the task brief for the send-to-agent sheet, built from what the inbox already knows.
pub fn brief_preview(item: &SourceItem) -> String {
    // An alarm or a cost shows no status: its chip says where it stands.
    let status = match item.source {
        SourceKind::Aws => String::new(),
        _ => format!(" · {}", item.status),
    };
    let mut text = format!(
        "# {}\n\n{}{status}\n{}\n",
        item.title,
        item_name(item),
        item.url
    );
    if !item.body.trim().is_empty() {
        text.push('\n');
        text.push_str(item.body.trim());
        text.push('\n');
    }
    text
}

/// What Settings says under the path of one agent program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramLine {
    Looking,
    Fine(String),
    Problem(String),
}

/// The line under an agent's path entry; None when Core cannot tell (then the line is hidden).
pub fn program_line(programs: &Programs, agent: impl Into<Kind>) -> Option<ProgramLine> {
    let agent = agent.into();
    match programs {
        Programs::Unknown | Programs::Unsupported => None,
        Programs::Loading => Some(ProgramLine::Looking),
        Programs::Failed(message) => Some(ProgramLine::Problem(message.clone())),
        Programs::Loaded(list) => {
            let entry = list.iter().find(|p| p.agent == agent)?;
            Some(match (&entry.source, &entry.path, &entry.problem) {
                (_, _, Some(problem)) if !problem.trim().is_empty() => {
                    ProgramLine::Problem(problem.clone())
                }
                (ProgramSource::Found, Some(path), _) => {
                    ProgramLine::Fine(format!("Found: {path}"))
                }
                (ProgramSource::Setting, Some(path), _) => {
                    ProgramLine::Fine(format!("Using: {path}"))
                }
                _ => ProgramLine::Problem("Not found. Install it or choose it here.".into()),
            })
        }
    }
}

/// True when a failed agent's reason says its program could not be started, so Settings can fix it.
pub fn failure_needs_program_setting(reason: &str) -> bool {
    let reason = reason.trim_start();
    [Kind::CLAUDE, Kind::CODEX, Kind::OPENCODE]
        .into_iter()
        .any(|kind| reason.starts_with(&format!("{} was not found", kind.word())))
        || reason.contains("in Settings")
}

/// A link to the original of an item, or to a pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenLink {
    pub label: String,
    pub url: String,
}

/// "Open in Jira", "Open in GitHub", "Open in Slack".
pub fn link_label(source: SourceKind) -> &'static str {
    match source {
        SourceKind::Jira => "Open in Jira",
        SourceKind::Github => "Open in GitHub",
        SourceKind::Slack => "Open in Slack",
        SourceKind::Yumdrake => "Open in Yumdrake",
        SourceKind::Aws => "Open in AWS",
    }
}

/// Whether `uri` is a web address the app may hand to the browser. Schemes are case-insensitive
/// (RFC 3986), so "HTTPS://x.test" opens like "https://x.test".
pub fn has_web_scheme(uri: &str) -> bool {
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Whether the owner's machine may be sent to `url`. The text of an item comes from outside, so
/// only https qualifies; http only for an item of Jira when the configured address (`link_base`)
/// is http and the URL is under it. A run opens only at the Yumdrake server that was set up.
pub fn safe_link_url(url: &str, source: Option<SourceKind>, base_url: &str) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    if source == Some(SourceKind::Yumdrake) {
        let server = clean_server(base_url);
        return url.contains("://") && server.is_some() && clean_server(url) == server;
    }
    let lower = url.to_ascii_lowercase();
    let has_host = |rest: &str| {
        rest.chars()
            .next()
            .is_some_and(|c| !matches!(c, '/' | '?' | '#'))
    };
    if let Some(rest) = lower.strip_prefix("https://") {
        return has_host(rest);
    }
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };
    let base = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    if source != Some(SourceKind::Jira) || !base.starts_with("http://") || !has_host(rest) {
        return false;
    }
    lower
        .strip_prefix(&base)
        .is_some_and(|after| after.is_empty() || after.starts_with(['/', '?', '#']))
}

/// The address the owner set up for a source; only there may its links be plain http.
pub fn link_base(source: SourceKind, settings: Option<&Settings>) -> &str {
    settings.map_or("", |s| match source {
        SourceKind::Jira => &s.jira_base_url,
        SourceKind::Yumdrake => &s.yumdrake_url,
        SourceKind::Github | SourceKind::Slack | SourceKind::Aws => "",
    })
}

pub fn item_link(item: &SourceItem, settings: Option<&Settings>) -> Option<OpenLink> {
    let base = link_base(item.source, settings);
    safe_link_url(&item.url, Some(item.source), base).then(|| OpenLink {
        label: link_label(item.source).into(),
        url: item.url.clone(),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentLinks {
    pub source: Option<OpenLink>,
    pub pull_request: Option<OpenLink>,
}

pub fn agent_links(session: &Session, state: &AppState) -> AgentLinks {
    let source = session
        .source_item_id
        .as_ref()
        .and_then(|id| state.inbox.iter().find(|i| &i.id == id))
        .and_then(|item| item_link(item, state.settings.as_ref()));
    let pull_request = session
        .pr_url
        .as_ref()
        .filter(|url| safe_link_url(url, None, ""))
        .map(|url| OpenLink {
            label: "Open pull request".into(),
            url: url.clone(),
        });
    AgentLinks {
        source,
        pull_request,
    }
}

/// What opens an agent's folder on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderTool {
    VsCode,
    FileManager,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderButton {
    pub label: &'static str,
    pub enabled: bool,
    /// Why it is off, in a few words.
    pub reason: Option<String>,
}

pub fn folder_button(session: &Session, folder_exists: bool, tool: FolderTool) -> FolderButton {
    let label = match tool {
        FolderTool::VsCode => "Open in VS Code",
        FolderTool::FileManager => "Open folder",
    };
    let reason = if session.host != LOCAL_HOST {
        Some(format!(
            "The folder is on {}, not on this computer.",
            session.host
        ))
    } else if folder_exists {
        None
    } else {
        Some(match session.state {
            SessionState::Preparing => "The folder is not ready yet.".to_string(),
            SessionState::Done => "The folder was removed when the agent finished.".to_string(),
            _ => "The folder does not exist.".to_string(),
        })
    };
    FolderButton {
        label,
        enabled: reason.is_none(),
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_data;
    use chrono::Duration;

    #[test]
    fn a_slack_agent_is_named_by_its_channel_and_never_by_slacks_ids() {
        let mut data = crate::testing::sample_data();
        let slack = data
            .inbox
            .iter()
            .find(|i| i.source == SourceKind::Slack)
            .expect("a Slack item")
            .clone();
        data.sessions[0].source_item_id = Some(slack.id.clone());
        let session = data.sessions[0].clone();
        let mut state = AppState {
            inbox: vec![SourceItem {
                detail: None,
                ..slack.clone()
            }],
            ..AppState::default()
        };
        assert_eq!(agent_key(&session, &state), "Slack");
        assert_eq!(source_label(&session, &state), "Slack");
        state.inbox = vec![SourceItem {
            detail: Some(crate::testing::slack_detail("ready")),
            ..slack
        }];
        let key = agent_key(&session, &state);
        assert!(key.starts_with('#'), "{key}");
        // A name that begins with the ids loses them.
        let named = Session {
            name: format!("{} Raise the upload limit", state.inbox[0].external_id),
            ..session.clone()
        };
        assert_eq!(agent_title(&named, &state), "Raise the upload limit");
        assert_eq!(source_label(&session, &state), format!("Slack {key}"));
        assert_eq!(shown_key(&session, &state), Some(key));
    }

    #[test]
    fn a_host_that_needs_an_update_shows_the_command_core_sent_and_others_show_nothing() {
        let mut host = Host {
            name: "dev".into(),
            ssh_target: "me@dev".into(),
            daemon_version: Some("0.1.1".into()),
            status: HostStatus::NeedsUpdate,
            update_command: Some("yard host add dev me@dev".into()),
            claude_path: None,
            codex_path: None,
            opencode_path: None,
        };
        assert_eq!(
            host_update_text(&host).as_deref(),
            Some("Run this on this computer:\nyard host add dev me@dev")
        );
        host.update_command = None;
        assert_eq!(host_update_text(&host), None);
    }

    #[test]
    fn failed_agents_have_their_own_group_and_preparing_ones_sit_under_running() {
        assert_eq!(group_of(SessionState::Failed), Group::Failed);
        assert_eq!(group_of(SessionState::Preparing), Group::Running);
        assert_eq!(group_of(SessionState::WaitingOnMe), Group::WaitingOnMe);
    }

    #[test]
    fn sidebar_groups_follow_design_order_and_skip_empty_groups() {
        let mut state = AppState::default();
        state.set_agents(sample_data().sessions);
        let groups = sidebar_groups(&state, "");
        let order: Vec<Group> = groups.iter().map(|(g, _)| *g).collect();
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(order, sorted);
        assert!(groups.iter().all(|(_, agents)| !agents.is_empty()));
        assert_eq!(groups[0].0, Group::WaitingOnMe);
    }

    #[test]
    fn finished_turns_stay_listed_below_those_that_ask() {
        let template = sample_data().sessions.remove(0);
        let session = |id: &str, reason, age| Session {
            id: id.into(),
            state: SessionState::WaitingOnMe,
            waiting_reason: Some(reason),
            question: None,
            created_at: Utc::now() - Duration::minutes(age),
            ..template.clone()
        };
        let mut state = AppState::default();
        // The finished ones are the newest.
        state.set_agents(vec![
            session("done-new", WaitingReason::Question, 1),
            session("asks-old", WaitingReason::Terminal, 30),
            session("done-old", WaitingReason::Question, 20),
            session("asks-new", WaitingReason::Interrupted, 10),
        ]);
        let ids: Vec<&str> = sidebar_groups(&state, "")[0]
            .1
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids, ["asks-new", "asks-old", "done-new", "done-old"]);
        assert_eq!(group_count(&state, Group::WaitingOnMe), 4);
    }

    #[test]
    fn search_matches_name_and_branch_ignoring_case() {
        let mut state = AppState::default();
        state.set_agents(sample_data().sessions);
        let by_name = sidebar_groups(&state, "DOCDB");
        assert_eq!(by_name.iter().map(|(_, a)| a.len()).sum::<usize>(), 1);
        assert!(sidebar_groups(&state, "no-such-agent").is_empty());
    }

    #[test]
    fn interrupted_shows_continue_and_the_terminal_reason_points_at_the_terminal() {
        let mut s = sample_data().sessions.remove(0);
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::Interrupted);
        // Stopped, or brought back live and waiting in its terminal: Continue is in the banner.
        for terminal in [TerminalStatus::None, TerminalStatus::Live] {
            s.terminal = terminal;
            assert_eq!(banner_for(&s), Some(Banner::Interrupted));
        }
        s.waiting_reason = Some(WaitingReason::Terminal);
        s.agent = AgentKind::Claude;
        assert_eq!(
            banner_for(&s),
            Some(Banner::AskingInTerminal {
                agent: "Claude Code"
            })
        );
    }

    /// The words of the sidebar rows and the header chip are the macOS app's, letter for letter.
    #[test]
    fn the_words_of_a_waiting_agent_are_the_same_as_in_the_mac_app() {
        for (reason, mac) in [
            (WaitingReason::Question, "Finished, your turn"),
            (WaitingReason::Terminal, "Asks something in its terminal"),
            (
                WaitingReason::Interrupted,
                "Stopped in the middle of its work",
            ),
        ] {
            assert_eq!(waiting_reason_label(reason), mac);
        }
    }

    #[test]
    fn a_waiting_agent_without_a_reason_of_its_own_is_answered_in_its_terminal() {
        let mut s = sample_data().sessions.remove(0);
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = None;
        assert!(matches!(
            banner_for(&s),
            Some(Banner::AskingInTerminal { .. })
        ));
    }

    #[test]
    fn failed_and_review_banners() {
        let mut s = sample_data().sessions.remove(0);
        s.state = SessionState::Failed;
        s.waiting_reason = None;
        assert_eq!(banner_for(&s), Some(Banner::Failed));
        s.state = SessionState::Review;
        s.pr_url = Some("https://example.test/pr/1".into());
        assert_eq!(
            banner_for(&s),
            Some(Banner::Review {
                pr_url: "https://example.test/pr/1".into()
            })
        );
        s.state = SessionState::Running;
        assert_eq!(banner_for(&s), None);
    }

    #[test]
    fn the_dismiss_all_question_counts_the_items() {
        assert_eq!(dismiss_all_question(1).0, "Dismiss 1 item?");
        assert_eq!(dismiss_all_question(3).0, "Dismiss 3 items?");
        assert_eq!(
            dismiss_all_question(3).1,
            "Only the items shown now are dismissed. You can still see them with Show dismissed."
        );
    }

    #[test]
    fn inbox_filter_applies_source_unseen_and_dismissed() {
        let items = sample_data().inbox;
        let all = filter_inbox(&items, &InboxFilter::default(), "");
        assert!(all.iter().all(|i| !i.dismissed));
        let jira = filter_inbox(
            &items,
            &InboxFilter {
                source: Some(SourceKind::Jira),
                ..Default::default()
            },
            "",
        );
        assert!(!jira.is_empty() && jira.iter().all(|i| i.source == SourceKind::Jira));
        let with_dismissed = filter_inbox(
            &items,
            &InboxFilter {
                show_dismissed: true,
                ..Default::default()
            },
            "",
        );
        assert!(with_dismissed.len() >= all.len());
        let unseen = filter_inbox(
            &items,
            &InboxFilter {
                unseen_only: true,
                ..Default::default()
            },
            "",
        );
        assert!(unseen.iter().all(|i| !i.seen));
    }

    #[test]
    fn tokens_are_abbreviated() {
        assert_eq!(format_tokens(950), "950");
        assert_eq!(format_tokens(12_340), "12.3k");
        assert_eq!(format_tokens(3_400_000), "3.4M");
    }

    #[test]
    fn unpriced_models_read_as_unknown_cost_not_zero() {
        let used = TokenUsage {
            input_tokens: 5_000,
            output_tokens: 900,
            ..Default::default()
        };
        let unpriced = vec!["gpt-9".to_string()];
        assert_eq!(agent_cost_label(&used, &unpriced), "cost unknown for gpt-9");
        assert_eq!(agent_cost_label(&used, &[]), "$0.00");
        let priced = TokenUsage {
            estimated_cost_usd: 1.234,
            ..used.clone()
        };
        assert_eq!(agent_cost_label(&priced, &unpriced), "$1.23");
        assert_eq!(
            total_cost_label(&priced, &unpriced),
            "$1.23, cost unknown for gpt-9"
        );
        assert_eq!(
            total_cost_label(&TokenUsage::default(), &unpriced),
            "cost unknown for gpt-9"
        );
    }

    #[test]
    fn unpriced_note_joins_several_models() {
        let models: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            unpriced_note(&models).unwrap(),
            "cost unknown for a, b and c"
        );
        assert!(unpriced_note(&[]).is_none());
    }

    #[test]
    fn relative_time_buckets() {
        let now = Utc::now();
        assert_eq!(relative_time(now - Duration::seconds(10), now), "just now");
        assert_eq!(relative_time(now - Duration::minutes(5), now), "5 min ago");
        assert_eq!(relative_time(now - Duration::hours(3), now), "3 h ago");
        assert_eq!(relative_time(now - Duration::days(4), now), "4 d ago");
    }

    #[test]
    fn blank_agents_say_manual_and_sourced_agents_name_their_item() {
        let data = sample_data();
        let state = AppState {
            inbox: data.inbox.clone(),
            ..AppState::default()
        };
        let sourced = data
            .sessions
            .iter()
            .find(|s| s.source_item_id.is_some())
            .unwrap();
        let blank = data
            .sessions
            .iter()
            .find(|s| s.source_item_id.is_none())
            .unwrap();
        assert_eq!(source_label(blank, &state), "Manual");
        assert!(source_label(sourced, &state).contains("DO-"));
    }

    #[test]
    fn ui_vocabulary_never_says_session() {
        for state in SessionState::ALL {
            assert!(!state_label(*state).to_lowercase().contains("session"));
        }
    }

    fn entry(source: ProgramSource, path: Option<&str>, problem: Option<&str>) -> Programs {
        Programs::Loaded(vec![AgentProgram {
            agent: AgentKind::Claude,
            source,
            path: path.map(str::to_string),
            problem: problem.map(str::to_string),
        }
        .into()])
    }

    #[test]
    fn the_program_line_says_what_is_in_use_or_what_is_wrong() {
        let claude = AgentKind::Claude;
        assert_eq!(
            program_line(
                &entry(ProgramSource::Found, Some("/a/claude"), None),
                claude
            ),
            Some(ProgramLine::Fine("Found: /a/claude".into()))
        );
        assert_eq!(
            program_line(
                &entry(ProgramSource::Setting, Some("/b/claude"), None),
                claude
            ),
            Some(ProgramLine::Fine("Using: /b/claude".into()))
        );
        assert_eq!(
            program_line(&entry(ProgramSource::Missing, None, None), claude),
            Some(ProgramLine::Problem(
                "Not found. Install it or choose it here.".into()
            ))
        );
        assert_eq!(
            program_line(
                &entry(
                    ProgramSource::Setting,
                    Some("/b/claude"),
                    Some("It is not executable.")
                ),
                claude
            ),
            Some(ProgramLine::Problem("It is not executable.".into()))
        );
        assert_eq!(
            program_line(&Programs::Loading, claude),
            Some(ProgramLine::Looking)
        );
        assert_eq!(program_line(&Programs::Unsupported, claude), None);
        assert_eq!(program_line(&Programs::Unknown, claude), None);
        // Core named only Claude; Codex has no line rather than a wrong one.
        assert_eq!(
            program_line(
                &entry(ProgramSource::Found, Some("/a"), None),
                AgentKind::Codex
            ),
            None
        );
    }

    #[test]
    fn only_failures_about_the_program_offer_settings() {
        assert!(failure_needs_program_setting(
            "claude was not found. Install it or set its path in Settings."
        ));
        assert!(failure_needs_program_setting("codex was not found"));
        assert!(failure_needs_program_setting(
            "The path set in Settings no longer works"
        ));
        assert!(!failure_needs_program_setting(
            "Could not resume: the workspace folder is gone"
        ));
    }

    fn item(source: SourceKind, url: &str, body: &str) -> SourceItem {
        let mut i = sample_data().inbox[0].clone();
        i.source = source;
        i.url = url.into();
        i.body = body.into();
        i
    }

    fn settings_with_jira(base: &str) -> Settings {
        Settings {
            jira_base_url: base.into(),
            ..Settings::default()
        }
    }

    #[test]
    fn every_item_links_to_its_original_named_by_source() {
        for (source, label) in [
            (SourceKind::Jira, "Open in Jira"),
            (SourceKind::Github, "Open in GitHub"),
            (SourceKind::Slack, "Open in Slack"),
        ] {
            let link = item_link(&item(source, "https://x.test/a?b=1#c", ""), None).unwrap();
            assert_eq!(link.label, label);
            assert_eq!(link.url, "https://x.test/a?b=1#c");
        }
    }

    #[test]
    fn only_web_addresses_are_opened() {
        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ssh://host/x",
            "slack://channel?team=T1",
            "vscode://open",
            "https://",
            "https:///x",
            "https://x.test/a b",
            "https://x.test/\nfoo",
            "//x.test/a",
            "x.test/a",
        ] {
            assert!(!safe_link_url(bad, Some(SourceKind::Github), ""), "{bad:?}");
            assert_eq!(
                item_link(&item(SourceKind::Github, bad, ""), None),
                None,
                "{bad:?}"
            );
        }
        assert!(safe_link_url("HTTPS://x.test/a", None, ""));
    }

    #[test]
    fn plain_http_is_for_a_jira_the_owner_set_up_over_http() {
        let base = "http://jira.lan:8080";
        assert!(safe_link_url(
            "http://jira.lan:8080/browse/DO-1",
            Some(SourceKind::Jira),
            base
        ));
        assert!(safe_link_url(
            "http://jira.lan:8080",
            Some(SourceKind::Jira),
            "http://jira.lan:8080/"
        ));
        // Another host, a look-alike host, another source, or an https Jira: no.
        assert!(!safe_link_url(
            "http://evil.test/browse/DO-1",
            Some(SourceKind::Jira),
            base
        ));
        assert!(!safe_link_url(
            "http://jira.lan:8080.evil.test/x",
            Some(SourceKind::Jira),
            base
        ));
        assert!(!safe_link_url(
            "http://jira.lan:8080/x",
            Some(SourceKind::Github),
            base
        ));
        assert!(!safe_link_url("http://jira.lan:8080/x", None, base));
        assert!(!safe_link_url(
            "http://jira.lan/x",
            Some(SourceKind::Jira),
            "https://jira.lan"
        ));
        assert!(!safe_link_url(
            "http://jira.lan/x",
            Some(SourceKind::Jira),
            ""
        ));
        let link = item_link(
            &item(SourceKind::Jira, "http://jira.lan:8080/browse/DO-1", ""),
            Some(&settings_with_jira(base)),
        );
        assert!(link.is_some());
        assert_eq!(
            item_link(
                &item(SourceKind::Jira, "http://jira.lan:8080/browse/DO-1", ""),
                None
            ),
            None
        );
    }

    #[test]
    fn an_agent_links_to_its_item_and_to_its_pull_request() {
        let mut state = AppState::default();
        let mut it = item(
            SourceKind::Jira,
            "https://example.atlassian.net/browse/DO-4710",
            "",
        );
        it.id = "item-1".into();
        state.inbox = vec![it];
        let mut s = sample_data().sessions[0].clone();
        s.source_item_id = Some("item-1".into());
        s.pr_url = Some("https://github.com/o/r/pull/7".into());
        let links = agent_links(&s, &state);
        assert_eq!(links.source.unwrap().label, "Open in Jira");
        let pr = links.pull_request.unwrap();
        assert_eq!(pr.label, "Open pull request");
        assert_eq!(pr.url, "https://github.com/o/r/pull/7");

        s.pr_url = Some("javascript:alert(1)".into());
        s.source_item_id = Some("gone".into());
        assert_eq!(agent_links(&s, &state), AgentLinks::default());
    }

    fn local_agent(state: SessionState) -> Session {
        let mut s = sample_data().sessions[0].clone();
        s.host = LOCAL_HOST.into();
        s.state = state;
        s
    }

    #[test]
    fn the_folder_button_says_which_program_opens_it() {
        let s = local_agent(SessionState::Running);
        let code = folder_button(&s, true, FolderTool::VsCode);
        assert_eq!(
            (code.label, code.enabled, code.reason),
            ("Open in VS Code", true, None)
        );
        let files = folder_button(&s, true, FolderTool::FileManager);
        assert_eq!((files.label, files.enabled), ("Open folder", true));
    }

    #[test]
    fn the_folder_button_is_off_with_a_reason_when_there_is_no_folder_here() {
        let mut remote = local_agent(SessionState::Running);
        remote.host = "gpu-lab".into();
        let b = folder_button(&remote, true, FolderTool::VsCode);
        assert!(!b.enabled);
        assert!(b.reason.unwrap().contains("gpu-lab"));

        let missing = folder_button(
            &local_agent(SessionState::Running),
            false,
            FolderTool::VsCode,
        );
        assert!(!missing.enabled);
        assert!(missing.reason.is_some());
        let preparing = folder_button(
            &local_agent(SessionState::Preparing),
            false,
            FolderTool::VsCode,
        );
        assert!(preparing.reason.unwrap().contains("not ready"));
        let done = folder_button(&local_agent(SessionState::Done), false, FolderTool::VsCode);
        assert!(done.reason.unwrap().contains("finished"));
    }

    #[test]
    fn old_figures_say_that_they_are_old_and_why() {
        let text = stale_message("Core did not answer in time.");
        assert!(text.contains("old") && text.contains("Core did not answer in time."));
    }

    #[test]
    fn a_web_address_opens_whatever_the_case_of_its_scheme() {
        for ok in [
            "https://x.test",
            "HTTPS://x.test/a",
            "Http://x.test",
            "http://x.test",
        ] {
            assert!(has_web_scheme(ok), "{ok}");
        }
        for no in [
            "file:///etc/passwd",
            "ftp://x.test",
            "javascript:alert(1)",
            "https:/x",
            "",
            "ht",
            "é",
        ] {
            assert!(!has_web_scheme(no), "{no}");
        }
    }

    // ----- removing finished agents -----

    fn state_with(extra_done: bool) -> AppState {
        let mut state = AppState::default();
        let mut sessions = sample_data().sessions;
        if extra_done {
            let mut another = sessions.iter().find(|s| s.id == "ag-done").unwrap().clone();
            another.id = "ag-done-2".into();
            another.name = "Scratch sketch".into();
            another.created_at -= Duration::minutes(10);
            sessions.push(another);
        }
        state.set_agents(sessions);
        state
    }

    #[test]
    fn only_done_and_failed_agents_can_be_removed_and_only_by_a_core_that_can() {
        let mut state = state_with(false);
        for (id, expected) in [
            ("ag-done", true),
            ("ag-failed", true),
            ("ag-docdb", false),
            ("ag-scratch", false),
            ("ag-review", false),
        ] {
            assert_eq!(can_remove(&state, &state.agents[id]), expected, "{id}");
        }
        state.remove_supported = Some(false);
        assert!(!can_remove(&state, &state.agents["ag-done"]));
    }

    #[test]
    fn remove_all_finished_means_the_done_group_as_the_sidebar_shows_it() {
        let state = state_with(true);
        assert_eq!(finished_agent_ids(&state, ""), ["ag-done", "ag-done-2"]);
        assert_eq!(finished_agent_ids(&state, "sketch"), ["ag-done-2"]);
    }

    #[test]
    fn the_next_agent_is_the_one_below_else_the_one_above_else_none() {
        let state = state_with(true);
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // Done is the last group: its first agent is followed by the second
        assert_eq!(
            next_after_removal(&state, Grouping::State, "ag-done", &ids(&["ag-done"])),
            Some("ag-done-2".to_string())
        );
        // the last one of all: the one above
        assert_eq!(
            next_after_removal(&state, Grouping::State, "ag-done-2", &ids(&["ag-done-2"])),
            Some("ag-done".to_string())
        );
        // everything below goes too: the last agent of the group above
        let last_failed = sidebar_groups(&state, "")
            .into_iter()
            .find(|(g, _)| *g == Group::Failed)
            .and_then(|(_, agents)| agents.last().map(|s| s.id.clone()));
        assert!(last_failed.is_some());
        assert_eq!(
            next_after_removal(
                &state,
                Grouping::State,
                "ag-done",
                &ids(&["ag-done", "ag-done-2"])
            ),
            last_failed
        );
        let mut alone = AppState::default();
        alone.set_agents(vec![state.agents["ag-done"].clone()]);
        assert_eq!(
            next_after_removal(&alone, Grouping::State, "ag-done", &ids(&["ag-done"])),
            None
        );
    }

    #[test]
    fn the_question_names_the_agent_and_says_files_stay_with_the_folder() {
        let state = state_with(false);
        let done = &state.agents["ag-done"];
        let here = |_: &Session| true;
        let prompt = removal_prompt(&[done], &here);
        assert_eq!(
            prompt.title,
            format!("Remove \"{}\" from the list?", done.name)
        );
        assert!(prompt.message.contains("not deleted"));
        assert!(prompt.message.contains(&done.path), "{}", prompt.message);
        let gone = removal_prompt(&[done], &|_: &Session| false);
        assert!(gone.message.contains("not deleted") && !gone.message.contains(&done.path));
    }

    #[test]
    fn the_question_for_several_names_the_number_and_a_name_stays_plain() {
        let state = state_with(true);
        let two = [&state.agents["ag-done"], &state.agents["ag-done-2"]];
        let prompt = removal_prompt(&two, &|_: &Session| true);
        assert!(
            prompt.title.contains("2 finished agents"),
            "{}",
            prompt.title
        );
        assert!(prompt.message.contains("2 folders"), "{}", prompt.message);
        let mut odd = state.agents["ag-done"].clone();
        odd.name = "<b>bold</b> & **x**".into();
        let prompt = removal_prompt(&[&odd], &|_: &Session| false);
        assert!(prompt.title.contains("<b>bold</b> & **x**"));
    }
}

#[cfg(test)]
mod yumdrake_tests {
    use super::*;

    fn run(url: &str) -> SourceItem {
        let mut item = crate::testing::sample_data()
            .inbox
            .into_iter()
            .find(|i| i.source == SourceKind::Yumdrake)
            .expect("a sample run");
        item.external_id = "yum.acme.example:8443/7/4812".into();
        item.url = url.into();
        item
    }

    fn server(address: &str) -> Settings {
        Settings {
            yumdrake_url: address.into(),
            ..Settings::default()
        }
    }

    #[test]
    fn a_run_opens_only_at_the_server_that_was_set_up() {
        let settings = server("https://yum.acme.example");
        for url in [
            "https://yum.acme.example/runs/1",
            "https://Yum.Acme.example:443/runs/1",
        ] {
            assert!(item_link(&run(url), Some(&settings)).is_some(), "{url}");
        }
        for url in [
            "https://evil.test/runs/1",
            "https://yum.acme.example.evil.test/runs/1",
            "https://yum.acme.example@evil.test/runs/1",
            "https://yum.acme.example:444/runs/1",
            "http://yum.acme.example/runs/1",
            "yum.acme.example/runs/1",
        ] {
            assert!(item_link(&run(url), Some(&settings)).is_none(), "{url}");
        }
        assert!(item_link(&run("https://yum.acme.example/runs/1"), None).is_none());
    }

    #[test]
    fn a_run_is_named_by_its_number_and_opens_in_yumdrake() {
        let item = run("https://yum.acme.example:8443/runs/4812");
        assert_eq!(readable_id(&item), "#4812");
        assert_eq!(item_name(&item), "Yumdrake #4812");
        let settings = server("https://yum.acme.example:8443");
        assert_eq!(
            item_link(&item, Some(&settings)).unwrap().label,
            "Open in Yumdrake"
        );
        let found = filter_inbox(
            std::slice::from_ref(&item),
            &InboxFilter::default(),
            "#4812",
        );
        assert_eq!(found.len(), 1);
        assert!(crate::ready::stamp(&item).is_none(), "no ticket check");
        assert_eq!(
            crate::templates::branch_for_item(&item),
            "run-4812-deploy-backends-staging"
        );
    }

    #[test]
    fn the_agent_of_a_run_is_found_by_its_number() {
        let mut state = AppState::default();
        let data = crate::testing::sample_data();
        let mut agent = data.sessions[0].clone();
        agent.source_item_id = Some("item-yd-4812".into());
        agent.name = "Fix the deploy".into();
        agent.branch = None;
        state.inbox = vec![run("https://yum.acme.example/runs/4812")];
        state.agents.insert(agent.id.clone(), agent);
        let found = |typed: &str| {
            sidebar_groups(&state, typed)
                .iter()
                .map(|(_, agents)| agents.len())
                .sum::<usize>()
        };
        assert_eq!(found("#4812"), 1);
        assert_eq!(found("#4813"), 0);
    }

    #[test]
    fn a_sample_run_is_laid_out_as_core_sends_one() {
        let item = run("https://yum.acme.example/runs/4812");
        assert_eq!(item.body, "");
        let detail = item.detail.unwrap();
        let failed = &detail.sections[0];
        assert!(failed.markdown.is_none() && !failed.links.is_empty());
    }

    #[test]
    fn plain_http_is_for_a_yumdrake_the_owner_set_up_over_http() {
        let settings = Settings {
            yumdrake_url: "http://localhost:18280".into(),
            ..Settings::default()
        };
        assert!(item_link(&run("http://localhost:18280/runs/4812"), Some(&settings)).is_some());
        assert!(item_link(&run("http://localhost:9/runs/4812"), Some(&settings)).is_none());
        assert!(item_link(&run("http://localhost:18280/runs/4812"), None).is_none());
    }
}

#[cfg(test)]
mod aws_tests {
    use super::*;
    use crate::api_types::Template;
    use crate::templates::{branch_for_item, Fill};
    use crate::testing::aws_items;

    #[test]
    fn an_alarm_and_a_cost_are_named_by_the_service_and_never_by_their_ids() {
        for item in aws_items() {
            assert_eq!(source_kind_label(item.source), "AWS");
            assert_eq!(readable_id(&item), "AWS");
            assert_eq!(item_name(&item), "AWS");
            assert_eq!(item_link(&item, None).unwrap().label, "Open in AWS");
            assert!(!brief_preview(&item).contains(&item.status), "{item:?}");
            assert!(item.detail.unwrap().actions.is_empty());
        }
    }

    #[test]
    fn their_branches_start_with_what_they_are_and_go_on_with_the_title() {
        let [alarm, cost] = aws_items();
        assert_eq!(branch_for_item(&alarm), "alarm-orders-5xx-rate");
        assert_eq!(
            branch_for_item(&cost),
            "cost-amazon-ec2-costs-more-than-usual"
        );
        let template: Template = serde_json::from_value(serde_json::json!(
            {"name": "Look", "workspace": "worktree", "first_prompt": "Look at {ticket}"}
        ))
        .unwrap();
        let fill = Fill::new(&template, Some(&cost), None);
        assert_eq!(fill.message(), "Look at Amazon EC2 costs more than usual");
        assert_eq!(crate::ready::stamp(&alarm), None);
    }

    #[test]
    fn what_aws_wrote_does_not_go_into_the_first_prompt_unfenced() {
        let template: Template = serde_json::from_value(serde_json::json!(
            {"name": "Look", "workspace": "worktree",
             "first_prompt": "{ticket}|{title}|{description}"}
        ))
        .unwrap();
        for item in aws_items() {
            let fill = Fill::new(&template, Some(&item), None);
            let title = &item.title;
            assert_eq!(fill.message(), format!("{title}|{title}|"));
            assert!(fill.blanks().is_empty());
        }
    }

    #[test]
    fn a_title_without_latin_letters_or_digits_leaves_no_dash_at_the_end() {
        let [mut alarm, mut cost] = aws_items();
        for title in ["\u{5ea}\u{5e7}\u{5dc}\u{5d4} !!", "!!!", "-", ""] {
            alarm.title = title.into();
            cost.title = title.into();
            assert_eq!(branch_for_item(&alarm), "alarm", "{title:?}");
            assert_eq!(branch_for_item(&cost), "cost");
            for pattern in ["alarm/{ticket}", "fix-{ticket}", "{ticket}"] {
                let template: Template = serde_json::from_value(serde_json::json!(
                    {"name": "Look", "workspace": "worktree", "first_prompt": "x",
                     "branch_pattern": pattern}
                ))
                .unwrap();
                let branch = Fill::new(&template, Some(&alarm), None).branch();
                let end = branch.unwrap_or_default();
                assert!(!end.ends_with(['-', '/']), "{title:?} {pattern}: {end}");
            }
        }
    }
}
