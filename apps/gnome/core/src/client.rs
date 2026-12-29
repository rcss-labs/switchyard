//! JSON-RPC 2.0 over the Core Unix socket (docs/api.md): one JSON object per line, answers matched by id,
//! pushed `event` notifications after `events.subscribe`, automatic reconnect with backoff.
//!
//! Callbacks run on the connection thread. The GTK app hops them onto the main loop. Nothing here logs
//! request parameters, so a token passed to `connectors.set_token` cannot leak through this module.

use crate::error::{RpcError, RpcResult};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use switchyard_proto::{error_code, method, Event, Request};

/// What the connection reports to the application.
// Events are short-lived and few, so boxing the large variant would only burden callers.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ClientEvent {
    Connecting,
    /// Handshake finished (ping and events.subscribe). Sent again after every reconnect: re-list everything.
    Ready {
        version: String,
        /// What `system.ping` said Core can do; empty for an older Core.
        capabilities: Vec<String>,
    },
    Disconnected {
        error: String,
    },
    Event(Event),
}

pub type Handler = Arc<dyn Fn(ClientEvent) + Send + Sync>;
type Callback = Box<dyn FnOnce(RpcResult<Value>) + Send>;

/// `$SWITCHYARD_SOCKET` if set, else `$XDG_RUNTIME_DIR/switchyard.sock`.
pub fn default_socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("SWITCHYARD_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", current_uid())));
    runtime.join("switchyard.sock")
}

fn current_uid() -> u32 {
    // Reading /proc avoids an unsafe libc call; the owner of our own /proc entry is our uid.
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(1000)
}

/// A sentence for the disconnected screen.
pub fn describe_connect_error(error: &std::io::Error, path: &Path) -> String {
    use std::io::ErrorKind::*;
    match error.kind() {
        NotFound => format!(
            "Switchyard Core is not running (no socket at {}).",
            path.display()
        ),
        ConnectionRefused => format!(
            "Switchyard Core is not accepting connections (stale socket at {}).",
            path.display()
        ),
        PermissionDenied => format!("Not allowed to use the socket at {}.", path.display()),
        _ => format!("Could not connect to {}: {error}", path.display()),
    }
}

#[derive(Debug, Clone)]
pub struct ClientConfig {
    pub socket_path: PathBuf,
    pub initial_delay: Duration,
    pub max_delay: Duration,
}

impl ClientConfig {
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
            initial_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(5),
        }
    }
}

struct Shared {
    config: ClientConfig,
    handler: Handler,
    running: AtomicBool,
    next_id: AtomicU64,
    writer: Mutex<Option<UnixStream>>,
    pending: Mutex<HashMap<u64, Callback>>,
    /// See `limit_choice::note_orders`.
    limit_orders: Mutex<HashMap<String, Vec<Value>>>,
}

pub struct Client {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Client {
    pub fn new(config: ClientConfig, handler: Handler) -> Self {
        Client {
            shared: Arc::new(Shared {
                config,
                handler,
                running: AtomicBool::new(false),
                next_id: AtomicU64::new(1),
                writer: Mutex::new(None),
                pending: Mutex::new(HashMap::new()),
                limit_orders: Mutex::default(),
            }),
            thread: Mutex::new(None),
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.shared.config.socket_path
    }

    pub fn is_connected(&self) -> bool {
        self.shared.writer.lock().unwrap().is_some()
    }

    /// Starts connecting in the background. Calling it twice does nothing.
    pub fn start(&self) {
        if self.shared.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let shared = self.shared.clone();
        let handle = std::thread::Builder::new()
            .name("core-connection".into())
            .spawn(move || connection_loop(shared))
            .expect("spawn connection thread");
        *self.thread.lock().unwrap() = Some(handle);
    }

    pub fn stop(&self) {
        self.shared.running.store(false, Ordering::SeqCst);
        if let Some(stream) = self.shared.writer.lock().unwrap().take() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        // Not held while joining: a callback on that thread may stop the client too.
        let handle = self.thread.lock().unwrap().take();
        if let Some(handle) = handle {
            // A callback may drop the last owner of the client on its own thread.
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    /// The limit order of an agent, or of `limit_choice::SETTINGS`, as Core last sent it, when it
    /// named an engine this version does not know.
    pub fn limit_order(&self, id: &str) -> Option<Vec<Value>> {
        self.shared.limit_orders.lock().unwrap().get(id).cloned()
    }

    /// Sends a request. `callback` runs exactly once: with the result, or with `Disconnected`
    /// immediately when there is no connection and later if the connection drops first.
    pub fn call(
        &self,
        method: &str,
        params: Value,
        callback: impl FnOnce(RpcResult<Value>) + Send + 'static,
    ) {
        self.send(method, params, callback);
    }

    /// The same, but it ends with `TimedOut` when no answer came within `limit`.
    pub fn call_within(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
        callback: impl FnOnce(RpcResult<Value>) + Send + 'static,
    ) {
        let id = self.send(method, params, callback);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            std::thread::sleep(limit);
            // Gone from the list when the answer came: whoever takes it out calls it.
            let waiting = shared.pending.lock().unwrap().remove(&id);
            if let Some(callback) = waiting {
                callback(Err(RpcError::TimedOut));
            }
        });
    }

    fn send(
        &self,
        method: &str,
        params: Value,
        callback: impl FnOnce(RpcResult<Value>) + Send + 'static,
    ) -> u64 {
        let id = self.shared.next_id.fetch_add(1, Ordering::SeqCst);
        let line = match serde_json::to_string(&Request::new(id, method, params)) {
            Ok(line) => line,
            Err(e) => {
                callback(Err(RpcError::Decode(e.to_string())));
                return id;
            }
        };
        // Register before writing so a fast answer cannot arrive unmatched.
        self.shared
            .pending
            .lock()
            .unwrap()
            .insert(id, Box::new(callback));
        let written = {
            let mut guard = self.shared.writer.lock().unwrap();
            match guard.as_mut() {
                Some(stream) => stream
                    .write_all(line.as_bytes())
                    .and_then(|_| stream.write_all(b"\n"))
                    .and_then(|_| stream.flush())
                    .is_ok(),
                None => false,
            }
        };
        if !written {
            // Taken out first: in an `if let` the lock would be held while the callback runs,
            // and a callback may call again.
            let waiting = self.shared.pending.lock().unwrap().remove(&id);
            if let Some(callback) = waiting {
                callback(Err(RpcError::Disconnected));
            }
        }
        id
    }

    /// Typed variant: decodes the result into `T`.
    pub fn call_typed<T: DeserializeOwned + 'static>(
        &self,
        method: &str,
        params: Value,
        callback: impl FnOnce(RpcResult<T>) + Send + 'static,
    ) {
        self.call(method, params, move |result| {
            callback(result.and_then(|value| {
                serde_json::from_value(value).map_err(|e| RpcError::Decode(e.to_string()))
            }))
        });
    }

    /// Blocking call for tests and tools. Never call it from the GTK main loop.
    pub fn call_sync(&self, method: &str, params: Value, timeout: Duration) -> RpcResult<Value> {
        let (tx, rx) = mpsc::channel();
        self.call(method, params, move |result| {
            let _ = tx.send(result);
        });
        rx.recv_timeout(timeout)
            .unwrap_or_else(|_| Err(RpcError::Local("timed out waiting for Core".into())))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop();
    }
}

fn emit(shared: &Shared, event: ClientEvent) {
    (shared.handler)(event);
}

fn connection_loop(shared: Arc<Shared>) {
    let mut delay = shared.config.initial_delay;
    while shared.running.load(Ordering::SeqCst) {
        emit(&shared, ClientEvent::Connecting);
        let error = match run_connection(&shared) {
            Ok(was_ready) => {
                if was_ready {
                    delay = shared.config.initial_delay;
                }
                "Connection to Switchyard Core was closed.".to_string()
            }
            Err(message) => message,
        };
        fail_all_pending(&shared);
        if !shared.running.load(Ordering::SeqCst) {
            break;
        }
        emit(&shared, ClientEvent::Disconnected { error });
        sleep_while_running(&shared, delay);
        delay = (delay * 2).min(shared.config.max_delay);
    }
}

fn sleep_while_running(shared: &Shared, total: Duration) {
    let step = Duration::from_millis(25);
    let mut slept = Duration::ZERO;
    while slept < total && shared.running.load(Ordering::SeqCst) {
        std::thread::sleep(step);
        slept += step;
    }
}

fn fail_all_pending(shared: &Shared) {
    let drained: Vec<Callback> = shared
        .pending
        .lock()
        .unwrap()
        .drain()
        .map(|(_, cb)| cb)
        .collect();
    for callback in drained {
        callback(Err(RpcError::Disconnected));
    }
}

/// Returns Ok(true) when the connection reached `Ready` before it ended.
fn run_connection(shared: &Arc<Shared>) -> Result<bool, String> {
    let path = &shared.config.socket_path;
    let stream = UnixStream::connect(path).map_err(|e| describe_connect_error(&e, path))?;
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut handshake_writer = stream.try_clone().map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;

    let ping = handshake_request(
        shared,
        &mut handshake_writer,
        &mut reader,
        method::SYSTEM_PING,
    )?;
    let version = ping
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let capabilities: Vec<String> = ping
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    handshake_request(
        shared,
        &mut handshake_writer,
        &mut reader,
        method::EVENTS_SUBSCRIBE,
    )?;

    stream.set_read_timeout(None).map_err(|e| e.to_string())?;
    *shared.writer.lock().unwrap() = Some(handshake_writer);
    if !shared.running.load(Ordering::SeqCst) {
        return Ok(false);
    }
    emit(
        shared,
        ClientEvent::Ready {
            version,
            capabilities,
        },
    );

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => handle_line(shared, line.trim_end()),
        }
    }
    *shared.writer.lock().unwrap() = None;
    Ok(true)
}

fn handshake_request(
    shared: &Shared,
    writer: &mut UnixStream,
    reader: &mut BufReader<UnixStream>,
    method: &str,
) -> Result<Value, String> {
    let id = shared.next_id.fetch_add(1, Ordering::SeqCst);
    let request =
        serde_json::to_string(&Request::new(id, method, json!({}))).map_err(|e| e.to_string())?;
    writer
        .write_all(format!("{request}\n").as_bytes())
        .map_err(|e| format!("Could not talk to Switchyard Core: {e}"))?;
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|e| format!("Switchyard Core did not answer: {e}"))?;
        if read == 0 {
            return Err("Switchyard Core closed the connection during the handshake.".into());
        }
        let Ok(value) = serde_json::from_str::<Value>(line.trim_end()) else {
            continue;
        };
        if value.get("id").and_then(Value::as_u64) != Some(id) {
            continue;
        }
        if let Some(error) = value.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(format!("Switchyard Core refused {method}: {message}"));
        }
        return Ok(value.get("result").cloned().unwrap_or(Value::Null));
    }
}

/// What an `error` answer of Core means.
fn error_of(error: &Value) -> RpcError {
    let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603);
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("unknown error")
        .to_string();
    let field = error.pointer("/data/field").and_then(Value::as_str);
    let why = error.pointer("/data/why").and_then(Value::as_str);
    // `connectors.connect` and `servers.save` name the field they refuse.
    match (why, field) {
        (Some(why), _) if code == error_code::CONFLICT => RpcError::SwitchRefused {
            why: why.to_string(),
            gaps: error
                .pointer("/data/gaps")
                .and_then(|gaps| serde_json::from_value(gaps.clone()).ok())
                .unwrap_or_default(),
            message,
        },
        (None, Some(field)) => RpcError::Refused {
            field: field.to_string(),
            message,
        },
        _ => match error.pointer("/data/command").and_then(Value::as_str) {
            Some(command) if code == error_code::CONNECTOR_REFUSED => RpcError::RefusedCommand {
                message,
                command: command.to_string(),
            },
            _ => RpcError::Rpc { code, message },
        },
    }
}

fn handle_line(shared: &Shared, line: &str) {
    if line.is_empty() {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if value.get("method").and_then(Value::as_str) == Some("event") {
        if let Some(params) = value.get("params") {
            // An update status with a phase this version does not know is read as idle.
            let mut params = params.clone();
            crate::updates::tolerate_event(&mut params);
            note_orders(shared, &params);
            // A session of a kind the shared types do not list keeps its word.
            crate::agent_kinds::tolerate(&mut params);
            // An event type or notice kind this version does not know is skipped, not fatal.
            if let Ok(event) = serde_json::from_value::<Event>(params) {
                emit(shared, ClientEvent::Event(event));
            }
        }
        return;
    }
    let Some(id) = value.get("id").and_then(Value::as_u64) else {
        return;
    };
    let Some(callback) = shared.pending.lock().unwrap().remove(&id) else {
        return;
    };
    if let Some(error) = value.get("error").filter(|e| !e.is_null()) {
        callback(Err(error_of(error)));
    } else {
        let mut result = value.get("result").cloned().unwrap_or(Value::Null);
        note_orders(shared, &result);
        crate::agent_kinds::tolerate(&mut result);
        callback(Ok(result));
    }
}

fn note_orders(shared: &Shared, value: &Value) {
    let mut orders = shared.limit_orders.lock().unwrap();
    crate::limit_choice::note_orders(&mut orders, value);
}

#[cfg(test)]
mod error_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_conflict_with_a_reason_is_a_refused_switch() {
        let answer = |code: i64| {
            error_of(&json!({"code": code, "message": "no", "data": {"why": "working"}}))
        };
        assert!(matches!(
            answer(error_code::CONFLICT),
            RpcError::SwitchRefused { .. }
        ));
        assert!(matches!(
            answer(error_code::NOT_FOUND),
            RpcError::Rpc { .. }
        ));
    }
}
