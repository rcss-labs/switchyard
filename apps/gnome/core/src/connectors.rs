//! Connecting Jira, GitHub, Slack, 1Password and Yumdrake: the words, buttons and rules, without any screen.
//! docs/superpowers/specs/2026-12-23-connectors-design.md. The Mac's `Connectors.swift` is the model.

use crate::error::RpcError;
use crate::secret::Secret;
use crate::state::{Connectors, Notice};
use chrono::{DateTime, TimeZone};
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::fmt;
use switchyard_proto::{
    error_code, ConnectorAccess, ConnectorState, ConnectorStatus, Settings, SourceKind,
};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    Jira,
    Github,
    Slack,
    Onepassword,
    /// Yumdrake's login of the owner, for the Inbox. Its form holds both Yumdrake logins.
    Yumdrake,
    /// Yumdrake's login of agents.
    YumdrakeAgents,
    /// AWS alarms and costs: no token, the SSO profiles of the owner.
    Aws,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Site,
    Email,
    Token,
    AgentsToken,
}

/// Where the Yumdrake command is downloaded.
pub const YUMDRAKE_RELEASES: &str = "https://github.com/rcss-labs/yumdrake/releases";
pub const CLI_MISSING: &str = "The yumdrake command isn't installed here, so agents can't use it";
pub const CLI_RELEASES: &str = "Yumdrake CLI releases";
/// Under the Yumdrake card: a log an agent reads is not held by Yumdrake's data policy.
pub const YUMDRAKE_HELP: &str = "Agents can read every log their token allows. Give view_logs only for environments whose logs an AI may read.";
pub const ADDRESS_PROBLEM: &str = "Use an https address. http works only for localhost.";

/// A Slack app with the user scopes intake needs (docs/slack.md).
const SLACK_MANIFEST: &str = "display_information:\n  name: Switchyard\noauth_config:\n  scopes:\n    user:\n      - reactions:read\n      - channels:history\n      - groups:history\n      - im:history\n      - mpim:history\n      - users:read\n      - channels:read\n      - groups:read\n      - chat:write\n";

impl Service {
    pub const ALL: [Service; 7] = [
        Service::Jira,
        Service::Github,
        Service::Slack,
        Service::Onepassword,
        Service::Yumdrake,
        Service::YumdrakeAgents,
        Service::Aws,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Service::Jira => "jira",
            Service::Github => "github",
            Service::Slack => "slack",
            Service::Onepassword => "onepassword",
            Service::Yumdrake => "yumdrake",
            Service::YumdrakeAgents => "yumdrake_agents",
            Service::Aws => "aws",
        }
    }

    pub fn from_name(name: &str) -> Option<Service> {
        Service::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn title(self) -> &'static str {
        match self {
            Service::Jira => "Jira",
            Service::Github => "GitHub",
            Service::Slack => "Slack",
            Service::Onepassword => "1Password",
            Service::Yumdrake | Service::YumdrakeAgents => "Yumdrake",
            Service::Aws => "AWS",
        }
    }

    /// Which of the two logins of one server this is.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Service::Yumdrake => Some("Inbox"),
            Service::YumdrakeAgents => Some("Agents"),
            _ => None,
        }
    }

    pub fn is_yumdrake(self) -> bool {
        self.label().is_some()
    }

    /// The Inbox source it feeds; 1Password and the agents' login feed none.
    pub fn source(self) -> Option<SourceKind> {
        match self {
            Service::Jira => Some(SourceKind::Jira),
            Service::Github => Some(SourceKind::Github),
            Service::Slack => Some(SourceKind::Slack),
            Service::Onepassword | Service::YumdrakeAgents => None,
            Service::Yumdrake => Some(SourceKind::Yumdrake),
            Service::Aws => Some(SourceKind::Aws),
        }
    }

    /// What the form asks for, in this order.
    pub fn fields(self) -> &'static [Field] {
        match self {
            Service::Jira => &[Field::Site, Field::Email, Field::Token],
            Service::Yumdrake | Service::YumdrakeAgents => {
                &[Field::Site, Field::Token, Field::AgentsToken]
            }
            Service::Aws => &[],
            _ => &[Field::Token],
        }
    }

    /// The field an error of Core belongs to. One that this form does not have is about the token.
    pub fn field_of(self, sent: &str) -> Field {
        let field = match sent {
            "site" => Field::Site,
            "email" => Field::Email,
            _ if self == Service::YumdrakeAgents => Field::AgentsToken,
            _ => Field::Token,
        };
        if self.fields().contains(&field) {
            field
        } else {
            Field::Token
        }
    }

    /// Where the token is made. Yumdrake's page is on the owner's server: `cli_page`.
    pub fn token_page(self) -> String {
        match self {
            Service::Jira => "https://id.atlassian.com/manage-profile/security/api-tokens".into(),
            Service::Github => {
                "https://github.com/settings/tokens/new?description=Switchyard&scopes=repo".into()
            }
            Service::Slack => {
                let manifest: String = SLACK_MANIFEST
                    .bytes()
                    .map(|b| {
                        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                            (b as char).to_string()
                        } else {
                            format!("%{b:02X}")
                        }
                    })
                    .collect();
                format!("https://api.slack.com/apps?new_app=1&manifest_yaml={manifest}")
            }
            Service::Onepassword => {
                "https://developer.1password.com/docs/service-accounts/get-started".into()
            }
            Service::Yumdrake | Service::YumdrakeAgents | Service::Aws => String::new(),
        }
    }

    pub fn token_page_title(self) -> &'static str {
        match self {
            Service::Jira => "Create an API token",
            Service::Github => "Create a token",
            Service::Slack => "Create the Slack app",
            Service::Onepassword => "How to create a service account",
            Service::Yumdrake | Service::YumdrakeAgents => "Open the token page",
            Service::Aws => "",
        }
    }

    pub fn permissions(self) -> &'static str {
        match self {
            Service::Jira => "Choose \"Create API token\", not the one with scopes. It can do what your account can.",
            Service::Github => "Needs the repo scope.",
            Service::Slack => "Needs reactions:read, users:read, the four history scopes (channels, groups, im, mpim) and chat:write; channels:read and groups:read add channel names. Choose \"Install to workspace\", then copy the User OAuth Token.",
            Service::Onepassword => "A service account that may read the vaults your credentials are in.",
            Service::Yumdrake => "Your own read-only token. Allow view_logs, so that an agent you start on a run gets its log.",
            Service::YumdrakeAgents => "A token of a service user. A global admin of Yumdrake creates it. Start with read-only.",
            Service::Aws => "",
        }
    }
}

/// Told apart by shape as well as by colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Empty,
    Filled,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Connect,
    Edit,
    Disconnect,
    ReplaceToken,
    CheckAgain,
    CheckNow,
}

impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Action::Connect => "Connect…",
            Action::Edit => "Edit",
            Action::Disconnect => "Disconnect",
            Action::ReplaceToken => "Replace token",
            Action::CheckAgain => "Check again",
            Action::CheckNow => "Check now",
        }
    }
}

/// The accessible name of a card's button: the two Yumdrake lines have the same buttons.
pub fn action_name(action: Action, service: Service) -> String {
    match service.label() {
        Some(login) => format!("{} ({login})", action.title()),
        None => action.title().into(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub shape: Shape,
    pub words: String,
    pub actions: Vec<Action>,
    /// What is wrong although the login works.
    pub note: Option<String>,
    /// A sentence of Core that is no problem.
    pub info: Option<String>,
    /// The `yumdrake` command is not on this computer.
    pub cli_missing: bool,
}

fn filled(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|t| !t.is_empty())
}

/// A scope of `missing` in plain words, with its name.
fn permission(scope: &str) -> &str {
    match scope {
        "repo" => "your private repositories (repo)",
        "reactions:read" => "your reactions (reactions:read)",
        "channels:history" => "messages in public channels (channels:history)",
        "groups:history" => "messages in private channels (groups:history)",
        "im:history" => "direct messages (im:history)",
        "mpim:history" => "group messages (mpim:history)",
        "users:read" => "people's names (users:read)",
        "view_logs" => "run logs (view_logs)",
        other => other,
    }
}

/// "a", "a and b", "a, b and c".
fn joined(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [only] => only.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// `checks` is false with an older Core, which knows only whether a token is there.
pub fn card<Z: TimeZone>(
    service: Service,
    status: &ConnectorStatus,
    checks: bool,
    now: &DateTime<Z>,
) -> Card
where
    Z::Offset: fmt::Display,
{
    let mut card = state_card(service, status, checks, now);
    if service == Service::Aws {
        // There is no token to edit, and the command to run is Core's to say.
        card.actions.retain(|a| *a != Action::Edit);
        // Asking again is how a login that was renewed, or a new permission, is seen at once.
        if status.state == ConnectorState::Connected {
            card.actions.insert(0, Action::CheckNow);
        }
        // The card says the command itself, once for all the profiles of a login.
        card.note = None;
        if status.state == ConnectorState::Unchecked && status.is_set {
            card.words = "Connected, not checked yet".into();
        }
    }
    let Some(label) = service.label() else {
        return card;
    };
    // The two logins share a card, so each line says which it is.
    let mut words = std::mem::take(&mut card.words);
    if ["Not ", "Connected", "Saved"]
        .iter()
        .any(|start| words.starts_with(start))
    {
        words[..1].make_ascii_lowercase();
    }
    if service == Service::YumdrakeAgents && status.state == ConnectorState::Connected {
        words += match status.access {
            Some(ConnectorAccess::ReadOnly) => ", read-only",
            Some(ConnectorAccess::Changes) => ", may change things",
            None => "",
        };
    }
    card.words = format!("{label}: {words}");
    card.info = filled(&status.note).map(str::to_string);
    card.cli_missing = status.cli_missing == Some(true);
    if needs_token(status) {
        card.note = filled(&status.problem).map(str::to_string);
    }
    card
}

/// Whether Core keeps a login's token and will not use it until it is typed again.
pub fn needs_token(status: &ConnectorStatus) -> bool {
    status.is_set && status.state == ConnectorState::Unchecked && filled(&status.problem).is_some()
}

/// The state without which of the two Yumdrake logins it is.
fn state_card<Z: TimeZone>(
    service: Service,
    status: &ConnectorStatus,
    checks: bool,
    now: &DateTime<Z>,
) -> Card
where
    Z::Offset: fmt::Display,
{
    use Action::*;
    let made = |shape, words: String, actions: &[Action]| Card {
        shape,
        words,
        actions: actions.to_vec(),
        note: None,
        info: None,
        cli_missing: false,
    };
    let state = match status.state {
        ConnectorState::Unchecked if !status.is_set => ConnectorState::NotSet,
        _ if !checks && !status.is_set => ConnectorState::NotSet,
        state => state,
    };
    if state == ConnectorState::NotSet {
        return made(Shape::Empty, "Not connected".into(), &[Connect]);
    }
    if !checks {
        return made(Shape::Empty, "Saved, not checked".into(), &[Edit]);
    }
    match state {
        ConnectorState::Connected => {
            let mut words = "Connected".to_string();
            if let Some(account) = filled(&status.account) {
                words += &format!(" as {account}");
            }
            // The server of the two Yumdrake logins is one, and the form shows it.
            if let Some(place) = filled(&status.place).filter(|_| !service.is_yumdrake()) {
                words += &format!(" · {place}");
            }
            let mut card = made(Shape::Filled, words, &[Edit, Disconnect]);
            // Signed in, and still nothing arrives.
            if let (Service::Jira, Some(problem)) = (service, filled(&status.problem)) {
                card.shape = Shape::Warning;
                card.note = Some(format!("Jira does not accept the query: {problem}"));
            }
            card
        }
        ConnectorState::Refused => {
            let words = filled(&status.problem).map_or_else(
                || match service {
                    Service::Aws => "AWS refuses every login.".into(),
                    _ => format!("{} no longer accepts this token.", service.title()),
                },
                str::to_string,
            );
            match service {
                Service::Aws => made(Shape::Warning, words, &[CheckAgain, Disconnect]),
                _ => made(Shape::Warning, words, &[ReplaceToken, Disconnect]),
            }
        }
        ConnectorState::Incomplete => {
            let who = filled(&status.account)
                .map_or_else(|| "Connected".into(), |a| format!("Connected as {a}"));
            let words = if status.missing.is_empty() {
                filled(&status.problem).map_or_else(
                    || format!("{who}, but it lacks a permission."),
                    str::to_string,
                )
            } else {
                let missing: Vec<&str> = status.missing.iter().map(|m| permission(m)).collect();
                format!("{who}, but it may not read {}.", joined(&missing))
            };
            made(Shape::Warning, words, &[ReplaceToken, Disconnect])
        }
        ConnectorState::Unreachable => {
            let mut words = filled(&status.problem).map_or_else(
                || format!("{} cannot be reached.", service.title()),
                str::to_string,
            );
            if !words.ends_with('.') {
                words.push('.');
            }
            if let Some(worked) = status.worked_at {
                let worked = worked.with_timezone(&now.timezone());
                let format = if worked.date_naive() == now.date_naive() {
                    "%H:%M"
                } else {
                    "%-d %b, %H:%M"
                };
                words += &format!(" Last worked {}.", worked.format(format));
            }
            made(Shape::Warning, words, &[CheckAgain, Edit, Disconnect])
        }
        ConnectorState::Unchecked | ConnectorState::NotSet => made(
            Shape::Empty,
            "Saved, not checked yet".into(),
            &[CheckNow, Edit, Disconnect],
        ),
    }
}

/// A state of a newer Core says nothing about whether it works: read it as unchecked, so that the
/// list is not lost over it. An access it has newly is left out for the same reason.
pub fn tolerate_states(list: &mut Value) {
    let Some(entries) = list.as_array_mut() else {
        return;
    };
    for entry in entries {
        if let Some(fields) = entry.as_object_mut() {
            let known = |v: &Value| serde_json::from_value::<ConnectorAccess>(v.clone()).is_ok();
            if fields.get("access").is_some_and(|v| !known(v)) {
                fields.remove("access");
            }
        }
        let Some(state) = entry.get_mut("state") else {
            continue;
        };
        if serde_json::from_value::<ConnectorState>(state.clone()).is_err() {
            *state = json!(ConnectorState::Unchecked);
        }
    }
}

fn invisible(c: char) -> bool {
    matches!(u32::from(c),
        0x00AD | 0x034F | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x115F..=0x1160
        | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

/// A token or e-mail address holds no white space and nothing invisible, so a paste loses them.
pub fn clean_token(pasted: &str) -> String {
    pasted
        .chars()
        .filter(|&c| !(c.is_whitespace() || c.is_control() || invisible(c)))
        .collect()
}

/// The host of what was pasted or typed: `https://team.atlassian.net/jira/your-work` is
/// `team.atlassian.net`, and a word without a dot is a team of atlassian.net.
pub fn clean_site(pasted: &str) -> String {
    let lower = clean_token(pasted).to_lowercase();
    let rest = lower.split_once("://").map_or(&*lower, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let rest = rest.rsplit('@').next().unwrap_or("");
    let (host, port) = rest.split_once(':').unwrap_or((rest, ""));
    let mut host = host.trim_end_matches('.').to_string();
    if host.is_empty() {
        return host;
    }
    if !host.contains('.') {
        host.push_str(".atlassian.net");
    }
    if !port.is_empty() {
        host = format!("{host}:{port}");
    }
    host
}

/// `scheme://host[:port]` of a pasted or typed Yumdrake address, as Core keeps it. None for
/// what is no address, and for plain http to another computer.
pub fn clean_server(pasted: &str) -> Option<String> {
    let lower = clean_token(pasted).to_lowercase();
    let (scheme, rest) = lower.split_once("://").unwrap_or(("https", &lower));
    let rest = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let rest = rest.rsplit('@').next().unwrap_or("");
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, Some(port)),
        _ => (rest, None),
    };
    let host = host.trim_end_matches('.');
    let ipv6 = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .and_then(|h| h.parse::<std::net::Ipv6Addr>().ok());
    let named = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !(named || ipv6.is_some()) || port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return None;
    }
    let loopback = host == "localhost"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
        || ipv6.is_some_and(|ip| ip.is_loopback());
    if !(scheme == "https" || (scheme == "http" && loopback)) {
        return None;
    }
    let usual = if scheme == "https" { 443 } else { 80 };
    let port = port
        .and_then(|p| p.parse::<u16>().ok())
        .filter(|p| *p != usual)
        .map(|p| format!(":{p}"))
        .unwrap_or_default();
    Some(format!("{scheme}://{host}{port}"))
}

/// The page of a Yumdrake server where tokens are made.
pub fn cli_page(site: &str) -> Option<String> {
    clean_server(site).map(|server| format!("{server}/cli"))
}

/// What the site field should hold after a change, when the change was a paste of an address. More
/// than one character at once is a paste; typing "https://team" is left alone until the field is left.
pub fn site_after_paste(old: &str, new: &str) -> Option<String> {
    let pasted = new.chars().count() > old.chars().count() + 1 && new.contains('/');
    pasted.then(|| clean_site(new)).filter(|site| site != new)
}

/// As `site_after_paste`, for a Yumdrake address.
pub fn server_after_paste(old: &str, new: &str) -> Option<String> {
    let pasted = new.chars().count() > old.chars().count() + 1 && new.contains('/');
    pasted
        .then(|| clean_server(new))
        .flatten()
        .filter(|server| server != new)
}

/// An emptied query is the default one again.
pub fn query_or_default(text: &str) -> String {
    if text.trim().is_empty() {
        Settings::default().jira_jql
    } else {
        text.to_string()
    }
}

pub fn ticket_count(count: u64) -> String {
    let tickets = if count == 1 { "ticket" } else { "tickets" };
    format!("Finds {count} {tickets}")
}

/// Core never repeats a token; this keeps it that way on screen if it ever did.
pub fn without_token(message: &str, token: &str) -> String {
    if token.is_empty() {
        message.to_string()
    } else {
        message.replace(token, "•••")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Connect,
    Edit,
    Replace,
}

/// The heading of what Disconnect asks.
pub fn disconnect_title(service: Service) -> String {
    match service {
        Service::Yumdrake => "Disconnect Yumdrake (Inbox)?".into(),
        Service::YumdrakeAgents => "Disconnect Yumdrake (Agents)?".into(),
        _ => format!("Disconnect {}?", service.title()),
    }
}

/// What Disconnect asks before it does.
pub fn disconnect_message(service: Service) -> String {
    match service {
        Service::Jira => "The token is deleted and Jira is turned off. Site, email and JQL are kept. Items in the Inbox stay.".into(),
        Service::Github | Service::Slack => format!(
            "The token is deleted and {} is turned off. Items in the Inbox stay.",
            service.title()
        ),
        Service::Onepassword => "The token is deleted.".into(),
        Service::Yumdrake => "Your token is deleted and failed runs leave the Inbox. Agents keep their own login.".into(),
        Service::Aws => "AWS is turned off. Nothing is deleted, and your AWS configuration is not changed.".into(),
        Service::YumdrakeAgents => "The agents' token is deleted. Agents that are started or resumed from now on do not get it. The Inbox stays.".into(),
    }
}

/// Which form a card opens: a refused or incomplete login wants a new token.
pub fn form_mode(status: Option<&ConnectorStatus>) -> Mode {
    match status {
        Some(s) if s.is_set => match s.state {
            ConnectorState::Refused | ConnectorState::Incomplete => Mode::Replace,
            _ => Mode::Edit,
        },
        _ => Mode::Connect,
    }
}

/// What `connectors.connect` is sent. Printing it does not show the token.
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectRequest {
    pub service: Service,
    pub token: Option<Secret>,
    pub site: Option<String>,
    pub email: Option<String>,
    pub unchecked: bool,
}

impl ConnectRequest {
    /// The one place the token is read; the result goes into the request body only.
    pub fn params(&self) -> Value {
        let mut params = json!({"name": self.service.name()});
        if let Some(token) = &self.token {
            params["token"] = json!(token.expose());
        }
        if let Some(site) = &self.site {
            params["site"] = json!(site);
        }
        if let Some(email) = &self.email {
            params["email"] = json!(email);
        }
        if self.unchecked {
            params["unchecked"] = json!(true);
        }
        params
    }
}

/// What is typed into the one form of all services.
#[derive(Clone)]
pub struct Form {
    pub service: Service,
    pub mode: Mode,
    pub has_saved_token: bool,
    /// False: an older Core, which saves without asking the service.
    pub checks: bool,
    pub site: String,
    pub email: String,
    pub token: String,
    /// The Yumdrake form only: the agents' token, whether one is saved, the server the saved
    /// ones belong to, and the token that "Connect…" or "Replace token" was pressed for.
    pub agents_token: String,
    pub has_saved_agents: bool,
    /// Core has refused the saved one, so it is not one to keep.
    pub token_refused: bool,
    pub agents_refused: bool,
    /// Core will not use the saved one until it is typed again.
    pub token_stale: bool,
    pub agents_stale: bool,
    pub saved_site: String,
    /// The server Core has taken a login's token for since the form opened.
    pub token_at: Option<String>,
    pub agents_at: Option<String>,
    pub wanted: Option<Field>,
}

impl fmt::Debug for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Form({}, {:?})", self.service.name(), self.mode)
    }
}

impl Form {
    pub fn new(service: Service, mode: Mode, has_saved_token: bool, checks: bool) -> Form {
        Form {
            service,
            mode,
            has_saved_token,
            checks,
            site: String::new(),
            email: String::new(),
            token: String::new(),
            agents_token: String::new(),
            has_saved_agents: false,
            token_refused: false,
            agents_refused: false,
            token_stale: false,
            agents_stale: false,
            saved_site: String::new(),
            token_at: None,
            agents_at: None,
            wanted: None,
        }
    }

    /// Core ties a token to the server it was given for.
    fn moved(&self, field: Field) -> bool {
        let at = match field {
            Field::AgentsToken => &self.agents_at,
            _ => &self.token_at,
        };
        let stale = match field {
            Field::AgentsToken => self.agents_stale,
            _ => self.token_stale,
        };
        if at.is_none() && stale {
            return true;
        }
        clean_server(at.as_ref().unwrap_or(&self.saved_site)) != clean_server(&self.site)
    }

    fn holds(&self, field: Field) -> bool {
        match field {
            Field::Token => self.has_saved_token,
            Field::AgentsToken => self.has_saved_agents,
            Field::Site | Field::Email => false,
        }
    }

    /// Whether the field of a token may stay empty, because one is saved.
    fn keeps_saved(&self, field: Field) -> bool {
        if !self.service.is_yumdrake() {
            return field == Field::Token && self.mode == Mode::Edit && self.has_saved_token;
        }
        let refused = match field {
            Field::AgentsToken => self.agents_refused,
            _ => self.token_refused,
        };
        self.holds(field) && !refused && self.wanted != Some(field) && !self.moved(field)
    }

    fn is_empty(&self, field: Field) -> bool {
        match field {
            Field::Site => clean_site(&self.site).is_empty(),
            Field::Email => clean_token(&self.email).is_empty(),
            Field::Token => clean_token(&self.token).is_empty(),
            Field::AgentsToken => clean_token(&self.agents_token).is_empty(),
        }
    }

    /// A saved login that still wants its token typed for this server.
    pub fn missing_at_new_server(&self) -> Option<Field> {
        if !self.service.is_yumdrake() {
            return None;
        }
        [Field::Token, Field::AgentsToken]
            .into_iter()
            .find(|&f| self.holds(f) && self.moved(f) && self.is_empty(f))
    }

    pub fn first_empty_field(&self) -> Option<Field> {
        let fields = self.service.fields().iter();
        fields
            .copied()
            .find(|&f| self.is_empty(f) && !(self.service.is_yumdrake() && self.keeps_saved(f)))
    }

    pub fn can_submit(&self) -> bool {
        if self.service.is_yumdrake() {
            // Either login works without the other.
            let tokens = [Field::Token, Field::AgentsToken];
            // For a login that wants its token again, one of the two has to be typed.
            let waits =
                tokens.iter().all(|&f| self.is_empty(f)) && self.missing_at_new_server().is_some();
            return !self.is_empty(Field::Site)
                && !waits
                && self.wanted.is_none_or(|f| !self.is_empty(f))
                && tokens
                    .iter()
                    .any(|&f| !self.is_empty(f) || self.keeps_saved(f));
        }
        self.service
            .fields()
            .iter()
            .all(|&f| !self.is_empty(f) || self.keeps_saved(f))
    }

    pub fn title(&self) -> String {
        let title = self.service.title();
        match self.mode {
            Mode::Connect => format!("Connect {title}"),
            Mode::Edit => format!("Edit {title}"),
            Mode::Replace => format!("Replace the {title} token"),
        }
    }

    pub fn submit_title(&self) -> &'static str {
        if self.checks {
            "Check and save"
        } else {
            "Save"
        }
    }

    pub fn hint(&self, field: Field) -> Option<&'static str> {
        if self.service.is_yumdrake() && self.holds(field) && self.moved(field) {
            Some("Enter this token again for the new server")
        } else if self.keeps_saved(field) {
            Some("Leave empty to keep the present token")
        } else {
            // The agents' token is the one that need not be there.
            (field == Field::AgentsToken && self.wanted != Some(field)).then_some("Optional")
        }
    }

    pub fn request(&self, unchecked: bool) -> ConnectRequest {
        let jira = self.service == Service::Jira;
        let token = clean_token(&self.token);
        ConnectRequest {
            service: self.service,
            token: (!token.is_empty()).then(|| Secret::new(token)),
            site: jira.then(|| clean_site(&self.site)),
            email: jira.then(|| clean_token(&self.email)),
            unchecked,
        }
    }

    /// What is sent, in this order: one call, or one for each Yumdrake login, the owner's first.
    pub fn requests(&self, unchecked: bool) -> Vec<ConnectRequest> {
        if !self.service.is_yumdrake() {
            return vec![self.request(unchecked)];
        }
        let server = clean_server(&self.site).unwrap_or_default();
        let logins = [
            (Service::Yumdrake, &self.token),
            (Service::YumdrakeAgents, &self.agents_token),
        ];
        let request = |service, token: &str| ConnectRequest {
            service,
            token: (!token.is_empty()).then(|| Secret::new(token.to_string())),
            site: Some(server.clone()),
            email: None,
            unchecked,
        };
        let changed: Vec<ConnectRequest> = logins
            .iter()
            .filter_map(|&(service, typed)| {
                let token = clean_token(typed);
                (!token.is_empty()).then(|| request(service, &token))
            })
            .collect();
        if !changed.is_empty() {
            return changed;
        }
        // Nothing typed: the saved logins are checked again.
        logins
            .iter()
            .filter(|(service, _)| self.holds(service.field_of("token")))
            .map(|&(service, _)| request(service, ""))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// Under that field.
    Field(Field, String),
    /// Only then is "Save without checking" offered.
    Unreachable(String),
    Other(String),
}

/// A call as it is remembered once Core took it.
fn taken(request: &ConnectRequest) -> ConnectRequest {
    ConnectRequest {
        unchecked: false,
        ..request.clone()
    }
}

/// One opening of the form.
#[derive(Debug)]
pub struct FormState {
    pub form: Form,
    pub checking: bool,
    pub failure: Option<Failure>,
    /// Cancelled or saved: nothing more is sent.
    closed: bool,
    /// The call that runs, those still to make, and those Core took.
    current: Option<ConnectRequest>,
    queue: VecDeque<ConnectRequest>,
    /// The last call Core took of each login, while the form still says the same.
    done: Vec<ConnectRequest>,
}

impl FormState {
    pub fn new(form: Form) -> FormState {
        FormState {
            form,
            checking: false,
            failure: None,
            closed: false,
            current: None,
            queue: VecDeque::new(),
            done: vec![],
        }
    }

    /// The request to send, unless one runs already or the form is not filled in.
    pub fn begin(&mut self, unchecked: bool) -> Option<ConnectRequest> {
        if self.closed || self.checking || !self.form.can_submit() {
            return None;
        }
        self.failure = None;
        if self.form.service.is_yumdrake() && clean_server(&self.form.site).is_none() {
            self.failure = Some(Failure::Field(Field::Site, ADDRESS_PROBLEM.into()));
            return None;
        }
        self.checking = true;
        let all = self.form.requests(unchecked);
        // What Core took already is not sent again, unless nothing else would be.
        self.queue = all
            .iter()
            .filter(|r| !self.done.contains(&taken(r)))
            .cloned()
            .collect();
        if self.queue.is_empty() {
            if self.name_missing() {
                self.checking = false;
                return None;
            }
            self.queue = all.into();
        }
        self.current = self.queue.pop_front();
        self.current.clone()
    }

    /// Core took the running call: the next one to send, or none when the form is done.
    pub fn succeeded(&mut self) -> Option<ConnectRequest> {
        if let Some(request) = self.current.take() {
            self.took(&request);
        }
        self.current = self.queue.pop_front();
        self.checking = self.current.is_some();
        // Not done while a saved login still has no token for the new server: what Core took
        // is kept, so that it is not sent again.
        if self.current.is_none() && !self.name_missing() {
            self.done.clear();
        }
        self.current.clone()
    }

    /// Says under its field which login still wants its token.
    fn name_missing(&mut self) -> bool {
        let Some(field) = self.form.missing_at_new_server() else {
            return false;
        };
        let whose = match field {
            Field::AgentsToken => Service::YumdrakeAgents,
            _ => Service::Yumdrake,
        };
        let whose = whose.label().unwrap_or_default();
        let words = format!("{whose}: Enter this token again for the new server");
        self.failure = Some(Failure::Field(field, words));
        true
    }

    fn took(&mut self, request: &ConnectRequest) {
        self.done.retain(|d| d.service != request.service);
        self.done.push(taken(request));
        let form = &mut self.form;
        let field = match request.service {
            Service::Yumdrake => {
                form.has_saved_token = true;
                form.token_refused = false;
                form.token_at = request.site.clone();
                Field::Token
            }
            Service::YumdrakeAgents => {
                form.has_saved_agents = true;
                form.agents_refused = false;
                form.agents_at = request.site.clone();
                Field::AgentsToken
            }
            _ => return,
        };
        if form.wanted == Some(field) {
            form.wanted = None;
        }
    }

    /// Whether a token that was sent is still held for the next send.
    pub fn remembers_a_token(&self) -> bool {
        let calls = self.done.iter().chain(&self.queue).chain(&self.current);
        calls.into_iter().any(|r| r.token.is_some())
    }

    pub fn failed(&mut self, error: &RpcError, token: &str) {
        self.checking = false;
        // The longer first: masking a part of it would leave the rest to be read.
        let mut tokens = [clean_token(token), clean_token(&self.form.agents_token)];
        tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
        let mut words = error.user_message();
        for token in &tokens {
            words = without_token(&words, token);
        }
        let service = self
            .current
            .take()
            .map_or(self.form.service, |request| request.service);
        self.queue.clear();
        if let Some(whose) = service.label() {
            words = format!("{whose}: {words}");
        }
        self.failure = Some(match error {
            RpcError::Refused { field, .. } => Failure::Field(service.field_of(field), words),
            RpcError::Rpc { code, .. } if *code == error_code::CONNECTOR_UNREACHABLE => {
                Failure::Unreachable(words)
            }
            _ => Failure::Other(words),
        });
    }

    /// What Core said was about what was sent then.
    pub fn edited(&mut self) {
        if !self.checking {
            self.failure = None;
            let form = &self.form;
            let server = clean_server(&form.site);
            self.done.retain(|d| {
                let typed = match d.service {
                    Service::YumdrakeAgents => &form.agents_token,
                    _ => &form.token,
                };
                let sent = d.token.as_ref().map_or("", Secret::expose);
                d.site == server && sent == clean_token(typed)
            });
        }
    }

    pub fn offers_unchecked(&self) -> bool {
        self.form.checks && matches!(self.failure, Some(Failure::Unreachable(_)))
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.checking = false;
        self.form.token.clear();
        self.form.agents_token.clear();
        self.current = None;
        self.queue.clear();
        self.done.clear();
    }
}

/// The "Test" button next to Jira's query. An answer counts only while the query it was asked for
/// is still the one shown.
#[derive(Debug, Default)]
pub struct JqlTest {
    asked: u64,
    pub running: bool,
}

impl JqlTest {
    pub fn start(&mut self) -> u64 {
        self.asked += 1;
        self.running = true;
        self.asked
    }

    pub fn accepts(&mut self, ticket: u64) -> bool {
        let current = ticket == self.asked;
        if current {
            self.running = false;
        }
        current
    }

    pub fn edited(&mut self) {
        self.asked += 1;
        self.running = false;
    }
}

/// A source that is on and needs the owner: a row at the top of the Inbox.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceProblem {
    pub service: Service,
    pub words: String,
}

impl SourceProblem {
    pub fn button(&self) -> String {
        format!("Open {} settings", self.service.title())
    }

    /// The words of most states begin with the service; the others are prefixed with it.
    pub fn line(&self) -> String {
        let title = self.service.title();
        if self.words.starts_with(&format!("{title} ")) {
            self.words.clone()
        } else {
            format!("{title}: {}", self.words)
        }
    }
}

pub fn source_problems<Z: TimeZone>(
    connectors: &[ConnectorStatus],
    enabled: &[SourceKind],
    now: &DateTime<Z>,
) -> Vec<SourceProblem>
where
    Z::Offset: fmt::Display,
{
    Service::ALL
        .into_iter()
        .filter_map(|service| {
            service.source().filter(|s| enabled.contains(s))?;
            let status = connectors.iter().find(|c| c.name == service.name())?;
            // Without view_logs the runs arrive all the same: the card alone says it.
            if service == Service::Yumdrake
                && status.state == ConnectorState::Incomplete
                && status.missing == ["view_logs"]
            {
                return None;
            }
            // An expired login has its own row, with the command to copy.
            if service == Service::Aws && status.command.is_some() {
                return None;
            }
            let card = state_card(service, status, true, now);
            let words = match status.state {
                ConnectorState::Refused | ConnectorState::Incomplete => card.words,
                // Signed in, and something is still wrong: Jira does not accept the query.
                ConnectorState::Connected => card.note?,
                _ => return None,
            };
            Some(SourceProblem { service, words })
        })
        .collect()
}

/// Whether Core is known to have no Yumdrake, which "not listed yet" is not.
pub fn yumdrake_gone(connectors: &Connectors) -> bool {
    match connectors {
        Connectors::Unknown => false,
        Connectors::Unsupported => true,
        Connectors::Loaded(_) => !has_yumdrake(connectors),
    }
}

/// Whether this Core has the Yumdrake connectors.
pub fn has_yumdrake(connectors: &Connectors) -> bool {
    matches!(connectors, Connectors::Loaded(list)
        if list.iter().any(|c| c.name == Service::Yumdrake.name()))
}

/// Which card the notice of a refused login opens: the connector it names, else the one its title
/// begins with, else the first with a problem.
pub fn notice_service(notice: &Notice, problems: &[SourceProblem]) -> Option<Service> {
    notice
        .connector
        .as_deref()
        .and_then(Service::from_name)
        .or_else(|| {
            Service::ALL
                .into_iter()
                .find(|s| s.source().is_some() && notice.title.starts_with(s.title()))
        })
        .or_else(|| problems.first().map(|p| p.service))
}

/// A colour of the state words and shapes, as sRGB numbers.
pub struct Ink {
    pub name: &'static str,
    pub light: u32,
    pub dark: u32,
}

pub const OK: Ink = Ink {
    name: "ok",
    light: 0x1C6B30,
    dark: 0x6FD68A,
};
pub const PROBLEM: Ink = Ink {
    name: "problem",
    light: 0xA23B00,
    dark: 0xFFA14D,
};
pub const QUIET: Ink = Ink {
    name: "quiet",
    light: 0x55555A,
    dark: 0xBDBDC2,
};
pub const INKS: [Ink; 3] = [OK, PROBLEM, QUIET];
pub const LIGHT_BACKGROUNDS: [u32; 2] = [0xFFFFFF, 0xECECEC];
pub const DARK_BACKGROUNDS: [u32; 2] = [0x1E1E1E, 0x323232];

/// The contrast ratio of WCAG 2.
pub fn contrast(a: u32, b: u32) -> f64 {
    let luminance = |rgb: u32| {
        let channel = |shift: u32| {
            let c = f64::from((rgb >> shift) & 0xFF) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    };
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The keys to send to `settings.save`: what `draft` changed from `base`, moved onto what is stored
/// now. Core keeps every key it is not sent, so what a connect saved meanwhile is not put back.
pub fn settings_to_save(draft: &Settings, base: &Settings, fresh: &Settings) -> Map<String, Value> {
    let object = |s: &Settings| match json!(s) {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    let (before, now) = (object(base), object(fresh));
    let mut changes = object(draft);
    changes.retain(|key, value| before.get(key) != Some(value));
    if changes.contains_key("enabled_sources") {
        // Each source on its own: connecting turns one on while the owner changes another.
        let kept: Vec<SourceKind> = SourceKind::ALL
            .iter()
            .copied()
            .filter(|kind| {
                let (mine, was) = (
                    draft.enabled_sources.contains(kind),
                    base.enabled_sources.contains(kind),
                );
                if mine == was {
                    fresh.enabled_sources.contains(kind)
                } else {
                    mine
                }
            })
            .collect();
        changes.insert("enabled_sources".into(), json!(kept));
    }
    changes.retain(|key, value| now.get(key) != Some(value));
    changes
}
