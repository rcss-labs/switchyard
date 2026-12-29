//! The clean cutoff before a switch: the working engine is told to finish and start nothing new,
//! Core waits for the end of its turn, and only then everything moves. Nothing is stopped while
//! it waits, so the session is not held either.

use super::handover::Why;
use super::runs::{is_live, PromptLine};
use super::switch::{busy, name_of};
use super::*;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use switchyard_proto::{
    AgentKind, HookEvent, NoticeKind, Session, Step, SwitchPhase, Switching, TerminalTyped,
    WaitingReason, NOT_TYPED_OWNER_INPUT, TYPE_CHECK_EMPTY, TYPE_WIND_DOWN,
};

pub(super) const WIND_DOWN: &str =
    "Finish the task you are on and start no new one. Wait for commands you left running in the \
     background, or say that they still run. Then stop, and say what is done, what is left and \
     what to know for going on. {E} takes over from you.";
/// A switch held this long by a prompt line that cannot be checked is said to the owner.
const TOLD_AFTER: TimeDelta = TimeDelta::minutes(2);
const ASK_AGAIN: TimeDelta = TimeDelta::seconds(30);
/// The app answers a `terminal_type` within this, or it did not type.
const ANSWER_WITHIN: TimeDelta = TimeDelta::seconds(30);
/// Text may be typed while an engine check that takes longer than this runs.
const SLOW_CHECK: TimeDelta = TimeDelta::seconds(2);
/// A turn has ended only when no other began this long after it: a queued message starts one at
/// once.
const SETTLE: TimeDelta = TimeDelta::seconds(5);
/// After the end of a turn, the end of a subagent that was not heard is not waited for longer.
const SUBAGENTS_SURE: TimeDelta = TimeDelta::minutes(10);

/// What a waiting switch keeps in the run record. No `Debug`: it holds the owner's words.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Waiting {
    pub remark: Option<String>,
    pub accept_gaps: bool,
    /// The engine worked when the switch was asked for, or has since: its turn is waited for.
    pub was_working: bool,
    /// The engine was asked to wind down: once for each waiting switch.
    pub told: bool,
    /// Since when, with the turn over, the prompt line could not be checked.
    unchecked_since: Option<DateTime<Utc>>,
    /// The owner was told so: once for each waiting switch.
    said_held: bool,
    /// The app last answered that text is at the prompt, or nothing.
    unsent: bool,
    /// The owner was told why the engine cannot start yet: once for each waiting switch.
    said_unstartable: bool,
    tell_after: Option<DateTime<Utc>>,
    check_after: Option<DateTime<Utc>>,
}

/// The last end of a turn that was heard.
#[derive(Debug, Clone, Copy)]
pub(super) struct TurnEnd {
    at: DateTime<Utc>,
    /// Not interrupted and not failed.
    by_itself: bool,
}

/// What an app answered to a `terminal_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Typed {
    Yes,
    OwnerInput,
    /// It did not type, and said so, or could not be told.
    Refused,
    /// It may have typed.
    NoAnswer,
}

impl Typed {
    pub(super) fn of(answer: &TerminalTyped) -> Self {
        match (answer.typed, answer.reason.as_deref()) {
            (true, _) => Typed::Yes,
            (false, Some(NOT_TYPED_OWNER_INPUT)) => Typed::OwnerInput,
            (false, _) => Typed::Refused,
        }
    }
}

/// Whether an agent took the words that Core had typed to wind it down.
pub(super) fn is_wind_down(prompt: &str) -> bool {
    let fixed = WIND_DOWN.split("{E}").next().unwrap_or(WIND_DOWN);
    prompt.starts_with(fixed)
}

/// A waiting switch that is being looked at, until this is dropped.
struct Looking {
    engine: Arc<Engine>,
    id: String,
}

impl Looking {
    fn take(engine: Arc<Engine>, id: &str) -> Option<Self> {
        let id = id.to_string();
        let new = engine.switches.looking.lock().unwrap().insert(id.clone());
        new.then(|| Looking { engine, id })
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        let looking = self.engine.switches.looking.lock();
        looking
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}

pub(super) fn is_finishing(session: &Session) -> bool {
    let switching = session.switching.as_ref();
    switching.is_some_and(|w| w.phase == SwitchPhase::Finishing)
}

impl Engine {
    /// Waits for the end of the turn and then switches to `to`. A switch that waits already only
    /// changes its target.
    pub(super) fn finish_then_switch(
        &self,
        id: &str,
        to: AgentKind,
        by_itself: bool,
    ) -> Result<(), RpcError> {
        self.wait_to_switch(id, to, by_itself, None, false)
    }

    /// The same with what the owner sent: stored before the phase is shown.
    pub(super) fn wait_to_switch(
        &self,
        id: &str,
        to: AgentKind,
        by_itself: bool,
        remark: Option<String>,
        accept_gaps: bool,
    ) -> Result<(), RpcError> {
        let under_way = |s: &Session| {
            let phase = s.switching.as_ref().map(|w| w.phase);
            phase.is_some_and(|p| !matches!(p, SwitchPhase::Finishing | SwitchPhase::Asks))
        };
        let session = self.session(id)?;
        if under_way(&session) {
            return Err(busy());
        }
        let kept = self.carried(id).waiting;
        let had = kept.is_some();
        let mut waiting = kept
            .filter(|_| is_finishing(&session))
            .unwrap_or_else(|| Waiting {
                was_working: self.in_mid_turn(&session) || self.subagents_running(&session),
                ..Waiting::default()
            });
        waiting.remark = remark.or(waiting.remark);
        waiting.accept_gaps |= accept_gaps;
        self.keep_waiting(id, Some(waiting));
        let mut refused = false;
        self.update_session(id, |s| {
            refused = under_way(s);
            if refused {
                return false;
            }
            s.switching = Some(Switching {
                to,
                phase: SwitchPhase::Finishing,
                gaps: Vec::new(),
                by_itself,
            });
            true
        })?;
        if refused {
            if !had {
                self.keep_waiting(id, None);
            }
            return Err(busy());
        }
        Ok(())
    }

    /// When the prompt of an agent whose switch waits is looked at again.
    #[doc(hidden)]
    pub fn looks_again_at_for_test(&self, id: &str) -> Option<DateTime<Utc>> {
        let waiting = self.waiting(id);
        waiting.check_after.max(waiting.tell_after)
    }

    #[doc(hidden)]
    pub fn finish_then_switch_for_test(&self, id: &str, to: AgentKind) -> Result<(), String> {
        self.finish_then_switch(id, to, true).map_err(|e| e.message)
    }

    /// Looks at every switch that waits. One that is being looked at already is left to that.
    pub(super) fn watch_waiting_switches(&self) {
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for session in sessions {
            // A computer that is away can be asked nothing: it is waited for.
            if !is_finishing(&session)
                || !is_live(session.state)
                || (!self.host_connected(&session.host) && !self.host_forgotten(&session.host))
            {
                continue;
            }
            let Some(looking) = Looking::take(self.arc(), &session.id) else {
                continue;
            };
            tokio::spawn(async move {
                looking.engine.look_at_waiting(&looking.id).await;
            });
        }
    }

    /// The session of a switch that still waits, with its limit stop, and where it goes.
    fn waiting_switch(&self, id: &str) -> Option<(Session, AgentKind, bool)> {
        let session = self.session(id).ok()?;
        let waits = is_finishing(&session) && is_live(session.state);
        let switching = session.switching.as_ref().filter(|_| waits)?;
        let (to, by_itself) = (switching.to, switching.by_itself);
        Some((self.shown(session), to, by_itself))
    }

    /// Text of an app's terminal that cannot be ruled out holds the switch: said after a while.
    fn held_by_the_prompt(&self, session: &Session, to: AgentKind, line: PromptLine) {
        let now = self.now();
        let (mut say, mut unsent) = (false, false);
        self.change_waiting(&session.id, |w| {
            let since = *w.unchecked_since.get_or_insert(now);
            say = !w.said_held && now - since >= TOLD_AFTER;
            w.said_held |= say;
            unsent = w.unsent && line == PromptLine::App;
        });
        if say {
            let why = match unsent {
                true => "there may be unsent text at its prompt.",
                false => "its prompt line cannot be checked. Switch now moves it.",
            };
            self.say_waits(session, to, why);
        }
    }

    /// The engine cannot start for a reason that may pass.
    pub(super) fn try_again_later(&self, session: &Session, to: AgentKind, why: &str) {
        let again = self.now() + ASK_AGAIN;
        let mut say = false;
        self.change_waiting(&session.id, |w| {
            w.check_after = Some(again);
            say = !w.said_unstartable;
            w.said_unstartable = true;
        });
        if say {
            self.say_waits(session, to, why);
        }
    }

    fn say_waits(&self, session: &Session, to: AgentKind, why: &str) {
        let body = format!("{} waits to switch to {}: {why}", session.name, name_of(to));
        self.notice(NoticeKind::WaitingOnYou, session, "waits to switch", &body);
    }

    /// Whether the engine has done all it had begun. Its own limit ends that at once, but not a
    /// dialog in its terminal: that waits for the owner's answer.
    pub(super) fn has_finished(&self, session: &Session) -> bool {
        let dialog = session.state == SessionState::WaitingOnMe
            && session.waiting_reason == Some(WaitingReason::Terminal);
        !dialog
            && !self.questions.is_open(&session.id)
            && (session.limit_stop.is_some()
                || (!self.in_mid_turn(session)
                    && self.has_settled(&session.id)
                    && !self.subagents_running(session)))
    }

    /// An end that this Core did not hear is long past.
    fn has_settled(&self, id: &str) -> bool {
        let ended = self.switches.turn_ended.lock().unwrap().get(id).copied();
        ended.is_none_or(|end| self.now() - end.at >= SETTLE)
    }

    async fn look_at_waiting(&self, id: &str) {
        let Some((session, to, by_itself)) = self.waiting_switch(id) else {
            return;
        };
        if by_itself && !self.still_goes_back(id, to) {
            self.drop_way_back(id, to);
            return;
        }
        if !self.has_finished(&session) {
            let turn = self.in_mid_turn(&session);
            let waiting = self.waiting(id);
            if waiting.unchecked_since.is_some() || (turn && !waiting.was_working) {
                self.change_waiting(id, |w| {
                    w.unchecked_since = None;
                    w.was_working |= turn;
                });
            }
            if turn {
                self.tell_to_wind_down(&session, to).await;
            }
            return;
        }
        let not_yet = self.waiting(id).check_after;
        let line = self.prompt_line(id);
        // Counted from the first look, whatever the app is asked and answers after it.
        if line != PromptLine::NoApps {
            self.held_by_the_prompt(&session, to, line);
        }
        if not_yet.is_some_and(|at| self.now() < at) || line == PromptLine::Unknown {
            return;
        }
        // Those that move by themselves move one after the other. A look that ends without a
        // switch gives its turn back.
        let turn = match by_itself {
            true => match self.limits.at_limit.take_turn(self.now()) {
                None => return,
                turn => turn,
            },
            false => None,
        };
        // Everything slow comes before the session is taken, and a message that arrives
        // meanwhile ends this look.
        let submitted = self.last_submitted(id);
        // The switch stops the program, and what is typed at its prompt would be lost with it.
        // Asked first: while text holds the switch no engine is checked.
        if line == PromptLine::App && !self.prompt_is_empty(id).await {
            return;
        }
        let started = self.now();
        if !self.can_start_there(&session, to).await {
            return;
        }
        let slow = self.now() - started > SLOW_CHECK;
        if line == PromptLine::App && slow && !self.prompt_is_empty(id).await {
            return;
        }
        // The setting or the limits may have changed while the app and the engine were asked.
        if by_itself && !self.still_goes_back(id, to) {
            self.drop_way_back(id, to);
            return;
        }
        self.switch_after_waiting(id, to, submitted).await;
        // Back to waiting, it has not moved.
        if let Some(turn) = turn.filter(|_| self.waiting_switch(id).is_none()) {
            turn.used();
        }
    }

    async fn prompt_is_empty(&self, id: &str) -> bool {
        let typed = self.ask_app(id, TYPE_CHECK_EMPTY, Vec::new()).await;
        let again = self.now() + ASK_AGAIN;
        self.change_waiting(id, |w| match typed {
            Typed::Yes => w.unchecked_since = None,
            _ => {
                w.check_after = Some(again);
                w.unsent = typed != Typed::Refused;
            }
        });
        typed == Typed::Yes
    }

    async fn tell_to_wind_down(&self, session: &Session, to: AgentKind) {
        let id = session.id.as_str();
        let waiting = self.waiting(id);
        let not_yet = waiting.tell_after.is_some_and(|at| self.now() < at);
        // A dialog would take the words as its answer.
        let asks = session.state != SessionState::Running
            || session.waiting_reason == Some(WaitingReason::Terminal)
            || self.questions.dialog_is_open(id);
        if waiting.told || not_yet || asks || self.terminal_of(id).is_none() {
            return;
        }
        // Kept before the app is asked: a restart meanwhile must not say it twice.
        self.change_waiting(id, |w| w.told = true);
        let text = WIND_DOWN.replace("{E}", name_of(to));
        let steps = vec![Step::Paste(text), Step::Key("enter".into())];
        let typed = self.ask_app(id, TYPE_WIND_DOWN, steps).await;
        if matches!(typed, Typed::OwnerInput | Typed::Refused) {
            let again = self.now() + ASK_AGAIN;
            self.change_waiting(id, |w| {
                w.told = false;
                w.tell_after = Some(again);
            });
        }
    }

    /// Has the app that has the terminal type `steps`, and waits for its answer.
    pub(super) async fn ask_app(&self, id: &str, reason: &str, steps: Vec<Step>) -> Typed {
        let Some((conn, client_id)) = self.terminal_of(id) else {
            return Typed::Refused;
        };
        let type_id = uuid::Uuid::new_v4().to_string();
        let (answer, mut answered) = tokio::sync::oneshot::channel();
        let typing = &self.switches.typing;
        typing.lock().unwrap().insert(type_id.clone(), answer);
        let asked_at = self.now();
        let event = Event::TerminalType {
            type_id: type_id.clone(),
            submitted_at: self.last_submitted(id),
            session_id: id.to_string(),
            client_id,
            steps,
            reason: reason.into(),
        };
        let mut stop = self.stop.subscribe();
        let sent = self.bus.publish_to(conn, &event);
        if sent {
            while self.now() - asked_at <= ANSWER_WITHIN && !*stop.borrow() {
                let pause = std::time::Duration::from_millis(100);
                tokio::select! {
                    typed = &mut answered => return typed.unwrap_or(Typed::NoAnswer),
                    _ = tokio::time::sleep(pause) => {}
                    _ = stop.changed() => break,
                }
            }
        }
        self.switches.typing.lock().unwrap().remove(&type_id);
        // One that was taken just before the time ran out counts.
        if let Ok(typed) = answered.try_recv() {
            return typed;
        }
        match sent {
            true => Typed::NoAnswer,
            false => Typed::Refused,
        }
    }

    /// The turn is over: the session is taken now, and everything is checked again.
    async fn switch_after_waiting(
        &self,
        id: &str,
        checked: AgentKind,
        submitted: Option<DateTime<Utc>>,
    ) {
        // Another engine chosen meanwhile is checked by the next look.
        let waits = self.waiting_switch(id).filter(|(_, to, _)| *to == checked);
        let Some((session, to, by_itself)) = waits else {
            return;
        };
        let waiting = self.waiting(id);
        let why = if session.limit_stop.is_some() {
            Why::Limit
        } else if waiting.was_working && self.turn_ended_by_itself(id) {
            Why::WoundDown
        } else if by_itself {
            Why::ByItself
        } else {
            Why::Owner {
                in_turn: false,
                question: None,
            }
        };
        self.switch_waited(id, to, why, waiting, by_itself, submitted)
            .await;
    }

    // ---- what the run record keeps ----

    pub(super) fn waiting(&self, id: &str) -> Waiting {
        self.carried(id).waiting.unwrap_or_default()
    }

    /// The switch does not wait any more.
    pub(super) fn drop_finishing(&self, id: &str) {
        self.drop_finishing_to(id, None);
    }

    /// The same only while it waits for `to`; says whether it did.
    pub(super) fn drop_finishing_to(&self, id: &str, to: Option<AgentKind>) -> bool {
        let mut dropped = false;
        let _ = self.update_session(id, |s| {
            let target = s.switching.as_ref().map(|w| w.to);
            dropped = is_finishing(s) && to.is_none_or(|to| target == Some(to));
            if dropped {
                s.switching = None;
            }
            dropped
        });
        if dropped {
            self.keep_waiting(id, None);
        }
        dropped
    }

    // ---- the end of a turn ----

    pub(super) fn turn_ended_by_itself(&self, id: &str) -> bool {
        let ended = self.switches.turn_ended.lock().unwrap();
        ended.get(id).is_some_and(|end| end.by_itself)
    }

    /// What a switch that waits has to know of an agent's own turns and of Claude's subagents.
    pub(super) fn note_turn_for_switch(&self, session: &Session, event: &HookEvent) {
        let id = session.id.as_str();
        match event.event.as_str() {
            "SubagentStart" | "SubagentStop" if session.agent == AgentKind::Claude => {
                let one = event.payload["agent_id"].as_str().unwrap_or_default();
                let mut all = self.switches.subagents.lock().unwrap();
                let running = all.entry(id.to_string()).or_default();
                match event.event.as_str() {
                    "SubagentStart" => running.insert(one.to_string()),
                    _ => running.remove(one),
                };
            }
            "Stop" | "StopFailure" | "Interrupt" => {
                let now = self.now();
                let mut ended = self.switches.turn_ended.lock().unwrap();
                let by_itself = event.event == "Stop";
                ended.insert(id.to_string(), TurnEnd { at: now, by_itself });
            }
            "UserPromptSubmit" => {
                self.switches.turn_ended.lock().unwrap().remove(id);
                // Also a turn too short for the watcher to see.
                if !self.waiting(id).was_working {
                    self.change_waiting(id, |w| w.was_working = true);
                }
            }
            "SessionEnd" => self.forget_subagents(id),
            _ => {}
        }
    }

    pub(super) fn forget_subagents(&self, id: &str) {
        self.switches.subagents.lock().unwrap().remove(id);
        self.switches.turn_ended.lock().unwrap().remove(id);
    }

    /// Asked only when the agent's own turn is over.
    pub(super) fn subagents_running(&self, session: &Session) -> bool {
        let subagents = self.switches.subagents.lock().unwrap();
        if subagents
            .get(&session.id)
            .is_none_or(|running| running.is_empty())
        {
            return false;
        }
        let now = self.now();
        let mut ended = self.switches.turn_ended.lock().unwrap();
        let end = ended.entry(session.id.clone()).or_insert(TurnEnd {
            at: now,
            by_itself: false,
        });
        now - end.at < SUBAGENTS_SURE
    }
}
