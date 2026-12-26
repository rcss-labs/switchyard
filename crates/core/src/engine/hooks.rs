//! `hook.event`: what an agent does, as its own hooks report it. A hook here is only listened to;
//! its answer never says anything about a call of the agent.

use super::kinds::can;
use super::questions::agent_of;
use super::*;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::kinds::Answers;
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

/// What a session says when its turn was interrupted.
pub(super) const INTERRUPTED: &str = "Interrupted.";

impl Engine {
    pub(crate) async fn hook_event(&self, event: HookEvent) -> ApiResult {
        let mut session = self.session(&event.session_id)?;
        // These only confirm a step of the task list: they say nothing about the session.
        if matches!(event.event.as_str(), "TaskCreated" | "TaskCompleted") {
            self.progress_event(&session, &event);
            return empty();
        }
        // These only mark the time of a subagent.
        if matches!(event.event.as_str(), "SubagentStart" | "SubagentStop") {
            let name = event.payload["agent_type"].as_str().unwrap_or("subagent");
            let end = event.event == "SubagentStop";
            self.timeline.subagent(&session.id, name, end, self.now());
            return empty();
        }
        // A CLI that started and was given nothing to do has no conversation to lose yet.
        if !matches!(event.event.as_str(), "SessionStart" | "SessionEnd") {
            self.mark_started(&mut session);
        }
        self.last_events
            .lock()
            .unwrap()
            .insert(session.id.clone(), event.event.clone());
        self.note_hook_event(&session.id, &event.event);
        // The id of a conversation that the agent names itself is learned from its hooks.
        let learned = match session.agent {
            AgentKind::Codex if session.conversation_id.is_none() => event
                .payload
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty()),
            // Core names the conversation of the others.
            AgentKind::Codex | AgentKind::Claude | AgentKind::Opencode => None,
        };
        if let Some(conversation) = learned {
            let _ = self.update_session(&session.id, |s| {
                s.conversation_id = Some(conversation.to_string());
                true
            });
        }
        let asked = self.apply_event(&session, &event);
        self.watch_circles(&session, &event);
        self.note_files(&session, &event);
        self.watch_limits(&session, &event);
        let wrote = event.payload["tool_name"]
            .as_str()
            .is_some_and(|tool| super::circles::WRITES.contains(&tool));
        if wrote && event.event.starts_with("PostToolUse") {
            self.collisions.wrote(&session.id, self.now());
        }
        self.progress_event(&session, &event);
        match (asked, can(session.agent).answers) {
            // Claude shows its dialog while this hook runs on: it can wait for the answer.
            (Some(question), Answers::Hook) => Ok(serde_json::json!({ "question_id": question })),
            (Some(_), Answers::Keys | Answers::Api) | (None, _) => empty(),
        }
    }

    /// The whole state table of a directly run agent (docs/direct-terminal.md, section 3): what
    /// Core shows follows from the hook events and from nothing on a screen.
    /// Gives the id of the question that a `PermissionRequest` opened.
    fn apply_event(&self, session: &Session, event: &HookEvent) -> Option<String> {
        let id = session.id.as_str();
        self.note_has_spoken(id);
        let now = self.now();
        // A tool call is told with the progress it brings, which is told at a measured pace.
        if matches!(event.event.as_str(), "PostToolUse" | "PostToolUseFailure") {
            self.note_event_quietly(id, now);
        } else {
            let _ = self.update_session(id, |s| {
                s.last_event_at = Some(now);
                true
            });
        }
        let text = |key: &str| {
            event
                .payload
                .get(key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
        };
        let agent_id = agent_of(&event.payload);
        let mut asked = None;
        if event.event == "SessionEnd" && agent_id.is_none() {
            self.questions.drop_answers(id);
        }
        let ended = match event.event.as_str() {
            "UserPromptSubmit" | "Stop" | "StopFailure" | "Interrupt" | "SessionEnd" => {
                self.end_turn_questions(id, agent_id.as_deref())
            }
            "PostToolUse" | "PostToolUseFailure" => self.tool_call_ended(id, &event.payload),
            _ => false,
        };
        if event.event == "UserPromptSubmit" && agent_id.is_none() {
            self.questions.take_declined(id);
        }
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
                let question = message.and_then(|m| self.ask_in_message(id, &m));
                let opened = question.is_some();
                self.mark_idle(id, question);
                if opened {
                    self.publish_questions(id);
                }
            }
            "Interrupt" => self.mark_idle(id, Some(INTERRUPTED.into())),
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
                    self.asks_in_terminal(id, WaitingReason::Terminal, None)
                }
                Some("idle_prompt") => self.asks_in_terminal(id, WaitingReason::Question, None),
                _ => {}
            },
            "PermissionRequest" => {
                asked = self.ask_permission(session, &event.payload);
                if asked.is_none() {
                    self.asks_in_terminal(id, WaitingReason::Terminal, None)
                }
            }
            // The run's end is reported by `yard run`; this is only extra.
            _ => {}
        }
        if ended {
            self.publish_questions(id);
        }
        asked
    }

    /// A working agent asks something that the owner answers in its terminal.
    fn asks_in_terminal(&self, id: &str, reason: WaitingReason, question: Option<String>) {
        // A question that is known says more than this, and is not to be said twice.
        if self.questions.is_open(id) {
            return;
        }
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

    /// An agent that still asks something goes on waiting.
    pub(super) fn leave_waiting(&self, id: &str, reasons: &[WaitingReason]) {
        if self.questions.is_open(id) {
            return;
        }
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
        self.end_questions(session_id);
        self.forget_circles(session_id);
        self.limits_relaunched(session_id);
        let mut watch = self.direct_watch.lock().unwrap();
        watch.since.insert(session_id.to_string(), Instant::now());
        watch.spoke.remove(session_id);
        drop(watch);
        self.progress_run_began(session_id);
    }

    pub(crate) fn forget_watch(&self, session_id: &str) {
        self.questions.forget(session_id);
        self.forget_circles(session_id);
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
