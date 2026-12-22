//! One agent socket per session on a remote host.
//!
//! A session's socket answers only for that session: a call that names another session id is
//! refused here, before it travels up the link, so an agent on the host cannot ask for another
//! agent's credentials or answer its hooks. Nor does a caller that runs below another agent get an
//! answer, whatever it names. Core still checks every call independently.

use crate::peer::{rpc_error, waits_for_owner, Handler, Peer};
use crate::runs::Hub;
use crate::secure_socket::{bind_secure, peer_pid, peer_uid_matches, SocketGuard};
use crate::AGENT_METHODS;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

/// What one agent may have open at the same time, well below what the link carries: an agent that
/// asks without end holds up only itself.
const CALLS_AT_ONCE: usize = 8;
const WAITING_AT_ONCE: usize = 32;
/// The agent shows it to the owner as the reason why its call was denied.
const TOO_MANY_WAIT: &str = "32 approvals of this agent are waiting already. Answer them in \
     Switchyard, then let the agent make this call again";

/// The current Core link, shared by the control socket and every agent socket.
pub type Controller = Arc<Mutex<Option<Peer>>>;

struct Open {
    task: JoinHandle<()>,
    _guard: SocketGuard,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct AgentSockets {
    dir: PathBuf,
    uid: u32,
    timeout: Duration,
    controller: Controller,
    open: Mutex<HashMap<String, Open>>,
    /// Knows the runs, and so who may speak for a session. Until it is set nobody may.
    hub: Hubs,
}

type Hubs = Arc<OnceLock<Weak<Hub>>>;

/// Refuses a caller that does not belong to the agent of the session it names.
pub(crate) async fn refuse_strangers(
    hub: &Hubs,
    peer_pid: Option<u32>,
    session_id: &str,
) -> Result<(), RpcError> {
    match hub.get().and_then(Weak::upgrade) {
        Some(hub) => hub.refuse_strangers(peer_pid, session_id).await,
        None => Err(rpc_error(error_code::POLICY_DENIED, "not ready yet")),
    }
}

impl AgentSockets {
    pub fn new(dir: PathBuf, uid: u32, timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            dir,
            uid,
            timeout,
            controller: Arc::new(Mutex::new(None)),
            open: Mutex::new(HashMap::new()),
            hub: Arc::default(),
        })
    }

    pub(crate) fn set_hub(&self, hub: &Arc<Hub>) {
        let _ = self.hub.set(Arc::downgrade(hub));
    }

    pub(crate) fn hub(&self) -> Hubs {
        self.hub.clone()
    }

    pub(crate) fn controller(&self) -> Controller {
        self.controller.clone()
    }

    /// Where the `yard run --host` processes are noted for the Runner after this one.
    pub(crate) fn yards_file(&self) -> PathBuf {
        self.dir.join("yards.json")
    }

    /// `<dir>/agents/<first 16 alphanumerics of the id>.sock`: short enough for `sun_path`.
    pub fn path_for(&self, session_id: &str) -> PathBuf {
        let short: String = session_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(16)
            .collect();
        self.dir.join("agents").join(format!("{short}.sock"))
    }

    /// Opens (or reopens) the session's socket and returns its path. Must run inside the runtime.
    pub fn open(&self, session_id: &str) -> std::io::Result<PathBuf> {
        if session_id.is_empty() || session_id.len() > 256 {
            return Err(std::io::Error::other("bad session id"));
        }
        let path = self.path_for(session_id);
        let mut open = self.open.lock().unwrap();
        open.remove(session_id);
        let (listener, guard) =
            bind_secure(&path).map_err(|e| std::io::Error::other(e.to_string()))?;
        let agent = Arc::new(SessionHandler {
            session_id: session_id.to_string(),
            controller: self.controller.clone(),
            timeout: self.timeout,
            calls: Semaphore::new(CALLS_AT_ONCE),
            waiting: Semaphore::new(WAITING_AT_ONCE),
            hub: self.hub(),
        });
        let uid = self.uid;
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                if !peer_uid_matches(&stream, uid) {
                    continue;
                }
                let handler = Arc::new(SessionConn {
                    agent: agent.clone(),
                    peer_pid: peer_pid(&stream),
                });
                let (r, w) = stream.into_split();
                let peer = Peer::start(r, w, handler, None);
                tokio::spawn(async move {
                    peer.closed().await;
                });
            }
        });
        open.insert(
            session_id.to_string(),
            Open {
                task,
                _guard: guard,
            },
        );
        Ok(path)
    }

    /// Opens the session's socket unless it is open.
    pub(crate) fn open_if_closed(&self, session_id: &str) -> std::io::Result<()> {
        if self.open.lock().unwrap().contains_key(session_id) {
            return Ok(());
        }
        self.open(session_id).map(|_| ())
    }

    pub fn close(&self, session_id: &str) {
        self.open.lock().unwrap().remove(session_id);
    }
}

/// How long Core may take to answer. A hook that waits for the owner says how long it does; it
/// gives up by itself a little later, so the usual time is only added as a margin.
pub(crate) fn answer_limit(method: &str, params: &Value, usual: Duration) -> Duration {
    const LONGEST: u64 = 3600;
    if !waits_for_owner(method) {
        return usual;
    }
    let asked = params.get("wait_seconds").and_then(Value::as_u64);
    Duration::from_secs(asked.unwrap_or(LONGEST).min(LONGEST)) + usual
}

struct SessionHandler {
    session_id: String,
    controller: Controller,
    timeout: Duration,
    calls: Semaphore,
    waiting: Semaphore,
    hub: Hubs,
}

/// One connection on a session's socket.
struct SessionConn {
    agent: Arc<SessionHandler>,
    peer_pid: Option<u32>,
}

#[async_trait]
impl Handler for SessionConn {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let agent = &self.agent;
        if !AGENT_METHODS.contains(&method) {
            return Err(rpc_error(
                error_code::POLICY_DENIED,
                format!("{method} is not available on a remote host"),
            ));
        }
        if params.get("session_id").and_then(Value::as_str) != Some(agent.session_id.as_str()) {
            return Err(rpc_error(
                error_code::NOT_FOUND,
                "this socket belongs to another session",
            ));
        }
        refuse_strangers(&agent.hub, self.peer_pid, &agent.session_id).await?;
        let _place = if waits_for_owner(method) {
            agent
                .waiting
                .try_acquire()
                .map_err(|_| rpc_error(error_code::INTERNAL, TOO_MANY_WAIT))
        } else {
            let closed = |_| rpc_error(error_code::INTERNAL, "closed");
            agent.calls.acquire().await.map_err(closed)
        }?;
        let peer = agent.controller.lock().unwrap().clone();
        match peer {
            Some(peer) if !peer.is_closed() => {
                let limit = answer_limit(method, &params, agent.timeout);
                peer.call(method, params, limit).await
            }
            _ => Err(rpc_error(
                error_code::INTERNAL,
                "Core is unreachable from this host",
            )),
        }
    }
}
