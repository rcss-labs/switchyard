//! What an agent's CLI gives to `yard hook event`, and the wait of Claude's permission hook for
//! the owner's answer.

use crate::client;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;
use switchyard_proto::rpc::method;

pub const MAX_STDIN_BYTES: usize = 16 << 20;

/// Reads stdin with a size cap. Over the cap is an error, not a truncation.
pub fn read_stdin_capped(mut input: impl Read) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    (&mut input)
        .take(MAX_STDIN_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("could not read hook input: {e}"))?;
    if buf.len() > MAX_STDIN_BYTES {
        return Err("hook input is too large".into());
    }
    Ok(buf)
}

/// Longer than Core and the Runner hold one `hook.answer`.
const HELD_CALL: Duration = Duration::from_secs(25);

static TERMINATED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_terminate(_: libc::c_int) {
    TERMINATED.store(true, Ordering::SeqCst);
}

/// Claude ends its hook with SIGTERM when the owner said no in the terminal. From now on that is
/// noted instead, so that Core can be told.
pub fn watch_for_termination() {
    // SAFETY: a zeroed sigaction with a handler that only stores to an atomic.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = on_terminate as *const () as usize;
        act.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut act.sa_mask);
        libc::sigaction(libc::SIGTERM, &act, std::ptr::null_mut());
    }
}

/// Asks Core until the owner has answered, and gives what the hook then prints. `None` when the
/// question is over or anything at all went wrong: the agent's terminal has its dialog.
pub fn wait_for_answer(socket: &Path, session_id: &str, question_id: &str) -> Option<Value> {
    let params = json!({"session_id": session_id, "question_id": question_id});
    let call =
        |params: Value, limit| client::call(socket, method::HOOK_ANSWER, params, limit, 16 << 20);
    loop {
        let (tx, rx) = mpsc::channel();
        let (socket, asked) = (socket.to_path_buf(), params.clone());
        std::thread::spawn(move || {
            let answer = client::call(&socket, method::HOOK_ANSWER, asked, HELD_CALL, 16 << 20);
            let _ = tx.send(answer);
        });
        let answer = loop {
            if TERMINATED.load(Ordering::SeqCst) {
                let mut over = params.clone();
                over["over"] = json!(true);
                let _ = call(over, Duration::from_secs(2));
                return None;
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(answer) => break answer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        };
        let answer = answer.ok()?;
        if let Some(output) = answer.get("output") {
            return Some(output.clone());
        }
        if answer.get("gone").is_some() {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_stdin_is_an_error() {
        let big = std::io::repeat(b'a').take(MAX_STDIN_BYTES as u64 + 10);
        assert!(read_stdin_capped(big).is_err());
        assert_eq!(read_stdin_capped(&b"abc"[..]).unwrap(), b"abc");
    }
}
