//! The list of an agent's servers: read, add, change, remove, and the event. Only this file
//! knows the form of `session_servers.data`.

use super::super::*;
use super::not_built;
use crate::call::{ServersRefParams, ServersSaveParams};
use serde::Deserialize;
use std::time::Duration;
use switchyard_proto::{
    Server, ServerProblem, Servers, HOST_KEY_CHANGED, HOST_KEY_OFFERED, PROBLEM_HOST_KEY_CHANGED,
    PROBLEM_HOST_KEY_NEW, PROBLEM_PASSPHRASE, PROBLEM_REFUSED, PROTOCOLS, STATE_NEEDS_YOU,
    STATE_NEW,
};
use switchyard_store::StoredServer;

const EVENT_GAP: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Kept {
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
    #[allow(dead_code)]
    pub(super) fn new(session_id: &str, position: i64, stored: Stored) -> Row {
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
    let certificate = server.protocol == switchyard_proto::PROTOCOL_RDP;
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

#[allow(dead_code)]
pub(super) fn is_host_key_problem(problem: &ServerProblem) -> bool {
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

    pub(crate) async fn servers_list(&self, _session_id: &str) -> Result<Servers, RpcError> {
        Ok(Servers {
            servers: Vec::new(),
            protocols: PROTOCOLS.iter().map(|p| p.to_string()).collect(),
            computer: String::new(),
            secret_store: String::new(),
            usable: false,
            note: None,
            rdp_program: None,
        })
    }

    pub(crate) async fn servers_save(&self, _p: ServersSaveParams) -> Result<Servers, RpcError> {
        Err(not_built())
    }

    pub(crate) async fn servers_remove(&self, _p: ServersRefParams) -> Result<Servers, RpcError> {
        Err(not_built())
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
