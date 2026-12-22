//! The Unix socket server: accepts local clients, checks peer UID, frames lines with a size
//! limit, answers requests concurrently and pushes events to subscribers.

use crate::admin::AdminTokens;
use crate::api::{Api, Scope};
use crate::bus::{EventBus, Line};
use crate::dispatch::{parse_request, Conn, Dispatcher, Parsed};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::{error_code, Response};
use switchyard_runner::peer::waits_for_owner;
use switchyard_runner::secure_socket::{
    bind_secure, current_uid, peer_uid_matches, BindError, SocketGuard,
};
use switchyard_runner::wire::{self, read_line_limited, MAX_LINE_BYTES};
use tokio::io::BufReader;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch, Semaphore};
use tokio::task::JoinSet;

const OUTBOUND_QUEUE: usize = 1024;
const MAX_IN_FLIGHT_PER_CONNECTION: usize = 32;
/// Connections to one agent's socket. Every hook that waits for an approval holds one for as long
/// as it waits, and a busy agent makes dozens of calls at once.
const MAX_AGENT_SOCKET_CONNECTIONS: usize = 128;
/// One line on the owner's own socket. A 1 MiB file saved with `tool_files.save` can become
/// about 6 MiB of JSON once every character is escaped. Agent sockets and Runner links keep
/// `MAX_LINE_BYTES` (1 MiB).
pub const OWNER_MAX_LINE_BYTES: usize = 8 << 20;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub socket_path: PathBuf,
    /// Peers with another UID are dropped without a response.
    pub expected_uid: u32,
    pub max_line_bytes: usize,
    pub max_connections: usize,
    pub admin_ttl: Duration,
    pub version: String,
}

impl ServerConfig {
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            expected_uid: current_uid(),
            max_line_bytes: OWNER_MAX_LINE_BYTES,
            max_connections: 256,
            admin_ttl: Duration::from_secs(300),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

pub struct Server {
    listener: UnixListener,
    _guard: SocketGuard,
    dispatcher: Arc<Dispatcher>,
    api: Arc<dyn Api>,
    config: ServerConfig,
    shutdown: watch::Sender<bool>,
}

#[derive(Clone)]
pub struct ShutdownHandle(watch::Sender<bool>);

impl ShutdownHandle {
    pub fn shutdown(&self) {
        self.0.send_replace(true);
    }
}

impl Server {
    pub fn bind(
        config: ServerConfig,
        api: Arc<dyn Api>,
        bus: EventBus,
    ) -> Result<Server, BindError> {
        Self::bind_with(config, api, bus, AdminTokens::system)
    }

    /// Like [`Server::bind`] with a custom admin token store (tests inject a clock).
    pub fn bind_with(
        config: ServerConfig,
        api: Arc<dyn Api>,
        bus: EventBus,
        admin: impl FnOnce(Duration) -> AdminTokens,
    ) -> Result<Server, BindError> {
        let (listener, guard) = bind_secure(&config.socket_path)?;
        let dispatcher = Arc::new(Dispatcher::new(
            api.clone(),
            bus,
            admin(config.admin_ttl),
            config.version.clone(),
        ));
        Ok(Server {
            listener,
            _guard: guard,
            dispatcher,
            api,
            config,
            shutdown: watch::channel(false).0,
        })
    }

    pub fn dispatcher(&self) -> Arc<Dispatcher> {
        self.dispatcher.clone()
    }

    pub fn shutdown_handle(&self) -> ShutdownHandle {
        ShutdownHandle(self.shutdown.clone())
    }

    /// Serves until shutdown, then closes connections, runs `Api::shutdown` and removes the socket.
    pub async fn run(self) {
        let mut stop = self.shutdown.subscribe();
        let limit = Arc::new(Semaphore::new(self.config.max_connections));
        let next_id = AtomicU64::new(1);
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
                accepted = self.listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    if !peer_uid_matches(&stream, self.config.expected_uid) {
                        tracing::warn!("rejected a connection from another user");
                        continue;
                    }
                    let Ok(permit) = limit.clone().try_acquire_owned() else {
                        tracing::warn!("connection limit reached");
                        continue;
                    };
                    let id = next_id.fetch_add(1, Ordering::Relaxed);
                    let dispatcher = self.dispatcher.clone();
                    let max_line = self.config.max_line_bytes;
                    let stop = self.shutdown.subscribe();
                    connections.spawn(async move {
                        serve_connection(stream, id, Scope::Local, dispatcher, max_line, stop).await;
                        drop(permit);
                    });
                }
            }
        }
        drop(self.listener);
        // Connections watch the same signal; give them a moment to flush and close.
        let drain = async { while connections.join_next().await.is_some() {} };
        if tokio::time::timeout(Duration::from_secs(5), drain)
            .await
            .is_err()
        {
            connections.abort_all();
        }
        self.api.shutdown().await;
    }
}

async fn serve_connection(
    stream: UnixStream,
    id: u64,
    scope: Scope,
    dispatcher: Arc<Dispatcher>,
    max_line: usize,
    mut stop: watch::Receiver<bool>,
) {
    let peer_pid = stream
        .peer_cred()
        .ok()
        .and_then(|cred| cred.pid())
        .and_then(|pid| u32::try_from(pid).ok());
    let (read_half, mut write_half) = stream.into_split();
    let owners_socket = scope == Scope::Local;
    let (out_tx, mut out_rx) = mpsc::channel::<Line>(OUTBOUND_QUEUE);
    let kill = Arc::new(watch::channel(false).0);
    let mut killed = kill.subscribe();

    let writer = tokio::spawn(async move {
        while let Some(line) = out_rx.recv().await {
            if wire::write_line(&mut write_half, &line).await.is_err() {
                break;
            }
        }
    });

    // Hooks that wait for the owner end with their connection: an answer must not be used up for
    // a hook that is gone.
    let waiting = Arc::new(std::sync::Mutex::new(Vec::new()));
    let conn = Arc::new(Conn {
        id,
        out: out_tx.clone(),
        kill: kill.clone(),
        peer_pid,
        gone: Default::default(),
    });
    let reader = {
        let out = out_tx.clone();
        let conn = conn.clone();
        let dispatcher = dispatcher.clone();
        let waiting = waiting.clone();
        async move {
            let mut reader = BufReader::new(read_half);
            let permits = Arc::new(Semaphore::new(MAX_IN_FLIGHT_PER_CONNECTION));
            loop {
                match read_line_limited(&mut reader, max_line).await {
                    Ok(wire::Line::Data(bytes)) => {
                        if bytes.iter().all(u8::is_ascii_whitespace) {
                            continue;
                        }
                        match parse_request(&bytes) {
                            Parsed::Ignore => {}
                            Parsed::Reject(resp) => {
                                let _ = out.send(encode(&resp)).await;
                            }
                            Parsed::Request(req) => {
                                let Ok(permit) = permits.clone().acquire_owned().await else {
                                    break;
                                };
                                let (out, conn, dispatcher, scope) =
                                    (out.clone(), conn.clone(), dispatcher.clone(), scope.clone());
                                let waits = waits_for_owner(&req.method);
                                let task = tokio::spawn(async move {
                                    let resp = dispatcher.handle(&scope, Some(&conn), req).await;
                                    let _ = out.send(encode(&resp)).await;
                                    drop(permit);
                                });
                                if waits {
                                    waiting.lock().unwrap().push(task.abort_handle());
                                }
                            }
                        }
                    }
                    Ok(wire::Line::TooLong) => {
                        let resp = Response::err(None, error_code::PARSE, "request line too long");
                        let _ = out.send(encode(&resp)).await;
                        break;
                    }
                    Ok(wire::Line::Eof) | Err(_) => break,
                }
            }
        }
    };

    let core_is_stopping = tokio::select! {
        _ = reader => false,
        _ = killed.changed() => false,
        _ = stop.changed() => true,
    };
    dispatcher.bus().unsubscribe(id);
    conn.gone.store(true, Ordering::SeqCst);
    for hook in waiting.lock().unwrap().drain(..) {
        hook.abort();
    }
    if owners_socket {
        dispatcher.api().disconnected(&conn, core_is_stopping);
    }
    drop(conn);
    drop(out_tx);
    // Let queued responses flush if the client is still reading; never wait on a stuck one.
    let _ = tokio::time::timeout(Duration::from_secs(1), writer).await;
}

fn encode(resp: &Response) -> Line {
    serde_json::to_string(resp)
        .unwrap_or_else(|_| {
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"encode failed"}}"#
                .into()
        })
        .into()
}

/// One agent's own socket. Dropping it stops serving and removes the file.
pub struct AgentSocket {
    task: tokio::task::JoinHandle<()>,
    _guard: SocketGuard,
}

impl Drop for AgentSocket {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Serves `session_id`'s agent socket at `path` (mode 0600, in a private directory). Callers get
/// the `Session` scope: hook and credential calls for that one session, nothing else.
pub fn bind_agent_socket(
    path: &std::path::Path,
    session_id: &str,
    dispatcher: Arc<Dispatcher>,
    expected_uid: u32,
) -> Result<AgentSocket, BindError> {
    let (listener, guard) = bind_secure(path)?;
    let scope = Scope::Session(session_id.to_string());
    let next_id = Arc::new(AtomicU64::new(1 << 40));
    let task = tokio::spawn(async move {
        let limit = Arc::new(Semaphore::new(MAX_AGENT_SOCKET_CONNECTIONS));
        // Dropped with the task, which ends the connections too.
        let (stop_tx, _) = watch::channel(false);
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            if !peer_uid_matches(&stream, expected_uid) {
                continue;
            }
            let Ok(permit) = limit.clone().try_acquire_owned() else {
                continue;
            };
            let (dispatcher, scope) = (dispatcher.clone(), scope.clone());
            let id = next_id.fetch_add(1, Ordering::Relaxed);
            let stop = stop_tx.subscribe();
            tokio::spawn(async move {
                serve_connection(stream, id, scope, dispatcher, MAX_LINE_BYTES, stop).await;
                drop(permit);
            });
        }
    });
    Ok(AgentSocket {
        task,
        _guard: guard,
    })
}
