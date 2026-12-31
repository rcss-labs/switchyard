//! Who gets a secret, how a login ended, and telling the owner.
//!
//! A secret goes out once for an attempt (one connection of `yard`), and only after the accepted
//! key was offered in it. Attempts are kept in memory only.

use super::super::*;
use super::book::{computer_of, settle, FullKey, Of, Stored};
use super::keys::{accepted_may_change, counts};
use super::owner::{Caller, Owner};
use crate::call::{ServersResultParams, ServersSecretParams};
use chrono::TimeDelta;
use std::collections::{HashSet, VecDeque};
use switchyard_proto::{
    default_port, is_database, Access, AccessReport, NoticeKind, Server, ServerProblem,
    ServerResult, AUTH_AWS_SSO, AUTH_KEY_FILE, AUTH_OWN, AUTH_PASSWORD, DETAIL_BUILD, DETAIL_CPU,
    DETAIL_MISSING, DETAIL_NAME, DETAIL_OPEN, DETAIL_REFUSED, DETAIL_TIMEOUT, HOST_KEY_ACCEPTED,
    HOST_KEY_CHANGED, HOST_KEY_OFFERED, OUTCOME_AWS_LOGIN, OUTCOME_HOST_KEY, OUTCOME_KEY_FILE,
    OUTCOME_NO_PROGRAM, OUTCOME_NO_TLS, OUTCOME_OK, OUTCOME_OLD_PROGRAM, OUTCOME_REACHED,
    OUTCOME_REFUSED, OUTCOME_UNREACHABLE, PROBLEM_AWS_LOGIN, PROBLEM_CAN_WRITE, PROBLEM_FAILED,
    PROBLEM_KEY_FILE, PROBLEM_NO_PROGRAM, PROBLEM_NO_TLS, PROBLEM_OLD_PROGRAM, PROBLEM_PASSPHRASE,
    PROBLEM_REACHED, PROBLEM_REFUSED, PROBLEM_UNREACHABLE, PROTOCOL_MONGODB, PROTOCOL_POSTGRES,
    PROTOCOL_RDP, PROTOCOL_SSH, STATE_NEEDS_YOU, STATE_NEW, STATE_READY, STATE_UNREACHABLE,
};
use switchyard_runner::caller;
use switchyard_secrets::Secret;

/// How long after the accepted key the secret of an attempt can be asked for, and how long a
/// login that got it may take to report.
const YOUNG: TimeDelta = TimeDelta::seconds(60);
/// The attempts remembered for one server.
const ATTEMPTS: usize = 64;
/// A check is ended after 52 seconds; what a try reports within this time is not told to the
/// owner.
const TRY_TIME: TimeDelta = TimeDelta::seconds(60);
/// So many logins with the secret and without `ok` hold it back.
const UNFINISHED: usize = 3;
/// The reads of one server's secret that wait for the key store at a time.
const READS: usize = 8;
/// Of what the check of a database's login found: how many findings are kept, the characters of
/// one, and those of the sentence about them.
const FINDINGS: usize = 20;
const FINDING: usize = 120;
const SENTENCE: usize = 300;

#[derive(Default)]
struct Attempt {
    id: String,
    /// When it was first heard of.
    at: DateTime<Utc>,
    /// The accepted key, as it was offered in this attempt, when first, and the revision of
    /// the server then.
    key: Option<(FullKey, DateTime<Utc>, u64)>,
    /// Another key than the accepted one was offered: nothing goes out.
    other_key: bool,
    /// The secret was asked for.
    asked: bool,
    /// It was let out, once.
    used: bool,
    given: Option<DateTime<Utc>>,
    /// The login itself worked.
    ok: bool,
    /// Another result than `ok` came.
    ended: bool,
    /// Not counted as unfinished any more: a login worked since, or the owner acted.
    settled: bool,
    /// It began before a refusal: its `ok` does not clear that.
    void: bool,
    /// Why the secret was kept back, for the problem of a login that then fails.
    unreadable: bool,
    none_saved: bool,
    /// A passphrase was asked for and none is stored.
    no_passphrase: bool,
}

#[derive(Default)]
struct Memory {
    attempts: HashMap<Of, VecDeque<Attempt>>,
    /// The problems the owner was told of, by kind.
    told: HashSet<(Of, String)>,
    /// The servers whose key store entry the owner was told of.
    unreadable: HashSet<Of>,
    /// The servers the owner tries now, since when.
    tried: HashMap<Of, DateTime<Utc>>,
    /// The key store reads under way.
    reading: HashMap<Of, usize>,
}

/// One read of a server's secret; it is counted until this is dropped.
struct Reading<'a>(&'a Kept, Of);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        let mut memory = self.0 .0.lock().unwrap();
        if let Some(count) = memory.reading.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                memory.reading.remove(&self.1);
            }
        }
    }
}

/// An attempt that is over comes off first, then one that never got anywhere in time: two
/// connections that run beside each other do not push each other out.
fn to_evict(attempts: &VecDeque<Attempt>, now: DateTime<Utc>) -> usize {
    let first = |is: &dyn Fn(&Attempt) -> bool| attempts.iter().position(is);
    first(&|a| a.ok || a.settled || (a.ended && a.given.is_none()))
        .or_else(|| first(&|a| a.given.is_none() && now - a.at > YOUNG))
        .or_else(|| first(&|a| a.given.is_none()))
        .unwrap_or(0)
}

#[derive(Default)]
pub(crate) struct Kept(Mutex<Memory>);

fn of(owner: &Owner, id: &str) -> Of {
    (owner.clone(), id.to_string())
}

impl Memory {
    fn attempt(&mut self, of: Of, id: &str, now: DateTime<Utc>) -> &mut Attempt {
        let attempts = self.attempts.entry(of).or_default();
        let at = match attempts.iter().position(|a| a.id == id) {
            Some(at) => at,
            None => {
                if attempts.len() >= ATTEMPTS {
                    attempts.remove(to_evict(attempts, now));
                }
                attempts.push_back(Attempt {
                    id: id.to_string(),
                    at: now,
                    ..Default::default()
                });
                attempts.len() - 1
            }
        };
        &mut attempts[at]
    }

    /// The server was refused: what began before says nothing about that any more.
    fn void(&mut self, of: &Of) {
        for attempt in self.attempts.get_mut(of).into_iter().flatten() {
            attempt.void = true;
        }
    }

    fn is_void(&self, of: &Of, id: &str) -> bool {
        let mut attempts = self.attempts.get(of).into_iter().flatten();
        attempts.any(|a| a.id == id && a.void)
    }

    fn settle(&mut self, of: &Of) {
        for attempt in self.attempts.get_mut(of).into_iter().flatten() {
            attempt.settled = true;
        }
    }

    fn unfinished(&self, of: &Of, now: DateTime<Utc>) -> usize {
        let attempts = self.attempts.get(of).into_iter().flatten();
        attempts
            .filter(|a| {
                !a.ok && !a.settled && a.given.is_some_and(|at| a.ended || now - at > YOUNG)
            })
            .count()
    }
}

fn kept_back(why: &str) -> RpcError {
    rpc(error_code::CREDENTIALS_UNAVAILABLE, why)
}

/// The connection was made to what the server was before.
pub(super) fn changed_since() -> RpcError {
    kept_back("The server has changed since this connection was made.")
}

/// What the stored server itself says against giving its secret.
fn closed(stored: &Stored) -> Option<&'static str> {
    if can_write(&stored.server) {
        Some("This login can write.")
    } else if stored.server.host_key.state != HOST_KEY_ACCEPTED {
        Some(match is_database(&stored.server.protocol) {
            true => "The server's certificate is not accepted.",
            false => "The server's key is not accepted.",
        })
    } else if stored.refused.is_some() {
        Some("The server refused the last login.")
    } else {
        None
    }
}

impl Engine {
    fn memory(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.servers.secret.0.lock().unwrap()
    }

    /// `{secret}`.
    pub(crate) async fn servers_secret(&self, p: ServersSecretParams) -> ApiResult {
        let caller = self.servers_caller(&p.session_id)?;
        let row = self.server_row(&p.session_id, &p.id)?;
        self.may_speak_for(&caller, &row)?;
        if row.stored.server.revision != p.revision {
            return Err(changed_since());
        }
        let which = of(&row.owner, &p.id);
        let now = self.now();
        self.memory().attempt(which.clone(), &p.attempt, now).asked = true;
        self.server_hold_unfinished(&caller, &which)?;
        let stored = self.server_row(&p.session_id, &p.id)?.stored;
        if !caller.is_live() {
            return Err(kept_back("The session is not running."));
        }
        if let Some(why) = closed(&stored) {
            return Err(kept_back(why));
        }
        if !expected(&stored.server, &p.prompt) {
            return Err(kept_back("This question is not answered."));
        }
        let _reading = {
            let mut memory = self.memory();
            let reading = memory.reading.get(&which).copied().unwrap_or(0);
            let attempt = memory.attempt(which.clone(), &p.attempt, now);
            let shown = attempt.key.as_ref().is_some_and(|(key, at, revision)| {
                counts(&stored, key)
                    && *revision == stored.server.revision
                    && (TimeDelta::zero()..=YOUNG).contains(&(now - *at))
            });
            if !shown || attempt.other_key || attempt.used {
                return Err(kept_back(
                    "The accepted key was not shown in this attempt, or the attempt is used.",
                ));
            }
            if !stored.server.has_secret || stored.entry.is_none() {
                attempt.none_saved = true;
                attempt.no_passphrase = stored.server.auth == AUTH_KEY_FILE;
                return Err(kept_back("No password is saved for this server."));
            }
            if reading >= READS {
                return Err(kept_back(
                    "The key store has not answered the reads before.",
                ));
            }
            attempt.used = true;
            *memory.reading.entry(which.clone()).or_default() += 1;
            Reading(&self.servers.secret, which.clone())
        };
        let account = stored.entry.clone().ok_or_else(|| not_found("server"))?;

        // Nothing is held while the key store answers: what is read for a server that was
        // saved or removed meanwhile is seen below and dropped.
        let broker = self.broker.clone();
        let read = super::super::blocking(self.cfg.secret_timeout, move || {
            broker.server_secret(&account)
        })
        .await;
        let secret: Result<Secret, String> = match read {
            Ok(Ok(Some(secret))) => Ok(secret),
            Ok(Ok(None)) => Err("It is not there.".into()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match secret {
            Ok(secret) => {
                // The key store may have taken its time. A helper that left gets nothing, and
                // its login is not counted as one that had the password.
                if caller::is_gone() {
                    return Err(kept_back("Nobody waits for the password any more."));
                }
                self.unchanged(&p.session_id, &p.id, &stored)?;
                let now = self.now();
                let mut memory = self.memory();
                memory.unreadable.remove(&which);
                memory.attempt(which, &p.attempt, now).given = Some(now);
                Ok(json!({"secret": secret.expose()}))
            }
            Err(why) => {
                let first = {
                    let mut memory = self.memory();
                    memory.attempt(which.clone(), &p.attempt, now).unreadable = true;
                    memory.unreadable.insert(which)
                };
                if first {
                    let name = &stored.server.name;
                    self.bus.publish(&Event::Notice {
                        kind: NoticeKind::CredentialUnavailable,
                        title: format!("The password of {name} is not available"),
                        body: why,
                        session_id: caller.session_id().map(str::to_string),
                        connector: None,
                        question_id: None,
                    });
                }
                Err(kept_back("The password could not be read."))
            }
        }
    }

    /// The agent still runs, or the try, the server is still one it can use, and is still the one
    /// that was asked about.
    fn unchanged(&self, session_id: &str, id: &str, before: &Stored) -> Result<(), RpcError> {
        let now = self.server_row(session_id, id)?.stored;
        let same = self.servers_caller(session_id)?.is_live()
            && closed(&now).is_none()
            && (accepted_may_change(&now.server) || now.accepted == before.accepted)
            && now.server.revision == before.server.revision
            && now.server.has_secret
            && now.entry == before.entry;
        same.then_some(())
            .ok_or_else(|| kept_back("The server has changed meanwhile."))
    }

    /// Holds the secret back as after a refusal once too many logins that got it never worked.
    fn server_hold_unfinished(&self, caller: &Caller, which: &Of) -> Result<(), RpcError> {
        let now = self.now();
        if self.memory().unfinished(which, now) < UNFINISHED {
            return Ok(());
        }
        let row = self.change_own_server(&which.0, &which.1, |stored| {
            if stored.refused.is_some() {
                return false;
            }
            self.memory().void(which);
            stored.refused = Some(ServerProblem {
                kind: PROBLEM_REFUSED.into(),
                text: "Three logins in a row did not finish.".into(),
            });
            settle(stored);
            true
        })?;
        self.server_tell_owner(caller, &which.0, &row.stored.server);
        Ok(())
    }

    /// `{logged_in}`.
    pub(crate) async fn servers_result(&self, p: ServersResultParams) -> ApiResult {
        let caller = self.servers_caller(&p.session_id)?;
        self.may_speak_for(&caller, &self.server_row(&p.session_id, &p.id)?)?;
        self.server_result(&caller, p)
    }

    pub(super) fn server_result(&self, caller: &Caller, p: ServersResultParams) -> ApiResult {
        let row = self.server_row(&p.session_id, &p.id)?;
        let which = of(&row.owner, &p.id);
        let stored = row.stored;
        let server = &stored.server;
        if p.revision != server.revision {
            return Err(changed_since());
        }
        let outcome = p.outcome.as_str();
        let now = self.now();
        if outcome == OUTCOME_REACHED {
            return self.server_reached(&p, &which, &stored, now);
        }
        // What the check of the login found: of a database, and only with its `ok`.
        let found = p
            .access
            .as_ref()
            .filter(|_| outcome == OUTCOME_OK && is_database(&server.protocol));
        let writes = found.filter(|found| !found.reads_only);
        if outcome == OUTCOME_OK && server.auth == AUTH_PASSWORD && stored.refused.is_none() {
            // An `ok` of a login that never asked: the server wants no password of this user.
            let unasked = {
                let mut memory = self.memory();
                let attempt = memory.attempt(which.clone(), &p.attempt, now);
                let unasked = !attempt.ok
                    && !attempt.ended
                    && !attempt.other_key
                    && !attempt.asked
                    && attempt.key.as_ref().is_some_and(|(key, _, revision)| {
                        counts(&stored, key) && *revision == server.revision
                    });
                if unasked {
                    attempt.ok = true;
                    attempt.settled = true;
                }
                unasked
            };
            if unasked {
                if let Some(found) = writes {
                    self.server_can_write(caller, &p, &which, found, now)?;
                    return to_value(&ServerResult { logged_in: false });
                }
                let text = "It let this user in without asking for the password.";
                self.server_answered(&p, &which, now, text, found)?;
                return to_value(&ServerResult { logged_in: false });
            }
        }
        // A login that worked before may say later that it can write: that only restricts.
        if let Some(found) = writes {
            let logged_in = self.memory().attempt(which.clone(), &p.attempt, now).ok;
            if logged_in {
                self.server_can_write(caller, &p, &which, found, now)?;
                return to_value(&ServerResult { logged_in });
            }
        }
        // Whether "refused" is the server's word on a login it was given, and why not.
        let (logged_in, counts, no_passphrase, withheld) = {
            let mut memory = self.memory();
            let attempt = memory.attempt(which.clone(), &p.attempt, now);
            let logged_in = attempt.ok;
            // One refusal of a login, and none after the owner acted or a login worked.
            if outcome == OUTCOME_REFUSED && (attempt.ended || attempt.settled) {
                return to_value(&ServerResult { logged_in });
            }
            let seen = attempt.key.as_ref().is_some_and(|(key, _, revision)| {
                counts(&stored, key) && *revision == server.revision
            });
            // `ok` is believed only from a login that could have worked: it ends a refusal.
            let needs_secret = server.auth == AUTH_PASSWORD
                || (server.auth == AUTH_KEY_FILE
                    && (attempt.asked || (stored.refused.is_some() && server.has_secret)));
            if outcome == OUTCOME_OK
                && (!seen
                    || attempt.other_key
                    || attempt.ended
                    || (needs_secret && attempt.given.is_none()))
            {
                return to_value(&ServerResult { logged_in });
            }
            let counts = attempt.given.is_some()
                // A login of the owner's own setup, or a key without a passphrase, asks for
                // nothing; the server's key shows that the server was spoken to.
                || (seen
                    && (server.auth == AUTH_OWN
                        // The token is `yard`'s own: Core is never asked for it.
                        || server.auth == AUTH_AWS_SSO
                        || (server.auth == AUTH_KEY_FILE && !attempt.asked)));
            let withheld = if attempt.unreadable {
                format!(
                    "The password could not be read from {}.",
                    self.broker.secret_store_name()
                )
            } else if attempt.none_saved {
                "No password is saved for this server.".into()
            } else {
                "Switchyard did not give the password in this connection, so the login failed."
                    .into()
            };
            let no_passphrase = attempt.no_passphrase;
            if outcome == OUTCOME_OK {
                attempt.ok = true;
                if !(attempt.void && stored.refused.is_some()) {
                    memory.settle(&which);
                }
            } else {
                attempt.ended = true;
            }
            (logged_in, counts, no_passphrase, withheld)
        };
        if let Some(found) = writes {
            self.server_can_write(caller, &p, &which, found, now)?;
            return to_value(&ServerResult { logged_in });
        }
        let answer = to_value(&ServerResult { logged_in });
        // These say how the login went. After one that worked they are about the connection.
        let about_the_login =
            ![OUTCOME_KEY_FILE, OUTCOME_NO_PROGRAM, OUTCOME_OLD_PROGRAM].contains(&outcome);
        if logged_in && about_the_login {
            return answer;
        }
        let computer = match caller {
            Caller::Agent(session) => computer_of(session),
            Caller::Try => "this computer".into(),
        };
        let detail = p.detail.as_deref();
        let mut applied = false;
        let row = self.change_server(&p.session_id, &p.id, |stored| {
            if stored.server.revision != p.revision {
                return false;
            }
            // Only the owner or a new secret ends a refusal for a login that began before it.
            if outcome == OUTCOME_OK
                && stored.refused.is_some()
                && self.memory().is_void(&which, &p.attempt)
            {
                return false;
            }
            // Only the owner lifts this: no later `ok` of any connection, and no refusal of
            // one takes its place.
            if [OUTCOME_OK, OUTCOME_REFUSED].contains(&outcome) && can_write(&stored.server) {
                return false;
            }
            applied = true;
            let before = stored.clone();
            let server = &stored.server;
            let waiting =
                [HOST_KEY_OFFERED, HOST_KEY_CHANGED].contains(&server.host_key.state.as_str());
            let problem = |kind: &str, text: String| {
                Some(ServerProblem {
                    kind: kind.into(),
                    text,
                })
            };
            let (state, shown) = match outcome {
                OUTCOME_OK => (STATE_READY, None),
                OUTCOME_REFUSED if no_passphrase => {
                    let text = "The key needs a passphrase.".into();
                    stored.refused = problem(PROBLEM_PASSPHRASE, text);
                    (STATE_NEEDS_YOU, stored.refused.clone())
                }
                OUTCOME_REFUSED if counts => {
                    stored.refused = problem(PROBLEM_REFUSED, refused_text(server, &computer));
                    (STATE_NEEDS_YOU, stored.refused.clone())
                }
                OUTCOME_REFUSED => (STATE_UNREACHABLE, problem(PROBLEM_FAILED, withheld)),
                OUTCOME_UNREACHABLE => (
                    STATE_UNREACHABLE,
                    problem(PROBLEM_UNREACHABLE, unreachable_text(server, detail)),
                ),
                OUTCOME_KEY_FILE => (
                    STATE_NEEDS_YOU,
                    problem(PROBLEM_KEY_FILE, key_file_text(server, &computer, detail)),
                ),
                OUTCOME_NO_PROGRAM => (
                    STATE_NEEDS_YOU,
                    problem(PROBLEM_NO_PROGRAM, no_program_text(server, &computer)),
                ),
                OUTCOME_OLD_PROGRAM => (
                    STATE_NEEDS_YOU,
                    problem(PROBLEM_OLD_PROGRAM, old_program_text(server, &computer)),
                ),
                OUTCOME_AWS_LOGIN if server.aws.is_some() => (
                    STATE_UNREACHABLE,
                    problem(PROBLEM_AWS_LOGIN, aws_login_text(server, &computer, detail)),
                ),
                OUTCOME_NO_TLS if is_database(&server.protocol) => (
                    STATE_UNREACHABLE,
                    problem(PROBLEM_NO_TLS, no_tls_text(&computer, detail)),
                ),
                // A waiting key is its own problem; `settle` below says it.
                OUTCOME_HOST_KEY if waiting => (STATE_NEEDS_YOU, None),
                // `failed`, and every word this version does not know. What the program
                // wrote may be the server's words: it is shown nowhere.
                _ => (
                    STATE_UNREACHABLE,
                    problem(PROBLEM_FAILED, "The connection failed.".into()),
                ),
            };
            stored.server.state = state.into();
            stored.server.problem = shown;
            if outcome == OUTCOME_OK {
                stored.refused = None;
                stored.server.worked_at = Some(now);
                if let Some(found) = found {
                    stored.server.access = Some(access(found, now));
                }
            }
            if outcome == OUTCOME_REFUSED && stored.refused.is_some() {
                self.memory().void(&which);
            }
            // A key that waits for the owner, then a refusal, is what is shown.
            if waiting || stored.refused.is_some() {
                settle(stored);
            }
            stored.server != before.server || stored.refused != before.refused
        })?;
        let stored = row.stored;
        if applied {
            self.servers_check_reported(&which);
        }
        if outcome == OUTCOME_OK && stored.refused.is_none() {
            self.server_told_forget(&which.0, &p.id);
        } else if outcome != OUTCOME_OK {
            self.server_hold_unfinished(caller, &which)?;
        }
        self.server_tell_owner(caller, &which.0, &stored.server);
        self.memory().tried.remove(&which);
        answer
    }

    /// The check found that the login of a database can write. It is held back as after a
    /// refusal, whatever else was said of this connection, until the owner acts.
    fn server_can_write(
        &self,
        caller: &Caller,
        p: &ServersResultParams,
        which: &Of,
        found: &AccessReport,
        now: DateTime<Utc>,
    ) -> Result<(), RpcError> {
        {
            let mut memory = self.memory();
            let attempt = memory.attempt(which.clone(), &p.attempt, now);
            attempt.ok = true;
            attempt.settled = true;
        }
        let mut applied = false;
        let row = self.change_server(&p.session_id, &p.id, |stored| {
            if stored.server.revision != p.revision {
                return false;
            }
            applied = true;
            self.memory().void(which);
            let found = access(found, now);
            stored.refused = Some(ServerProblem {
                kind: PROBLEM_CAN_WRITE.into(),
                text: can_write_text(&found.findings),
            });
            stored.server.access = Some(found);
            stored.server.worked_at = Some(now);
            settle(stored);
            true
        })?;
        if applied {
            self.servers_check_reported(which);
        }
        self.server_tell_owner(caller, &which.0, &row.stored.server);
        self.memory().tried.remove(which);
        Ok(())
    }

    /// The server answered and no login was tried: that is noted on its row and nothing else,
    /// no refusal ends and nothing is counted.
    fn server_reached(
        &self,
        p: &ServersResultParams,
        which: &Of,
        stored: &Stored,
        now: DateTime<Utc>,
    ) -> ApiResult {
        let (seen, logged_in) = {
            let mut memory = self.memory();
            let attempt = memory.attempt(which.clone(), &p.attempt, now);
            // Neither a login nor one that did not finish; an `ok` may still follow.
            attempt.settled = true;
            let seen = !attempt.other_key
                && attempt.key.as_ref().is_some_and(|(key, _, revision)| {
                    counts(stored, key) && *revision == p.revision
                });
            (seen, attempt.ok)
        };
        if seen && !logged_in {
            self.server_answered(
                p,
                which,
                now,
                "It answers. The password was not tried.",
                None,
            )?;
        }
        to_value(&ServerResult { logged_in })
    }

    /// Notes on a row that the server answered, without a password having been tried.
    fn server_answered(
        &self,
        p: &ServersResultParams,
        which: &Of,
        now: DateTime<Utc>,
        text: &str,
        found: Option<&AccessReport>,
    ) -> Result<(), RpcError> {
        let mut applied = false;
        self.change_server(&p.session_id, &p.id, |stored| {
            // A key that waits for the owner stays what the row says.
            if stored.refused.is_some()
                || stored.server.revision != p.revision
                || stored.server.host_key.state != HOST_KEY_ACCEPTED
            {
                return false;
            }
            stored.server.state = STATE_NEW.into();
            stored.server.problem = Some(ServerProblem {
                kind: PROBLEM_REACHED.into(),
                text: text.into(),
            });
            stored.server.worked_at = Some(now);
            // What the check found of a login that only reads; of one that can write stays.
            if let Some(found) = found.filter(|_| !can_write(&stored.server)) {
                stored.server.access = Some(access(found, now));
            }
            applied = true;
            true
        })?;
        if applied {
            self.servers_check_reported(which);
            self.memory().tried.remove(which);
        }
        Ok(())
    }

    /// Tells the owner once that an agent cannot go on with a server without them.
    pub(super) fn server_tell_owner(&self, caller: &Caller, owner: &Owner, server: &Server) {
        let Some(problem) = server
            .problem
            .as_ref()
            .filter(|_| server.state == STATE_NEEDS_YOU)
        else {
            return;
        };
        // What a try in Settings finds is shown there.
        let Caller::Agent(session) = caller else {
            return;
        };
        let which = of(owner, &server.id);
        {
            let now = self.now();
            let mut memory = self.memory();
            let tried = memory.tried.get(&which);
            if tried.is_some_and(|since| now - *since <= TRY_TIME) {
                return;
            }
            if !memory.told.insert((which, problem.kind.clone())) {
                return;
            }
        }
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::ServerNeedsYou,
            title: session.name.clone(),
            body: format!("{}: {}", server.name, problem.text),
            session_id: Some(session.id.clone()),
            connector: None,
            question_id: None,
        });
    }

    /// The server's key was offered in an attempt.
    pub(super) fn server_key_seen(
        &self,
        which: &Of,
        attempt: &str,
        (key, revision): (&FullKey, u64),
        accepted: bool,
    ) {
        let now = self.now();
        let mut memory = self.memory();
        let attempt = memory.attempt(which.clone(), attempt, now);
        // Two keys in one connection are not one server either.
        let another = attempt.key.as_ref().is_some_and(|(seen, _, _)| seen != key);
        if !accepted || another {
            attempt.other_key = true;
        } else if attempt.key.is_none() {
            attempt.key = Some((key.clone(), now, revision));
        }
    }

    /// It worked, or the owner changed something: a problem is worth telling again.
    pub(super) fn server_told_forget(&self, owner: &Owner, id: &str) {
        let which = of(owner, id);
        self.memory().told.retain(|(told, _)| *told != which);
    }

    /// The owner acted: logins that did not finish before are not counted.
    pub(super) fn server_owner_acted(&self, owner: &Owner, id: &str) {
        self.server_told_forget(owner, id);
        self.memory().settle(&of(owner, id));
    }

    /// The server is gone or another one now.
    pub(super) fn server_memory_forget(&self, owner: &Owner, id: &str) {
        let which = of(owner, id);
        self.server_told_forget(owner, id);
        let mut memory = self.memory();
        memory.attempts.remove(&which);
        memory.unreadable.remove(&which);
        memory.tried.remove(&which);
    }

    /// Nothing of a removed session's servers is remembered.
    pub(super) fn server_memory_forget_session(&self, session_id: &str) {
        let owner = Owner::session(session_id);
        let mut memory = self.memory();
        memory.attempts.retain(|of, _| of.0 != owner);
        memory.told.retain(|(of, _)| of.0 != owner);
        memory.unreadable.retain(|of| of.0 != owner);
        memory.tried.retain(|of, _| of.0 != owner);
    }

    /// The owner acts on the server by a try: what it reports next is not told as a notice.
    pub(super) fn server_refusal_forgotten(&self, owner: &Owner, id: &str) {
        let now = self.now();
        let which = of(owner, id);
        let mut memory = self.memory();
        memory.settle(&which);
        memory.tried.insert(which, now);
    }

    /// No attempt at a server of this session's own gets a secret any more.
    pub(super) fn server_attempts_end(&self, session_id: &str) {
        let ended = Owner::session(session_id);
        for ((owner, _), attempts) in self.memory().attempts.iter_mut() {
            if *owner == ended {
                attempts.iter_mut().for_each(|a| a.used = true);
            }
        }
    }
}

/// Whether `prompt` is the question the login of this server expects.
pub(crate) fn expected(server: &Server, prompt: &str) -> bool {
    match (server.protocol.as_str(), server.auth.as_str()) {
        (PROTOCOL_SSH, AUTH_PASSWORD) => {
            let asked = prompt.trim_end().to_lowercase();
            asked.ends_with("password:") && !asked.contains("passphrase")
        }
        (PROTOCOL_SSH, AUTH_KEY_FILE) => prompt.starts_with("Enter passphrase for key"),
        (PROTOCOL_RDP, AUTH_PASSWORD) => prompt == PROTOCOL_RDP,
        (PROTOCOL_POSTGRES | PROTOCOL_MONGODB, AUTH_PASSWORD) => prompt == server.protocol,
        _ => false,
    }
}

/// Whether the last check of the login found that it can write. Only of a database: an older
/// Core keeps `access` on a row it turns into another server.
fn can_write(server: &Server) -> bool {
    is_database(&server.protocol)
        && server
            .access
            .as_ref()
            .is_some_and(|access| !access.reads_only)
}

/// A finding in one line: no control character and none that turns or hides text, cut.
fn plain(text: &str) -> String {
    let hidden = |c: char| {
        matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let kept = text.chars().filter(|&c| !c.is_control() && !hidden(c));
    kept.take(FINDING).collect()
}

/// What is kept of a report: `yard`'s findings, cut, and Core's time.
fn access(found: &AccessReport, now: DateTime<Utc>) -> Access {
    let findings = found.findings.iter().map(|finding| plain(finding));
    Access {
        checked_at: now,
        reads_only: found.reads_only,
        findings: findings.filter(|f| !f.is_empty()).take(FINDINGS).collect(),
    }
}

fn can_write_text(findings: &[String]) -> String {
    const START: &str = "This login can write";
    const END: &str = " Use a login that can only read.";
    let what: Vec<&str> = findings.iter().map(|f| f.trim_end_matches('.')).collect();
    let mut what = what.join("; ");
    if what.is_empty() {
        return format!("{START}.{END}");
    }
    // ": " before the findings and "." after them.
    let room = SENTENCE - START.len() - END.len() - 3;
    if what.chars().count() > room {
        what = what.chars().take(room - 1).chain(['…']).collect();
    }
    format!("{START}: {what}.{END}")
}

fn aws_login_text(server: &Server, computer: &str, detail: Option<&str>) -> String {
    let profile = server.aws.as_ref().map(|aws| aws.profile.as_str());
    let profile = profile.unwrap_or_default();
    match detail {
        Some("profile") => format!("{profile} is not an SSO profile."),
        _ => format!(
            "The AWS login of {profile} has expired. Run `aws sso login --profile {profile}` on \
             {computer}."
        ),
    }
}

fn no_tls_text(computer: &str, detail: Option<&str>) -> String {
    match detail {
        Some(DETAIL_CPU) => {
            format!("The processor of {computer} is too old for Switchyard's TLS.")
        }
        Some(DETAIL_BUILD) => format!("Switchyard on {computer} cannot speak TLS yet."),
        _ => format!("Switchyard on {computer} cannot speak TLS."),
    }
}

fn refused_text(server: &Server, computer: &str) -> String {
    if is_database(&server.protocol) {
        return "The database refused the login.".into();
    }
    match server.auth.as_str() {
        AUTH_PASSWORD => "The server refused the password.".into(),
        AUTH_KEY_FILE => "The server refused the key, or the passphrase is wrong.".into(),
        _ if server.protocol == PROTOCOL_SSH => format!(
            "The server refused your own SSH login. Check that `ssh {}` works in a terminal on \
             {computer}.",
            server.address
        ),
        _ => "The server refused the login.".into(),
    }
}

fn unreachable_text(server: &Server, detail: Option<&str>) -> String {
    let start = format!("Could not reach {}", server.address);
    match detail {
        Some(DETAIL_REFUSED) => match server.port.or_else(|| default_port(&server.protocol)) {
            Some(port) => format!("{start}: nothing answers on port {port}."),
            None if server.protocol == PROTOCOL_RDP => {
                format!("{start}: nothing answers on port 3389.")
            }
            // The SSH configuration may name another port than 22.
            None => format!("{start}: nothing answers on its SSH port."),
        },
        Some(DETAIL_TIMEOUT) => format!("{start}: no answer in 10 seconds."),
        Some(DETAIL_NAME) => format!("{start}: the name was not found."),
        _ => format!("{start}."),
    }
}

fn key_file_text(server: &Server, computer: &str, detail: Option<&str>) -> String {
    let path = server.key_file.as_deref().unwrap_or_default();
    match detail {
        Some(DETAIL_MISSING) => format!("There is no file {path} on {computer}."),
        Some(DETAIL_OPEN) => format!("Others can read {path}. Run `chmod 600 {path}`."),
        _ => format!("The key file {path} on {computer} cannot be used."),
    }
}

fn no_program_text(server: &Server, computer: &str) -> String {
    if server.protocol == PROTOCOL_SSH {
        format!("There is no `ssh` program on {computer}.")
    } else {
        format!("There is no RDP program on {computer}.")
    }
}

fn old_program_text(server: &Server, computer: &str) -> String {
    if server.protocol == PROTOCOL_SSH {
        format!("The `ssh` on {computer} is too old: OpenSSH 8.5 or newer is needed.")
    } else {
        format!("The RDP program on {computer} is too old.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_of_the_login_or_of_nothing() {
        let server = |protocol: &str, auth: &str| -> Server {
            serde_json::from_value(json!({"id": "i", "name": "n", "protocol": protocol,
                "address": "a", "auth": auth, "has_secret": true,
                "host_key": {"state": "accepted"}, "state": "new", "revision": 1}))
            .unwrap()
        };
        for auth in [AUTH_OWN, "token"] {
            assert!(!expected(&server("ssh", auth), "Password:"), "{auth}");
        }
        assert!(!expected(&server("winrm", "password"), "Password:"));
        assert!(!expected(&server("rdp", "key_file"), "rdp"));
    }
}
