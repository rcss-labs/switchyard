//! The list of an agent's servers: read, add, change, remove, and the event. Only this file
//! knows the form of `session_servers.data`.

use super::super::*;
use crate::call::{ServersRefParams, ServersSaveParams};
use serde::Deserialize;
use std::time::Duration;
use switchyard_proto::{
    HostKey, Server, ServerInput, ServerProblem, Servers, AUTH_KEY_FILE, AUTH_PASSWORD,
    HOST_KEY_CHANGED, HOST_KEY_NONE, HOST_KEY_OFFERED, LOCAL_HOST, MAX_SERVERS,
    PROBLEM_HOST_KEY_CHANGED, PROBLEM_HOST_KEY_NEW, PROBLEM_PASSPHRASE, PROBLEM_REFUSED, PROTOCOLS,
    PROTOCOL_RDP, STATE_NEEDS_YOU, STATE_NEW,
};
use switchyard_secrets::{server_account, Secret};
use switchyard_store::StoredServer;

const EVENT_GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Kept {
    /// Held while the list or a secret is changed or read in the key store, so that no
    /// password goes out for a server that is being made into another one.
    pub(super) edit: tokio::sync::Mutex<()>,
    /// Held for every read and write back of a row: a change is not lost beside another.
    rows: Mutex<()>,
    events: Arc<Mutex<HashMap<String, EventSlot>>>,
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
    /// The login was refused and the owner has not acted: no secret goes out. It stands also
    /// while another problem is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) refused: Option<ServerProblem>,
}

/// The fields this version knows. Every other one is a newer version's and stays.
const TOP_FIELDS: &[&str] = &["server", "accepted", "offered", "refused"];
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
];

pub(super) struct Row {
    pub(super) session_id: String,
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
    fn new(session_id: &str, position: i64, stored: Stored) -> Row {
        Row {
            session_id: session_id.to_string(),
            position,
            raw: Value::Null,
            stored,
        }
    }

    fn read(row: StoredServer) -> Option<Row> {
        let raw: Value = serde_json::from_str(&row.data).ok()?;
        let stored = Stored::deserialize(&raw).ok()?;
        Some(Row {
            session_id: row.session_id,
            position: row.position,
            raw,
            stored,
        })
    }

    fn data(&self) -> Result<String, RpcError> {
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
    let certificate = server.protocol == PROTOCOL_RDP;
    let text = match (kind, certificate) {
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
    pub(super) fn server_rows(&self, session_id: &str) -> Result<Vec<Row>, RpcError> {
        let rows = self.store.servers_of(session_id).map_err(store_err)?;
        Ok(rows.into_iter().filter_map(Row::read).collect())
    }

    pub(super) fn server_row(&self, session_id: &str, id: &str) -> Result<Row, RpcError> {
        self.server_rows(session_id)?
            .into_iter()
            .find(|row| row.stored.server.id == id)
            .ok_or_else(|| not_found("server"))
    }

    fn put_server_row(&self, row: &Row) -> Result<(), RpcError> {
        self.store
            .put_server(&StoredServer {
                session_id: row.session_id.clone(),
                id: row.stored.server.id.clone(),
                position: row.position,
                data: row.data()?,
            })
            .map_err(store_err)
    }

    /// Read, change, write and tell. `change` answers false when it changed nothing.
    pub(super) fn change_server(
        &self,
        session_id: &str,
        id: &str,
        change: impl FnOnce(&mut Stored) -> bool,
    ) -> Result<Stored, RpcError> {
        let _rows = self.servers.book.rows.lock().unwrap();
        let mut row = self.server_row(session_id, id)?;
        if change(&mut row.stored) {
            self.put_server_row(&row)?;
            self.server_changed(session_id);
        }
        Ok(row.stored)
    }

    pub(crate) async fn servers_list(&self, session_id: &str) -> Result<Servers, RpcError> {
        let session = self.session(session_id)?;
        let done = session.state == SessionState::Done;
        let servers = self
            .server_rows(session_id)?
            .into_iter()
            .map(|row| {
                let mut server = row.stored.server;
                server.has_secret &= !done;
                server
            })
            .collect();
        let (usable, note) = self.servers_usable(&session);
        Ok(Servers {
            servers,
            protocols: PROTOCOLS.iter().map(|p| p.to_string()).collect(),
            computer: computer_of(&session),
            secret_store: self.broker.secret_store_name().into(),
            usable,
            note,
            rdp_program: self.servers_rdp_program().await,
        })
    }

    pub(crate) async fn servers_save(&self, p: ServersSaveParams) -> Result<Servers, RpcError> {
        let session_id = p.session_id.clone();
        self.save_server(p).await?;
        self.servers_list(&session_id).await
    }

    async fn save_server(&self, p: ServersSaveParams) -> Result<(), RpcError> {
        let _edit = self.servers.book.edit.lock().await;
        let session_id = p.session_id.as_str();
        let done = |session: Session| session.state == SessionState::Done;
        if done(self.session(session_id)?) {
            return Err(conflict("This agent is finished."));
        }
        let input = p.server;
        let rows = self.server_rows(session_id)?;
        let old = match &input.id {
            Some(id) => Some(
                rows.iter()
                    .find(|row| &row.stored.server.id == id)
                    .map(|row| row.stored.server.clone())
                    .ok_or_else(|| not_found("server"))?,
            ),
            None => None,
        };
        // Upper and lower case do not tell two names apart.
        if let Some(other) = rows.iter().map(|row| &row.stored.server).find(|other| {
            other.name.eq_ignore_ascii_case(&input.name) && Some(&other.id) != input.id.as_ref()
        }) {
            return Err(RpcError {
                data: Some(json!({"field": "name"})),
                ..conflict(format!(
                    "This agent already has a server named {}.",
                    other.name
                ))
            });
        }
        if old.is_none() && rows.len() >= MAX_SERVERS {
            return Err(conflict(format!(
                "An agent has at most {MAX_SERVERS} servers."
            )));
        }
        let id = match &old {
            Some(old) => old.id.clone(),
            None => uuid::Uuid::new_v4().to_string(),
        };
        let account = server_account(session_id, &id)
            .ok_or_else(|| invalid("this session cannot have servers"))?;

        let had = old.as_ref().is_some_and(|old| old.has_secret);
        let takes_one = [AUTH_PASSWORD, AUTH_KEY_FILE].contains(&input.auth.as_str());
        let auth_changed = old.as_ref().is_some_and(|old| old.auth != input.auth);
        let written = p.secret.is_some();
        let has_secret = match p.secret {
            Some(secret) => {
                self.server_secret_write(&account, secret, old.is_none())
                    .await?;
                true
            }
            None if had && (p.forget_secret || auth_changed || !takes_one) => {
                self.server_secret_delete(&account).await?;
                false
            }
            None => had,
        };

        let secret_changed = written || had != has_secret;
        let (revised, renamed) = {
            let _rows = self.servers.book.rows.lock().unwrap();
            // As it is now: the key may have been offered while the key store answered.
            let row = match &old {
                Some(_) => self.server_row(session_id, &id)?,
                None => Row::new(
                    session_id,
                    rows.iter().map(|r| r.position).max().unwrap_or(0) + 1,
                    new_server(&id, &input),
                ),
            };
            let renamed = row.stored.server.name != input.name;
            let before = row.stored.server.revision;
            let row = changed_server(row, input, has_secret, secret_changed);
            self.put_server_row(&row)?;
            (row.stored.server.revision != before, renamed)
        };
        if revised {
            self.server_memory_forget(session_id, &id);
        } else if renamed {
            self.server_told_forget(session_id, &id);
        }
        // The agent may have finished meanwhile: nothing of it stays in the key store.
        if written && self.session(session_id).map_or(true, done) {
            self.server_secret_delete(&account).await?;
            self.change_server(session_id, &id, |stored| {
                stored.server.has_secret = false;
                true
            })?;
        }
        self.server_changed(session_id);
        Ok(())
    }

    async fn server_secret_write(
        &self,
        account: &str,
        secret: Secret,
        new_server: bool,
    ) -> Result<(), RpcError> {
        let (broker, name) = (self.broker.clone(), account.to_string());
        let written = super::super::blocking(self.cfg.secret_timeout, move || {
            broker.set_server_secret(&name, secret)
        })
        .await;
        let why = match written {
            Ok(Ok(())) => {
                // What was to be deleted under this name is no longer there.
                return self.store.clear_secret_leftover(account).map_err(store_err);
            }
            Ok(Err(e)) => e.to_string(),
            Err(e) => {
                // It may still be written; a server that is not saved must not leave it.
                if new_server {
                    self.store
                        .note_secret_leftover(account)
                        .map_err(store_err)?;
                }
                e.to_string()
            }
        };
        Err(RpcError {
            data: Some(json!({"field": "secret"})),
            ..rpc(
                error_code::CREDENTIALS_UNAVAILABLE,
                format!(
                    "Nothing was saved: {} did not take the password. {why}",
                    self.broker.secret_store_name()
                ),
            )
        })
    }

    /// One that cannot be deleted now is written down, for Core's next start.
    async fn server_secret_delete(&self, account: &str) -> Result<(), RpcError> {
        let (broker, name) = (self.broker.clone(), account.to_string());
        let deleted = super::super::blocking(self.cfg.secret_timeout, move || {
            broker.delete_server_secret(&name)
        })
        .await;
        if matches!(deleted, Ok(Ok(()))) {
            return Ok(());
        }
        self.store.note_secret_leftover(account).map_err(store_err)
    }

    pub(crate) async fn servers_remove(&self, p: ServersRefParams) -> Result<Servers, RpcError> {
        {
            let _edit = self.servers.book.edit.lock().await;
            self.session(&p.session_id)?;
            let had = {
                let _rows = self.servers.book.rows.lock().unwrap();
                let row = self.server_row(&p.session_id, &p.id)?;
                self.store
                    .delete_server(&p.session_id, &p.id)
                    .map_err(store_err)?;
                row.stored.server.has_secret
            };
            self.server_memory_forget(&p.session_id, &p.id);
            if let Some(account) = server_account(&p.session_id, &p.id).filter(|_| had) {
                self.server_secret_delete(&account).await?;
            }
            self.server_changed(&p.session_id);
        }
        self.servers_list(&p.session_id).await
    }

    /// The owner acts on a server: a refused login, or a passphrase that was missing, keeps the
    /// secret back no longer.
    #[allow(dead_code)] // for the try
    pub(crate) fn servers_clear_refusal(&self, session_id: &str, id: &str) -> Result<(), RpcError> {
        self.server_refusal_forgotten(session_id, id);
        self.change_server(session_id, id, |stored| {
            let shown = stored.server.problem.as_ref().is_some_and(is_refusal);
            let kept = stored.refused.take().is_some();
            if shown {
                settle(stored);
            }
            kept || shown
        })?;
        Ok(())
    }

    /// The secrets of a session are deleted: no server says it has one, and no attempt that is
    /// open gets one.
    #[allow(dead_code)] // for the end of an agent
    pub(crate) fn servers_secrets_gone(&self, session_id: &str) -> Result<(), RpcError> {
        self.server_attempts_end(session_id);
        let _rows = self.servers.book.rows.lock().unwrap();
        let mut changed = false;
        for mut row in self.server_rows(session_id)? {
            if row.stored.server.has_secret {
                row.stored.server.has_secret = false;
                row.stored.server.revision += 1;
                self.put_server_row(&row)?;
                changed = true;
            }
        }
        if changed {
            self.server_changed(session_id);
        }
        Ok(())
    }

    /// Sends `servers_changed`, at most once a second for a session. A change within that
    /// second is told at its end.
    pub(crate) fn server_changed(&self, session_id: &str) {
        let events = self.servers.book.events.clone();
        let mut slots = events.lock().unwrap();
        let slot = slots.entry(session_id.to_string()).or_default();
        if slot.waiting {
            return;
        }
        let now = tokio::time::Instant::now();
        let event = Event::ServersChanged {
            session_id: session_id.to_string(),
        };
        match slot.sent.map(|at| at + EVENT_GAP).filter(|due| *due > now) {
            None => {
                slot.sent = Some(now);
                self.bus.publish(&event);
            }
            Some(due) => {
                slot.waiting = true;
                let (bus, events, id) = (self.bus.clone(), events.clone(), session_id.to_string());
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
        },
        accepted: None,
        offered: None,
        refused: None,
    }
}

/// The row with what the owner saved. The revision grows when it is another server now; then
/// what was refused or tried of the old one no longer counts.
fn changed_server(mut row: Row, input: ServerInput, has_secret: bool, secret_changed: bool) -> Row {
    let stored = &mut row.stored;
    let server = &mut stored.server;
    let moved = server.address != input.address
        || server.port != input.port
        || server.protocol != input.protocol;
    let revised = server.revision == 0
        || moved
        || server.user != input.user
        || server.auth != input.auth
        || server.key_file != input.key_file
        || secret_changed;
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
        engine.servers_clear_refusal("s", "a").unwrap();
        engine.servers_clear_refusal("s", "b").unwrap();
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
        let unknown = engine.servers_clear_refusal("s", "c").unwrap_err();
        assert_eq!(unknown.code, error_code::NOT_FOUND);
    }

    #[tokio::test]
    async fn gone_secrets_are_said_by_every_server() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        put(&engine, "a", refused_server("a", "accepted"));
        engine.servers_secrets_gone("s").unwrap();
        let a = data(&engine, "a");
        assert_eq!(a["server"]["has_secret"], false);
        assert_eq!(
            (&a["later"], &a["server"]["colour"]),
            (&json!(1), &json!("red"))
        );
        assert_eq!(a["refused"]["kind"], "refused");
    }
}
