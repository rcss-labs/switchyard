//! Pure view logic: labels, grouping, banners, filters and number formatting.
//! The UI says "agent", never "session" (design 0); every user-facing string lives here or in the views.

use crate::state::{AppState, Programs};
use chrono::{DateTime, Utc};
use switchyard_proto::*;

pub fn state_label(state: SessionState) -> &'static str {
    match state {
        SessionState::Preparing => "Preparing",
        SessionState::Planning => "Planning",
        SessionState::WaitingOnMe => "Waiting on me",
        SessionState::Running => "Running",
        SessionState::Review => "Review",
        SessionState::Done => "Done",
        SessionState::Failed => "Failed",
    }
}

pub fn waiting_reason_label(reason: WaitingReason) -> &'static str {
    match reason {
        WaitingReason::PlanReady => "Plan ready",
        WaitingReason::Approval => "Approval needed",
        WaitingReason::Question => "Has a question",
        WaitingReason::CredentialsUnavailable => "Credentials unavailable",
        WaitingReason::Terminal => "Asking in the terminal",
        WaitingReason::Interrupted => "Stopped in the middle of its work",
    }
}

pub fn agent_kind_label(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "Claude Code",
        AgentKind::Codex => "Codex",
    }
}

pub fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Jira => "Jira",
        SourceKind::Github => "GitHub",
        SourceKind::Slack => "Slack",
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

pub fn rule_mode_label(mode: RuleMode) -> &'static str {
    match mode {
        RuleMode::Allow => "Allow",
        RuleMode::Ask => "Ask",
        RuleMode::Block => "Block",
    }
}

pub fn decision_label(decision: ApprovalDecision) -> &'static str {
    match decision {
        ApprovalDecision::Once => "Allowed once",
        ApprovalDecision::Session => "Allowed for this agent",
        ApprovalDecision::Always => "Always allowed",
        ApprovalDecision::Deny => "Denied",
    }
}

pub fn answered_from_label(from: AnsweredFrom) -> &'static str {
    match from {
        AnsweredFrom::App => "in the app",
        AnsweredFrom::Terminal => "in the terminal",
    }
}

pub fn credential_kind_label(kind: CredentialKind) -> &'static str {
    match kind {
        CredentialKind::AwsRole => "AWS role",
        CredentialKind::OnePassword => "1Password",
        CredentialKind::Keychain => "Keychain",
        CredentialKind::Kwallet => "KWallet",
        CredentialKind::SecretService => "Secret Service",
        CredentialKind::Env => "Environment",
    }
}

pub fn rule_scope_label(scope: RuleScope) -> &'static str {
    match scope {
        RuleScope::Global => "Global",
        RuleScope::Repo => "Repository",
        RuleScope::Folder => "Folder",
    }
}

pub fn capability_label(c: Capability) -> &'static str {
    match c {
        Capability::WorkspaceFiles => "Read and edit files in the workspace",
        Capability::LocalCommands => "Run local commands in the workspace",
        Capability::FilesOutsideWorkspace => "Edit files outside the workspace",
        Capability::GitPushOwnBranch => "Commit and push to the agent's own branch",
        Capability::OpenDraftPr => "Open draft pull requests",
        Capability::MarkPrReady => "Mark PR ready, request reviewers",
        Capability::PushProtectedOrMerge => "Push to protected branches, merge PRs",
        Capability::AwsRead => "AWS read-only",
        Capability::AwsWriteNonprod => "AWS writes, non-prod",
        Capability::AwsWriteProd => "AWS writes, prod",
        Capability::TerraformPlan => "Terraform and Packer plan and validate",
        Capability::TerraformApply => "Terraform apply",
        Capability::UseCredentialHelpers => "Use credentials through helpers",
        Capability::ReadRawSecrets => "Read raw secret values",
        Capability::WriteBackComments => "Write comments back to Jira, GitHub and Slack",
        Capability::NetworkOutsideAllowlist => "Network access outside the allowlist",
        Capability::InstallSystemPackages => "Install system packages",
        Capability::TamperWithGuardrails => "Change or bypass the guardrails",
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
        SessionState::Preparing | SessionState::Planning | SessionState::Running => Group::Running,
    }
}

/// The short key shown first in an agent's header: the ticket id when there is one.
pub fn agent_key(session: &Session, state: &AppState) -> String {
    session
        .source_item_id
        .as_ref()
        .and_then(|id| state.inbox.iter().find(|i| &i.id == id))
        .map(|item| item.external_id.clone())
        .unwrap_or_else(|| {
            let short: String = session.id.chars().take(8).collect();
            short
        })
}

/// "Manual" for a blank agent, else the linked item's title.
pub fn source_label(session: &Session, state: &AppState) -> String {
    match &session.source_item_id {
        None => "Manual".into(),
        Some(id) => state
            .inbox
            .iter()
            .find(|i| &i.id == id)
            .map(|i| format!("{} {}", source_kind_label(i.source), i.external_id))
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
        Some(agent_kind_label(session.agent)),
        Some(session.host.as_str()),
    ]
    .into_iter()
    .flatten()
    .any(|field| field.to_lowercase().contains(&query))
}

/// The sidebar list: only groups that have agents, newest first inside a group.
pub fn sidebar_groups<'a>(state: &'a AppState, search: &str) -> Vec<(Group, Vec<&'a Session>)> {
    Group::ALL
        .iter()
        .filter_map(|&group| {
            let mut agents: Vec<&Session> = state
                .agents
                .values()
                .filter(|s| group_of(s.state) == group && matches_search(s, search))
                .collect();
            agents.sort_by(|a, b| b.created_at.cmp(&a.created_at));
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
pub fn next_after_removal(state: &AppState, selected: &str, removed: &[String]) -> Option<String> {
    let order: Vec<&str> = sidebar_groups(state, "")
        .into_iter()
        .flat_map(|(_, agents)| agents.into_iter().map(|s| s.id.as_str()))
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
// One banner is built per refresh and dropped; the approval's folder text makes that variant the large one.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Banner {
    Approval {
        approval_id: String,
        label: String,
        detail: String,
        more: usize,
        also: Vec<GatedPart>,
        /// What approving really opens, as Core words it. Shown in full beside the buttons.
        warning: Option<String>,
        /// The folder allowing this for the session would open.
        folder: Option<Box<ApprovalFolder>>,
    },
    PlanReady,
    /// The repository has settings that run outside the policy (hooks, MCP servers, risky settings);
    /// the owner must choose. `unreviewable` lists files Core cannot show: then trust is not offered.
    NeedsConsent {
        settings: Vec<String>,
        unreviewable: Vec<String>,
    },
    Credentials,
    Question,
    Failed,
    Preparing,
    Review {
        pr_url: String,
    },
    /// The run ended in the middle of a turn (the app quit, the connection dropped): the agent waits
    /// for Continue, because a command may have run halfway and the owner decides.
    Interrupted,
    /// The CLI asks something Core cannot see (trust dialog, login, a network prompt): answered in the
    /// terminal. Names the program as the owner knows it.
    AskingInTerminal {
        agent: &'static str,
    },
}

/// One button of an approval. `main` is the one that looks like the main action.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalButton {
    pub label: String,
    pub decision: ApprovalDecision,
    /// Sent as `open_folder`: only with `Session` and an approval that has a folder.
    pub open_folder: bool,
    pub main: bool,
    pub tip: Option<&'static str>,
}

/// The buttons of the banner. Deny is separate: it asks for a note first.
pub fn approval_buttons(folder: Option<&ApprovalFolder>) -> Vec<ApprovalButton> {
    let button = |label: &str, decision, main, tip| ApprovalButton {
        label: label.to_string(),
        decision,
        open_folder: false,
        main,
        tip,
    };
    match folder {
        Some(folder) => approval_tab_buttons(Some(folder)),
        None => vec![
            button("Allow once", ApprovalDecision::Once, true, None),
            button(
                "Allow for this agent",
                ApprovalDecision::Session,
                false,
                None,
            ),
            button(
                "Always",
                ApprovalDecision::Always,
                false,
                Some("Adds an allow rule to the policy. Asks you to confirm it is you."),
            ),
        ],
    }
}

/// The buttons where there is less room (the Approvals tab): the same meaning, fewer of them.
pub fn approval_tab_buttons(folder: Option<&ApprovalFolder>) -> Vec<ApprovalButton> {
    match folder {
        None => vec![ApprovalButton {
            label: "Allow once".into(),
            decision: ApprovalDecision::Once,
            open_folder: false,
            main: true,
            tip: None,
        }],
        Some(folder) => {
            let mut buttons = vec![ApprovalButton {
                label: format!("Allow {} for this session", folder_name(folder)),
                decision: ApprovalDecision::Session,
                open_folder: true,
                main: true,
                tip: Some("Opens the folder for the rest of this session. The agent restarts with its conversation."),
            }];
            // The tool that asked cannot be allowed one file: only the whole folder, or Deny.
            if !folder.only_whole_folder {
                buttons.push(ApprovalButton {
                    label: "Only this file".into(),
                    decision: ApprovalDecision::Once,
                    open_folder: false,
                    main: false,
                    tip: None,
                });
            }
            buttons
        }
    }
}

/// Whether "Allow once" may be offered anywhere (notification, tray, buttons) for this approval.
pub fn allows_once(folder: Option<&ApprovalFolder>) -> bool {
    !folder.is_some_and(|f| f.only_whole_folder)
}

/// The folder's name from outside as one plain line; without one, the last part of its path.
fn folder_name(folder: &ApprovalFolder) -> String {
    let name = crate::suggest::plain_line(&folder.name);
    if !name.is_empty() {
        return name;
    }
    let last = folder
        .path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let last = crate::suggest::plain_line(last);
    if last.is_empty() {
        "this folder".into()
    } else {
        last
    }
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

/// "Other agents have it open: A, B", in an approval for a folder they already have.
pub fn other_agents_line(names: &[String]) -> Option<String> {
    let list = names_line(names);
    if list.is_empty() {
        return None;
    }
    let lead = if names.len() == 1 {
        "Another agent has it open"
    } else {
        "Other agents have it open"
    };
    Some(format!("{lead}: {list}"))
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

/// What allowing the folder opens: the path as shown (never the real one when they differ), what
/// access means, what a special folder is, whether it has uncommitted changes, and who else has it.
/// Empty without a folder. All of it is outside text, shown as plain lines.
pub fn approval_folder_lines(folder: Option<&ApprovalFolder>) -> Vec<String> {
    let Some(folder) = folder else { return vec![] };
    let shown = if folder.shown_path.trim().is_empty() {
        &folder.path
    } else {
        &folder.shown_path
    };
    let mut lines = vec![crate::suggest::one_line(shown)];
    let access = crate::suggest::one_line(&folder.access);
    if !access.is_empty() {
        lines.push(access);
    }
    if let Some(about) = folder.about.as_deref().map(crate::suggest::one_line) {
        if !about.is_empty() {
            lines.push(about);
        }
    }
    if folder.dirty {
        lines.push("It has uncommitted changes".into());
    }
    lines.extend(other_agents_line(&folder.other_agents));
    lines
}

/// One line per gated part of the same command. Allow covers the whole command, so each is listed.
pub fn also_lines(also: &[GatedPart]) -> Vec<String> {
    also.iter()
        .map(|part| format!("{}: {}", capability_label(part.capability), part.detail))
        .collect()
}

/// What the sandbox cannot cover, one short sentence each, as Core reports it (`known_gaps`).
/// Blank entries and repeats are dropped so the note is hidden when there is nothing to say.
pub fn known_gaps_lines(gaps: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for gap in gaps.iter().map(|g| g.trim()).filter(|g| !g.is_empty()) {
        if !lines.iter().any(|l| l == gap) {
            lines.push(gap.to_string());
        }
    }
    lines
}

/// The plan's Approve button stays reachable while a plan-first agent has no approved plan, whatever
/// else happened (an approval during planning returns the agent to planning, a retry keeps the gate).
pub fn plan_approval_open(session: &Session) -> bool {
    let waiting_for_plan = session.waiting_reason == Some(WaitingReason::PlanReady)
        && session.state == SessionState::WaitingOnMe;
    let gated = session.plan_first
        && !session.plan_approved
        && !matches!(session.state, SessionState::Preparing | SessionState::Done);
    waiting_for_plan || gated
}

/// Consent can only be given when every file could be reviewed; Core refuses to trust otherwise.
pub fn can_trust_project(session: &Session) -> bool {
    session.unreviewable_files.is_empty()
}

pub fn banner_for(session: &Session, state: &AppState) -> Option<Banner> {
    let mut pending = state.pending_for(&session.id);
    if let Some(first) = pending.next() {
        return Some(Banner::Approval {
            approval_id: first.id.clone(),
            label: capability_label(first.capability).to_string(),
            detail: first.detail.clone(),
            more: pending.count(),
            also: first.also.clone(),
            warning: first.warning.clone(),
            folder: first.folder.clone().map(Box::new),
        });
    }
    match session.waiting_reason {
        Some(WaitingReason::PlanReady) if session.state == SessionState::WaitingOnMe => {
            return Some(Banner::PlanReady)
        }
        Some(WaitingReason::CredentialsUnavailable) => return Some(Banner::Credentials),
        Some(WaitingReason::Question) => return Some(Banner::Question),
        Some(WaitingReason::Interrupted) => return Some(Banner::Interrupted),
        Some(WaitingReason::Terminal) => {
            return Some(Banner::AskingInTerminal {
                agent: agent_kind_label(session.agent),
            })
        }
        _ => {}
    }
    if state.needs_consent(&session.id) {
        return Some(Banner::NeedsConsent {
            settings: session.outside_policy.clone(),
            unreviewable: session.unreviewable_files.clone(),
        });
    }
    match session.state {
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
        })
        .collect();
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    list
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
    let mut text = format!(
        "# {}\n\n{} {} · {}\n{}\n",
        item.title,
        source_kind_label(item.source),
        item.external_id,
        item.status,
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
pub fn program_line(programs: &Programs, agent: AgentKind) -> Option<ProgramLine> {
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
    reason.starts_with("claude was not found")
        || reason.starts_with("codex was not found")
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
    }
}

/// Whether `uri` is a web address the app may hand to the browser. Schemes are case-insensitive
/// (RFC 3986), so "HTTPS://x.test" opens like "https://x.test".
pub fn has_web_scheme(uri: &str) -> bool {
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Whether the owner's machine may be sent to `url`. The text of an item comes from outside, so
/// only https qualifies; http only for an item of Jira when the configured Jira address is http
/// and the URL is under it.
pub fn safe_link_url(url: &str, source: Option<SourceKind>, jira_base_url: &str) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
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
    let base = jira_base_url
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    if source != Some(SourceKind::Jira) || !base.starts_with("http://") || !has_host(rest) {
        return false;
    }
    lower
        .strip_prefix(&base)
        .is_some_and(|after| after.is_empty() || after.starts_with(['/', '?', '#']))
}

pub fn item_link(item: &SourceItem, settings: Option<&Settings>) -> Option<OpenLink> {
    let jira_base = settings.map(|s| s.jira_base_url.as_str()).unwrap_or("");
    safe_link_url(&item.url, Some(item.source), jira_base).then(|| OpenLink {
        label: link_label(item.source).into(),
        url: item.url.clone(),
    })
}

const EXCERPT_CHARS: usize = 300;

/// What the item says, as one short plain-text excerpt; None when Core sent no text.
pub fn item_text(item: &SourceItem) -> Option<String> {
    let text = item.body.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= EXCERPT_CHARS {
        return Some(text);
    }
    let cut: String = text.chars().take(EXCERPT_CHARS).collect();
    Some(format!("{}\u{2026}", cut.trim_end()))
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
    fn a_host_that_needs_an_update_shows_the_command_core_sent_and_others_show_nothing() {
        let mut host = Host {
            name: "dev".into(),
            ssh_target: "me@dev".into(),
            daemon_version: Some("0.1.1".into()),
            status: HostStatus::NeedsUpdate,
            update_command: Some("yard host add dev me@dev".into()),
            claude_path: None,
            codex_path: None,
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
        assert_eq!(group_of(SessionState::Planning), Group::Running);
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
    fn search_matches_name_and_branch_ignoring_case() {
        let mut state = AppState::default();
        state.set_agents(sample_data().sessions);
        let by_name = sidebar_groups(&state, "DOCDB");
        assert_eq!(by_name.iter().map(|(_, a)| a.len()).sum::<usize>(), 1);
        assert!(sidebar_groups(&state, "no-such-agent").is_empty());
    }

    #[test]
    fn pending_approval_wins_over_every_other_banner() {
        let data = sample_data();
        let mut state = AppState::default();
        state.set_agents(data.sessions.clone());
        state.approvals = data.approvals.clone();
        let waiting = data
            .approvals
            .iter()
            .find(|a| a.decision.is_none())
            .map(|a| a.session_id.clone())
            .unwrap();
        let banner = banner_for(&state.agents[&waiting], &state).unwrap();
        assert!(matches!(banner, Banner::Approval { .. }));
    }

    #[test]
    fn a_session_needing_consent_gets_the_consent_banner_with_every_hook() {
        let mut state = AppState::default();
        let mut s = sample_data().sessions.remove(0);
        s.state = SessionState::Failed;
        s.waiting_reason = None;
        s.outside_policy = vec![
            "Hook PreToolUse: ./scripts/lint.sh".into(),
            "MCP server: internal-db".into(),
        ];
        s.needs_project_consent = true;
        state.agents.insert(s.id.clone(), s.clone());
        match banner_for(&s, &state) {
            Some(Banner::NeedsConsent {
                settings,
                unreviewable,
            }) => {
                assert_eq!(settings.len(), 2);
                assert!(unreviewable.is_empty());
            }
            other => panic!("{other:?}"),
        }
        s.needs_project_consent = false;
        state.agents.insert(s.id.clone(), s.clone());
        assert_eq!(banner_for(&s, &state), Some(Banner::Failed));
    }

    #[test]
    fn unreviewable_files_forbid_trusting_the_project() {
        let mut s = sample_data()
            .sessions
            .into_iter()
            .find(|s| s.id == "ag-consent")
            .unwrap();
        assert!(can_trust_project(&s));
        s.unreviewable_files = vec![".claude/settings.json: is a symlink".into()];
        assert!(!can_trust_project(&s));
    }

    #[test]
    fn the_plan_can_be_approved_in_every_live_state_until_it_is() {
        let mut s = sample_data()
            .sessions
            .into_iter()
            .find(|s| s.id == "ag-docdb")
            .unwrap();
        s.plan_first = false;
        s.waiting_reason = None;
        s.state = SessionState::Running;
        assert!(!plan_approval_open(&s));
        s.plan_first = true;
        for state in [
            SessionState::Planning,
            SessionState::Running,
            SessionState::WaitingOnMe,
            SessionState::Failed,
        ] {
            s.state = state;
            assert!(plan_approval_open(&s), "{state:?}");
        }
        s.state = SessionState::Preparing;
        assert!(!plan_approval_open(&s));
        s.state = SessionState::Planning;
        s.plan_approved = true;
        assert!(!plan_approval_open(&s));
    }

    #[test]
    fn the_approval_banner_carries_the_warning() {
        let mut data = sample_data();
        let approval = data
            .approvals
            .iter()
            .find(|a| a.id == "appr-2")
            .unwrap()
            .clone();
        let session = data
            .sessions
            .iter_mut()
            .find(|s| s.id == approval.session_id)
            .unwrap()
            .clone();
        let state = AppState {
            approvals: vec![approval.clone()],
            ..AppState::default()
        };
        match banner_for(&session, &state).unwrap() {
            Banner::Approval { warning, .. } => assert_eq!(warning, approval.warning),
            other => panic!("{other:?}"),
        }
    }

    fn folder(name: &str, dirty: bool) -> ApprovalFolder {
        ApprovalFolder {
            path: format!("/home/dev/code/{name}"),
            name: name.into(),
            shown_path: format!("/home/dev/code/{name}"),
            access: "The agent gets full access to this folder for this session.".into(),
            about: None,
            is_repo: true,
            dirty,
            other_agents: vec![],
            only_whole_folder: false,
            no_dialog: false,
        }
    }

    fn captions(buttons: &[ApprovalButton]) -> Vec<(&str, ApprovalDecision, bool)> {
        buttons
            .iter()
            .map(|b| (b.label.as_str(), b.decision, b.open_folder))
            .collect()
    }

    #[test]
    fn an_approval_without_a_folder_keeps_its_buttons() {
        assert_eq!(
            captions(&approval_buttons(None)),
            vec![
                ("Allow once", ApprovalDecision::Once, false),
                ("Allow for this agent", ApprovalDecision::Session, false),
                ("Always", ApprovalDecision::Always, false),
            ]
        );
        assert_eq!(
            captions(&approval_tab_buttons(None)),
            vec![("Allow once", ApprovalDecision::Once, false)]
        );
        assert!(approval_folder_lines(None).is_empty());
    }

    #[test]
    fn an_approval_with_a_folder_offers_the_folder_first_and_only_this_file_second() {
        let infra = folder("infra", false);
        let expected = vec![
            (
                "Allow infra for this session",
                ApprovalDecision::Session,
                true,
            ),
            ("Only this file", ApprovalDecision::Once, false),
        ];
        assert_eq!(captions(&approval_buttons(Some(&infra))), expected);
        assert_eq!(captions(&approval_tab_buttons(Some(&infra))), expected);
        assert!(
            approval_buttons(Some(&infra))[0].main,
            "the folder is the main button"
        );
    }

    #[test]
    fn when_one_file_cannot_be_allowed_only_the_whole_folder_is_offered() {
        let mut whole = folder("infra", false);
        whole.only_whole_folder = true;
        let expected = vec![(
            "Allow infra for this session",
            ApprovalDecision::Session,
            true,
        )];
        assert_eq!(captions(&approval_buttons(Some(&whole))), expected);
        assert_eq!(captions(&approval_tab_buttons(Some(&whole))), expected);
        assert!(!allows_once(Some(&whole)));
        assert!(allows_once(Some(&folder("infra", false))));
        assert!(allows_once(None));
    }

    #[test]
    fn the_folder_lines_say_the_shown_path_the_access_and_what_else_there_is_to_know() {
        assert_eq!(
            approval_folder_lines(Some(&folder("infra", false))),
            vec![
                "/home/dev/code/infra",
                "The agent gets full access to this folder for this session."
            ]
        );
        let mut busy = folder("infra", true);
        busy.about = Some("This is your home folder.".into());
        busy.other_agents = vec!["Fix lint".into()];
        assert_eq!(
            approval_folder_lines(Some(&busy)),
            vec![
                "/home/dev/code/infra",
                "The agent gets full access to this folder for this session.",
                "This is your home folder.",
                "It has uncommitted changes",
                "Another agent has it open: Fix lint",
            ]
        );
    }

    #[test]
    fn the_real_path_is_never_shown_when_it_differs_and_an_older_core_shows_the_path() {
        let mut odd = folder("infra", false);
        odd.path = "/home/dev/\u{202e}code".into();
        odd.shown_path = r"/home/dev/\u{202e}code".into();
        let lines = approval_folder_lines(Some(&odd));
        assert_eq!(lines[0], r"/home/dev/\u{202e}code");
        assert!(lines.iter().all(|l| !l.contains('\u{202e}')));
        let mut older = folder("infra", false);
        older.shown_path = String::new();
        older.access = String::new();
        assert_eq!(
            approval_folder_lines(Some(&older)),
            vec!["/home/dev/code/infra"]
        );
    }

    #[test]
    fn other_agents_are_one_plain_line_and_a_long_list_is_cut() {
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(other_agents_line(&[]), None);
        assert_eq!(
            other_agents_line(&names(&["A"])).as_deref(),
            Some("Another agent has it open: A")
        );
        assert_eq!(
            other_agents_line(&names(&["A", "B"])).as_deref(),
            Some("Other agents have it open: A, B")
        );
        assert_eq!(
            other_agents_line(&names(&["A", "B", "C", "D", "E"])).as_deref(),
            Some("Other agents have it open: A, B, C and 2 more")
        );
        assert_eq!(
            session_other_agents_line(&names(&["A", "B"])).as_deref(),
            Some("Other agents work in this folder too: A, B")
        );
        assert_eq!(
            session_other_agents_line(&names(&["A"])).as_deref(),
            Some("Another agent works in this folder too: A")
        );
        assert_eq!(session_other_agents_line(&[]), None);
    }

    #[test]
    fn a_name_from_outside_is_one_plain_line_and_an_empty_one_falls_back_to_the_folder() {
        let mut odd = folder("infra", false);
        odd.name = "<b>in\nfra</b>".into();
        assert_eq!(
            approval_buttons(Some(&odd))[0].label,
            "Allow <b>in fra</b> for this session"
        );
        odd.name = "  ".into();
        assert_eq!(
            approval_buttons(Some(&odd))[0].label,
            "Allow infra for this session"
        );
        odd.path = "/".into();
        assert_eq!(
            approval_buttons(Some(&odd))[0].label,
            "Allow this folder for this session"
        );
    }

    #[test]
    fn the_approval_banner_carries_the_folder() {
        let mut data = sample_data();
        let mut approval = data
            .approvals
            .iter()
            .find(|a| a.id == "appr-1")
            .unwrap()
            .clone();
        approval.folder = Some(folder("infra", true));
        let session = data
            .sessions
            .iter_mut()
            .find(|s| s.id == approval.session_id)
            .unwrap()
            .clone();
        let state = AppState {
            approvals: vec![approval.clone()],
            ..AppState::default()
        };
        match banner_for(&session, &state).unwrap() {
            Banner::Approval { folder, .. } => {
                assert_eq!(folder.as_deref(), approval.folder.as_ref())
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn interrupted_shows_continue_and_the_terminal_reason_points_at_the_terminal() {
        let state = AppState::default();
        let mut s = sample_data().sessions.remove(0);
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::Interrupted);
        // Stopped, or brought back live and waiting in its terminal: Continue is in the banner.
        for terminal in [TerminalStatus::None, TerminalStatus::Live] {
            s.terminal = terminal;
            assert_eq!(banner_for(&s, &state), Some(Banner::Interrupted));
        }
        s.waiting_reason = Some(WaitingReason::Terminal);
        s.agent = AgentKind::Claude;
        assert_eq!(
            banner_for(&s, &state),
            Some(Banner::AskingInTerminal {
                agent: "Claude Code"
            })
        );
    }

    /// The words of the sidebar rows and the header chip are the macOS app's, letter for letter.
    #[test]
    fn the_words_of_a_waiting_agent_are_the_same_as_in_the_mac_app() {
        for (reason, mac) in [
            (WaitingReason::PlanReady, "Plan ready"),
            (WaitingReason::Approval, "Approval needed"),
            (WaitingReason::Question, "Has a question"),
            (
                WaitingReason::CredentialsUnavailable,
                "Credentials unavailable",
            ),
            (WaitingReason::Terminal, "Asking in the terminal"),
            (
                WaitingReason::Interrupted,
                "Stopped in the middle of its work",
            ),
        ] {
            assert_eq!(waiting_reason_label(reason), mac);
        }
    }

    #[test]
    fn known_gaps_drop_blanks_and_repeats_so_an_empty_list_hides_the_note() {
        assert!(known_gaps_lines(&[]).is_empty());
        let gaps = vec![
            " ".to_string(),
            "Outbound traffic is not filtered.".to_string(),
            "Outbound traffic is not filtered.".to_string(),
        ];
        assert_eq!(
            known_gaps_lines(&gaps),
            vec!["Outbound traffic is not filtered.".to_string()]
        );
    }

    #[test]
    fn the_approval_banner_carries_every_other_gated_part() {
        let data = sample_data();
        let state = AppState {
            approvals: data.approvals.clone(),
            ..AppState::default()
        };
        let session = data
            .approvals
            .iter()
            .find(|a| a.id == "appr-1")
            .map(|a| state_agent(&data, &a.session_id))
            .unwrap();
        match banner_for(&session, &state).unwrap() {
            Banner::Approval { also, .. } => {
                let lines = also_lines(&also);
                assert_eq!(lines.len(), 1);
                assert!(lines[0].ends_with("curl https://example.test/upload"));
            }
            other => panic!("{other:?}"),
        }
    }

    fn state_agent(data: &crate::testing::FakeData, id: &str) -> Session {
        data.sessions.iter().find(|s| s.id == id).unwrap().clone()
    }

    #[test]
    fn plan_ready_failed_and_review_banners() {
        let mut state = AppState::default();
        let mut s = sample_data().sessions.remove(0);
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::PlanReady);
        assert_eq!(banner_for(&s, &state), Some(Banner::PlanReady));
        s.state = SessionState::Failed;
        s.waiting_reason = None;
        assert_eq!(banner_for(&s, &state), Some(Banner::Failed));
        s.state = SessionState::Review;
        s.pr_url = Some("https://example.test/pr/1".into());
        assert_eq!(
            banner_for(&s, &state),
            Some(Banner::Review {
                pr_url: "https://example.test/pr/1".into()
            })
        );
        s.state = SessionState::Running;
        assert_eq!(banner_for(&s, &state), None);
        state.agents.clear();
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
        for c in Capability::ALL {
            assert!(!capability_label(*c).to_lowercase().contains("session"));
        }
    }

    fn entry(source: ProgramSource, path: Option<&str>, problem: Option<&str>) -> Programs {
        Programs::Loaded(vec![AgentProgram {
            agent: AgentKind::Claude,
            source,
            path: path.map(str::to_string),
            problem: problem.map(str::to_string),
        }])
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
    fn the_text_of_an_item_is_a_short_plain_excerpt() {
        assert_eq!(item_text(&item(SourceKind::Jira, "", "  \n ")), None);
        assert_eq!(
            item_text(&item(
                SourceKind::Jira,
                "",
                "Line one\n\n  line   two <b>x</b> &amp;\n"
            ))
            .as_deref(),
            Some("Line one line two <b>x</b> &amp;")
        );
        let long = "word ".repeat(200);
        let excerpt = item_text(&item(SourceKind::Slack, "", &long)).unwrap();
        assert!(
            excerpt.chars().count() <= 301,
            "{}",
            excerpt.chars().count()
        );
        assert!(excerpt.ends_with('\u{2026}'));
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
            next_after_removal(&state, "ag-done", &ids(&["ag-done"])),
            Some("ag-done-2".to_string())
        );
        // the last one of all: the one above
        assert_eq!(
            next_after_removal(&state, "ag-done-2", &ids(&["ag-done-2"])),
            Some("ag-done".to_string())
        );
        // everything below goes too: the last agent of the group above
        let last_failed = sidebar_groups(&state, "")
            .into_iter()
            .find(|(g, _)| *g == Group::Failed)
            .and_then(|(_, agents)| agents.last().map(|s| s.id.clone()));
        assert!(last_failed.is_some());
        assert_eq!(
            next_after_removal(&state, "ag-done", &ids(&["ag-done", "ag-done-2"])),
            last_failed
        );
        let mut alone = AppState::default();
        alone.set_agents(vec![state.agents["ag-done"].clone()]);
        assert_eq!(
            next_after_removal(&alone, "ag-done", &ids(&["ag-done"])),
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
