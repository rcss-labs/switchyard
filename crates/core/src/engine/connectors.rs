//! Connecting Jira, GitHub, Slack, 1Password and the two Yumdrake logins: each login is checked with its service before it
//! is saved, and what the service last said is kept, without any token.

use super::inbox::kind_name;
use super::*;
use crate::call::{ConnectParams, SetTokenParams};
use crate::dispatch::Conn;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;
use switchyard_intake::check::{self, CheckError, Field, Identity, PollFailure, YumdrakeIdentity};
use switchyard_intake::Token;
use switchyard_proto::{ConnectorAccess, ConnectorState, ConnectorStatus, NoticeKind, SourceKind};
use switchyard_runner::caller;
use switchyard_secrets::{OpCheckError, Secret, SecretsError};

const CONNECTORS: [&str; 7] = [
    "jira",
    "github",
    "slack",
    "onepassword",
    YUMDRAKE,
    YUMDRAKE_AGENTS,
    AWS,
];
/// The owner's own login, which fills the Inbox.
const YUMDRAKE: &str = "yumdrake";
/// Read with the owner's SSO profiles: there is no token.
const AWS: &str = "aws";
/// The login that agents get.
pub(super) const YUMDRAKE_AGENTS: &str = "yumdrake_agents";
const SHARED_TOKEN: &str = "Agents need a token of their own.";
const SAME_PERSON: &str = "Runs that agents start count as yours: they appear in your Inbox, \
     and you may not be able to approve them.";
/// Failures in a row to reach a service before a connected entry says so.
const UNREACHABLE_AFTER: u32 = 3;

pub(super) fn source_kind(name: &str) -> Option<SourceKind> {
    match name {
        "jira" => Some(SourceKind::Jira),
        "github" => Some(SourceKind::Github),
        "slack" => Some(SourceKind::Slack),
        YUMDRAKE => Some(SourceKind::Yumdrake),
        AWS => Some(SourceKind::Aws),
        _ => None,
    }
}

fn is_yumdrake(name: &str) -> bool {
    name == YUMDRAKE || name == YUMDRAKE_AGENTS
}

/// Where a connector's token is stored.
#[derive(Clone, Copy)]
enum Slot {
    Source(SourceKind),
    OnePassword,
    YumdrakeAgents,
}

impl Slot {
    fn of(name: &str) -> Self {
        match source_kind(name) {
            Some(kind) => Slot::Source(kind),
            None if name == YUMDRAKE_AGENTS => Slot::YumdrakeAgents,
            None => Slot::OnePassword,
        }
    }

    fn get(self, b: &Broker) -> Result<Option<Secret>, SecretsError> {
        match self {
            Slot::Source(kind) => b.connector_token(kind),
            Slot::OnePassword => b.op_service_account_token(),
            Slot::YumdrakeAgents => b.yumdrake_agents_token(),
        }
    }

    fn has(self, b: &Broker) -> Result<bool, SecretsError> {
        match self {
            Slot::Source(kind) => b.has_connector_token(kind),
            Slot::OnePassword => b.has_op_service_account_token(),
            Slot::YumdrakeAgents => b.has_yumdrake_agents_token(),
        }
    }

    fn set(self, b: &Broker, token: Secret) -> Result<(), SecretsError> {
        match self {
            Slot::Source(kind) => b.set_connector_token(kind, token),
            Slot::OnePassword => b.set_op_service_account_token(token),
            Slot::YumdrakeAgents => b.set_yumdrake_agents_token(token),
        }
    }

    fn delete(self, b: &Broker) -> Result<(), SecretsError> {
        match self {
            Slot::Source(kind) => b.delete_connector_token(kind),
            Slot::OnePassword => b.delete_op_service_account_token(),
            Slot::YumdrakeAgents => b.delete_yumdrake_agents_token(),
        }
    }
}

/// A Yumdrake token is stored as `SERVER TOKEN`, in one entry: whoever reads it also reads the
/// server it was given for, so it cannot be sent to another one.
fn bind(server: &str, token: &Secret) -> Secret {
    Secret::new(format!("{server} {}", token.expose()))
}

/// The server and the token of a stored Yumdrake login. Without a server it is for none.
fn unbind(stored: &Secret) -> (String, Secret) {
    let (server, token) = stored.expose().split_once(' ').unwrap_or(("", ""));
    (server.to_string(), Secret::new(token.to_string()))
}

/// The server of both Yumdrake logins; `None` when none that may be asked is set.
pub(super) fn yumdrake_url(settings: &Settings) -> Option<String> {
    check::yumdrake_server(&settings.yumdrake_url)
}

/// A stored Yumdrake login that may be used now.
pub(super) struct YumdrakeLogin {
    /// The server in the settings, which is the one the token was given for.
    pub server: String,
    pub token: Secret,
    /// For the agents' environment: a refused token is not handed out.
    pub state: ConnectorState,
    /// Who the token belongs to, once the server was asked.
    pub user_id: Option<i64>,
}

/// Why there is no Yumdrake login to use.
pub(super) enum NoLogin {
    Server,
    Token,
    /// The stored token was given for another server: it has to be entered again.
    OtherServer,
    /// The stored token was saved while no server was set, so it is for none.
    SavedWithoutServer,
    /// The secret store could not be read.
    Unreadable(String),
}

impl NoLogin {
    /// Why a token that was stored for `bound_to` is not for the server that is set now.
    fn not_for_this_server(bound_to: &str) -> Self {
        match bound_to {
            "" => NoLogin::SavedWithoutServer,
            _ => NoLogin::OtherServer,
        }
    }

    pub(super) fn message(&self) -> &str {
        match self {
            NoLogin::Server => "Enter the Yumdrake server.",
            NoLogin::Token => "no token set",
            NoLogin::OtherServer => "Enter the token again: it was given for another server.",
            NoLogin::SavedWithoutServer => {
                "Enter the token again: it was saved before a server was set."
            }
            NoLogin::Unreadable(why) => why,
        }
    }
}

/// What a check found out about a login.
struct Who {
    identity: Identity,
    yumdrake: Option<YumdrakeIdentity>,
}

impl From<Identity> for Who {
    fn from(identity: Identity) -> Self {
        Who {
            identity,
            yumdrake: None,
        }
    }
}

impl From<YumdrakeIdentity> for Who {
    fn from(found: YumdrakeIdentity) -> Self {
        Who {
            identity: found.identity.clone(),
            yumdrake: Some(found),
        }
    }
}

/// The name the owner knows a service by.
pub(super) fn service_name(name: &str) -> &'static str {
    match name {
        "jira" => "Jira",
        "github" => "GitHub",
        "slack" => "Slack",
        "yumdrake" | "yumdrake_agents" => "Yumdrake",
        "aws" => "AWS",
        _ => "1Password",
    }
}

/// What a notice calls a login: Yumdrake has two.
fn login_name(name: &str) -> &'static str {
    match name {
        YUMDRAKE => "Yumdrake's Inbox login",
        YUMDRAKE_AGENTS => "Yumdrake's agents' login",
        _ => service_name(name),
    }
}

pub(super) fn no_longer_accepted(name: &str) -> String {
    match name {
        "jira" => "Jira no longer accepts this email and token.".into(),
        name => format!("{} no longer accepts this token.", service_name(name)),
    }
}

/// What is known of one connector. Stored, so that it is there right after a start; no secret.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Record {
    /// Never `not_set` or `incomplete`: those follow from the store and the settings.
    state: ConnectorState,
    account: Option<String>,
    place: Option<String>,
    problem: Option<String>,
    /// The permissions the service listed for the token.
    scopes: Option<Vec<String>>,
    checked_at: Option<DateTime<Utc>>,
    worked_at: Option<DateTime<Utc>>,
    failures: u32,
    /// Yumdrake: the owner of the token, the token itself, and what it may do.
    user_id: Option<i64>,
    token_id: Option<i64>,
    read_only: Option<bool>,
    may_view_logs: Option<bool>,
}

impl Record {
    /// The part whose change clients are told about.
    fn told(&self) -> Record {
        Record {
            checked_at: None,
            worked_at: None,
            failures: 0,
            ..self.clone()
        }
    }

    fn identified(&mut self, who: &Who) {
        let yumdrake = who.yumdrake.as_ref();
        self.user_id = yumdrake.map(|y| y.user_id);
        self.token_id = yumdrake.and_then(|y| y.token_id);
        self.read_only = yumdrake.map(|y| y.read_only);
        self.may_view_logs = yumdrake.map(|y| y.may_view_logs);
        let who = &who.identity;
        let known = |text: &str| (!text.is_empty()).then(|| text.to_string());
        self.account = known(&who.account);
        self.place = known(&who.place);
        self.scopes = who.scopes.clone();
    }

    /// What a check of the login found. `saved`: the login was accepted before it was stored.
    fn checked(
        &mut self,
        name: &str,
        result: &Result<Who, CheckError>,
        saved: bool,
        now: DateTime<Utc>,
    ) {
        self.checked_at = Some(now);
        self.failures = 0;
        match result {
            Ok(who) => {
                self.identified(who);
                self.state = ConnectorState::Connected;
                self.problem = None;
                self.worked_at = Some(now);
            }
            Err(CheckError::Login(reason)) => {
                self.state = ConnectorState::Refused;
                self.problem = Some(match saved {
                    true => no_longer_accepted(name),
                    false => reason.clone(),
                });
            }
            Err(CheckError::Refused { reason, .. }) => {
                self.state = ConnectorState::Refused;
                self.problem = Some(reason.clone());
            }
            // A server that does not answer says nothing new about a token it refused, and
            // agents must not get that one again.
            Err(CheckError::Unreachable(_))
                if name == YUMDRAKE_AGENTS && self.state == ConnectorState::Refused => {}
            Err(CheckError::Unreachable(why)) => {
                self.state = ConnectorState::Unreachable;
                self.problem = Some(why.clone());
            }
        }
    }

    /// What a poll of the inbox found.
    fn polled(&mut self, failure: Option<&(PollFailure, String)>, now: DateTime<Utc>) {
        self.checked_at = Some(now);
        match failure.map(|(failure, words)| (failure, words.as_str())) {
            None => {
                self.state = ConnectorState::Connected;
                self.problem = None;
                self.worked_at = Some(now);
                self.failures = 0;
            }
            Some((PollFailure::Refused, words)) => {
                self.state = ConnectorState::Refused;
                self.problem = Some(words.to_string());
                self.failures = 0;
            }
            Some((PollFailure::Unreachable(why), _)) => {
                self.failures = self.failures.saturating_add(1);
                let still_counts =
                    self.state == ConnectorState::Connected && self.failures < UNREACHABLE_AFTER;
                if self.state != ConnectorState::Refused && !still_counts {
                    self.state = ConnectorState::Unreachable;
                    self.problem = Some(why.clone());
                }
            }
            // Only a login that is accepted is told what is wrong with its query.
            Some((PollFailure::Query(reason), _)) => {
                self.state = ConnectorState::Connected;
                self.problem = Some(reason.clone());
                self.failures = 0;
            }
            // It answered, so the failures to reach it are not in a row any more.
            Some((PollFailure::Other, _)) => self.failures = 0,
        }
    }
}

/// An answer about a saved login. One that is not Yumdrake's, such as a gateway's sign-in page,
/// says nothing about the login: only the connect form takes it as a wrong address.
fn of_saved_login(name: &str, answer: Result<Who, CheckError>) -> Result<Who, CheckError> {
    match answer {
        Err(CheckError::Refused {
            field: Field::Site, ..
        }) if is_yumdrake(name) => Err(CheckError::Unreachable(
            "Yumdrake cannot be reached: the answer at its address is not Yumdrake's.".into(),
        )),
        answer => answer,
    }
}

/// What has to be entered before Jira can be asked at all.
pub(super) fn jira_lacks(settings: &Settings) -> Option<&'static str> {
    if settings.jira_base_url.trim().is_empty() {
        Some("Enter the Jira site.")
    } else if settings.jira_email.trim().is_empty() {
        Some("Enter your email.")
    } else {
        None
    }
}

/// The permissions a token lacks for what is asked of it. A service that lists none for
/// this token says nothing about them.
fn missing(name: &str, record: &Record) -> Vec<String> {
    if name == YUMDRAKE && record.may_view_logs == Some(false) {
        return vec!["view_logs".into()];
    }
    let Some(granted) = &record.scopes else {
        return Vec::new();
    };
    let needed: &[&str] = match name {
        "github" => &["repo"],
        // The marked messages, what was said around them, and who said it.
        "slack" => &[
            "reactions:read",
            "channels:history",
            "groups:history",
            "im:history",
            "mpim:history",
            "users:read",
        ],
        _ => &[],
    };
    needed
        .iter()
        .filter(|scope| !granted.iter().any(|g| g == *scope))
        .map(|scope| (*scope).to_string())
        .collect()
}

#[derive(Default)]
struct Table {
    records: HashMap<String, Record>,
    /// Counts the changes of each login, so an answer about an earlier one is dropped.
    generations: HashMap<String, u64>,
    /// Counts the tokens written and deleted for each, to tell a late write from a newer change.
    writes: HashMap<String, u64>,
    /// The connectors whose token was deleted and not written since.
    deleted: HashSet<String>,
}

pub(super) struct Connectors {
    file: PathBuf,
    table: Mutex<Table>,
    /// One change of a login at a time.
    pub(super) change: tokio::sync::Mutex<()>,
    /// AWS has no token: what is known of it is kept apart.
    pub(super) aws: super::aws::AwsState,
}

impl Connectors {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("connectors.json");
        let records = std::fs::read(&file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        Self {
            file,
            table: Mutex::new(Table {
                records,
                generations: HashMap::new(),
                writes: HashMap::new(),
                deleted: HashSet::new(),
            }),
            change: Default::default(),
            aws: super::aws::AwsState::load(data_dir),
        }
    }

    fn save(&self, records: &HashMap<String, Record>) {
        let new = self.file.with_extension("json.new");
        let written = serde_json::to_vec(records)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&new, text))
            .and_then(|()| std::fs::rename(&new, &self.file));
        if let Err(e) = written {
            tracing::warn!("cannot remember what is known of the connectors: {e}");
        }
    }
}

fn refused(field: Field, reason: impl Into<String>) -> RpcError {
    let reason = reason.into();
    let field = match field {
        Field::Token => "token",
        Field::Site => "site",
        Field::Email => "email",
        Field::Jql => "jql",
    };
    RpcError {
        code: error_code::CONNECTOR_REFUSED,
        data: Some(json!({"field": field, "reason": reason})),
        message: reason,
    }
}

fn check_error(error: CheckError) -> RpcError {
    match error {
        CheckError::Login(reason) => refused(Field::Token, reason),
        CheckError::Refused { field, reason } => refused(field, reason),
        CheckError::Unreachable(why) => rpc(error_code::CONNECTOR_UNREACHABLE, why),
    }
}

/// SecretsError text never contains a token.
fn store_unavailable(e: impl std::fmt::Display) -> RpcError {
    rpc(error_code::CREDENTIALS_UNAVAILABLE, e.to_string())
}

pub(super) fn cancelled() -> RpcError {
    conflict("cancelled: nothing was saved")
}

impl Engine {
    pub(super) fn connector_generation(&self, name: &str) -> u64 {
        let table = self.connectors.table.lock().unwrap();
        table.generations.get(name).copied().unwrap_or(0)
    }

    fn new_generation(&self, name: &str) {
        let mut table = self.connectors.table.lock().unwrap();
        *table.generations.entry(name.to_string()).or_default() += 1;
    }

    /// Changes what is known of a connector and tells the clients. With `of`, only while the login
    /// is still the one that generation was read for. False when it is not.
    fn update_record(&self, name: &str, of: Option<u64>, change: impl FnOnce(&mut Record)) -> bool {
        let (before, after) = {
            let mut table = self.connectors.table.lock().unwrap();
            if of.is_some_and(|g| table.generations.get(name).copied().unwrap_or(0) != g) {
                return false;
            }
            let record = table.records.entry(name.to_string()).or_default();
            let before = record.clone();
            change(record);
            let after = record.clone();
            if before != after {
                self.connectors.save(&table.records);
            }
            (before, after)
        };
        if before.told() != after.told() {
            self.bus.publish(&Event::ConnectorsChanged {});
            self.taught_stale();
        }
        let refused = |r: &Record| r.state == ConnectorState::Refused;
        let told_of = source_kind(name).is_some() || name == YUMDRAKE_AGENTS;
        if refused(&after) && !refused(&before) && told_of {
            self.bus.publish(&Event::Notice {
                kind: NoticeKind::ConnectorRefused,
                title: format!("{} is not connected any more", login_name(name)),
                body: after.problem.unwrap_or_default(),
                session_id: None,
                connector: Some(name.to_string()),
                question_id: None,
            });
        }
        true
    }

    fn entry(&self, name: &str, is_set: bool) -> ConnectorStatus {
        let mut entry = ConnectorStatus {
            name: name.into(),
            is_set,
            state: ConnectorState::NotSet,
            ..Default::default()
        };
        if !is_set {
            return entry;
        }
        let (record, owner) = {
            let table = self.connectors.table.lock().unwrap();
            let record = table.records.get(name).cloned().unwrap_or_default();
            let owner = table.records.get(YUMDRAKE).and_then(|r| r.user_id);
            (record, owner)
        };
        entry.access = record.read_only.map(|read_only| match read_only {
            true => ConnectorAccess::ReadOnly,
            false => ConnectorAccess::Changes,
        });
        if name == YUMDRAKE_AGENTS {
            let mut notes = Vec::new();
            if let Some((credential, var)) = self.own_yumdrake_credential() {
                notes.push(format!(
                    "Your credential {credential} sets {var}, so Switchyard gives agents \
                     neither YUMDRAKE_SERVER nor YUMDRAKE_TOKEN."
                ));
            }
            if record.user_id.is_some() && record.user_id == owner {
                notes.push(SAME_PERSON.into());
            }
            entry.note = (!notes.is_empty()).then(|| notes.join(" "));
        }
        entry.state = record.state;
        if record.state == ConnectorState::Connected {
            let missing = missing(name, &record);
            if !missing.is_empty() {
                entry.state = ConnectorState::Incomplete;
                entry.missing = missing;
            }
        }
        entry.account = record.account;
        entry.place = record.place;
        entry.problem = record.problem;
        entry.checked_at = record.checked_at;
        entry.worked_at = record.worked_at;
        entry
    }

    /// The name of the agents' login, once Yumdrake said it.
    pub(super) fn yumdrake_agents_account(&self) -> Option<String> {
        let table = self.connectors.table.lock().unwrap();
        table.records.get(YUMDRAKE_AGENTS)?.account.clone()
    }

    /// Whether the service listed the token's permissions and `scope` is not among them.
    pub(super) fn token_lacks(&self, name: &str, scope: &str) -> bool {
        let table = self.connectors.table.lock().unwrap();
        let granted = table.records.get(name).and_then(|r| r.scopes.as_ref());
        granted.is_some_and(|granted| !granted.iter().any(|g| g == scope))
    }

    async fn secrets<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Broker) -> Result<T, SecretsError> + Send + 'static,
    ) -> Result<T, RpcError> {
        let broker = self.broker.clone();
        super::blocking(self.cfg.secret_timeout, move || work(&broker))
            .await
            .map_err(store_unavailable)?
            .map_err(store_unavailable)
    }

    /// The id of the owner of the Inbox's token, once Yumdrake was asked.
    pub fn yumdrake_user(&self) -> Option<i64> {
        let table = self.connectors.table.lock().unwrap();
        table.records.get(YUMDRAKE).and_then(|r| r.user_id)
    }

    /// The login of `yumdrake` or `yumdrake_agents`, only when its token was given for the server
    /// that is set now. Everything that sends a stored Yumdrake token takes it from here.
    pub(super) async fn yumdrake_login(&self, name: &str) -> Result<YumdrakeLogin, NoLogin> {
        // A login that is being saved is read when it is whole.
        let _change = self.connectors.change.lock().await;
        let stored = self
            .saved_token(name)
            .await
            .map_err(|e| NoLogin::Unreadable(e.message))?
            .ok_or(NoLogin::Token)?;
        let server = yumdrake_url(&self.settings()).ok_or(NoLogin::Server)?;
        let (bound_to, token) = unbind(&stored);
        if bound_to != server {
            return Err(NoLogin::not_for_this_server(&bound_to));
        }
        let table = self.connectors.table.lock().unwrap();
        let record = table.records.get(name).cloned().unwrap_or_default();
        Ok(YumdrakeLogin {
            server,
            token,
            state: record.state,
            user_id: record.user_id,
        })
    }

    /// Checks the agents' token now and then, also while the Inbox does not ask Yumdrake: an
    /// expired one is told of once and is not handed out.
    pub(super) async fn watch_yumdrake_agents(self: Arc<Self>) {
        let every = self.cfg.yumdrake_check_every;
        tokio::time::sleep(every.min(Duration::from_secs(5))).await;
        loop {
            // Without a server the key store is not read. With no token there is nothing to ask;
            // a key store that fails is asked next time.
            if !self.settings().yumdrake_url.trim().is_empty() {
                let _ = self.check_login(YUMDRAKE_AGENTS).await;
                // Also when nothing changed: the command may have been installed since.
                self.taught_stale();
            }
            tokio::time::sleep(every).await;
        }
    }

    /// Who the Inbox's token belongs to, asked of Yumdrake for a token that nothing has named yet,
    /// such as one saved from the command line. The answer is kept like that of a check.
    /// `generation` is the one taken before `login` was read, so that an answer about a token
    /// that was replaced since is not kept for the new one.
    pub(super) async fn identify_yumdrake(
        &self,
        login: &YumdrakeLogin,
        generation: u64,
    ) -> Result<i64, String> {
        let answer = self
            .ask_service(YUMDRAKE, &login.token, &login.server, "")
            .await;
        let answer = of_saved_login(YUMDRAKE, answer);
        let now = self.now();
        let kept = self.update_record(YUMDRAKE, Some(generation), |record| {
            record.checked(YUMDRAKE, &answer, true, now)
        });
        match answer {
            Ok(Who {
                yumdrake: Some(found),
                ..
            }) if kept => Ok(found.user_id),
            Err(CheckError::Login(_)) => Err(no_longer_accepted(YUMDRAKE)),
            Err(CheckError::Refused { reason, .. }) => Err(format!("Yumdrake: {reason}")),
            Err(CheckError::Unreachable(why)) => Err(why),
            Ok(_) => Err("Yumdrake: the login changed meanwhile.".into()),
        }
    }

    /// The token as it is stored: a Yumdrake one with its server.
    async fn saved_token(&self, name: &str) -> Result<Option<Secret>, RpcError> {
        let slot = Slot::of(name);
        self.secrets(move |b| slot.get(b)).await
    }

    /// One token may not serve both Yumdrake logins: agents would get the owner's.
    async fn refuse_shared_token(
        &self,
        name: &str,
        server: &str,
        token: &Secret,
        token_id: Option<i64>,
    ) -> Result<(), RpcError> {
        let other = match name {
            YUMDRAKE => YUMDRAKE_AGENTS,
            _ => YUMDRAKE,
        };
        let Some(stored) = self.saved_token(other).await? else {
            return Ok(());
        };
        let (their_server, theirs) = unbind(&stored);
        let their_id = {
            let table = self.connectors.table.lock().unwrap();
            table.records.get(other).and_then(|r| r.token_id)
        };
        let same_id = their_server == server && token_id.is_some() && token_id == their_id;
        if theirs.expose() == token.expose() || same_id {
            return Err(refused(Field::Token, SHARED_TOKEN));
        }
        Ok(())
    }

    /// Nothing that was known of either Yumdrake login holds for another server.
    fn forget_yumdrake(&self, names: &[&str]) {
        for name in names {
            self.forget(name);
        }
    }

    /// Writes a token without undoing anything; see `write_token`.
    async fn store_token(&self, name: &str, token: Secret) -> Result<(), RpcError> {
        let slot = Slot::of(name);
        self.secrets(move |b| slot.set(b, token)).await
    }

    /// Counts a change of a stored token.
    fn count_write(&self, name: &str) -> u64 {
        let mut table = self.connectors.table.lock().unwrap();
        table.deleted.remove(name);
        let count = table.writes.entry(name.to_string()).or_default();
        *count += 1;
        *count
    }

    async fn delete_token(&self, name: &str) -> Result<(), RpcError> {
        let slot = Slot::of(name);
        self.count_write(name);
        self.secrets(move |b| slot.delete(b)).await?;
        let mut table = self.connectors.table.lock().unwrap();
        table.deleted.insert(name.to_string());
        Ok(())
    }

    /// Puts back what was stored before a change that failed; `None` when there was nothing.
    async fn restore_token(&self, name: &str, previous: Option<Secret>) {
        let restored = match previous {
            Some(token) => self.store_token(name, token).await,
            None => self.delete_token(name).await,
        };
        if let Err(e) = restored {
            self.forget(name);
            tracing::warn!(
                connector = name,
                "the previous token is lost: {}",
                e.message
            );
        }
    }

    fn writes_of(&self, name: &str) -> u64 {
        let table = self.connectors.table.lock().unwrap();
        table.writes.get(name).copied().unwrap_or(0)
    }

    /// Stores a new token; when that fails, the previous one is stored again. `previous` is
    /// `None` when it could not be read.
    ///
    /// The store can answer after Core has stopped waiting and said "not saved" (macOS asking the
    /// owner): what it did then is undone when it answers.
    async fn write_token(
        &self,
        name: &str,
        token: Secret,
        previous: Option<Option<Secret>>,
    ) -> Result<(), RpcError> {
        let write = self.count_write(name);
        let (broker, slot) = (self.broker.clone(), Slot::of(name));
        let mut running = tokio::task::spawn_blocking(move || slot.set(&broker, token));
        let Ok(done) = tokio::time::timeout(self.cfg.secret_timeout, &mut running).await else {
            let (engine, name) = (self.arc(), name.to_string());
            tokio::spawn(async move {
                let stored = matches!(running.await, Ok(Ok(())));
                engine.undo_late_write(&name, write, stored, previous).await;
            });
            return Err(store_unavailable("the secret store did not answer in time"));
        };
        let stored = done.map_err(store_unavailable)?.map_err(store_unavailable);
        if let (Err(_), Some(previous @ Some(_))) = (&stored, previous) {
            self.restore_token(name, previous).await;
        }
        stored
    }

    async fn undo_late_write(
        &self,
        name: &str,
        write: u64,
        stored: bool,
        previous: Option<Option<Secret>>,
    ) {
        let _change = self.connectors.change.lock().await;
        // A later change is the one to keep. A token deleted since is deleted again; a newer one
        // may be under the late one now.
        if self.writes_of(name) != write {
            let deleted = self.connectors.table.lock().unwrap().deleted.contains(name);
            if deleted && stored {
                self.restore_token(name, None).await;
            }
            self.forget(name);
            return;
        }
        match previous {
            // A write that failed can have removed the old one, too.
            Some(Some(token)) => self.restore_token(name, Some(token)).await,
            Some(None) if stored => self.restore_token(name, None).await,
            None if stored => self.forget(name),
            _ => {}
        }
    }

    /// The token stored may not be the one that was checked: nothing is known of it.
    fn forget(&self, name: &str) {
        self.new_generation(name);
        self.update_record(name, None, |record| *record = Record::default());
    }

    async fn is_set(&self, names: &'static [&'static str]) -> Result<Vec<bool>, RpcError> {
        self.secrets(move |b| {
            // AWS has no token in any store: its entry says whether it is connected.
            let has = |name: &&str| match *name {
                AWS => Ok(false),
                name => Slot::of(name).has(b),
            };
            Ok(names.iter().map(|n| has(n).unwrap_or(false)).collect())
        })
        .await
    }

    async fn status(&self, name: &str) -> Result<ConnectorStatus, RpcError> {
        let Some(at) = CONNECTORS.iter().position(|c| *c == name) else {
            return Err(invalid("no such connector"));
        };
        if name == AWS {
            return Ok(self.aws_entry());
        }
        let is_set = self.is_set(&CONNECTORS).await?;
        let mut entry = self.entry(name, is_set[at]);
        self.look_for_cli(&mut entry, false).await;
        Ok(entry)
    }

    /// Says on the agents' entry whether the `PATH` that agents get has the `yumdrake` command.
    /// Without the agents' login nobody is asked: the owner's shell can be slow to start. With
    /// `ask_again` it is started for a command that the known `PATH` lacks.
    async fn look_for_cli(&self, entry: &mut ConnectorStatus, ask_again: bool) {
        if entry.name != YUMDRAKE_AGENTS || !entry.is_set {
            return;
        }
        let programs = self.cfg.programs.clone();
        let found = tokio::task::spawn_blocking(move || match ask_again {
            true => programs.find("yumdrake"),
            false => programs.find_known("yumdrake"),
        })
        .await;
        entry.cli_missing = found.ok().map(|path| path.is_none());
    }

    pub(crate) async fn connectors_list(&self) -> ApiResult {
        let is_set = self.is_set(&CONNECTORS).await?;
        let mut entries = Vec::new();
        for (name, set) in CONNECTORS.iter().zip(is_set) {
            if *name == AWS {
                entries.push(self.aws_entry());
                continue;
            }
            let mut entry = self.entry(name, set);
            self.look_for_cli(&mut entry, false).await;
            entries.push(entry);
        }
        to_value(&entries)
    }

    /// Asks the service who a token belongs to, for no longer than one check may take.
    async fn ask_service(
        &self,
        name: &str,
        token: &Secret,
        site: &str,
        email: &str,
    ) -> Result<Who, CheckError> {
        let limit = self.cfg.connector_check_timeout;
        let late = || {
            let service = service_name(name);
            CheckError::Unreachable(format!(
                "{service} cannot be reached: it did not answer in time."
            ))
        };
        let token_text = Token::new(token.expose());
        let http = self.http.as_ref();
        let asked = async {
            if is_yumdrake(name) {
                let found = check::yumdrake(http, site, &token_text).await;
                return found.map(Who::from);
            }
            let found = match source_kind(name) {
                Some(SourceKind::Jira) => check::jira(http, site, email, &token_text).await,
                Some(SourceKind::Github) => check::github(http, &token_text).await,
                Some(SourceKind::Slack) => check::slack(http, &token_text).await,
                _ => self.ask_one_password(token.clone()).await,
            };
            found.map(Who::from)
        };
        tokio::time::timeout(limit, asked)
            .await
            .unwrap_or_else(|_| Err(late()))
    }

    async fn ask_one_password(&self, token: Secret) -> Result<Identity, CheckError> {
        let (broker, limit) = (self.broker.clone(), self.cfg.connector_check_timeout);
        let unreachable = || CheckError::Unreachable("1Password cannot be reached.".into());
        let counted = super::blocking(limit, move || broker.op_vault_count(&token, limit))
            .await
            .map_err(|_| unreachable())?;
        match counted {
            Ok(vaults) => Ok(Identity {
                account: "service account".into(),
                place: match vaults {
                    1 => "1 vault".into(),
                    n => format!("{n} vaults"),
                },
                scopes: None,
            }),
            Err(OpCheckError::Refused) => Err(CheckError::Login(
                "1Password did not accept this token.".into(),
            )),
            Err(OpCheckError::NotInstalled) => Err(CheckError::Unreachable(
                "The 1Password command line tool (op) is not installed on this computer.".into(),
            )),
            Err(OpCheckError::Unreachable(why)) => Err(CheckError::Unreachable(format!(
                "1Password cannot be reached: {why}."
            ))),
        }
    }

    /// Checks a login, then saves token, site and email together and turns the source on. A
    /// connection that closes before the saving began saves nothing.
    pub(crate) async fn connectors_connect(&self, conn: &Conn, p: ConnectParams) -> ApiResult {
        let name = p.name.as_str();
        if name == AWS {
            return self.aws_connect(conn).await;
        }
        let generation = self.connector_generation(name);
        let given = p
            .token
            .as_ref()
            .map(|t| Secret::new(crate::call::bare_token(t.expose())))
            .filter(|t| !t.is_empty());
        let yumdrake = is_yumdrake(name);
        // The server a saved Yumdrake token was given for.
        let mut bound_to = None;
        let token = match &given {
            Some(token) => token.clone(),
            None => {
                let saved = self
                    .saved_token(name)
                    .await?
                    .ok_or_else(|| refused(Field::Token, "Paste a token first."))?;
                match yumdrake {
                    true => {
                        let (server, token) = unbind(&saved);
                        bound_to = Some(server);
                        token
                    }
                    false => saved,
                }
            }
        };
        let typed = |value: &Option<String>| {
            let value = value.as_deref().map(str::trim).filter(|v| !v.is_empty());
            value.map(str::to_string)
        };
        let jira = name == "jira";
        let (given_site, given_email) = (typed(&p.site), typed(&p.email));
        let (mut site, mut email) = (String::new(), String::new());
        // Whether something of the check was stored before, not given now.
        let mut used_saved = given.is_none();
        if jira {
            let settings = self.settings();
            used_saved |= given_site.is_none() || given_email.is_none();
            site = match &given_site {
                Some(pasted) => check::jira_site(pasted).ok_or_else(|| {
                    refused(
                        Field::Site,
                        "That is not a site address. Enter it like team.atlassian.net.",
                    )
                })?,
                None => settings.jira_base_url.trim().to_string(),
            };
            email = given_email
                .clone()
                .unwrap_or_else(|| settings.jira_email.trim().to_string());
            if site.is_empty() {
                return Err(refused(Field::Site, "Enter the Jira site."));
            }
            if email.is_empty() {
                return Err(refused(Field::Email, "Enter your email."));
            }
        }
        if yumdrake {
            used_saved |= given_site.is_none();
            site = match &given_site {
                Some(pasted) => check::yumdrake_server(pasted).ok_or_else(|| {
                    refused(
                        Field::Site,
                        "That is not a server address. Enter it like yumdrake.example.com; \
                         http is only for this computer.",
                    )
                })?,
                None => yumdrake_url(&self.settings())
                    .ok_or_else(|| refused(Field::Site, NoLogin::Server.message()))?,
            };
            if let Some(server) = bound_to.filter(|server| *server != site) {
                let lacks = NoLogin::not_for_this_server(&server);
                return Err(refused(Field::Token, lacks.message()));
            }
        }
        let mut checked: Option<Who> = None;
        if !p.unchecked {
            let answer = tokio::select! {
                answer = self.ask_service(name, &token, &site, &email) => answer,
                () = caller::gone() => return Err(cancelled()),
            };
            checked = Some(answer.map_err(check_error)?);
        }

        let _change = self.connectors.change.lock().await;
        if conn.is_gone() {
            return Err(cancelled());
        }
        // What was saved, and checked, was replaced meanwhile: the check says nothing of it.
        if used_saved && self.connector_generation(name) != generation {
            checked = None;
            if given.is_none() && self.saved_token(name).await?.is_none() {
                return Err(refused(Field::Token, "Paste a token first."));
            }
        }
        let mut moved = false;
        if yumdrake {
            let token_id = checked
                .as_ref()
                .and_then(|who| who.yumdrake.as_ref()?.token_id);
            self.refuse_shared_token(name, &site, &token, token_id)
                .await?;
            moved = given_site.is_some() && yumdrake_url(&self.settings()).as_ref() != Some(&site);
        }
        let given = given.map(|token| match yumdrake {
            true => bind(&site, &token),
            false => token,
        });
        // Only what this call gave is written: the rest may have been saved anew meanwhile.
        let site = given_site.is_some().then_some(site);
        self.new_generation(name);
        let user = self.yumdrake_user();
        let saved = self.save_login(name, given, site, given_email).await;
        if saved.is_ok() {
            let now = self.now();
            self.update_record(name, None, |record| {
                *record = Record::default();
                if let Some(who) = checked {
                    record.checked(name, &Ok(who), false, now);
                }
            });
            if moved {
                let other = match name {
                    YUMDRAKE => YUMDRAKE_AGENTS,
                    _ => YUMDRAKE,
                };
                self.forget_yumdrake(&[other]);
            }
            let another =
                user.is_some_and(|user| self.yumdrake_user().is_some_and(|now| now != user));
            if yumdrake && (moved || another) {
                self.yumdrake_everyone_anew()?;
            }
        }
        // Again: an answer that was asked for while the login was being saved is dropped too.
        self.new_generation(name);
        saved?;
        self.bus.publish(&Event::ConnectorsChanged {});
        self.taught_stale();
        // Which runs are listed follows the Inbox's login, which a move of the agents' clears.
        if name == YUMDRAKE || (name == YUMDRAKE_AGENTS && moved) {
            self.publish_unseen();
        }
        to_value(&self.status(name).await?)
    }

    /// All or nothing: the token, then the settings; a failure of either brings back what was.
    async fn save_login(
        &self,
        name: &str,
        token: Option<Secret>,
        site: Option<String>,
        email: Option<String>,
    ) -> Result<(), RpcError> {
        // Without a token the saved login is only checked again: a source that is off stays off.
        let new_login = token.is_some();
        let replaced = match token {
            Some(token) => {
                let previous = self.saved_token(name).await.ok();
                self.write_token(name, token, previous.clone()).await?;
                Some(previous)
            }
            None => None,
        };
        let kind = source_kind(name);
        if kind.is_none() && !is_yumdrake(name) {
            return Ok(());
        }
        let saved = self.change_settings(|settings| {
            if is_yumdrake(name) {
                if let Some(server) = site {
                    settings.yumdrake_url = server;
                }
            } else if kind == Some(SourceKind::Jira) {
                if let Some(site) = site {
                    settings.jira_base_url = site;
                }
                if let Some(email) = email {
                    settings.jira_email = email;
                }
            }
            if let Some(kind) = kind.filter(|_| new_login) {
                if !settings.enabled_sources.contains(&kind) {
                    settings.enabled_sources.push(kind);
                }
            }
        });
        if saved.is_err() {
            if let Some(previous) = replaced {
                // One that could not be read is not there to keep: the new one must not stay
                // with the old site.
                self.restore_token(name, previous.flatten()).await;
            }
        }
        saved
    }

    /// With another login everybody's failures count from now, or those of days would come at once.
    fn yumdrake_everyone_anew(&self) -> Result<(), RpcError> {
        let now = self.now();
        self.change_settings(|settings| {
            if let Some(since) = &mut settings.yumdrake_everyone_since {
                *since = now;
            }
        })
    }

    fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), RpcError> {
        let _guard = self.settings_lock.lock().unwrap();
        let mut settings = self.settings();
        change(&mut settings);
        self.store.put_settings(&settings).map_err(store_err)
    }

    /// What is known follows the settings that were saved.
    pub(super) fn settings_changed(&self, before: &Settings, after: &Settings) {
        self.taught_stale();
        if before.suggest_agent_by_limits != after.suggest_agent_by_limits {
            self.publish_limits_now();
        }
        if yumdrake_url(before) != yumdrake_url(after) {
            self.forget_yumdrake(&[YUMDRAKE, YUMDRAKE_AGENTS]);
        }
        let shown = |s: &Settings| {
            let on = s.enabled_sources.contains(&SourceKind::Yumdrake);
            (on, yumdrake_url(s))
        };
        if shown(before) != shown(after) {
            self.publish_unseen();
        }
        self.aws_settings_changed(before, after);
        // The Mac's search index holds names until its app reads the settings again.
        if before.launcher != after.launcher {
            self.bus.publish(&Event::ConnectorsChanged {});
        }
        let site = |s: &Settings| (s.jira_base_url.clone(), s.jira_email.clone());
        if site(before) != site(after) {
            self.new_generation("jira");
            self.update_record("jira", None, |record| *record = Record::default());
        } else if before.jira_jql != after.jira_jql {
            self.update_record("jira", None, |record| {
                if record.state == ConnectorState::Connected {
                    record.problem = None;
                }
            });
        }
    }

    pub(crate) async fn connectors_set_token(&self, p: SetTokenParams) -> ApiResult {
        let name = p.name.as_str();
        let pasted = Secret::new(p.token);
        let token = Secret::new(crate::call::bare_token(pasted.expose()));
        let _change = self.connectors.change.lock().await;
        let token = match is_yumdrake(name) {
            true => {
                // Given for the server that is set now; with none set, for none.
                let server = yumdrake_url(&self.settings()).unwrap_or_default();
                self.refuse_shared_token(name, &server, &token, None)
                    .await?;
                bind(&server, &token)
            }
            false => token,
        };
        self.new_generation(name);
        let previous = self.saved_token(name).await.ok();
        let stored = self.write_token(name, token, previous).await;
        if stored.is_ok() {
            self.update_record(name, None, |record| *record = Record::default());
        }
        self.new_generation(name);
        stored?;
        self.bus.publish(&Event::ConnectorsChanged {});
        self.taught_stale();
        empty()
    }

    /// Something that was not entered is not the service refusing: nothing was asked.
    pub(super) fn lacking(&self, name: &str, generation: u64, what: &str) {
        self.update_record(name, Some(generation), |record| {
            *record = Record {
                problem: Some(what.to_string()),
                ..Record::default()
            };
        });
    }

    pub(crate) async fn connectors_check(&self, name: &str) -> ApiResult {
        // It has no token: what follows would read another login's.
        if name == AWS {
            return self.aws_check().await;
        }
        self.check_login(name).await?;
        let mut entry = self.status(name).await?;
        // The owner asked: a command installed just now is looked for again.
        self.look_for_cli(&mut entry, true).await;
        self.taught_stale();
        to_value(&entry)
    }

    /// Asks the service about a stored login and keeps what it said.
    async fn check_login(&self, name: &str) -> Result<(), RpcError> {
        let generation = self.connector_generation(name);
        // A Yumdrake token comes with the only server it may be sent to. The settings are not
        // read again for it: `settings.save` can change them at any time.
        let login = match is_yumdrake(name) {
            true => match self.yumdrake_login(name).await {
                Ok(login) => Some((login.token, Some(login.server))),
                Err(NoLogin::Token) => None,
                Err(NoLogin::Unreadable(why)) => return Err(store_unavailable(why)),
                Err(lacks) => {
                    self.lacking(name, generation, lacks.message());
                    None
                }
            },
            false => self.saved_token(name).await?.map(|token| (token, None)),
        };
        if let Some((token, server)) = login {
            let settings = self.settings();
            if let Some(lacks) = jira_lacks(&settings).filter(|_| name == "jira") {
                self.lacking(name, generation, lacks);
                return Ok(());
            }
            let site = server.unwrap_or_else(|| settings.jira_base_url.clone());
            let answer = self
                .ask_service(name, &token, &site, &settings.jira_email)
                .await;
            let answer = of_saved_login(name, answer);
            let now = self.now();
            self.update_record(name, Some(generation), |record| {
                record.checked(name, &answer, true, now)
            });
        }
        Ok(())
    }

    pub(crate) async fn connectors_disconnect(&self, name: &str) -> ApiResult {
        // It has no token: what follows would delete another login's.
        if name == AWS {
            return self.aws_disconnect().await;
        }
        let _change = self.connectors.change.lock().await;
        self.new_generation(name);
        let deleted = self.delete_token(name).await.and_then(|()| {
            let kind = source_kind(name);
            self.change_settings(|s| s.enabled_sources.retain(|k| Some(*k) != kind))
        });
        if deleted.is_ok() {
            self.update_record(name, None, |record| *record = Record::default());
        }
        self.new_generation(name);
        deleted?;
        self.bus.publish(&Event::ConnectorsChanged {});
        self.taught_stale();
        // Its items are not listed without it.
        if name == YUMDRAKE {
            self.publish_unseen();
        }
        to_value(&self.status(name).await?)
    }

    pub(crate) async fn connectors_test_query(&self, jql: &str) -> ApiResult {
        let token = self
            .saved_token("jira")
            .await?
            .ok_or_else(|| refused(Field::Token, "Connect Jira first."))?;
        let settings = self.settings();
        let token = Token::new(token.expose());
        let asked = check::jira_count(
            self.http.as_ref(),
            &settings.jira_base_url,
            &settings.jira_email,
            &token,
            jql,
        );
        let count = tokio::time::timeout(self.cfg.connector_check_timeout, asked)
            .await
            .map_err(|_| {
                rpc(
                    error_code::CONNECTOR_UNREACHABLE,
                    "Jira cannot be reached: it did not answer in time.",
                )
            })?
            .map_err(|e| match e {
                CheckError::Login(_) => refused(Field::Token, no_longer_accepted("jira")),
                other => check_error(other),
            })?;
        Ok(json!({"count": count}))
    }

    /// Takes over what a poll of a source found, unless its login was changed since it began.
    pub(super) async fn source_polled(
        &self,
        kind: SourceKind,
        generation: u64,
        token: &Secret,
        failure: Option<&(PollFailure, String)>,
    ) {
        let name = kind_name(kind);
        let now = self.now();
        if !self.update_record(name, Some(generation), |r| r.polled(failure, now)) {
            return;
        }
        // A token that was saved without a check is not named yet: ask once who it belongs to.
        let unnamed = {
            let table = self.connectors.table.lock().unwrap();
            let record = table.records.get(name);
            record.is_none_or(|r| r.account.is_none())
        };
        let answered = matches!(
            failure.map(|(failure, _)| failure),
            None | Some(PollFailure::Query(_)) | Some(PollFailure::Other)
        );
        // A Yumdrake login is named before its source is made, and its token goes to no other site.
        if !unnamed || !answered || kind == SourceKind::Yumdrake {
            return;
        }
        let settings = self.settings();
        let asked = self
            .ask_service(name, token, &settings.jira_base_url, &settings.jira_email)
            .await;
        if let Ok(who) = asked {
            self.update_record(name, Some(generation), |record| {
                record.identified(&who);
                if record.state == ConnectorState::Unchecked {
                    record.state = ConnectorState::Connected;
                    record.worked_at = Some(now);
                }
            });
        }
    }
}
