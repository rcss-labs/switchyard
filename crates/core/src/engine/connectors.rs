//! Connecting Jira, GitHub, Slack and 1Password: each login is checked with its service before it
//! is saved, and what the service last said is kept, without any token.

use super::inbox::kind_name;
use super::*;
use crate::call::{ConnectParams, SetTokenParams};
use crate::dispatch::Conn;
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use switchyard_intake::check::{self, CheckError, Field, Identity, PollFailure};
use switchyard_intake::Token;
use switchyard_proto::{ConnectorState, ConnectorStatus, NoticeKind, SourceKind};
use switchyard_runner::caller;
use switchyard_secrets::{OpCheckError, Secret, SecretsError};

const CONNECTORS: [&str; 4] = ["jira", "github", "slack", "onepassword"];
/// Failures in a row to reach a service before a connected entry says so.
const UNREACHABLE_AFTER: u32 = 3;

pub(super) fn source_kind(name: &str) -> Option<SourceKind> {
    match name {
        "jira" => Some(SourceKind::Jira),
        "github" => Some(SourceKind::Github),
        "slack" => Some(SourceKind::Slack),
        _ => None,
    }
}

/// The name the owner knows a service by.
pub(super) fn service_name(name: &str) -> &'static str {
    match name {
        "jira" => "Jira",
        "github" => "GitHub",
        "slack" => "Slack",
        "yumdrake" | "yumdrake_agents" => "Yumdrake",
        _ => "1Password",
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

    fn identified(&mut self, who: &Identity) {
        let known = |text: &str| (!text.is_empty()).then(|| text.to_string());
        self.account = known(&who.account);
        self.place = known(&who.place);
        self.scopes = who.scopes.clone();
    }

    /// What a check of the login found. `saved`: the login was accepted before it was stored.
    fn checked(
        &mut self,
        name: &str,
        result: &Result<Identity, CheckError>,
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
            Err(CheckError::Unreachable(why)) => {
                self.state = ConnectorState::Unreachable;
                self.problem = Some(why.clone());
            }
        }
    }

    /// What a poll of the inbox found.
    fn polled(&mut self, name: &str, failure: Option<&PollFailure>, now: DateTime<Utc>) {
        self.checked_at = Some(now);
        match failure {
            None => {
                self.state = ConnectorState::Connected;
                self.problem = None;
                self.worked_at = Some(now);
                self.failures = 0;
            }
            Some(PollFailure::Refused) => {
                self.state = ConnectorState::Refused;
                self.problem = Some(no_longer_accepted(name));
                self.failures = 0;
            }
            Some(PollFailure::Unreachable(why)) => {
                self.failures = self.failures.saturating_add(1);
                let still_counts =
                    self.state == ConnectorState::Connected && self.failures < UNREACHABLE_AFTER;
                if self.state != ConnectorState::Refused && !still_counts {
                    self.state = ConnectorState::Unreachable;
                    self.problem = Some(why.clone());
                }
            }
            // Only a login that is accepted is told what is wrong with its query.
            Some(PollFailure::Query(reason)) => {
                self.state = ConnectorState::Connected;
                self.problem = Some(reason.clone());
                self.failures = 0;
            }
            // It answered, so the failures to reach it are not in a row any more.
            Some(PollFailure::Other) => self.failures = 0,
        }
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
    change: tokio::sync::Mutex<()>,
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

fn cancelled() -> RpcError {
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
        }
        let refused = |r: &Record| r.state == ConnectorState::Refused;
        if refused(&after) && !refused(&before) && source_kind(name).is_some() {
            self.bus.publish(&Event::Notice {
                kind: NoticeKind::ConnectorRefused,
                title: format!("{} is not connected any more", service_name(name)),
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
        let record = {
            let table = self.connectors.table.lock().unwrap();
            table.records.get(name).cloned().unwrap_or_default()
        };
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

    async fn saved_token(&self, name: &str) -> Result<Option<Secret>, RpcError> {
        let kind = source_kind(name);
        self.secrets(move |b| match kind {
            Some(kind) => b.connector_token(kind),
            None => b.op_service_account_token(),
        })
        .await
    }

    /// Writes a token without undoing anything; see `write_token`.
    async fn store_token(&self, name: &str, token: Secret) -> Result<(), RpcError> {
        let kind = source_kind(name);
        self.secrets(move |b| match kind {
            Some(kind) => b.set_connector_token(kind, token),
            None => b.set_op_service_account_token(token),
        })
        .await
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
        let kind = source_kind(name);
        self.count_write(name);
        self.secrets(move |b| match kind {
            Some(kind) => b.delete_connector_token(kind),
            None => b.delete_op_service_account_token(),
        })
        .await?;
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
        let (broker, kind) = (self.broker.clone(), source_kind(name));
        let mut running = tokio::task::spawn_blocking(move || match kind {
            Some(kind) => broker.set_connector_token(kind, token),
            None => broker.set_op_service_account_token(token),
        });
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
            let has = |name: &&str| match source_kind(name) {
                Some(kind) => b.has_connector_token(kind),
                None => b.has_op_service_account_token(),
            };
            Ok(names.iter().map(|n| has(n).unwrap_or(false)).collect())
        })
        .await
    }

    async fn status(&self, name: &str) -> Result<ConnectorStatus, RpcError> {
        let Some(at) = CONNECTORS.iter().position(|c| *c == name) else {
            return Err(invalid("name must be jira, github, slack or onepassword"));
        };
        let is_set = self.is_set(&CONNECTORS).await?;
        Ok(self.entry(name, is_set[at]))
    }

    pub(crate) async fn connectors_list(&self) -> ApiResult {
        let is_set = self.is_set(&CONNECTORS).await?;
        let entries = CONNECTORS.iter().zip(is_set);
        to_value(
            &entries
                .map(|(name, set)| self.entry(name, set))
                .collect::<Vec<_>>(),
        )
    }

    /// Asks the service who a token belongs to, for no longer than one check may take.
    async fn ask_service(
        &self,
        name: &str,
        token: &Secret,
        site: &str,
        email: &str,
    ) -> Result<Identity, CheckError> {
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
            match source_kind(name) {
                Some(SourceKind::Jira) => check::jira(http, site, email, &token_text).await,
                Some(SourceKind::Github) => check::github(http, &token_text).await,
                Some(SourceKind::Slack) => check::slack(http, &token_text).await,
                // Not in CONNECTORS yet, so nobody asks.
                Some(SourceKind::Yumdrake) => {
                    Err(CheckError::Unreachable("Yumdrake is not known yet.".into()))
                }
                None => self.ask_one_password(token.clone()).await,
            }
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
        let generation = self.connector_generation(name);
        let given = p
            .token
            .as_ref()
            .map(|t| Secret::new(crate::call::bare_token(t.expose())))
            .filter(|t| !t.is_empty());
        let token = match &given {
            Some(token) => token.clone(),
            None => self
                .saved_token(name)
                .await?
                .ok_or_else(|| refused(Field::Token, "Paste a token first."))?,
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
        let mut checked = None;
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
        // Only what this call gave is written: the rest may have been saved anew meanwhile.
        let site = given_site.is_some().then_some(site);
        self.new_generation(name);
        let saved = self.save_login(name, given, site, given_email).await;
        if saved.is_ok() {
            let now = self.now();
            self.update_record(name, None, |record| {
                *record = Record::default();
                if let Some(who) = checked {
                    record.checked(name, &Ok(who), false, now);
                }
            });
        }
        // Again: an answer that was asked for while the login was being saved is dropped too.
        self.new_generation(name);
        saved?;
        self.bus.publish(&Event::ConnectorsChanged {});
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
        let replaced = match token {
            Some(token) => {
                let previous = self.saved_token(name).await.ok();
                self.write_token(name, token, previous.clone()).await?;
                Some(previous)
            }
            None => None,
        };
        let Some(kind) = source_kind(name) else {
            return Ok(());
        };
        let saved = self.change_settings(|settings| {
            if kind == SourceKind::Jira {
                if let Some(site) = site {
                    settings.jira_base_url = site;
                }
                if let Some(email) = email {
                    settings.jira_email = email;
                }
            }
            if !settings.enabled_sources.contains(&kind) {
                settings.enabled_sources.push(kind);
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

    fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), RpcError> {
        let _guard = self.settings_lock.lock().unwrap();
        let mut settings = self.settings();
        change(&mut settings);
        self.store.put_settings(&settings).map_err(store_err)
    }

    /// What is known follows the settings that were saved.
    pub(super) fn settings_changed(&self, before: &Settings, after: &Settings) {
        if before.suggest_agent_by_limits != after.suggest_agent_by_limits {
            self.publish_limits_now();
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
        self.new_generation(name);
        let previous = self.saved_token(name).await.ok();
        let stored = self.write_token(name, token, previous).await;
        if stored.is_ok() {
            self.update_record(name, None, |record| *record = Record::default());
        }
        self.new_generation(name);
        stored?;
        self.bus.publish(&Event::ConnectorsChanged {});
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
        let generation = self.connector_generation(name);
        if let Some(token) = self.saved_token(name).await? {
            let settings = self.settings();
            if let Some(lacks) = jira_lacks(&settings).filter(|_| name == "jira") {
                self.lacking(name, generation, lacks);
                return to_value(&self.status(name).await?);
            }
            let answer = self
                .ask_service(name, &token, &settings.jira_base_url, &settings.jira_email)
                .await;
            let now = self.now();
            self.update_record(name, Some(generation), |record| {
                record.checked(name, &answer, true, now)
            });
        }
        to_value(&self.status(name).await?)
    }

    pub(crate) async fn connectors_disconnect(&self, name: &str) -> ApiResult {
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
        failure: Option<&PollFailure>,
    ) {
        let name = kind_name(kind);
        let now = self.now();
        if !self.update_record(name, Some(generation), |r| r.polled(name, failure, now)) {
            return;
        }
        // A token that was saved without a check is not named yet: ask once who it belongs to.
        let unnamed = {
            let table = self.connectors.table.lock().unwrap();
            let record = table.records.get(name);
            record.is_none_or(|r| r.account.is_none())
        };
        let answered = matches!(
            failure,
            None | Some(PollFailure::Query(_)) | Some(PollFailure::Other)
        );
        if !unnamed || !answered {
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
