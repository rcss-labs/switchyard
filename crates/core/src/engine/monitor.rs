//! Watches for agents that say nothing, and the state changes that all of Core shares.

use super::*;
use switchyard_proto::{HostStatus, NoticeKind, SessionState, WaitingReason};

pub(super) async fn monitor_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.monitor_interval);
    let mut connected: Vec<String> = Vec::new();
    loop {
        ticker.tick().await;
        let hosts = engine.links().map(|l| l.hosts()).unwrap_or_default();
        let up = hosts
            .into_iter()
            .filter(|h| h.status == HostStatus::Connected);
        let up: Vec<String> = up.map(|h| h.name).collect();
        for host in up.iter().filter(|h| !connected.contains(h)) {
            let (engine, host) = (engine.clone(), host.clone());
            tokio::spawn(async move { engine.release_left_git_on(&host).await });
        }
        connected = up;
        let Ok(sessions) = engine.store.list_sessions() else {
            continue;
        };
        for s in sessions {
            if matches!(
                s.state,
                SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
            ) {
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

    /// `seen` is the session the screen was read for; one that has moved on is left alone.
    pub(super) fn set_waiting(
        &self,
        seen: &Session,
        reason: WaitingReason,
        notice: Option<(NoticeKind, &str)>,
    ) {
        let mut moved = false;
        let updated = self.update_session(&seen.id, |s| {
            if (s.state, s.waiting_reason) != (seen.state, seen.waiting_reason)
                || (s.state == SessionState::WaitingOnMe && s.waiting_reason == Some(reason))
            {
                return false;
            }
            moved = true;
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(reason);
            true
        });
        if let (true, Ok(s), Some((kind, text))) = (moved, updated, notice) {
            self.notice(kind, &s, text, "");
        }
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
