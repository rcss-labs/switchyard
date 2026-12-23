//! Watches for agents that say nothing, and the state changes that all of Core shares.

use super::*;
use switchyard_proto::{HostStatus, NoticeKind, SessionState, WaitingReason};

/// Of an agent's message in a notice; the whole one is in the session.
const LONGEST_QUESTION: usize = 500;

pub(super) async fn monitor_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.monitor_interval);
    loop {
        ticker.tick().await;
        let Ok(sessions) = engine.store.list_sessions() else {
            continue;
        };
        for s in sessions {
            if super::runs::is_live(s.state) {
                engine.watch_direct(&s);
            }
        }
    }
}

impl Engine {
    pub(crate) fn host_connected(&self, host: &str) -> bool {
        host == switchyard_proto::LOCAL_HOST
            || self.links().is_some_and(|l| {
                l.hosts()
                    .iter()
                    .any(|h| h.name == host && h.status == HostStatus::Connected)
            })
    }

    /// `seen` is the session the caller judged; one that has moved on is left alone. `question`:
    /// what the agent asks, when it is known.
    pub(super) fn set_waiting(
        &self,
        seen: &Session,
        reason: WaitingReason,
        question: Option<String>,
    ) {
        let _ = self.update_session_asking(&seen.id, question, |s| {
            if (s.state, s.waiting_reason) != (seen.state, seen.waiting_reason)
                || (s.state == SessionState::WaitingOnMe && s.waiting_reason == Some(reason))
            {
                return false;
            }
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(reason);
            true
        });
    }

    /// The notice that a session waits for the owner: about the question it shows, else with
    /// what the agent last said, when that is known.
    pub(super) fn publish_waiting(&self, session: &Session, message: Option<String>) {
        // An interruption that the owner's own "no" caused.
        if session.question.is_none()
            && message.as_deref() == Some(super::hooks::INTERRUPTED)
            && self.questions.take_declined(&session.id)
        {
            return;
        }
        let asked = session.question.as_ref().map(super::questions::said);
        let body = asked.or(message).unwrap_or_else(|| {
            match session.waiting_reason {
                Some(WaitingReason::Terminal) => "Asks something in its terminal",
                Some(WaitingReason::Interrupted) => "It was interrupted. Continue it to go on.",
                _ => "Finished, your turn",
            }
            .to_string()
        });
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::WaitingOnYou,
            title: session.name.clone(),
            body: shortened(&body),
            session_id: Some(session.id.clone()),
            connector: None,
            question_id: session.question.as_ref().map(|q| q.id.clone()),
        });
    }

    pub(crate) fn finish_quietly(&self, id: &str) {
        if let Ok(s) = self.update_session(id, |s| {
            s.state = SessionState::Done;
            s.waiting_reason = None;
            s.ended_at = Some(self.now());
            true
        }) {
            self.notice(
                NoticeKind::AgentFinished,
                &s,
                "finished",
                "The agent exited.",
            );
        }
    }
}

fn shortened(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= LONGEST_QUESTION {
        return text.to_string();
    }
    let start: String = text.chars().take(LONGEST_QUESTION).collect();
    format!("{}...", start.trim_end())
}
