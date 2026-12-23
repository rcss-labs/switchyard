//! `hook.event`: what an agent does, as its own hooks report it. A hook here is only listened to;
//! its answer never says anything about a call of the agent.

use super::*;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::{AgentKind, HookEvent, SessionState, TerminalStatus, WaitingReason};

/// A run that has said nothing after this long is probably asking something before any hook runs
/// (Claude's trust dialog, a login, an update notice).
pub(crate) const SILENT_START: Duration = Duration::from_secs(5);

/// Per directly run session: when its run began and whether its first hook event has come.
#[derive(Default)]
pub(crate) struct DirectWatch {
    since: HashMap<String, Instant>,
    spoke: HashSet<String>,
}

/// What Codex asks in its terminal, in its own words or else the command itself.
fn question_of(payload: &Value) -> Option<String> {
    let text = |at: &str| {
        let value = payload.pointer(at)?.as_str()?;
        (!value.trim().is_empty()).then(|| value.to_string())
    };
    text("/tool_input/description")
        .or_else(|| text("/tool_input/command"))
        .or_else(|| text("/tool_name"))
}

impl Engine {
    pub(crate) async fn hook_event(&self, event: HookEvent) -> ApiResult {
        let mut session = self.session(&event.session_id)?;
        // A CLI that started and was given nothing to do has no conversation to lose yet.
        if !matches!(event.event.as_str(), "SessionStart" | "SessionEnd") {
            self.mark_started(&mut session);
        }
        self.last_events
            .lock()
            .unwrap()
            .insert(session.id.clone(), event.event.clone());
        self.note_hook_event(&session.id, &event.event);
        if session.agent == AgentKind::Codex && session.conversation_id.is_none() {
            if let Some(conversation) = event
                .payload
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
            {
                let _ = self.update_session(&session.id, |s| {
                    s.conversation_id = Some(conversation.to_string());
                    true
                });
            }
        }
        self.apply_event(&session, &event);
        empty()
    }

    /// The whole state table of a directly run agent (docs/direct-terminal.md, section 3): what
    /// Core shows follows from the hook events and from nothing on a screen.
    fn apply_event(&self, session: &Session, event: &HookEvent) {
        let id = session.id.as_str();
        self.note_has_spoken(id);
        let now = self.now();
        let _ = self.update_session(id, |s| {
            s.last_event_at = Some(now);
            true
        });
        let text = |key: &str| {
            event
                .payload
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
        };
        match event.event.as_str() {
            "SessionStart" => {
                if let Some(conversation) = text("session_id") {
                    let _ = self.update_session(id, |s| {
                        if s.conversation_id.is_none() {
                            s.conversation_id = Some(conversation);
                            true
                        } else {
                            false
                        }
                    });
                }
                // It says that the CLI is up, not that it works: what else the session waits for
                // (Continue after an interruption, the owner's next message) stays.
                self.leave_waiting(id, &[WaitingReason::Terminal]);
                if self.turn_is_over(id) {
                    self.asks_in_terminal(id, WaitingReason::Question, None);
                }
            }
            "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" => self.leave_waiting(
                id,
                &[
                    WaitingReason::Question,
                    WaitingReason::Terminal,
                    WaitingReason::Interrupted,
                ],
            ),
            "Stop" => {
                let message = text("last_assistant_message");
                self.note_last_message(id, message.clone());
                self.mark_idle(id, message);
            }
            "Interrupt" => self.mark_idle(id, Some("Interrupted.".into())),
            "StopFailure" => {
                let error = [text("error"), text("error_details")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(": ");
                let shown = if error.is_empty() {
                    "The turn ended with an error.".to_string()
                } else {
                    format!("The turn ended with an error: {error}")
                };
                self.note_last_message(id, Some(shown.clone()));
                self.mark_idle(id, Some(shown));
            }
            "Notification" => match text("notification_type").as_deref() {
                Some("permission_prompt" | "elicitation_dialog" | "agent_needs_input") => {
                    self.asks_in_terminal(id, WaitingReason::Terminal, text("message"))
                }
                Some("idle_prompt") => {
                    self.asks_in_terminal(id, WaitingReason::Question, text("message"))
                }
                _ => {}
            },
            "PermissionRequest" => {
                self.asks_in_terminal(id, WaitingReason::Terminal, question_of(&event.payload))
            }
            // The run's end is reported by `yard run`; this is only extra.
            _ => {}
        }
    }

    /// A working agent asks something that the owner answers in its terminal.
    fn asks_in_terminal(&self, id: &str, reason: WaitingReason, question: Option<String>) {
        if let Ok(seen) = self.session(id) {
            if seen.state == SessionState::Running {
                self.set_waiting(&seen, reason, question);
            }
        }
    }

    fn note_last_message(&self, id: &str, message: Option<String>) {
        if message.is_some() {
            let _ = self.update_session(id, |s| {
                s.last_message = message;
                true
            });
        }
    }

    fn leave_waiting(&self, id: &str, reasons: &[WaitingReason]) {
        let _ = self.update_session(id, |s| {
            let leaves = s.state == SessionState::WaitingOnMe
                && s.waiting_reason.is_some_and(|r| reasons.contains(&r));
            if leaves {
                s.state = SessionState::Running;
                s.waiting_reason = None;
            }
            leaves
        });
    }

    /// The agent waits for the owner's next message.
    fn mark_idle(&self, id: &str, message: Option<String>) {
        let Ok(seen) = self.session(id) else { return };
        if super::runs::is_live(seen.state) {
            self.set_waiting(&seen, WaitingReason::Question, message);
        }
    }

    /// A run began (`runs.started`): the 5 s without a `SessionStart` count from now.
    pub fn note_run_started(&self, session_id: &str) {
        let mut watch = self.direct_watch.lock().unwrap();
        watch.since.insert(session_id.to_string(), Instant::now());
        watch.spoke.remove(session_id);
    }

    pub(crate) fn forget_watch(&self, session_id: &str) {
        let mut watch = self.direct_watch.lock().unwrap();
        watch.since.remove(session_id);
        watch.spoke.remove(session_id);
    }

    pub(crate) fn note_has_spoken(&self, session_id: &str) {
        let mut watch = self.direct_watch.lock().unwrap();
        watch.spoke.insert(session_id.to_string());
    }

    /// One look of the monitor at a directly run session: a run that is alive and has not said
    /// `SessionStart` within 5 s is asking something in the terminal.
    pub(crate) fn watch_direct(&self, session: &Session) {
        let silent = {
            let mut watch = self.direct_watch.lock().unwrap();
            if !matches!(
                session.terminal,
                TerminalStatus::Live | TerminalStatus::Elsewhere
            ) {
                watch.since.remove(&session.id);
                watch.spoke.remove(&session.id);
                return;
            }
            let Some(since) = watch.since.get(&session.id) else {
                return;
            };
            !watch.spoke.contains(&session.id) && since.elapsed() >= SILENT_START
        };
        if silent && session.state == SessionState::Running {
            self.set_waiting(session, WaitingReason::Terminal, None);
        }
    }

    /// The agent has spoken: from now on its conversation must not be silently replaced.
    fn mark_started(&self, session: &mut Session) {
        if !session.agent_started {
            if let Ok(updated) = self.update_session(&session.id, |s| {
                s.agent_started = true;
                true
            }) {
                *session = updated;
            }
        }
    }
}
