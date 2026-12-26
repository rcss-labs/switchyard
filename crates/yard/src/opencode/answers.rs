//! The wait for the owner's answer to a permission request, as Claude's hook waits, and the one
//! request that posts it. Only the answer the owner clicked is posted, once, to the request it
//! was given for.

use super::server::Api;
use super::Core;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use switchyard_proto::rpc::method;
use switchyard_proto::{HookReply, PermissionReply};

/// Longer than Core and the Runner hold one `hook.answer`.
const HELD_CALL: Duration = Duration::from_secs(25);
const WAITING: u8 = 0;
/// The question is over: Core is told.
const OVER: u8 = 1;
/// The run ends, and Core ends its questions by itself.
const LEFT: u8 = 2;

pub struct Wait {
    state: Arc<AtomicU8>,
    thread: JoinHandle<()>,
}

/// What one wait is about.
pub struct Request {
    pub session: String,
    pub request: String,
    pub question: String,
}

impl Wait {
    pub fn start(core: Core, api: Api, request: Request) -> Wait {
        let state = Arc::new(AtomicU8::new(WAITING));
        let asked = state.clone();
        let thread = std::thread::spawn(move || wait(&core, &api, &request, &asked));
        Wait { state, thread }
    }

    /// The request was answered on the screen, or is gone.
    pub fn over(&self) {
        let _ = self
            .state
            .compare_exchange(WAITING, OVER, Ordering::SeqCst, Ordering::SeqCst);
    }

    pub fn leave(&self) {
        let _ = self
            .state
            .compare_exchange(WAITING, LEFT, Ordering::SeqCst, Ordering::SeqCst);
    }

    pub fn join(self) {
        let _ = self.thread.join();
    }
}

fn wait(core: &Core, api: &Api, request: &Request, state: &AtomicU8) {
    let params = json!({
        "session_id": core.session(), "question_id": request.question,
    });
    let ended = || match state.load(Ordering::SeqCst) {
        WAITING => false,
        now => {
            if now == OVER {
                let mut over = params.clone();
                over["over"] = json!(true);
                let _ = core.call(method::HOOK_ANSWER, over, Duration::from_secs(2));
            }
            true
        }
    };
    loop {
        if ended() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (asking, asked) = (core.clone(), params.clone());
        std::thread::spawn(move || {
            let _ = tx.send(asking.call(method::HOOK_ANSWER, asked, HELD_CALL));
        });
        let answer: Value = loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(Some(answer)) => break answer,
                // Core is away or does not know: the agent's screen has its dialog.
                Ok(None) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    if ended() {
                        return;
                    }
                }
            }
        };
        if answer.get("gone").is_some() {
            return;
        }
        if let Ok(reply) = serde_json::from_value::<HookReply>(answer) {
            if !ended() {
                post(core, api, request, reply.reply);
            }
            return;
        }
    }
}

fn post(core: &Core, api: &Api, request: &Request, reply: PermissionReply) {
    let body = match reply {
        PermissionReply::Once => json!({"decision": "once"}),
        // Without a message a refusal would end the whole turn.
        PermissionReply::Reject => {
            json!({"decision": "reject", "message": "The owner said no."})
        }
    };
    let path = format!(
        "/api/session/{}/permission/{}/reply",
        request.session, request.request
    );
    match api.post(&path, &body) {
        // A 404 means that the question is over: it was answered on the screen.
        Some((200..=299 | 404, _)) => {}
        // The answer did not arrive, and the dialog is still on the screen.
        _ => core.tell(
            "Notification",
            json!({"notification_type": "permission_prompt"}),
        ),
    }
}
