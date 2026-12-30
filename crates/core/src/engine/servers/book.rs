//! The list of an agent's servers: read, add, change, remove, and the event. Only this file
//! knows the form of `session_servers.data`.

use super::super::*;
use super::database;
use super::life::finished;
use super::owner::{Caller, Owner};
use super::DATABASES_BROUGHT_IN;
use crate::call::{ServersRefParams, ServersSaveParams};
use serde::Deserialize;
use std::collections::HashSet;
use std::time::Duration;
use switchyard_proto::{
    is_database, CaPrint, HostKey, Server, ServerInput, ServerProblem, Servers, Tls, AUTH_KEY_FILE,
    AUTH_PASSWORD, DATABASE_PROTOCOLS, HOST_KEY_CHANGED, HOST_KEY_NONE, HOST_KEY_OFFERED,
    LOCAL_HOST, MAX_SAVED_SERVERS, MAX_SERVERS, PROBLEM_FAILED, PROBLEM_HOST_KEY_CHANGED,
    PROBLEM_HOST_KEY_NEW, PROBLEM_PASSPHRASE, PROBLEM_REFUSED, PROTOCOLS, PROTOCOL_RDP,
    SAVED_OWNER, STATE_NEEDS_YOU, STATE_NEW, TLS_CA,
};
use switchyard_secrets::{server_account, Secret};
use switchyard_store::{SavedServer, StoredServer};

const EVENT_GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Kept {
    /// One for each server, held while it is saved, also while the key store is waited for.
    saves: Mutex<HashMap<Of, Arc<tokio::sync::Mutex<()>>>>,
    /// The key store entries whose write is not over: none of them is deleted or struck off.
    writing: Arc<Mutex<HashSet<String>>>,
    /// Held for every read and write back of a row: a change is not lost beside another.
    pub(super) rows: Mutex<()>,
    events: Arc<Mutex<HashMap<String, EventSlot>>>,
}

/// A server and whose list it stands in.
pub(super) type Of = (Owner, String);

/// Held while the write of a key store entry is not over.
struct Writing(Arc<Mutex<HashSet<String>>>, String);

impl Drop for Writing {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(&self.1);
    }
}

#[derive(Default)]
struct EventSlot {
    sent: Option<tokio::time::Instant>,
    waiting: bool,
}

/// A key or certificate in full, `key` in base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FullKey {
    pub(super) key_type: String,
    pub(super) key: String,
}

/// What is stored of a server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Stored {
    pub(super) server: Server,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) accepted: Option<FullKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) offered: Option<FullKey>,
    /// The certificates of a database's CA file, in base64. No list shows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) ca: Vec<String>,
    /// The login was refused and the owner has not acted: no secret goes out. It stands also
    /// while another problem is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) refused: Option<ServerProblem>,
    /// The key store entry of the secret; `has_secret` says whether there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) entry: Option<String>,
}

/// The fields this version knows. Every other one is a newer version's and stays.
const TOP_FIELDS: &[&str] = &["server", "accepted", "offered", "refused", "entry", "ca"];
const SERVER_FIELDS: &[&str] = &[
    "id",
    "name",
    "protocol",
    "address",
    "port",
    "user",
    "auth",
    "key_file",
    "has_secret",
    "host_key",
    "state",
    "problem",
    "worked_at",
    "revision",
    "database",
    "tls",
    "through",
    "aws",
    "limits",
    "hide",
    "access",
];

pub(super) struct Row {
    pub(super) owner: Owner,
    pub(super) position: i64,
    /// The data as read.
    raw: Value,
    pub(super) stored: Stored,
}

fn keep_unknown(old: &Value, new: &mut Value, known: &[&str]) {
    let (Some(old), Some(new)) = (old.as_object(), new.as_object_mut()) else {
        return;
    };
    for (field, value) in old {
        if !known.contains(&field.as_str()) {
            new.insert(field.clone(), value.clone());
        }
    }
}

impl Row {
    pub(super) fn is_named(&self, name: &str) -> bool {
        self.stored.server.name.eq_ignore_ascii_case(name)
    }

    fn new(owner: &Owner, position: i64, stored: Stored) -> Row {
        Row {
            owner: owner.clone(),
            position,
            raw: Value::Null,
            stored,
        }
    }

    pub(super) fn of_session(row: StoredServer) -> Option<Row> {
        Row::read(Owner::Session(row.session_id), row.position, &row.data)
    }

    pub(super) fn of_book(row: SavedServer) -> Option<Row> {
        Row::read(Owner::Saved, row.position, &row.data)
    }

    fn read(owner: Owner, position: i64, data: &str) -> Option<Row> {
        let raw: Value = serde_json::from_str(data).ok()?;
        let stored = Stored::deserialize(&raw).ok()?;
        Some(Row {
            owner,
            position,
            raw,
            stored,
        })
    }

    pub(super) fn data(&self) -> Result<String, RpcError> {
        let mut data = serde_json::to_value(&self.stored).map_err(internal)?;
        keep_unknown(&self.raw, &mut data, TOP_FIELDS);
        keep_unknown(&self.raw["server"], &mut data["server"], SERVER_FIELDS);
        Ok(data.to_string())
    }
}

/// What a server is shown with when nothing but its key and a refusal is known of it: a key
/// that waits for the owner comes first, then the refusal, else it is as never tried.
pub(super) fn settle(stored: &mut Stored) {
    let waiting = match stored.server.host_key.state.as_str() {
        HOST_KEY_OFFERED => Some(host_key_problem(PROBLEM_HOST_KEY_NEW, &stored.server)),
        HOST_KEY_CHANGED => Some(host_key_problem(PROBLEM_HOST_KEY_CHANGED, &stored.server)),
        _ => None,
    };
    let problem = waiting.or_else(|| stored.refused.clone());
    stored.server.state = if problem.is_some() {
        STATE_NEEDS_YOU
    } else {
        STATE_NEW
    }
    .into();
    stored.server.problem = problem;
}

pub(super) fn host_key_problem(kind: &str, server: &Server) -> ServerProblem {
    let database = is_database(&server.protocol);
    let certificate = database || server.protocol == PROTOCOL_RDP;
    let text = match (kind, certificate) {
        (PROBLEM_HOST_KEY_CHANGED, _) if database => {
            "The server's certificate has changed. Nothing is sent to it until you accept the new \
             certificate."
        }
        (PROBLEM_HOST_KEY_CHANGED, _) => {
            "The server's key has changed. Nothing is sent to it until you accept the new key."
        }
        (_, true) => "Check the server's certificate.",
        _ => "Check the server's key.",
    };
    ServerProblem {
        kind: kind.into(),
        text: text.into(),
    }
}

fn is_host_key_problem(problem: &ServerProblem) -> bool {
    [PROBLEM_HOST_KEY_NEW, PROBLEM_HOST_KEY_CHANGED].contains(&problem.kind.as_str())
}

fn is_refusal(problem: &ServerProblem) -> bool {
    [PROBLEM_REFUSED, PROBLEM_PASSPHRASE].contains(&problem.kind.as_str())
}

impl Engine {
    /// The servers that a session can use: its own, then those it was lent. What deletes takes
    /// `own_rows`. For `saved`: what a try in Settings reaches.
    pub(super) fn server_rows(&self, session_id: &str) -> Result<Vec<Row>, RpcError> {
        if session_id == SAVED_OWNER {
            return self.tried_rows();
        }
        let mut rows = self.own_rows(&Owner::session(session_id))?;
        rows.extend(self.lent_rows(session_id)?);
        Ok(rows)
    }

    /// Whether the session has rows of its own that this version cannot read.
    pub(super) fn server_rows_unread(&self, session_id: &str) -> bool {
        let all = self.store.servers_of(session_id);
        all.map_or(true, |all| {
            all.into_iter().any(|row| Row::of_session(row).is_none())
        })
    }

    /// A server that the session can use.
    pub(super) fn server_row(&self, session_id: &str, id: &str) -> Result<Row, RpcError> {
        self.server_rows(session_id)?
            .into_iter()
            .find(|row| row.stored.server.id == id)
            .ok_or_else(|| not_found("server"))
    }

    /// Changes a server that the session can use, in the list where it stands.
    pub(super) fn change_server(
        &self,
        session_id: &str,
        id: &str,
        change: impl FnOnce(&mut Stored) -> bool,
    ) -> Result<Row, RpcError> {
        let _rows = self.servers.book.rows.lock().unwrap();
        self.change_row(self.server_row(session_id, id)?, change)
    }

    pub(crate) async fn servers_list(&self, session_id: &str) -> Result<Servers, RpcError> {
        let session = match self.servers_caller(session_id)? {
            Caller::Agent(session) => session,
            Caller::Try => {
                let rows = self.tried_rows()?;
                let servers = rows.into_iter().map(|row| row.stored.server);
                return Ok(self.book_answer(servers.collect()));
            }
        };
        let done = finished(session.state);
        let servers = self
            .server_rows(session_id)?
            .into_iter()
            .map(|row| {
                let mut server = row.stored.server;
                server.has_secret &= !done;
                server.saved = row.owner == Owner::Saved;
                server
            })
            .collect();
        let said = self.servers_use(&session);
        let databases = self.runner_is_new_enough(&session.host, DATABASES_BROUGHT_IN);
        self.servers_listed(session_id, &said);
        let (usable, note, update_command) = said;
        Ok(Servers {
            servers,
            protocols: PROTOCOLS.iter().map(|p| p.to_string()).collect(),
            computer: computer_of(&session),
            secret_store: self.broker.secret_store_name().into(),
            usable,
            note,
            update_command,
            rdp_program: self.servers_rdp_program(Some(session_id)).await,
            database_protocols: DATABASE_PROTOCOLS
                .iter()
                .filter(|_| databases)
                .map(|p| p.to_string())
                .collect(),
            database_howto: databases.then(database::howto).unwrap_or_default(),
        })
    }

    pub(crate) async fn servers_save(&self, p: ServersSaveParams) -> Result<Servers, RpcError> {
        let session = self.session(&p.session_id)?;
        if finished(session.state) {
            return Err(conflict("This agent is finished."));
        }
        if let Some(id) = &p.server.id {
            self.not_lent(&p.session_id, id)?;
        }
        let host = session.host;
        if is_database(&p.server.protocol)
            && !self.runner_is_new_enough(&host, DATABASES_BROUGHT_IN)
        {
            return Err(conflict(format!(
                "Update Switchyard on {host} to use databases."
            )));
        }
        let owner = Owner::session(&p.session_id);
        self.save_server(&owner, p.server, p.secret, p.forget_secret)
            .await?;
        self.servers_list(&p.session_id).await
    }

    /// Whether nothing of a new password may be kept: the agent has finished.
    fn owner_is_done(&self, owner: &Owner) -> Result<bool, RpcError> {
        match owner {
            Owner::Session(id) => Ok(finished(self.session(id)?.state)),
            Owner::Saved => Ok(false),
        }
    }

    pub(super) async fn save_server(
        &self,
        owner: &Owner,
        input: ServerInput,
        secret: Option<Secret>,
        forget_secret: bool,
    ) -> Result<(), RpcError> {
        let id = match &input.id {
            Some(id) => id.clone(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        // Only another save of this server waits for this one. A new one has no other.
        let lock = input.id.as_ref().map(|_| self.server_save_lock(owner, &id));
        let _save = match &lock {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        let old = match &input.id {
            Some(_) => match self.own_row(owner, &id) {
                Ok(row) => Some(row.stored),
                Err(e) => {
                    self.server_save_lock_forget(owner, &id);
                    return Err(e);
                }
            },
            None => None,
        };
        self.name_and_room(owner, &id, &input.name, old.is_none())?;
        let rows = self.own_rows(owner)?;
        if let Some(problem) = database::save_problem(&input, &rows, old.as_ref(), owner) {
            return Err(problem);
        }
        let ca = match input.tls.as_ref().and_then(|tls| tls.ca.as_deref()) {
            Some(text) => Some(database::ca_of(text, input.ca_name.as_deref())?),
            None => None,
        };
        // Every secret gets an entry of its own, and the row is pointed at it once it is
        // written. So a write that is late, or that a stop of Core cuts off, is never read.
        let part = uuid::Uuid::new_v4().simple().to_string();
        let account = server_account(owner.name(), &id, &part)
            .ok_or_else(|| invalid("this session cannot have servers"))?;

        let old = old.as_ref();
        let had = old.is_some_and(|old| old.entry.is_some());
        let takes_one = [AUTH_PASSWORD, AUTH_KEY_FILE].contains(&input.auth.as_str());
        let auth_changed = old.is_some_and(|old| old.server.auth != input.auth);
        // A password typed for a server is not offered to a database, nor the other way.
        let other_kind = old.is_some_and(|old| {
            let was = old.server.protocol.as_str();
            was != input.protocol && (is_database(was) || is_database(&input.protocol))
        });
        let writing = match secret {
            Some(secret) => Some(self.server_entry_write(&account, secret).await?),
            None => None,
        };
        let written = writing.is_some();
        let dropped =
            !written && had && (forget_secret || auth_changed || other_kind || !takes_one);

        let saved = {
            let _rows = self.servers.book.rows.lock().unwrap();
            let rows = self.own_rows(owner)?;
            self.name_and_room(owner, &id, &input.name, old.is_none())
                .and_then(|()| {
                    // Again: a server on the way may have gone or changed meanwhile.
                    if let Some(problem) = database::save_problem(&input, &rows, old, owner) {
                        return Err(problem);
                    }
                    // As it is now: the key may have been offered while the key store answered.
                    let mut row = match old {
                        Some(_) => self.own_row(owner, &id)?,
                        None => Row::new(
                            owner,
                            rows.iter().map(|r| r.position).max().unwrap_or(0) + 1,
                            new_server(&id, &input),
                        ),
                    };
                    let renamed = row.stored.server.name != input.name;
                    let before = row.stored.server.revision;
                    let replaced = row.stored.entry.take();
                    // The agent may have finished meanwhile: nothing of it is kept.
                    // Removed meanwhile: its row would stay until the next start.
                    let entry = if self.owner_is_done(owner)? {
                        None
                    } else if written {
                        Some(account.clone())
                    } else {
                        replaced.clone().filter(|_| !dropped)
                    };
                    let replaced = replaced.filter(|old| entry.as_ref() != Some(old));
                    if let Some(replaced) = &replaced {
                        self.store
                            .note_secret_leftover(replaced)
                            .map_err(store_err)?;
                    }
                    let changed = written || replaced.is_some();
                    let mut row = changed_server(row, input, ca, entry.is_some(), changed);
                    row.stored.entry = entry;
                    let revised = row.stored.server.revision != before;
                    // First, so that no check outlives the way it was made on.
                    let behind = if revised {
                        self.forget_checks_behind(rows, &id)?
                    } else {
                        Vec::new()
                    };
                    self.put_server_row(&row)?;
                    if written && row.stored.entry.is_some() {
                        self.store
                            .clear_secret_leftover(&account)
                            .map_err(store_err)?;
                    }
                    Ok((revised, renamed, replaced, behind))
                })
        };
        drop(writing);
        // What no row names goes: the new one of a save that did not happen, or the old one.
        if written {
            self.server_entry_delete(&account).await?;
        }
        let (revised, renamed, replaced, behind) = saved?;
        if let Some(replaced) = replaced {
            self.server_entry_delete(&replaced).await?;
        }
        for database in &behind {
            self.server_memory_forget(owner, database);
        }
        if revised {
            self.server_memory_forget(owner, &id);
        } else if renamed {
            self.server_told_forget(owner, &id);
        }
        self.list_changed(owner);
        Ok(())
    }

    /// Behind another SSH server the same address may be another database: the databases that go
    /// through `id` are checked again. A login that was refused stays held for the owner.
    fn forget_checks_behind(&self, rows: Vec<Row>, id: &str) -> Result<Vec<String>, RpcError> {
        let mut forgotten = Vec::new();
        for mut row in rows {
            let server = &mut row.stored.server;
            if server.through.as_deref() != Some(id) || server.id == id {
                continue;
            }
            server.revision += 1;
            server.access = None;
            forgotten.push(server.id.clone());
            if !server.problem.as_ref().is_some_and(is_host_key_problem) {
                settle(&mut row.stored);
            }
            self.put_server_row(&row)?;
        }
        Ok(forgotten)
    }

    /// Upper and lower case do not tell two names apart, also where one is the agent's own and
    /// one was lent to it. A list has only so many of its own.
    fn name_and_room(
        &self,
        owner: &Owner,
        id: &str,
        name: &str,
        new: bool,
    ) -> Result<(), RpcError> {
        let taken = |message: String| {
            Err(RpcError {
                data: Some(json!({"field": "name"})),
                ..conflict(message)
            })
        };
        let rows = match owner {
            Owner::Session(session_id) => self.server_rows(session_id)?,
            Owner::Saved => self.own_rows(owner)?,
        };
        let mut others = rows.iter().filter(|row| row.stored.server.id != id);
        if let Some(other) = others.find(|other| other.is_named(name)) {
            let other = &other.stored.server.name;
            return taken(match owner {
                Owner::Session(_) => format!("This agent already has a server named {other}."),
                Owner::Saved => format!("There is already a saved connection named {other}."),
            });
        }
        if *owner == Owner::Saved {
            for session_id in self.store.sessions_granted(id).map_err(store_err)? {
                let own = self.own_rows(&Owner::session(&session_id))?;
                if own.iter().any(|own| own.is_named(name)) {
                    let agent = self.session(&session_id).map(|session| session.name);
                    return taken(format!(
                        "{} uses this connection and has a server of its own named {name}.",
                        agent.as_deref().unwrap_or("An agent")
                    ));
                }
            }
        }
        let own = rows.iter().filter(|row| row.owner == *owner).count();
        match owner {
            Owner::Session(_) if new && own >= MAX_SERVERS => Err(conflict(format!(
                "An agent has at most {MAX_SERVERS} servers."
            ))),
            Owner::Saved if new && own >= MAX_SAVED_SERVERS => Err(conflict(format!(
                "At most {MAX_SAVED_SERVERS} connections can be saved."
            ))),
            _ => Ok(()),
        }
    }

    fn server_save_lock(&self, owner: &Owner, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let of = (owner.clone(), id.to_string());
        let mut saves = self.servers.book.saves.lock().unwrap();
        saves.entry(of).or_default().clone()
    }

    fn server_save_lock_forget(&self, owner: &Owner, id: &str) {
        let of = (owner.clone(), id.to_string());
        self.servers.book.saves.lock().unwrap().remove(&of);
    }

    /// Writes a new entry, noted as left over until a row names it.
    async fn server_entry_write(&self, account: &str, secret: Secret) -> Result<Writing, RpcError> {
        let writing = self.servers.book.writing.clone();
        writing.lock().unwrap().insert(account.to_string());
        let writing = Writing(writing, account.to_string());
        self.store
            .note_secret_leftover(account)
            .map_err(store_err)?;
        let (broker, name) = (self.broker.clone(), account.to_string());
        let mut running =
            tokio::task::spawn_blocking(move || broker.set_server_secret(&name, secret));
        let why = match tokio::time::timeout(self.cfg.secret_timeout, &mut running).await {
            Ok(Ok(Ok(()))) => return Ok(writing),
            Ok(done) => {
                let why = match done {
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                    Ok(Ok(())) => String::new(),
                };
                // A write that failed may have left something.
                drop(writing);
                self.server_entry_delete(account).await?;
                why
            }
            Err(_) => {
                let (engine, account) = (self.arc(), account.to_string());
                tokio::spawn(async move {
                    let _ = running.await;
                    drop(writing);
                    if let Err(e) = engine.server_entry_delete(&account).await {
                        tracing::warn!("a password written late stays noted: {}", e.message);
                    }
                });
                "the secret store did not answer in time".into()
            }
        };
        Err(RpcError {
            data: Some(json!({"field": "secret"})),
            ..rpc(
                error_code::CREDENTIALS_UNAVAILABLE,
                format!(
                    "{} did not take the password, so nothing was saved. {why}",
                    self.broker.secret_store_name()
                ),
            )
        })
    }

    /// Deletes a key store entry that no row names. Every deletion of an entry goes through
    /// here: one whose write is not over stays noted, one a row names is only struck off the
    /// notes, and one that cannot be deleted now is deleted at Core's next start. False when
    /// the key store did not answer.
    pub(crate) async fn server_entry_delete(&self, account: &str) -> Result<bool, RpcError> {
        self.store
            .note_secret_leftover(account)
            .map_err(store_err)?;
        if self.servers.book.writing.lock().unwrap().contains(account) {
            return Ok(true);
        }
        if !self.entry_is_named(account)? {
            let (broker, name) = (self.broker.clone(), account.to_string());
            let deleted = super::super::blocking(self.cfg.secret_timeout, move || {
                broker.delete_server_secret(&name)
            })
            .await;
            match deleted {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    tracing::warn!("a server's secret stays until the next start: {e}");
                    return Ok(true);
                }
                Err(_) => return Ok(false),
            }
        }
        self.store
            .clear_secret_leftover(account)
            .map_err(store_err)?;
        Ok(true)
    }

    pub(crate) async fn servers_remove(&self, p: ServersRefParams) -> Result<Servers, RpcError> {
        self.session(&p.session_id)?;
        self.not_lent(&p.session_id, &p.id)?;
        self.remove_server(&Owner::session(&p.session_id), &p.id)
            .await?;
        self.servers_list(&p.session_id).await
    }

    /// The row goes at once, whatever a save or the key store is doing.
    pub(super) async fn remove_server(&self, owner: &Owner, id: &str) -> Result<(), RpcError> {
        let (entry, lent_to) = {
            let _rows = self.servers.book.rows.lock().unwrap();
            let entry = self.own_row(owner, id)?.stored.entry;
            if let Some(problem) = database::in_the_way(&self.own_rows(owner)?, id) {
                return Err(problem);
            }
            if let Some(entry) = &entry {
                self.store.note_secret_leftover(entry).map_err(store_err)?;
            }
            // Read before its grants go with it.
            let lent_to = match owner {
                Owner::Session(_) => Vec::new(),
                Owner::Saved => self.store.sessions_granted(id).map_err(store_err)?,
            };
            match owner {
                Owner::Session(session_id) => self.store.delete_server(session_id, id),
                Owner::Saved => self.store.delete_saved_server(id),
            }
            .map_err(store_err)?;
            (entry, lent_to)
        };
        self.server_save_lock_forget(owner, id);
        self.server_memory_forget(owner, id);
        self.list_changed(owner);
        for session_id in lent_to {
            self.server_changed(&session_id);
        }
        // An entry that is being written is noted already and goes when the write is over.
        if let Some(entry) = entry {
            self.server_entry_delete(&entry).await?;
        }
        Ok(())
    }

    /// The session is removed: nothing of its servers is remembered any more. Its rows and key
    /// store entries are the caller's to delete.
    pub(crate) fn servers_forget_session(&self, session_id: &str) {
        self.server_memory_forget_session(session_id);
        let book = &self.servers.book;
        let owner = Owner::session(session_id);
        book.saves.lock().unwrap().retain(|of, _| of.0 != owner);
        book.events.lock().unwrap().remove(session_id);
    }

    /// The owner acts on a server: a refused login, or a passphrase that was missing, keeps the
    /// secret back no longer.
    pub(crate) fn servers_clear_refusal(&self, owner: &Owner, id: &str) -> Result<(), RpcError> {
        self.server_refusal_forgotten(owner, id);
        self.change_own_server(owner, id, |stored| {
            let shown = stored.server.problem.as_ref().is_some_and(is_refusal);
            let kept = stored.refused.take().is_some();
            if shown {
                settle(stored);
            }
            kept || shown
        })?;
        Ok(())
    }

    /// Deletes every secret of a session, those its rows name and those noted: no server says
    /// it has one, and no attempt that is open gets one. The session row may be gone already.
    pub(crate) async fn servers_secrets_gone(&self, session_id: &str) -> Result<(), RpcError> {
        self.server_attempts_end(session_id);
        let of_session = format!("{session_id}.");
        let mut entries = self.store.secret_leftovers().map_err(store_err)?;
        entries.retain(|entry| entry.starts_with(&of_session));
        {
            let _rows = self.servers.book.rows.lock().unwrap();
            let mut changed = false;
            // Its own rows only: what it was lent keeps its password.
            for mut row in self.own_rows(&Owner::session(session_id))? {
                let entry = row.stored.entry.take();
                if let Some(entry) = &entry {
                    // Noted before the row lets go of it.
                    self.store.note_secret_leftover(entry).map_err(store_err)?;
                }
                if entry.is_some() || row.stored.server.has_secret {
                    row.stored.server.has_secret = false;
                    row.stored.server.revision += 1;
                    password_gone(&mut row.stored);
                    self.put_server_row(&row)?;
                    changed = true;
                }
                entries.extend(entry);
            }
            if changed {
                self.server_changed(session_id);
            }
        }
        entries.sort();
        entries.dedup();
        for entry in entries {
            // A key store that does not answer would be waited for once for each entry.
            if !self.server_entry_delete(&entry).await? {
                break;
            }
        }
        Ok(())
    }

    /// A list changed, or the state or key of a server in it.
    pub(super) fn list_changed(&self, owner: &Owner) {
        match owner {
            Owner::Session(id) => self.server_changed(id),
            Owner::Saved => {
                self.tell_soon(SAVED_OWNER, Event::SavedServersChanged {});
                // Those that were lent one see the same row.
                for session_id in self.store.sessions_with_grants().unwrap_or_default() {
                    self.server_changed(&session_id);
                }
            }
        }
    }

    pub(crate) fn server_changed(&self, session_id: &str) {
        let session_id = session_id.to_string();
        self.tell_soon(&session_id.clone(), Event::ServersChanged { session_id });
    }

    /// Sends `event`, the one of the list `of`, at most once a second. A change within that second
    /// is told at its end.
    fn tell_soon(&self, of: &str, event: Event) {
        let events = self.servers.book.events.clone();
        let mut slots = events.lock().unwrap();
        let slot = slots.entry(of.to_string()).or_default();
        if slot.waiting {
            return;
        }
        let now = tokio::time::Instant::now();
        match slot.sent.map(|at| at + EVENT_GAP).filter(|due| *due > now) {
            None => {
                slot.sent = Some(now);
                self.bus.publish(&event);
            }
            Some(due) => {
                slot.waiting = true;
                let (bus, events, id) = (self.bus.clone(), events.clone(), of.to_string());
                tokio::spawn(async move {
                    tokio::time::sleep_until(due).await;
                    if let Some(slot) = events.lock().unwrap().get_mut(&id) {
                        *slot = EventSlot {
                            sent: Some(due),
                            waiting: false,
                        };
                    }
                    bus.publish(&event);
                });
            }
        }
    }
}

/// What a server says that lost its password with the end of its agent, for when the agent is
/// taken up again. A key that waits for the owner comes first.
fn password_gone(stored: &mut Stored) {
    if stored
        .server
        .problem
        .as_ref()
        .is_some_and(is_host_key_problem)
    {
        return;
    }
    stored.server.state = STATE_NEEDS_YOU.into();
    stored.server.problem = Some(ServerProblem {
        kind: PROBLEM_FAILED.into(),
        text: "Its password was deleted when the agent finished. Type it again.".into(),
    });
}

/// "this computer" or the host's name: where the agent runs.
pub(super) fn computer_of(session: &Session) -> String {
    if session.host == LOCAL_HOST {
        "this computer".into()
    } else {
        session.host.clone()
    }
}

fn new_server(id: &str, input: &ServerInput) -> Stored {
    Stored {
        server: Server {
            id: id.into(),
            name: input.name.clone(),
            protocol: input.protocol.clone(),
            address: input.address.clone(),
            port: input.port,
            user: input.user.clone(),
            auth: input.auth.clone(),
            key_file: input.key_file.clone(),
            has_secret: false,
            host_key: HostKey {
                state: HOST_KEY_NONE.into(),
                accepted: None,
                offered: None,
            },
            state: STATE_NEW.into(),
            problem: None,
            worked_at: None,
            revision: 0,
            database: None,
            tls: None,
            through: None,
            aws: None,
            limits: None,
            hide: Vec::new(),
            access: None,
            saved: false,
        },
        accepted: None,
        offered: None,
        ca: Vec::new(),
        refused: None,
        entry: None,
    }
}

/// The row with what the owner saved. The revision grows when it is another server now; then
/// what was refused or tried of the old one no longer counts.
fn changed_server(
    mut row: Row,
    input: ServerInput,
    ca: Option<(Vec<String>, CaPrint)>,
    has_secret: bool,
    secret_changed: bool,
) -> Row {
    let stored = &mut row.stored;
    let server = &mut stored.server;
    let mode = input.tls.map(|tls| tls.mode);
    // Without a new file the stored one stays, as long as the mode asks for one.
    let (certificates, print) = match ca {
        Some((certificates, print)) => (certificates, Some(print)),
        None if mode.as_deref() == Some(TLS_CA) => {
            let print = server.tls.as_ref().and_then(|tls| tls.ca.clone());
            (stored.ca.clone(), print)
        }
        None => (Vec::new(), None),
    };
    let tls = mode.map(|mode| Tls { mode, ca: print });
    let checked = |tls: &Option<Tls>| {
        tls.as_ref().map(|tls| {
            let sha256 = tls.ca.as_ref().map(|ca| ca.sha256.clone());
            (tls.mode.clone(), sha256)
        })
    };
    // What was accepted under one rule of checking says nothing under another.
    let moved = server.address != input.address
        || server.port != input.port
        || server.protocol != input.protocol
        || checked(&server.tls) != checked(&tls);
    let revised = server.revision == 0
        || moved
        || server.user != input.user
        || server.auth != input.auth
        || server.key_file != input.key_file
        || server.database != input.database
        || server.through != input.through
        || server.aws != input.aws
        || secret_changed;
    let database = is_database(&input.protocol);
    server.database = input.database;
    server.tls = tls;
    server.through = input.through;
    server.aws = input.aws;
    server.limits = database.then(|| input.limits.unwrap_or_default());
    server.hide = input.hide;
    stored.ca = certificates;
    server.name = input.name;
    server.protocol = input.protocol;
    server.address = input.address;
    server.port = input.port;
    server.user = input.user;
    server.auth = input.auth;
    server.key_file = input.key_file;
    server.has_secret = has_secret;
    if revised {
        server.revision += 1;
        server.access = None;
        stored.refused = None;
    }
    if moved {
        server.host_key = HostKey {
            state: HOST_KEY_NONE.into(),
            accepted: None,
            offered: None,
        };
        server.worked_at = None;
        server.problem = None;
        server.state = STATE_NEW.into();
        stored.accepted = None;
        stored.offered = None;
    } else if revised && !server.problem.as_ref().is_some_and(is_host_key_problem) {
        settle(stored);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;
    impl switchyard_secrets::CommandRunner for Nothing {
        fn run(
            &self,
            _: &switchyard_secrets::CommandSpec,
        ) -> std::io::Result<switchyard_secrets::CommandOutput> {
            Err(std::io::Error::other("no commands"))
        }
    }

    fn engine(dir: &std::path::Path) -> Arc<Engine> {
        let mut cfg = CoreConfig::from_env().unwrap();
        cfg.home = dir.into();
        cfg.data_dir = dir.into();
        let http = switchyard_intake::FakeHttp::new(|_| {
            switchyard_intake::HttpResponse::json(200, &json!({}))
        });
        Engine::new(
            cfg,
            Arc::new(Store::open(dir.join("db")).unwrap()),
            Arc::new(Broker::new(Arc::new(Nothing))),
            Arc::new(http),
            EventBus::new(),
        )
    }

    fn put(engine: &Engine, id: &str, data: Value) {
        engine
            .store
            .put_server(&StoredServer {
                session_id: "s".into(),
                id: id.into(),
                position: 1,
                data: data.to_string(),
            })
            .unwrap();
    }

    fn data(engine: &Engine, id: &str) -> Value {
        let rows = engine.store.servers_of("s").unwrap();
        let row = rows.iter().find(|row| row.id == id).unwrap();
        serde_json::from_str(&row.data).unwrap()
    }

    fn refused_server(id: &str, host_key: &str) -> Value {
        let problem = json!({"kind": "refused", "text": "The server refused the password."});
        json!({"later": 1, "refused": problem.clone(), "server": {
            "id": id, "name": id, "protocol": "ssh", "address": "h", "auth": "password",
            "has_secret": true, "host_key": {"state": host_key}, "state": "needs_you",
            "problem": problem, "revision": 3, "colour": "red"}})
    }

    #[tokio::test]
    async fn clearing_a_refusal_works_the_state_out_again() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        put(&engine, "a", refused_server("a", "accepted"));
        put(&engine, "b", refused_server("b", "changed"));
        engine
            .servers_clear_refusal(&Owner::session("s"), "a")
            .unwrap();
        engine
            .servers_clear_refusal(&Owner::session("s"), "b")
            .unwrap();
        let a = data(&engine, "a");
        assert_eq!(a.get("refused"), None, "{a}");
        assert_eq!(a["server"]["state"], "new");
        assert_eq!(a["server"].get("problem"), None, "{a}");
        assert_eq!(
            (&a["later"], &a["server"]["colour"]),
            (&json!(1), &json!("red"))
        );
        let b = data(&engine, "b");
        assert_eq!(b.get("refused"), None, "{b}");
        assert_eq!(b["server"]["problem"]["kind"], "host_key_changed");
        assert_eq!(b["server"]["state"], "needs_you");
        let unknown = engine
            .servers_clear_refusal(&Owner::session("s"), "c")
            .unwrap_err();
        assert_eq!(unknown.code, error_code::NOT_FOUND);
    }

    #[tokio::test]
    async fn every_gone_secret_stays_noted_until_the_key_store_takes_it() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mut named = refused_server("a", "accepted");
        named["entry"] = json!("s.a.1");
        put(&engine, "a", named);
        for account in ["s.b.2", "other.c.3"] {
            engine.store.note_secret_leftover(account).unwrap();
        }
        // No session row, and a key store that takes nothing.
        engine.servers_secrets_gone("s").await.unwrap();
        let a = data(&engine, "a");
        assert_eq!(a.get("entry"), None, "{a}");
        assert_eq!(a["server"]["has_secret"], false);
        assert_eq!(
            engine.store.secret_leftovers().unwrap(),
            ["other.c.3", "s.a.1", "s.b.2"]
        );
    }

    #[tokio::test]
    async fn a_note_of_an_entry_that_a_row_names_is_only_struck_off() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mut named = refused_server("a", "accepted");
        named["entry"] = json!("s.a.1");
        put(&engine, "a", named);
        engine.store.note_secret_leftover("s.a.1").unwrap();
        // The key store of this engine takes nothing: a deletion would leave the note.
        engine.server_entry_delete("s.a.1").await.unwrap();
        assert!(engine.store.secret_leftovers().unwrap().is_empty());
        assert_eq!(data(&engine, "a")["entry"], "s.a.1");
    }

    /// The key store of this engine takes nothing: a deletion that was tried leaves the note.
    #[tokio::test]
    async fn a_saved_entry_is_deleted_only_when_no_row_of_the_book_names_it() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mut named = refused_server("a", "accepted");
        named["entry"] = json!("saved.a.1");
        // The second is a newer version's, which this one cannot read.
        for (id, data) in [
            ("a", named),
            (
                "b",
                json!({"server": {"shape": 2}, "entries": ["saved.b.1"]}),
            ),
        ] {
            let (id, data) = (id.to_string(), data.to_string());
            let row = SavedServer {
                id,
                position: 1,
                data,
            };
            engine.store.put_saved_server(&row).unwrap();
        }
        for account in ["saved.a.1", "saved.b.1", "saved.a.0"] {
            engine.server_entry_delete(account).await.unwrap();
        }
        let left = engine.store.saved_secret_leftovers().unwrap();
        assert_eq!(left, ["saved.a.0"]);
        // A session's end reaches no row and no note of the book.
        engine.servers_forget(SAVED_OWNER).await;
        engine.servers_forget("a").await;
        assert_eq!(engine.store.saved_servers().unwrap().len(), 2);
        assert_eq!(engine.store.saved_secret_leftovers().unwrap(), left);
    }

    /// Also while the grants still stand: the end of a session's secrets is of its own rows.
    #[tokio::test]
    async fn the_end_of_a_session_changes_nothing_that_it_was_lent() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mut lent = refused_server("a", "accepted");
        lent["entry"] = json!("saved.a.1");
        let row = SavedServer {
            id: "a".into(),
            position: 1,
            data: lent.to_string(),
        };
        engine.store.put_saved_server(&row).unwrap();
        engine.store.set_grants("s", &["a".into()]).unwrap();
        put(&engine, "b", refused_server("b", "accepted"));
        assert_eq!(engine.server_rows("s").unwrap().len(), 2);
        engine.servers_secrets_gone("s").await.unwrap();
        assert_eq!(data(&engine, "b")["server"]["has_secret"], false);
        assert_eq!(engine.store.saved_servers().unwrap(), [row]);
        assert!(engine.store.saved_secret_leftovers().unwrap().is_empty());
    }

    #[tokio::test]
    async fn gone_secrets_are_said_by_every_server() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        put(&engine, "a", refused_server("a", "accepted"));
        engine.servers_secrets_gone("s").await.unwrap();
        let a = data(&engine, "a");
        assert_eq!(a["server"]["has_secret"], false);
        assert_eq!(
            (&a["later"], &a["server"]["colour"]),
            (&json!(1), &json!("red"))
        );
        assert_eq!(a["refused"]["kind"], "refused");
        // An agent that is taken up again is told what to do.
        assert_eq!(a["server"]["state"], "needs_you");
        assert_eq!(
            a["server"]["problem"],
            json!({"kind": "failed",
                "text": "Its password was deleted when the agent finished. Type it again."})
        );
    }
}
