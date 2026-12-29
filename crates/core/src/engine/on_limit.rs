//! Switching at a limit: the order of the engines an agent goes on with, and which one that is.

use super::handover::Why;
use super::limits::{clock, KeptStop, BETWEEN_AGENTS};
use super::runs::is_live;
use super::switch::{name_of, SwitchFailure};
use super::wind_down::Typed;
use super::*;
use chrono::{DateTime, TimeDelta, Utc};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use switchyard_proto::{
    AgentKind, EngineChoice, InterruptionCause, NoticeKind, OnLimit, Session, TYPE_CHECK_EMPTY,
};

/// An engine that has said nothing this long after it was started by itself asks something in its
/// terminal: trust in the folder, a login.
const BEGINS_WITHIN: TimeDelta = TimeDelta::seconds(60);
/// What cannot start is not asked for again at every tick.
const LOOK_AGAIN: TimeDelta = TimeDelta::seconds(30);

/// The refusal of a process of an agent that tries to set the engine of an agent.
pub(super) const OWNER_CHOOSES_ENGINE: &str =
    "Only the owner chooses which engine an agent goes on with.";

/// What a switch knows of one engine: whether it can start here, whether it is signed out, and
/// when its limit is over (none while it has room).
pub(super) struct Candidate {
    pub agent: AgentKind,
    pub can_start: bool,
    pub signed_out: bool,
    pub spent_until: Option<DateTime<Utc>>,
}

/// The order with each engine once, the first entry of an engine kept, and each engine it does
/// not name added at the end, unticked.
pub(super) fn tidied(on_limit: OnLimit) -> OnLimit {
    let mut order: Vec<EngineChoice> = Vec::new();
    for choice in on_limit.order {
        if !order.iter().any(|kept| kept.agent == choice.agent) {
            order.push(choice);
        }
    }
    for &agent in AgentKind::ALL {
        if !order.iter().any(|kept| kept.agent == agent) {
            order.push(EngineChoice { agent, used: false });
        }
    }
    OnLimit {
        on: on_limit.on,
        order,
    }
}

/// The engines that are ticked, in the order.
fn ticked(order: &OnLimit) -> impl Iterator<Item = AgentKind> + '_ {
    order
        .order
        .iter()
        .filter(|choice| choice.used)
        .map(|choice| choice.agent)
}

/// Can the engine start now: it is not signed out, and its limit is over or was never seen.
fn is_free(agent: AgentKind, all: &[Candidate], now: DateTime<Utc>) -> bool {
    all.iter().any(|candidate| {
        candidate.agent == agent
            && candidate.can_start
            && !candidate.signed_out
            && candidate.spent_until.is_none_or(|until| until <= now)
    })
}

/// The engine that goes on at a limit of `working`: the first other ticked one in the order
/// that is free. None when switching at a limit is off.
pub(super) fn next(
    order: &OnLimit,
    working: AgentKind,
    all: &[Candidate],
    now: DateTime<Utc>,
) -> Option<AgentKind> {
    if !order.on {
        return None;
    }
    ticked(order)
        .filter(|&agent| agent != working)
        .find(|&agent| is_free(agent, all, now))
}

/// The first ticked engine higher in the order than `working` that is free: the one an agent
/// goes back to. None when switching at a limit is off.
pub(super) fn preferred(
    order: &OnLimit,
    working: AgentKind,
    all: &[Candidate],
    now: DateTime<Utc>,
) -> Option<AgentKind> {
    if !order.on {
        return None;
    }
    let position = order
        .order
        .iter()
        .position(|choice| choice.agent == working)?;
    order.order[..position]
        .iter()
        .filter(|choice| choice.used)
        .map(|choice| choice.agent)
        .find(|&agent| is_free(agent, all, now))
}

/// The ticked engine whose limit is over earliest, with that time. It can start and is not
/// signed out; an engine without a known time is not named.
pub(super) fn first_free(order: &OnLimit, all: &[Candidate]) -> Option<(AgentKind, DateTime<Utc>)> {
    ticked(order)
        .filter_map(|agent| {
            let candidate = all.iter().find(|candidate| candidate.agent == agent)?;
            if !candidate.can_start || candidate.signed_out {
                return None;
            }
            candidate.spent_until.map(|until| (agent, until))
        })
        .min_by_key(|&(_, until)| until)
}

/// An agent's own order when it has one, else the order of Settings.
pub(super) fn order_for(own: Option<&OnLimit>, settings: &OnLimit) -> OnLimit {
    own.unwrap_or(settings).clone()
}

/// What has been done about the newest limit stop of an agent.
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Nothing yet: it moves once switching at a limit is on for it.
    Fresh,
    /// No engine was left: the first one whose limit is over takes it.
    Waits,
    /// The first one is the working engine: it is told to go on.
    Continue,
    /// Moved, or left to the owner.
    Handled,
}

/// An engine that was started by itself and has not been heard yet.
#[derive(Clone)]
struct Trying {
    to: AgentKind,
    /// The record and the limit stop as they were, to go back to.
    before: Session,
    stop: Option<KeptStop>,
    since: DateTime<Utc>,
    /// Nothing was sent to it, so it may well say nothing.
    quiet: bool,
}

/// What Core does by itself at a limit. Only in memory: a stop from before a restart of Core is
/// left to the owner, and a restart in the middle leaves the agent in the engine it has.
pub(super) struct AtLimit {
    born: DateTime<Utc>,
    running: AtomicBool,
    kept: Mutex<Kept>,
}

#[derive(Default)]
struct Kept {
    /// By session: the time of its stop, and what was done about it.
    stops: HashMap<String, (DateTime<Utc>, Phase)>,
    trying: HashMap<String, Trying>,
    /// The engines that did not start for an agent since its last limit stop, with why.
    failed: HashMap<String, Vec<(AgentKind, String)>>,
    look_after: HashMap<String, DateTime<Utc>>,
    moved_at: Option<DateTime<Utc>>,
}

impl Default for AtLimit {
    fn default() -> Self {
        Self {
            born: Utc::now(),
            running: AtomicBool::new(false),
            kept: Mutex::default(),
        }
    }
}

impl AtLimit {
    /// A limit stopped the agent. One that a log dates before this Core started is old.
    pub(super) fn stopped(&self, id: &str, at: DateTime<Utc>) {
        let mut kept = self.kept.lock().unwrap();
        kept.failed.remove(id);
        kept.look_after.remove(id);
        match at >= self.born {
            true => kept.stops.insert(id.to_string(), (at, Phase::Fresh)),
            false => kept.stops.remove(id),
        };
    }

    /// The engine of the agent has begun.
    pub(super) fn heard(&self, id: &str) {
        self.kept.lock().unwrap().trying.remove(id);
    }

    pub(super) fn forget(&self, id: &str) {
        let mut kept = self.kept.lock().unwrap();
        kept.stops.remove(id);
        kept.trying.remove(id);
        kept.failed.remove(id);
        kept.look_after.remove(id);
    }

    fn phase(&self, id: &str) -> Option<(DateTime<Utc>, Phase)> {
        self.kept.lock().unwrap().stops.get(id).copied()
    }

    fn set_phase(&self, id: &str, phase: Phase) {
        if let Some(stop) = self.kept.lock().unwrap().stops.get_mut(id) {
            stop.1 = phase;
        }
    }

    fn failed(&self, id: &str) -> Vec<(AgentKind, String)> {
        let kept = self.kept.lock().unwrap();
        kept.failed.get(id).cloned().unwrap_or_default()
    }

    fn may_look(&self, id: &str, now: DateTime<Utc>) -> bool {
        let kept = self.kept.lock().unwrap();
        kept.look_after.get(id).is_none_or(|at| *at <= now)
    }

    fn look_later(&self, id: &str, now: DateTime<Utc>) {
        let mut kept = self.kept.lock().unwrap();
        kept.look_after.insert(id.to_string(), now + LOOK_AGAIN);
    }

    fn may_move(&self, now: DateTime<Utc>) -> bool {
        let kept = self.kept.lock().unwrap();
        kept.moved_at.is_none_or(|at| now - at >= BETWEEN_AGENTS)
    }

    fn moves(&self, now: DateTime<Utc>) {
        self.kept.lock().unwrap().moved_at = Some(now);
    }
}

/// Whether Core types the line into an agent that a limit stopped.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Typing {
    /// As `continue_after_limit` says.
    AsBefore,
    /// Whatever that setting says: no other engine was left, and this one is new first.
    Continue,
    /// The agent is to move to another engine, or waits for one.
    Hold,
}

/// Clears the flag of the round however it ends.
struct Round(Arc<Engine>);

impl Drop for Round {
    fn drop(&mut self) {
        self.0
            .limits
            .at_limit
            .running
            .store(false, Ordering::SeqCst);
    }
}

impl Engine {
    /// The order that applies to this session.
    pub(super) fn on_limit_of(&self, session: &Session) -> OnLimit {
        order_for(session.on_limit.as_ref(), &self.settings().on_limit)
    }

    pub(super) fn typing_after_limit(&self, id: &str) -> Typing {
        let Some((_, phase)) = self.limits.at_limit.phase(id) else {
            return Typing::AsBefore;
        };
        let applies = self.session(id).is_ok_and(|session| {
            let order = self.on_limit_of(&session);
            order.on && ticked(&order).next().is_some()
        });
        match phase {
            _ if !applies => Typing::AsBefore,
            Phase::Continue => Typing::Continue,
            Phase::Fresh | Phase::Waits => Typing::Hold,
            Phase::Handled => Typing::AsBefore,
        }
    }

    /// Looks at what is to be done at a limit, or after one. One round at a time, beside the loop:
    /// an app may take a while to answer.
    pub(super) fn on_limit_step(&self) {
        if self.limits.at_limit.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let round = Round(self.arc());
        tokio::spawn(async move { round.0.on_limit_round().await });
    }

    /// At most one agent moves in a round.
    async fn on_limit_round(&self) {
        self.look_at_trying().await;
        for (id, at) in self.limit_stops_by_age() {
            if self.act_at_limit(&id, at).await {
                return;
            }
        }
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for session in sessions {
            if self.go_back(&session).await {
                return;
            }
        }
    }

    /// The ticked engines of `order` that may be free, as they are on the computer now.
    async fn free_candidates(
        &self,
        session: &Session,
        order: &OnLimit,
        skip: &[(AgentKind, String)],
    ) -> Vec<Candidate> {
        let agents: Vec<AgentKind> = ticked(order)
            .filter(|agent| !skip.iter().any(|(failed, _)| failed == agent))
            .filter(|&agent| self.spent(agent, &session.host).is_none())
            .collect();
        if agents.is_empty() {
            return Vec::new();
        }
        self.engine_candidates(&session.host, agents).await
    }

    fn say(&self, session: &Session, title: &str, body: &str) {
        self.notice(NoticeKind::LimitWaits, session, title, body);
    }

    fn stays(&self, session: &Session, why: &str) {
        self.limits.at_limit.set_phase(&session.id, Phase::Handled);
        let body = format!(
            "{} stays with {}: {why}.",
            session.name,
            name_of(session.agent)
        );
        self.say(session, "did not switch the engine", &body);
    }

    /// The session, when a limit stop of `at` still holds it and nothing else is under way.
    fn still_stopped(&self, id: &str, at: DateTime<Utc>) -> Option<Session> {
        let session = self.shown(self.session(id).ok()?);
        let same = self.limits.at_limit.phase(id).is_some_and(|s| s.0 == at);
        let quit = session.interruption.as_ref().is_some_and(|i| {
            matches!(
                i.cause,
                InterruptionCause::AppQuit | InterruptionCause::Update
            )
        });
        let holds = same
            && !quit
            && is_live(session.state)
            && session.switching.is_none()
            && session.limit_stop.is_some()
            && self.host_connected(&session.host)
            && self.heard_since_stop(id);
        holds.then_some(session)
    }

    /// Whether the agent moved, or was being moved.
    async fn act_at_limit(&self, id: &str, at: DateTime<Utc>) -> bool {
        let at_limit = &self.limits.at_limit;
        let now = self.now();
        let Some((_, phase)) = at_limit.phase(id).filter(|stop| stop.0 == at) else {
            return false;
        };
        if phase == Phase::Handled || !at_limit.may_look(id, now) {
            return false;
        }
        let Some(session) = self.still_stopped(id, at) else {
            return false;
        };
        let order = self.on_limit_of(&session);
        if !order.on || ticked(&order).next().is_none() {
            return false;
        }
        // Claude's limit event names no time, and its status line ends with it.
        let unknown = !matches!(self.spent(session.agent, &session.host), Some((_, true)));
        if phase == Phase::Fresh && unknown {
            self.learn_reset(&session).await;
        }
        let working = session.agent;
        let mut all = self.free_candidates(&session, &order, &[]).await;
        // The one that stopped counts again only once it waits and its limit is over.
        if phase == Phase::Fresh {
            all.retain(|candidate| candidate.agent != working);
        }
        let first = ticked(&order).find(|&agent| is_free(agent, &all, self.now()));
        let Some(to) = first else {
            at_limit.look_later(id, self.now());
            if phase == Phase::Fresh {
                at_limit.set_phase(id, Phase::Waits);
                self.say_none_left(&session, &order).await;
            }
            return false;
        };
        if to == working {
            at_limit.set_phase(id, Phase::Continue);
            self.reset_is_past(id);
            return false;
        }
        if !at_limit.may_move(self.now()) {
            return false;
        }
        if self.owner_wrote_at_limit(id) {
            self.stays(&session, "there may be unsent text at its prompt");
            return false;
        }
        if self.terminal_of(id).is_none() {
            self.stays(&session, "the app has no terminal for it");
            return false;
        }
        at_limit.moves(self.now());
        let submitted = self.last_submitted(id);
        let answer = self.ask_app(id, TYPE_CHECK_EMPTY, Vec::new()).await;
        // What happened while the app was asked.
        let Some(session) = self.still_stopped(id, at) else {
            return true;
        };
        match answer {
            Typed::Yes if self.last_submitted(id) == submitted => {}
            Typed::Yes => return true,
            Typed::OwnerInput => {
                self.stays(&session, "there may be unsent text at its prompt");
                return true;
            }
            Typed::Refused | Typed::NoAnswer => {
                self.stays(&session, "the app could not look at its prompt");
                return true;
            }
        }
        if !self.on_limit_of(&session).on {
            return true;
        }
        match self.switch_at_limit(id, to, Why::Limit).await {
            // The session was not free: a later round tries.
            None => {}
            Some(Err(SwitchFailure::Unavailable(why))) => {
                at_limit.set_phase(id, Phase::Handled);
                // Before anything was stopped there is nothing to watch.
                if !at_limit.kept.lock().unwrap().trying.contains_key(id) {
                    self.stays(&session, &why);
                }
            }
            Some(_) => at_limit.set_phase(id, Phase::Handled),
        }
        true
    }

    async fn say_none_left(&self, session: &Session, order: &OnLimit) {
        let agents: Vec<AgentKind> = ticked(order).collect();
        let mut all = self.engine_candidates(&session.host, agents).await;
        // A guess is not named as the time of a reset.
        for candidate in &mut all {
            let spent = self.spent(candidate.agent, &session.host);
            candidate.spent_until = spent.filter(|(_, known)| *known).map(|(until, _)| until);
        }
        let mut body = format!("{} waits: no engine is left.", session.name);
        if let Some((agent, until)) = first_free(order, &all) {
            let name = name_of(agent);
            body.push_str(&format!(" {name} is new first, at {}.", clock(until)));
        }
        self.say(session, "no engine is left", &body);
    }

    /// Goes back to an engine higher in the order whose limit is over. Only an agent that was
    /// moved by itself, and only where the app can be asked about its prompt.
    async fn go_back(&self, session: &Session) -> bool {
        let at_limit = &self.limits.at_limit;
        let id = session.id.as_str();
        let now = self.now();
        let by_itself = session
            .engines
            .iter()
            .any(|tab| tab.agent == session.agent && tab.by_itself);
        if !by_itself || !is_live(session.state) || !at_limit.may_move(now) {
            return false;
        }
        let order = self.on_limit_of(session);
        let shown = self.shown(session.clone());
        let free =
            shown.switching.is_none() && shown.limit_stop.is_none() && shown.interruption.is_none();
        if !order.on
            || !free
            || !at_limit.may_look(id, now)
            || !self.host_connected(&session.host)
            || self.terminal_of(id).is_none()
            || at_limit.kept.lock().unwrap().trying.contains_key(id)
        {
            return false;
        }
        let higher = ticked(&order).take_while(|&agent| agent != session.agent);
        let failed = at_limit.failed(id);
        let any = higher
            .filter(|agent| !failed.iter().any(|(other, _)| other == agent))
            .any(|agent| self.spent(agent, &session.host).is_none());
        if !any {
            return false;
        }
        let all = self.free_candidates(session, &order, &failed).await;
        let Some(to) = preferred(&order, session.agent, &all, self.now()) else {
            at_limit.look_later(id, self.now());
            return false;
        };
        if self.finish_then_switch(id, to, true).is_err() {
            return false;
        }
        at_limit.moves(self.now());
        true
    }

    /// Called by a switch by itself, before the record names the new engine.
    pub(super) fn begins_by_itself(&self, before: &Session, to: AgentKind, quiet: bool) {
        let trying = Trying {
            to,
            stop: self.kept_stop(&before.id),
            before: before.clone(),
            since: self.now(),
            quiet,
        };
        let mut kept = self.limits.at_limit.kept.lock().unwrap();
        kept.trying.insert(before.id.clone(), trying);
    }

    pub(super) fn say_moved(&self, session: &Session, from: AgentKind, to: AgentKind, limit: bool) {
        let name = &session.name;
        let (engine, old) = (name_of(to), name_of(from));
        let body = match limit {
            true => format!("{name} continues with {engine}: {old} reached its limit."),
            false => format!("{name} is back with {engine}: its limit is over."),
        };
        let title = format!("moved to {engine}");
        self.notice(NoticeKind::LimitContinued, session, &title, &body);
    }

    async fn look_at_trying(&self) {
        let all: Vec<(String, Trying)> = {
            let kept = self.limits.at_limit.kept.lock().unwrap();
            kept.trying
                .iter()
                .map(|(id, t)| (id.clone(), t.clone()))
                .collect()
        };
        for (id, trying) in all {
            let Ok(session) = self.session(&id) else {
                self.limits.at_limit.heard(&id);
                continue;
            };
            if session.switching.is_some() {
                continue;
            }
            let other = session.agent != trying.to;
            if !other && session.state == SessionState::Failed {
                if self.run_may_remain(&id) != Some(true) {
                    self.did_not_start(session, trying).await;
                }
            } else if other || !is_live(session.state) || session.interruption.is_some() {
                self.limits.at_limit.heard(&id);
            } else if self.now() - trying.since >= BEGINS_WITHIN {
                self.limits.at_limit.heard(&id);
                if !trying.quiet {
                    let body = format!(
                        "{}: {} asks something in its terminal before it begins.",
                        session.name,
                        name_of(trying.to)
                    );
                    self.say(&session, "a question in the terminal", &body);
                }
            }
        }
    }

    /// Goes back to the record before, and gives the next engine of the order its turn.
    async fn did_not_start(&self, session: Session, trying: Trying) {
        let id = session.id.as_str();
        // Whoever holds the session goes first; a later round comes here again.
        let Ok(held) = self.mark_busy(id) else {
            return;
        };
        let reason = session.failure_reason.clone().unwrap_or_default();
        let at_limit = &self.limits.at_limit;
        {
            let mut kept = at_limit.kept.lock().unwrap();
            kept.trying.remove(id);
            let failed = kept.failed.entry(id.to_string()).or_default();
            failed.push((trying.to, reason));
        }
        let before = trying.before;
        let _ = self.update_session(id, |s| {
            s.agent = before.agent;
            s.conversation_id = before.conversation_id.clone();
            s.earlier_conversations = before.earlier_conversations.clone();
            s.agent_started = before.agent_started;
            s.engines = before.engines.clone();
            true
        });
        // The message was for the engine that did not start.
        self.forget_prompt(id);
        let at_stop = trying.stop.is_some();
        if let Some(stop) = trying.stop {
            self.restore_stop(id, stop);
        }
        self.stopped_without_offer(id, false, None);
        drop(held);

        let Ok(session) = self.session(id) else {
            return;
        };
        let order = self.on_limit_of(&session);
        let failed = at_limit.failed(id);
        let all = self.free_candidates(&session, &order, &failed).await;
        let now = self.now();
        let to = match at_stop {
            true => next(&order, session.agent, &all, now),
            false => preferred(&order, session.agent, &all, now),
        };
        if let Some(to) = to {
            let why = match at_stop {
                true => Why::Limit,
                false => Why::Owner {
                    in_turn: false,
                    question: None,
                },
            };
            // Nothing runs, so there is no prompt line to ask about.
            if let Some(Err(SwitchFailure::Unavailable(why))) =
                self.switch_at_limit(id, to, why).await
            {
                self.stays(&session, &why);
            }
            return;
        }
        let reasons: Vec<String> = failed
            .iter()
            .map(|(agent, why)| format!("{}: {why}", name_of(*agent)))
            .collect();
        self.stays(
            &session,
            &format!("no other engine starts. {}", reasons.join(" ")),
        );
    }

    /// `sessions.on_limit`: the owner's order for this agent, or back to Settings without one.
    pub(super) fn sessions_on_limit(&self, call: switchyard_proto::SetOnLimit) -> ApiResult {
        self.not_an_agent(&call.id, OWNER_CHOOSES_ENGINE)?;
        let own = call.on_limit.map(tidied);
        let session = self.update_session(&call.id, |stored| {
            let changes = stored.on_limit != own;
            stored.on_limit = own;
            changes
        })?;
        to_value(&self.shown(session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 28, 12, 0, 0).unwrap()
    }

    fn choice(agent: AgentKind, used: bool) -> EngineChoice {
        EngineChoice { agent, used }
    }

    fn order(on: bool, choices: &[(AgentKind, bool)]) -> OnLimit {
        OnLimit {
            on,
            order: choices
                .iter()
                .map(|&(agent, used)| choice(agent, used))
                .collect(),
        }
    }

    fn free(agent: AgentKind) -> Candidate {
        Candidate {
            agent,
            can_start: true,
            signed_out: false,
            spent_until: None,
        }
    }

    fn spent(agent: AgentKind, until: DateTime<Utc>) -> Candidate {
        Candidate {
            spent_until: Some(until),
            ..free(agent)
        }
    }

    #[test]
    fn the_order_decides() {
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        let codex_first = order(
            true,
            &[
                (AgentKind::Codex, true),
                (AgentKind::Claude, true),
                (AgentKind::Opencode, true),
            ],
        );
        assert_eq!(
            next(&codex_first, AgentKind::Opencode, &all, now()),
            Some(AgentKind::Codex)
        );
        let claude_first = order(
            true,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        assert_eq!(
            next(&claude_first, AgentKind::Opencode, &all, now()),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn an_engine_at_its_limit_is_passed_over() {
        let working = AgentKind::Opencode;
        let line = order(
            true,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let claude_spent = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&line, working, &claude_spent, now()),
            Some(AgentKind::Codex)
        );
        let reset_passed = [
            spent(AgentKind::Claude, now()),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&line, working, &reset_passed, now()),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn unticked_missing_and_signed_out_are_passed_over() {
        let unticked = order(
            true,
            &[
                (AgentKind::Claude, false),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&unticked, AgentKind::Opencode, &all, now()),
            Some(AgentKind::Codex)
        );

        let missing = order(true, &[(AgentKind::Codex, true)]);
        let codex_cannot_start = [
            Candidate {
                can_start: false,
                ..free(AgentKind::Codex)
            },
            free(AgentKind::Claude),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&missing, AgentKind::Claude, &codex_cannot_start, now()),
            None
        );

        let signed_out = [
            free(AgentKind::Claude),
            Candidate {
                signed_out: true,
                ..free(AgentKind::Codex)
            },
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&unticked, AgentKind::Opencode, &signed_out, now()),
            None
        );
    }

    #[test]
    fn all_spent_is_none_and_the_first_free_is_named() {
        let line = order(
            true,
            &[
                (AgentKind::Claude, false),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let later = now() + chrono::Duration::hours(2);
        let all = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            spent(AgentKind::Codex, later),
            free(AgentKind::Opencode),
        ];
        let working = AgentKind::Opencode;
        let all_spent = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            spent(AgentKind::Codex, later),
            spent(AgentKind::Opencode, now() + chrono::Duration::hours(3)),
        ];
        assert_eq!(next(&line, working, &all_spent, now()), None);
        assert_eq!(first_free(&line, &all), Some((AgentKind::Codex, later)));
        assert_eq!(first_free(&order(true, &[]), &all), None);
    }

    #[test]
    fn off_is_none() {
        let off = order(
            false,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(next(&off, AgentKind::Opencode, &all, now()), None);
        assert_eq!(preferred(&off, AgentKind::Opencode, &all, now()), None);
    }

    #[test]
    fn preferred_is_only_a_higher_one() {
        let line = order(
            true,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            preferred(&line, AgentKind::Codex, &all, now()),
            Some(AgentKind::Claude)
        );
        assert_eq!(preferred(&line, AgentKind::Claude, &all, now()), None);

        let claude_spent = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            preferred(&line, AgentKind::Codex, &claude_spent, now()),
            None
        );
    }

    #[test]
    fn an_order_without_an_engine_gets_it_at_the_end_unticked() {
        let missing = tidied(order(true, &[(AgentKind::Codex, true)]));
        assert_eq!(
            missing.order,
            vec![
                choice(AgentKind::Codex, true),
                choice(AgentKind::Claude, false),
                choice(AgentKind::Opencode, false),
            ]
        );
        assert!(missing.on);

        let twice = tidied(order(
            false,
            &[
                (AgentKind::Codex, true),
                (AgentKind::Codex, false),
                (AgentKind::Claude, true),
            ],
        ));
        assert_eq!(
            twice.order,
            vec![
                choice(AgentKind::Codex, true),
                choice(AgentKind::Claude, true),
                choice(AgentKind::Opencode, false),
            ]
        );
    }

    #[test]
    fn an_agent_without_its_own_follows_settings() {
        let settings = order(
            true,
            &[(AgentKind::Codex, true), (AgentKind::Claude, false)],
        );
        let own = order(false, &[(AgentKind::Opencode, true)]);
        assert_eq!(order_for(None, &settings), settings);
        assert_eq!(order_for(Some(&own), &settings), own);
    }
}
