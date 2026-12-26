//! The owner's OAuth client, the accounts and their tokens. `calendar.json` names the client and
//! the accounts, the key store holds the client's secret and one refresh token for each account,
//! and access tokens are only in memory.

use super::super::own_file;
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use switchyard_proto::{
    CalendarAccount, CalendarAccounts, CalendarEntry, NoticeKind, RemoveAccountParams,
    SetClientParams, SignInStep,
};
use switchyard_secrets::{calendar_key, Secret, SecretsError, CALENDAR_CLIENT_KEY};
use tokio::sync::watch;

/// The file in the data folder. No secret is in it.
const FILE: &str = "calendar.json";
const EXPIRED: &str = "A Google login has expired. Sign in again.";
const CLIENT_CHANGED: &str = "Sign in again: the client changed.";
const NO_KEY_STORE: &str = "The key store cannot be read.";
const BAD_CLIENT: &str = "Google does not accept the client ID and secret. Change the client.";
const UNREACHABLE: &str = "Google cannot be reached.";
const CHANGED_MEANWHILE: &str = "The login changed while Google was asked.";
const TESTING: &str =
    "Your Google project is in Testing, so logins end after 7 days. Set it to In production.";
/// A login that ends younger than this says that the project is in Testing.
const YOUNG: chrono::TimeDelta = chrono::TimeDelta::days(8);
/// An access token with less than this left is not used.
const SPARE: chrono::TimeDelta = chrono::TimeDelta::seconds(60);

#[derive(Default)]
pub(crate) struct Kept {
    /// One change of the file and the key store at a time. Taken only on a blocking thread, and
    /// before any other lock.
    change: Mutex<()>,
    /// `calendar.json` as it is on the disk. Nothing else is locked while this is held.
    file: Mutex<OnDisk>,
    /// By the account's name in small letters.
    tokens: Mutex<HashMap<String, Slot>>,
    slots: AtomicU64,
}

#[derive(Default)]
struct OnDisk {
    /// None until the file was read; then only this Core's own writes change it.
    file: Option<CalendarFile>,
    /// That it cannot be read has been said.
    failing: bool,
}

/// One account's access token. A slot that was removed belongs to a login that is over: what is
/// still being asked for it is not kept.
struct Slot {
    id: u64,
    access: Option<(Secret, DateTime<Utc>)>,
    /// Set while one request is under way, so that there is only one.
    asking: Option<watch::Receiver<Option<Asked>>>,
}

type Asked = Result<Secret, CalendarError>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct CalendarFile {
    pub(crate) client_id: String,
    #[serde(default)]
    pub(crate) accounts: Vec<StoredAccount>,
    /// Whether this client was told that its project is in Testing.
    #[serde(default)]
    testing_said: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredAccount {
    pub(crate) account: String,
    /// When the owner signed in.
    pub(crate) since: DateTime<Utc>,
    /// Why it has to sign in again, as a sentence. Kept, so that the owner is told once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ended: Option<String>,
}

impl CalendarFile {
    fn write(&self, data_dir: &Path) -> Result<(), RpcError> {
        let text = serde_json::to_vec(self).map_err(internal)?;
        own_file::write(&data_dir.join(FILE), &text).map_err(internal)
    }

    fn position(&self, account: &str) -> Option<usize> {
        self.accounts
            .iter()
            .position(|a| a.account.eq_ignore_ascii_case(account))
    }
}

/// Whether a calendar is on: as the owner chose, else when it is its account's primary one.
pub(super) fn calendar_is_on(settings: &Settings, account: &str, id: &str, primary: bool) -> bool {
    settings
        .calendar
        .calendars
        .iter()
        .find(|c| c.account.eq_ignore_ascii_case(account) && c.id == id)
        .map_or(primary, |choice| choice.on)
}

/// How an account is: `connected`, `refused` or `unreachable`, and why.
pub(super) fn account_state(
    stored: &StoredAccount,
    seen: Option<&AccountSeen>,
) -> (ConnectorState, Option<String>) {
    if let Some(why) = &stored.ended {
        return (ConnectorState::Refused, Some(why.clone()));
    }
    match seen {
        Some(seen)
            if matches!(
                seen.state,
                ConnectorState::Refused | ConnectorState::Unreachable
            ) =>
        {
            (seen.state, seen.problem.clone())
        }
        // Also one that was not asked yet.
        _ => (ConnectorState::Connected, None),
    }
}

fn key_store(e: impl std::fmt::Display) -> RpcError {
    rpc(error_code::CREDENTIALS_UNAVAILABLE, e.to_string())
}

impl Engine {
    /// What `calendar.json` says: read once, then from memory. A read that fails is no answer,
    /// and is tried again at the next call.
    pub(crate) fn calendar_file(&self) -> Result<CalendarFile, RpcError> {
        let mut on_disk = self.calendar.accounts.file.lock().unwrap();
        if let Some(file) = &on_disk.file {
            return Ok(file.clone());
        }
        match own_file::try_read::<CalendarFile>(&self.cfg.data_dir.join(FILE)) {
            Ok(file) => {
                on_disk.file = Some(file.clone());
                on_disk.failing = false;
                Ok(file)
            }
            Err(e) => {
                let why = format!("{FILE} cannot be read: {e}");
                // Once, until it works again.
                if !on_disk.failing {
                    tracing::warn!("{why}");
                }
                on_disk.failing = true;
                Err(internal(why))
            }
        }
    }

    /// The disk first: what cannot be written changes nothing. The caller holds the change lock.
    fn calendar_save(&self, file: CalendarFile) -> Result<(), RpcError> {
        file.write(&self.cfg.data_dir)?;
        self.calendar.accounts.file.lock().unwrap().file = Some(file);
        Ok(())
    }

    /// For a test that changes `calendar.json` behind Core's back: the next use reads it again.
    #[doc(hidden)]
    pub fn calendar_read_file_again(&self) {
        self.calendar.accounts.file.lock().unwrap().file = None;
    }

    /// Whether an account is signed in, for a hold that waits for the calendar after a start.
    pub(crate) fn calendar_has_accounts(&self) -> bool {
        self.calendar_file()
            .is_ok_and(|file| !file.accounts.is_empty())
    }

    /// One change of the file and the key store by itself, for a blocking thread.
    fn calendar_alone<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Engine) -> T + Send + 'static,
    ) -> impl FnOnce() -> T + Send + 'static {
        let engine = self.arc();
        move || {
            let kept = &engine.calendar.accounts.change;
            let _one = kept.lock().unwrap_or_else(|e| e.into_inner());
            work(&engine)
        }
    }

    /// Runs one change off the async threads. One that takes too long is reported and still
    /// ends whole.
    pub(super) async fn calendar_change<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Engine) -> T + Send + 'static,
    ) -> Result<T, String> {
        super::super::blocking(self.cfg.secret_timeout, self.calendar_alone(work))
            .await
            .map_err(|e| e.to_string())
    }

    pub(super) fn calendar_forget_token(&self, account: &str) {
        let mut tokens = self.calendar.accounts.tokens.lock().unwrap();
        tokens.remove(&account.to_lowercase());
    }

    pub(crate) async fn calendar_set_client(&self, params: SetClientParams) -> ApiResult {
        let client_id = params.client_id;
        let secret = params.secret.filter(|s| !s.is_empty()).map(Secret::new);
        self.calendar_change(move |engine| -> Result<(), RpcError> {
            let waiting = engine
                .calendar
                .seen
                .lock()
                .unwrap()
                .sign_in
                .as_ref()
                .is_some_and(|s| s.state == SignInStep::Waiting);
            if waiting {
                return Err(conflict("A sign-in is waiting. Finish or cancel it first."));
            }
            if client_id.is_empty() {
                return engine.calendar_disconnect();
            }
            engine.calendar_save_client(client_id, secret)?;
            engine.calendar_changed();
            engine.calendar.wanted.notify_one();
            Ok(())
        })
        .await
        .map_err(key_store)??;
        to_value(&self.calendar_card()?)
    }

    fn calendar_save_client(
        &self,
        client_id: String,
        secret: Option<Secret>,
    ) -> Result<(), RpcError> {
        // Before the key store: nothing is touched for a file that cannot be read.
        let mut file = self.calendar_file()?;
        // The secret first: a client is only named once its secret is there.
        match secret {
            Some(secret) => self.broker.set_calendar_secret(CALENDAR_CLIENT_KEY, secret),
            None => self.broker.delete_calendar_secret(CALENDAR_CLIENT_KEY),
        }
        .map_err(key_store)?;
        let changed = file.client_id != client_id;
        if changed {
            // A login belongs to the client it was given to.
            for account in &mut file.accounts {
                account.ended = Some(CLIENT_CHANGED.into());
            }
            file.client_id = client_id;
            file.testing_said = false;
        }
        self.calendar_save(file)?;
        self.calendar.accounts.tokens.lock().unwrap().clear();
        let mut seen = self.calendar.seen.lock().unwrap();
        for account in seen.accounts.values_mut() {
            if changed {
                account.state = ConnectorState::Refused;
                account.problem = Some(CLIENT_CHANGED.into());
            } else if [Some(BAD_CLIENT), Some(rounds::NOT_ENABLED)]
                .contains(&account.problem.as_deref())
            {
                account.state = ConnectorState::Connected;
                account.problem = None;
            }
        }
        Ok(())
    }

    /// Removes the client, every account and every token, ends the hold by the calendar and
    /// tells the apps. The file stays until the key store gave all of them up; from then on a
    /// step that fails stops none of the others.
    fn calendar_disconnect(&self) -> Result<(), RpcError> {
        for stored in self.calendar_file()?.accounts {
            self.broker
                .delete_calendar_secret(&calendar_key(&stored.account))
                .map_err(key_store)?;
        }
        self.broker
            .delete_calendar_secret(CALENDAR_CLIENT_KEY)
            .map_err(key_store)?;
        let removed = match std::fs::remove_file(self.cfg.data_dir.join(FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(internal(e)),
            _ => {
                self.calendar.accounts.file.lock().unwrap().file = Some(Default::default());
                Ok(())
            }
        };
        self.calendar.accounts.tokens.lock().unwrap().clear();
        {
            let mut seen = self.calendar.seen.lock().unwrap();
            seen.accounts.clear();
            seen.checked_at = None;
            seen.sign_in = None;
        }
        let forgotten = self.calendar_forget_choices(None);
        self.hold_set_meeting(None);
        self.calendar_changed();
        self.calendar.wanted.notify_one();
        removed.and(forgotten)
    }

    /// The owner's choices of one account's calendars, or of all.
    fn calendar_forget_choices(&self, account: Option<&str>) -> Result<(), RpcError> {
        let _one = self.settings_lock.lock().unwrap();
        let mut settings = self.settings();
        let before = settings.calendar.calendars.len();
        settings
            .calendar
            .calendars
            .retain(|c| account.is_some_and(|a| !c.account.eq_ignore_ascii_case(a)));
        if settings.calendar.calendars.len() != before {
            self.store.put_settings(&settings).map_err(store_err)?;
        }
        Ok(())
    }

    /// What Core knows: the file, what was last seen and the owner's choices.
    fn calendar_card(&self) -> Result<CalendarAccounts, RpcError> {
        let file = self.calendar_file()?;
        let settings = self.settings();
        let seen = self.calendar.seen.lock().unwrap();
        let accounts = file.accounts.iter().map(|stored| {
            let known = seen.accounts.get(&stored.account);
            let (state, problem) = account_state(stored, known);
            let calendars = known
                .iter()
                .flat_map(|k| &k.calendars)
                .map(|c| CalendarEntry {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    primary: c.primary,
                    on: calendar_is_on(&settings, &stored.account, &c.id, c.primary),
                });
            CalendarAccount {
                account: stored.account.clone(),
                state,
                problem,
                calendars: calendars.collect(),
            }
        });
        Ok(CalendarAccounts {
            accounts: accounts.collect(),
            sign_in: seen.sign_in.clone(),
            checked_at: seen.checked_at,
            client_id: Some(file.client_id).filter(|id| !id.is_empty()),
        })
    }

    pub(crate) async fn calendar_accounts(&self) -> ApiResult {
        self.calendar_card_opened();
        to_value(&self.calendar_card()?)
    }

    pub(crate) async fn calendar_remove_account(&self, params: RemoveAccountParams) -> ApiResult {
        self.calendar_change(move |engine| -> Result<(), RpcError> {
            let mut file = engine.calendar_file()?;
            let at = file
                .position(&params.account)
                .ok_or_else(|| not_found("account"))?;
            let account = file.accounts[at].account.clone();
            engine
                .broker
                .delete_calendar_secret(&calendar_key(&account))
                .map_err(key_store)?;
            file.accounts.remove(at);
            // The token is gone: a step that fails from here on stops none of the others.
            let saved = engine.calendar_save(file);
            engine.calendar_forget_token(&account);
            engine
                .calendar
                .seen
                .lock()
                .unwrap()
                .accounts
                .remove(&account);
            let forgotten = engine.calendar_forget_choices(Some(&account));
            engine.calendar_changed();
            engine.calendar.wanted.notify_one();
            saved.and(forgotten)
        })
        .await
        .map_err(key_store)??;
        to_value(&self.calendar_card()?)
    }

    /// The access token in memory, or a new one for the stored refresh token. Callers at the
    /// same time get the answer of one request.
    pub async fn calendar_access_token(&self, account: &str) -> Result<Secret, CalendarError> {
        let mut answer = {
            let kept = &self.calendar.accounts;
            let mut tokens = kept.tokens.lock().unwrap();
            let slot = tokens
                .entry(account.to_lowercase())
                .or_insert_with(|| Slot {
                    id: kept.slots.fetch_add(1, Ordering::SeqCst),
                    access: None,
                    asking: None,
                });
            if let Some((access, until)) = &slot.access {
                if *until - self.now() > SPARE {
                    return Ok(access.clone());
                }
            }
            match &slot.asking {
                Some(under_way) => under_way.clone(),
                None => {
                    let (tell, told) = watch::channel(None);
                    slot.asking = Some(told.clone());
                    let (engine, account, id) = (self.arc(), account.to_string(), slot.id);
                    // By itself, so that a caller who gives up takes nothing from the others.
                    tokio::spawn(async move {
                        let asked = engine.calendar_refresh(&account, id).await;
                        engine.calendar_slot(&account, id, |slot| slot.asking = None);
                        tell.send_replace(Some(asked));
                    });
                    told
                }
            }
        };
        let answered = answer.wait_for(Option::is_some).await;
        answered
            .ok()
            .and_then(|a| a.clone())
            .unwrap_or_else(|| Err(CalendarError::Unreachable(UNREACHABLE.into())))
    }

    /// Changes the slot `id` of an account, unless its login is over meanwhile.
    fn calendar_slot(&self, account: &str, id: u64, change: impl FnOnce(&mut Slot)) -> bool {
        let mut tokens = self.calendar.accounts.tokens.lock().unwrap();
        let slot = tokens.get_mut(&account.to_lowercase());
        slot.filter(|s| s.id == id).map(change).is_some()
    }

    async fn calendar_refresh(&self, account: &str, id: u64) -> Asked {
        let file = self
            .calendar_file()
            .map_err(|e| CalendarError::Unreachable(e.message))?;
        if file.client_id.is_empty() {
            return Err(CalendarError::NoClient);
        }
        // One that has to sign in again is not sent to Google.
        let login = match file.position(account) {
            Some(at) if file.accounts[at].ended.is_none() => file.accounts[at].since,
            _ => return Err(CalendarError::Expired),
        };
        let (broker, key) = (self.broker.clone(), calendar_key(account));
        let stored = super::super::blocking(self.cfg.secret_timeout, move || {
            let secret = broker.calendar_secret(CALENDAR_CLIENT_KEY)?;
            Ok::<_, SecretsError>((secret, broker.calendar_secret(&key)?))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|read| read.map_err(|e| e.to_string()));
        match &stored {
            Ok(_) => self.calendar_trouble_over(account, NO_KEY_STORE),
            Err(_) => self.calendar_trouble(account, NO_KEY_STORE),
        }
        let (secret, refresh) = stored.map_err(CalendarError::KeyStore)?;
        // A login without its token is over, and says nothing about the project.
        let Some(refresh) = refresh else {
            self.calendar_end(account, login, LoginEnd::Expired, false)
                .await;
            return Err(CalendarError::Expired);
        };
        let request =
            oauth::refresh_request(&self.cfg.google, &file.client_id, secret.as_ref(), &refresh);
        let response = self.http.send(request).await;
        let response = response.map_err(|_| CalendarError::Unreachable(UNREACHABLE.into()))?;
        let answer = oauth::token_answer(response.status, &response.body);
        // The end of a login names the login it is about, so that a newer one stays.
        match &answer {
            Err(oauth::TokenError::Ended) => {
                self.calendar_login_ended(account, login, LoginEnd::Expired)
                    .await;
                return Err(CalendarError::Expired);
            }
            Err(oauth::TokenError::Blocked(said)) => {
                let mut sent = vec![&refresh];
                sent.extend(secret.as_ref());
                let said = oauth::sentence(said, &sent);
                self.calendar_login_ended(account, login, LoginEnd::Blocked(said.clone()))
                    .await;
                return Err(CalendarError::Refused(said));
            }
            _ => {}
        }
        // What was asked for an account or a client that is gone meanwhile is nothing.
        if !self.calendar_slot(account, id, |_| {}) {
            return Err(self.calendar_gone(account));
        }
        match answer {
            Ok(tokens) => {
                let lasts = tokens.expires_in.min(86_400) as i64;
                let until = self.now() + chrono::TimeDelta::seconds(lasts);
                let access = tokens.access.clone();
                if !self.calendar_slot(account, id, |slot| slot.access = Some((access, until))) {
                    return Err(self.calendar_gone(account));
                }
                self.calendar_trouble_over(account, BAD_CLIENT);
                Ok(tokens.access)
            }
            Err(oauth::TokenError::BadClient) => {
                self.calendar_trouble(account, BAD_CLIENT);
                Err(CalendarError::Refused(BAD_CLIENT.into()))
            }
            Err(oauth::TokenError::Other(429)) => Err(CalendarError::Limited),
            Err(oauth::TokenError::Other(status)) => Err(CalendarError::Unreachable(format!(
                "Google answered with status {status}."
            ))),
            Err(oauth::TokenError::Ended | oauth::TokenError::Blocked(_)) => {
                unreachable!("answered above")
            }
        }
    }

    /// Why a request whose login is no longer there gives nothing.
    fn calendar_gone(&self, account: &str) -> CalendarError {
        let file = match self.calendar_file() {
            Ok(file) => file,
            Err(e) => return CalendarError::Unreachable(e.message),
        };
        if file.client_id.is_empty() {
            return CalendarError::NoClient;
        }
        match file.position(account) {
            Some(at) if file.accounts[at].ended.is_none() => {
                CalendarError::Unreachable(CHANGED_MEANWHILE.into())
            }
            _ => CalendarError::Expired,
        }
    }

    /// An account that cannot be asked for now says why. Not one that is gone, and not over a
    /// `refused`.
    fn calendar_trouble(&self, account: &str, problem: &str) {
        {
            let mut seen = self.calendar.seen.lock().unwrap();
            // Under the lock: a removal saves the file before it forgets what was seen.
            if self.calendar_login(account).is_none() {
                return;
            }
            let entry = seen.accounts.entry(account.to_string()).or_default();
            if entry.state == ConnectorState::Refused || entry.problem.as_deref() == Some(problem) {
                return;
            }
            entry.state = ConnectorState::Unreachable;
            entry.problem = Some(problem.into());
        }
        self.calendar_changed();
    }

    /// Takes `problem` back, when it is what the account says.
    fn calendar_trouble_over(&self, account: &str, problem: &str) {
        {
            let mut seen = self.calendar.seen.lock().unwrap();
            let entry = seen.accounts.get_mut(account);
            let Some(entry) = entry.filter(|e| e.problem.as_deref() == Some(problem)) else {
                return;
            };
            entry.state = ConnectorState::Connected;
            entry.problem = None;
        }
        self.calendar_changed();
    }

    /// A new account, or a new refresh token for one that is there. `client_id` is the client
    /// that the code was exchanged with: a login of another one than the file names now is not
    /// saved.
    pub async fn calendar_add_account(
        &self,
        account: &str,
        client_id: &str,
        refresh: Secret,
    ) -> Result<(), CalendarError> {
        let (account, client_id) = (account.to_string(), client_id.to_string());
        // Waited for to its end: a key store may ask the owner first, and a login is only
        // "not saved" when the write failed.
        let save = self.calendar_alone(move |engine| {
            let mut file = engine
                .calendar_file()
                .map_err(|e| CalendarError::KeyStore(e.message))?;
            if file.client_id.is_empty() {
                return Err(CalendarError::NoClient);
            }
            if file.client_id != client_id {
                return Err(CalendarError::Refused(CLIENT_CHANGED.into()));
            }
            engine
                .broker
                .set_calendar_secret(&calendar_key(&account), refresh)
                .map_err(|e| CalendarError::KeyStore(e.to_string()))?;
            let new = StoredAccount {
                account: account.clone(),
                since: engine.now(),
                ended: None,
            };
            let old = match file.position(&account) {
                Some(at) => Some(std::mem::replace(&mut file.accounts[at], new).account),
                None => {
                    file.accounts.push(new);
                    None
                }
            };
            if let Err(e) = engine.calendar_save(file) {
                // No key for an account that no file names.
                if old.is_none() {
                    let key = calendar_key(&account);
                    if let Err(e) = engine.broker.delete_calendar_secret(&key) {
                        tracing::warn!("a Google login is left in the key store: {e}");
                    }
                }
                return Err(CalendarError::KeyStore(e.message));
            }
            engine.calendar_forget_token(&account);
            {
                let mut seen = engine.calendar.seen.lock().unwrap();
                if let Some(mut known) = old.and_then(|old| seen.accounts.remove(&old)) {
                    known.state = ConnectorState::Connected;
                    known.problem = None;
                    seen.accounts.insert(account, known);
                }
            }
            engine.calendar_changed();
            engine.calendar.wanted.notify_one();
            Ok(())
        });
        tokio::task::spawn_blocking(save)
            .await
            .map_err(|e| CalendarError::KeyStore(e.to_string()))?
    }

    /// Which login an account has now: what [`Engine::calendar_login_ended`] is given, taken
    /// before Google is asked.
    pub fn calendar_login(&self, account: &str) -> Option<DateTime<Utc>> {
        let file = self.calendar_file().ok()?;
        file.position(account).map(|at| file.accounts[at].since)
    }

    /// Marks the account refused and tells the owner once. Does nothing when the owner signed
    /// in again since `login`.
    pub async fn calendar_login_ended(&self, account: &str, login: DateTime<Utc>, why: LoginEnd) {
        self.calendar_end(account, login, why, true).await;
    }

    async fn calendar_end(
        &self,
        account: &str,
        login: DateTime<Utc>,
        why: LoginEnd,
        may_be_testing: bool,
    ) {
        let account = account.to_string();
        let ended = self.calendar_change(move |engine| {
            engine.calendar_refuse(&account, login, why, may_be_testing)
        });
        if let Err(e) = ended.await {
            tracing::warn!("the end of a Google login is not kept: {e}");
        }
    }

    fn calendar_refuse(
        &self,
        account: &str,
        login: DateTime<Utc>,
        why: LoginEnd,
        may_be_testing: bool,
    ) {
        // Without the file nothing is known of the account.
        let Ok(mut file) = self.calendar_file() else {
            return;
        };
        let Some(at) = file.position(account) else {
            return;
        };
        if file.accounts[at].since != login {
            return;
        }
        // Also what was only seen counts: a file that could not be saved says nothing.
        let seen_refused = {
            let seen = self.calendar.seen.lock().unwrap();
            let known = seen.accounts.get(&file.accounts[at].account);
            known
                .filter(|k| k.state == ConnectorState::Refused)
                .and_then(|k| k.problem.clone())
        };
        let now = self.now();
        let stored = &mut file.accounts[at];
        let told = stored.ended.is_some() || seen_refused.is_some();
        let young = now - stored.since < YOUNG;
        let problem = stored.ended.clone().or(seen_refused);
        let problem = problem.unwrap_or_else(|| match &why {
            LoginEnd::Expired => EXPIRED.into(),
            LoginEnd::Blocked(said) => format!("{said} Your administrator must allow this app."),
        });
        if !told {
            stored.ended = Some(problem.clone());
        }
        let name = stored.account.clone();
        let testing =
            may_be_testing && !told && why == LoginEnd::Expired && young && !file.testing_said;
        file.testing_said |= testing;
        if !told {
            if let Err(e) = self.calendar_save(file) {
                tracing::warn!("the end of a Google login is not kept: {}", e.message);
            }
        }
        self.calendar_forget_token(&name);
        {
            let mut seen = self.calendar.seen.lock().unwrap();
            let entry = seen.accounts.entry(name.clone()).or_default();
            entry.state = ConnectorState::Refused;
            entry.problem = Some(problem.clone());
        }
        if told {
            return;
        }
        let (title, body) = match why {
            LoginEnd::Expired if testing => ("A Google login has expired", TESTING.into()),
            LoginEnd::Expired => (
                "A Google login has expired",
                format!("Sign in again. {name}"),
            ),
            LoginEnd::Blocked(_) => ("A Google account is blocked", format!("{problem} {name}")),
        };
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::ConnectorRefused,
            title: title.into(),
            body,
            session_id: None,
            connector: Some("calendar".into()),
            question_id: None,
        });
        self.calendar_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_intake::FakeHttp;
    use switchyard_proto::{SignInState, SignInStep};
    use switchyard_secrets::SystemRunner;

    fn engine(dir: &Path) -> Arc<Engine> {
        let mut cfg = CoreConfig::from_env().unwrap();
        cfg.home = dir.join("home");
        cfg.data_dir = dir.join("data");
        cfg.aws_config_file = dir.join("home/.aws/config");
        std::fs::create_dir_all(&cfg.data_dir).unwrap();
        Engine::new(
            cfg,
            Arc::new(Store::open_in_memory().unwrap()),
            // Refused before anything is asked of the key store.
            Arc::new(Broker::new(Arc::new(SystemRunner))),
            Arc::new(FakeHttp::new(|_| unreachable!("nothing is asked"))),
            EventBus::new(),
        )
    }

    #[tokio::test]
    async fn the_client_stays_while_a_sign_in_waits() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        engine.calendar.seen.lock().unwrap().sign_in = Some(SignInState {
            state: SignInStep::Waiting,
            problem: None,
        });
        for client_id in ["", "1.apps.googleusercontent.com"] {
            let params = SetClientParams {
                client_id: client_id.into(),
                secret: None,
            };
            let error = engine.calendar_set_client(params).await.unwrap_err();
            assert_eq!(error.code, error_code::CONFLICT, "{error:?}");
            assert_eq!(
                error.message,
                "A sign-in is waiting. Finish or cancel it first."
            );
        }
    }
}
