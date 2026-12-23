//! Blocking JSON-RPC client with a hard deadline. The whole exchange runs on a worker thread so
//! that even a connect that hangs cannot outlive the deadline.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use switchyard_proto::RpcError;

#[derive(Debug)]
pub enum CallError {
    /// Could not connect or the connection broke.
    Unreachable(String),
    Timeout,
    /// Core answered with something that is not a valid response.
    Protocol(String),
    /// Core answered with a JSON-RPC error.
    Rpc(RpcError),
    /// The caller stopped waiting for the answer.
    Stopped,
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Unreachable(e) => write!(f, "Core is unreachable: {e}"),
            CallError::Timeout => write!(f, "Core did not answer in time"),
            CallError::Protocol(e) => write!(f, "bad response from Core: {e}"),
            CallError::Rpc(e) => write!(f, "{} (code {})", e.message, e.code),
            CallError::Stopped => write!(f, "stopped before Core answered"),
        }
    }
}

impl std::error::Error for CallError {}

const REQUEST_ID: u64 = 1;

/// Reads one LF-terminated line of at most `max` bytes.
fn read_line_limited(reader: &mut impl BufRead, max: usize) -> Result<Option<Vec<u8>>, CallError> {
    let mut line = Vec::new();
    loop {
        let buf = match reader.fill_buf() {
            // A hook that is told to end still has its answer to read.
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            other => other.map_err(io_error)?,
        };
        if buf.is_empty() {
            return Ok(None);
        }
        let (take, found) = match buf.iter().position(|b| *b == b'\n') {
            Some(p) => (p, true),
            None => (buf.len(), false),
        };
        if line.len() + take > max {
            return Err(CallError::Protocol("response line too long".into()));
        }
        line.extend_from_slice(&buf[..take]);
        reader.consume(take + usize::from(found));
        if found {
            return Ok(Some(line));
        }
    }
}

fn io_error(e: std::io::Error) -> CallError {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => CallError::Timeout,
        _ => CallError::Unreachable(e.to_string()),
    }
}

fn exchange(
    socket: &Path,
    method: &str,
    params: Value,
    deadline: Instant,
    max_response: usize,
) -> Result<Value, CallError> {
    let remaining = |d: Instant| {
        d.checked_duration_since(Instant::now())
            .filter(|r| !r.is_zero())
    };
    let stream = UnixStream::connect(socket).map_err(io_error)?;
    let left = remaining(deadline).ok_or(CallError::Timeout)?;
    stream.set_write_timeout(Some(left)).map_err(io_error)?;
    let request = json!({"jsonrpc": "2.0", "id": REQUEST_ID, "method": method, "params": params});
    let mut writer = &stream;
    writer
        .write_all(format!("{request}\n").as_bytes())
        .map_err(io_error)?;
    let mut reader = BufReader::new(&stream);
    loop {
        let left = remaining(deadline).ok_or(CallError::Timeout)?;
        stream.set_read_timeout(Some(left)).map_err(io_error)?;
        let Some(line) = read_line_limited(&mut reader, max_response)? else {
            return Err(CallError::Unreachable(
                "connection closed before a response".into(),
            ));
        };
        let value: Value = serde_json::from_slice(&line)
            .map_err(|e| CallError::Protocol(format!("not JSON: {e}")))?;
        let Some(obj) = value.as_object() else {
            return Err(CallError::Protocol("response is not an object".into()));
        };
        if obj.contains_key("method") {
            continue; // an event pushed to this connection; not ours
        }
        if obj.get("id").and_then(Value::as_u64) != Some(REQUEST_ID) {
            return Err(CallError::Protocol("response id does not match".into()));
        }
        if let Some(err) = obj.get("error") {
            return match serde_json::from_value::<RpcError>(err.clone()) {
                Ok(e) => Err(CallError::Rpc(e)),
                Err(_) => Err(CallError::Protocol("malformed error".into())),
            };
        }
        return obj
            .get("result")
            .cloned()
            .ok_or_else(|| CallError::Protocol("response has neither result nor error".into()));
    }
}

/// Calls `method` and waits at most `timeout` for the answer.
pub fn call(
    socket: &Path,
    method: &str,
    params: Value,
    timeout: Duration,
    max_response: usize,
) -> Result<Value, CallError> {
    let deadline = Instant::now() + timeout;
    let (tx, rx) = mpsc::channel();
    let socket: PathBuf = socket.to_path_buf();
    let method = method.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(exchange(&socket, &method, params, deadline, max_response));
    });
    match rx.recv_timeout(timeout + Duration::from_millis(250)) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(CallError::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(CallError::Protocol("client thread failed".into()))
        }
    }
}
