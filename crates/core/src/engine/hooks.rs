//! `hook.event`: what an agent does, as its own hooks report it. A hook here is only listened to;
//! its answer never says anything about a call of the agent.

use super::kinds::can;
use super::questions::agent_of;
use super::*;
use crate::peer::{self, Peer};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::kinds::{Answers, EVENT_USAGE};
use switchyard_proto::{
    AgentKind, HookEvent, NoticeKind, Session, SessionState, TerminalStatus, WaitingReason,
    LOCAL_HOST,
};

/// A run that has said nothing after this long is probably asking something before any hook runs
/// (Claude's trust dialog, a login, an update notice).
pub(crate) const SILENT_START: Duration = Duration::from_secs(5);

/// Per directly run session: when its run began and whether its first hook event has come.
#[derive(Default)]
pub(crate) struct DirectWatch {
    since: HashMap<String, Instant>,
    spoke: HashSet<String>,
}

/// What a session says when `yard run` sees nothing of its agent.
const BLIND: &str =
    "Switchyard cannot see what this agent does. It runs; answer it in its terminal.";
/// The same when the first message could not be sent either.
const BLIND_UNSENT: &str =
    "Switchyard cannot see what this agent does. Your first message was not \
     sent: type it in its terminal.";
/// OpenCode's own hosted models are those of this provider.
const HOSTED_PROVIDER: &str = "opencode";
const HOSTED_MODEL_USED: &str =
    "This turn went to OpenCode's hosted model, not your configured one.";

/// Did the last check of the computer name OpenCode's own provider as connected? `None` when
/// no check has looked at OpenCode there.
fn hosted_is_connected(clis: Option<&Vec<switchyard_proto::CliCheck>>) -> Option<bool> {
    let check = clis?.iter().find(|c| c.agent == AgentKind::Opencode)?;
    let mut names = check.providers.iter().flatten();
    Some(names.any(|p| p == HOSTED_PROVIDER))
}

/// What a session says when its turn was interrupted.
pub(super) const INTERRUPTED: &str = "Interrupted.";

impl Engine {
    pub(crate) async fn hook_event(&self, event: HookEvent) -> ApiResult {
        let session = self.session(&event.session_id)?;
        if self.is_late_event(&session, event.run_id.as_deref()) {
            // The last figures of an engine that stopped still count, for its own conversation.
            if event.event == EVENT_USAGE {
                self.agent_usage(&session, &event.payload)?;
            }
            return empty();
        }
        self.telemetry.recorder.hook(&session, &event, self.now());
        // Only `yard run` reports by itself what it cannot see, of an agent answered by API.
        if can(session.agent).answers != Answers::Api {
            return self.told(session, &event);
        }
        if event.event == "Notification" {
            if let Some(kind @ ("blind" | "seeing")) = event.payload["notification_type"].as_str() {
                return self.run_notice(&session, kind, &event.payload);
            }
        }
        let id = session.id.clone();
        self.note_model(&session, &event);
        let answered = self.told(session, &event);
        self.sees_again(&id);
        answered
    }

    /// `blind` and `seeing` come only from the session's own `yard run`; any other caller is ignored.
    fn run_notice(&self, session: &Session, kind: &str, payload: &serde_json::Value) -> ApiResult {
        let id = session.id.as_str();
        if !self.is_its_run(id) || !notice_may_come_here(peer::current(), &session.host) {
            tracing::warn!(
                session = id,
                notice = kind,
                "notice ignored: not from the session's run"
            );
            return empty();
        }
        if kind == "blind" {
            self.set_until_seeing(id, payload["until_seeing"] == true);
            self.went_blind(id, payload["unsent"] == true);
        } else {
            self.set_until_seeing(id, false);
            self.sees_again(id);
        }
        empty()
    }

    fn went_blind(&self, id: &str, unsent: bool) {
        // Otherwise the silent start would be taken for a question in the terminal.
        self.note_has_spoken(id);
        let why = if unsent { BLIND_UNSENT } else { BLIND };
        // No turn may ever be heard of now. A message still kept would go again with the next
        // start; it was posted, or the owner is told to type it.
        self.forget_prompt(id);
        let _ = self.update_session(id, |s| {
            let tells = super::runs::is_live(s.state)
                && s.waiting_reason != Some(WaitingReason::Interrupted);
            if tells {
                s.failure_reason = Some(why.into());
            }
            tells
        });
    }

    /// What could not be seen was the run that is over now.
    pub(super) fn forget_blind(&self, id: &str) {
        self.set_until_seeing(id, false);
        let _ = self.update_session(id, |s| {
            let blind = matches!(s.failure_reason.as_deref(), Some(BLIND | BLIND_UNSENT));
            if blind {
                s.failure_reason = None;
            }
            blind
        });
    }

    /// Whatever a live session says of its failing is over once its agent is heard.
    fn sees_again(&self, id: &str) {
        let until_seeing = self.is_until_seeing(id);
        let _ = self.update_session(id, |s| {
            let blind = matches!(s.failure_reason.as_deref(), Some(BLIND | BLIND_UNSENT));
            let clears = super::runs::is_live(s.state)
                && s.waiting_reason != Some(WaitingReason::Interrupted)
                && s.failure_reason.is_some()
                && !(until_seeing && blind);
            if clears {
                s.failure_reason = None;
            }
            clears
        });
    }

    /// Says once that a turn went to a model the owner did not set up.
    fn note_model(&self, session: &Session, event: &HookEvent) {
        let model = event.payload["model"].as_str().unwrap_or_default();
        if model.split_once('/').map(|(provider, _)| provider) != Some(HOSTED_PROVIDER) {
            return;
        }
        let host = if session.host.is_empty() {
            LOCAL_HOST
        } else {
            &session.host
        };
        let known = hosted_is_connected(self.host_clis.lock().unwrap().get(host));
        match known {
            Some(connected) => self.say_hosted(session, connected),
            None => self.check_for_hosted(session.id.clone(), host.to_string()),
        }
    }

    /// The owner may have connected that provider, and no app has asked for a check yet.
    fn check_for_hosted(&self, id: String, host: String) {
        if !self.hosted_checks.lock().unwrap().insert(id.clone()) {
            return;
        }
        let engine = self.arc();
        tokio::spawn(async move {
            let _ = engine.hosts_check(&host).await;
            engine.hosted_checks.lock().unwrap().remove(&id);
            let known = hosted_is_connected(engine.host_clis.lock().unwrap().get(&host));
            if let (Some(connected), Ok(session)) = (known, engine.session(&id)) {
                engine.say_hosted(&session, connected);
            }
        });
    }

    /// The one notice of a session is used up only when it is given.
    fn say_hosted(&self, session: &Session, connected: bool) {
        if connected || !self.store.first_hosted_model(&session.id).unwrap_or(false) {
            return;
        }
        // No kind of notice is made for this; every app shows the words of this one as they are.
        self.notice(
            NoticeKind::AgentInCircles,
            session,
            "OpenCode's hosted model",
            HOSTED_MODEL_USED,
        );
    }

    fn told(&self, mut session: Session, event: &HookEvent) -> ApiResult {
        let by_api = can(session.agent).answers == Answers::Api;
        // What a child session of a server does is not the agent's own turn.
        let child = by_api && agent_of(&event.payload).is_some();
        if event.event == EVENT_USAGE {
            self.agent_usage(&session, &event.payload)?;
            return empty();
        }
        // These only confirm a step of the task list: they say nothing about the session.
        if matches!(event.event.as_str(), "TaskCreated" | "TaskCompleted") {
            self.progress_event(&session, event);
            return empty();
        }
        // These only mark the time of a subagent.
        if matches!(event.event.as_str(), "SubagentStart" | "SubagentStop") {
            let name = event.payload["agent_type"].as_str().unwrap_or("subagent");
            let end = event.event == "SubagentStop";
            self.note_turn_for_switch(&session, event);
            self.timeline.subagent(&session.id, name, end, self.now());
            // An execution that ended drops its requests without saying so.
            if end && child {
                self.end_childs_questions(&session.id, &event.payload);
            }
            return empty();
        }
        if child {
            match event.event.as_str() {
                "Stop" | "StopFailure" | "Interrupt" | "SessionEnd" => {
                    self.end_childs_questions(&session.id, &event.payload);
                    return empty();
                }
                "UserPromptSubmit" | "SessionStart" => return empty(),
                _ => {}
            }
        }
        // A CLI that started and was given nothing to do has no conversation to lose yet.
        if !matches!(event.event.as_str(), "SessionStart" | "SessionEnd") {
            self.mark_started(&mut session);
        }
        // Claude's idle notice comes also where nothing was said.
        let speaks = !matches!(
            event.event.as_str(),
            "SessionStart" | "SessionEnd" | "Notification"
        ) && agent_of(&event.payload).is_none();
        if !child {
            self.last_events
                .lock()
                .unwrap()
                .insert(session.id.clone(), event.event.clone());
            self.note_hook_event(&session.id, &event.event);
            if agent_of(&event.payload).is_none() {
                self.note_turn_for_switch(&session, event);
            }
        }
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
            self.learn_conversation(&session.id, conversation);
        }
        // After the learning, which may name the noted conversation.
        if speaks {
            self.forget_unbegun(&session.id, event.payload["session_id"].as_str());
        }
        if let Some(conversation) = begun_by_owner(&session, event) {
            // One that was resumed has been spoken in.
            let unbegun = event.payload["source"] != "resume";
            self.follow_conversation(&session, conversation, unbegun);
        }
        let asked = self.apply_event(&session, event);
        self.watch_circles(&session, event);
        self.note_files(&session, event);
        self.watch_limits(&session, event);
        let wrote = event.payload["tool_name"]
            .as_str()
            .is_some_and(|tool| super::circles::WRITES.contains(&tool));
        if wrote && event.event.starts_with("PostToolUse") {
            self.collisions.wrote(&session.id, self.now());
        }
        self.progress_event(&session, event);
        // Last, when the question and the limit of this event are known.
        if session.routine.is_some() && agent_of(&event.payload).is_none() {
            self.routine_agent_reported(&session.id, &event.event);
        }
        match (asked, can(session.agent).answers) {
            // The hook, or `yard run` for a server, can wait for the answer.
            (Some(question), Answers::Hook | Answers::Api) => {
                Ok(serde_json::json!({ "question_id": question }))
            }
            (Some(_), Answers::Keys) | (None, _) => empty(),
        }
    }

    fn end_childs_questions(&self, id: &str, payload: &serde_json::Value) {
        if self.end_turn_questions(id, agent_of(payload).as_deref()) {
            self.question_ended(id);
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
                // A child of a server goes on asking while its parent runs again.
                let own_only = event.event == "UserPromptSubmit"
                    && agent_id.is_none()
                    && can(session.agent).answers == Answers::Api;
                match own_only {
                    true => self.end_own_questions(id),
                    false => self.end_turn_questions(id, agent_id.as_deref()),
                }
            }
            // Where Core answers by API, `yard run` says itself which request is over.
            "PostToolUse" | "PostToolUseFailure" if can(session.agent).answers != Answers::Api => {
                self.tool_call_ended(id, &event.payload)
            }
            _ => false,
        };
        if event.event == "UserPromptSubmit" && agent_id.is_none() {
            self.questions.take_declined(id);
        }
        match event.event.as_str() {
            "SessionStart" => {
                if let Some(conversation) = text("session_id") {
                    self.learn_conversation(id, &conversation);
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
        self.forget_subagents(session_id);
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

/// The conversation that the owner began inside the agent (`/clear`, `/new`, Codex's `/fork`),
/// when this event says so. A subagent's start says nothing about it.
fn begun_by_owner<'a>(session: &Session, event: &'a HookEvent) -> Option<&'a str> {
    if event.event != "SessionStart" || agent_of(&event.payload).is_some() {
        return None;
    }
    let source = event.payload["source"].as_str();
    let id = event.payload["session_id"]
        .as_str()
        .filter(|id| is_plain_id(id))?;
    let earlier = session.earlier_conversations.iter().any(|c| c == id);
    // `/resume` to a conversation of this agent. Another one is not taken up.
    let back = source == Some("resume") && earlier;
    let begins = match session.agent {
        AgentKind::Claude => back || source == Some("clear"),
        AgentKind::Codex => back || matches!(source, Some("clear" | "startup" | "fork")),
        // `yard run` names no source, and tells a start only of the agent's own sessions. An
        // older one tells its first session again after Core was away.
        AgentKind::Opencode => !earlier,
    };
    let current = super::sessions::current_conversation(session)?;
    (begins && current != id).then_some(id)
}

/// The id names files and goes on command lines.
fn is_plain_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !id.is_empty() && id.len() <= 200 && !id.starts_with('-') && id.chars().all(plain)
}

/// Whether a notice that `peer` sends may speak for a session on `host`. Over a host's link
/// (`Peer::Inside`) it may. On Core's own socket, a session of another host is not ours to tell:
/// its run speaks over that host's link.
fn notice_may_come_here(peer: Peer, host: &str) -> bool {
    let of_another_host = !host.is_empty() && host != LOCAL_HOST;
    peer == Peer::Inside || !of_another_host
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_on_core_socket_is_not_taken_for_a_session_of_another_host() {
        assert!(notice_may_come_here(Peer::Process(7), "local"));
        assert!(notice_may_come_here(Peer::Process(7), ""));
        assert!(notice_may_come_here(Peer::Process(7), LOCAL_HOST));
    }

    #[test]
    fn a_notice_on_core_socket_for_a_session_of_another_host_is_ignored() {
        assert!(!notice_may_come_here(Peer::Process(7), "box"));
        assert!(!notice_may_come_here(Peer::Unknown, "box"));
    }

    #[test]
    fn a_notice_over_a_host_link_is_kept() {
        assert!(notice_may_come_here(Peer::Inside, "box"));
    }
}
