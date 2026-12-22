//! Watches agents: pane state, exits, and state transitions that no hook reports.

use super::*;
use switchyard_proto::{NoticeKind, SessionState, WaitingReason};
use switchyard_workspace::state::infer_state;

pub(super) async fn monitor_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.monitor_interval);
    loop {
        ticker.tick().await;
        let Ok(sessions) = engine.store.list_sessions() else {
            continue;
        };
        for s in sessions {
            if matches!(
                s.state,
                SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
            ) {
                if super::hooks::runs_directly(&s) {
                    engine.watch_direct(&s);
                } else {
                    engine.refresh_session(&s.id).await;
                }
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
                    .any(|h| h.name == host && h.status == switchyard_proto::HostStatus::Connected)
            })
    }

    /// Looks at one agent's pane and updates its state. Remote sessions are left alone while
    /// their host is disconnected: the agent is still running, only Core cannot see it.
    pub(crate) async fn refresh_session(&self, id: &str) {
        if self.direct() {
            return; // what a run does is reported, never looked up (runs.rs)
        }
        let Ok(s) = self.session(id) else { return };
        // A directly run agent has no screen to read: its hooks say what it does.
        if super::hooks::runs_directly(&s) {
            return;
        }
        if !matches!(
            s.state,
            SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
        ) {
            return;
        }
        if !self.host_connected(&s.host) {
            return;
        }
        let Ok(ws) = self.workspace(&s.host) else {
            return;
        };
        let Ok(status) = ws.tmux_status(&s.tmux_target).await else {
            return;
        };
        let Some(pane) = status else {
            // tmux itself went away (crash, reboot): bring the agent back where it was.
            self.resume_or_fail(id).await;
            return;
        };
        if pane.dead {
            match pane.exit_code {
                Some(0) => self.finish_quietly(id),
                None => self.fail_session(id, "the agent was killed (no exit status)"),
                Some(code) => self.fail_session(id, &format!("the agent exited with code {code}")),
            }
            return;
        }
        self.save_scrollback(&s, &ws).await;
        let Ok(screen) = ws.tmux_capture(&s.tmux_target, 0).await else {
            return;
        };
        let last = self.last_events.lock().unwrap().get(id).cloned();
        let Some((state, reason)) = infer_state(&screen, last.as_deref(), false) else {
            return;
        };
        // Reading the screen took a while. If the owner or a hook moved the session meanwhile, the
        // screen is older than the state: leave it to the next round.
        match self.session(id) {
            Ok(now) if (now.state, now.waiting_reason) == (s.state, s.waiting_reason) => {}
            _ => return,
        }
        self.apply_inferred(&s, state, reason).await;
    }

    async fn apply_inferred(
        &self,
        s: &Session,
        state: SessionState,
        reason: Option<WaitingReason>,
    ) {
        use SessionState::*;
        match (s.state, s.waiting_reason, state, reason) {
            // A stopped planner has a plan to show.
            (Planning, _, WaitingOnMe, Some(WaitingReason::Question)) => {
                self.plan_ready(&s.id, None).await
            }
            (Planning, ..) => {}
            // These wait for the user, not for the agent's screen.
            (
                WaitingOnMe,
                Some(WaitingReason::PlanReady | WaitingReason::CredentialsUnavailable),
                ..,
            ) => {}
            (_, _, WaitingOnMe, Some(WaitingReason::Approval)) => {
                self.set_waiting(s, WaitingReason::Approval, None);
            }
            (_, _, WaitingOnMe, Some(WaitingReason::Question)) if s.state == Running => {
                self.set_waiting(
                    s,
                    WaitingReason::Question,
                    Some((NoticeKind::AgentFinished, "waiting for you")),
                );
            }
            (WaitingOnMe, ..) if state == Running && self.pending_for(&s.id).is_empty() => {
                let resumed = self.active_state(s);
                let _ = self.update_session(&s.id, |x| {
                    x.state = resumed;
                    x.waiting_reason = None;
                    true
                });
            }
            _ => {}
        }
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
