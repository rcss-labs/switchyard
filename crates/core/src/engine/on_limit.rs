//! Switching at a limit: the order of the engines an agent goes on with, and which one that is.

use super::handover::Why;
use super::limits::{clock, KeptStop, BETWEEN_AGENTS};
use super::runs::{is_live, PromptLine};
use super::switch::{name_of, SwitchFailure};
use super::wind_down::Typed;
use super::*;
use chrono::{DateTime, TimeDelta, Utc};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use switchyard_proto::{
    AgentKind, EngineChoice, InterruptionCause, NoticeKind, OnLimit, Session, WaitingReason,
    TYPE_CHECK_EMPTY,
};

/// An engine that has said nothing this long after it was started by itself asks something in its
/// terminal: trust in the folder, a login.
const BEGINS_WITHIN: TimeDelta = TimeDelta::seconds(60);
/// What cannot start is not asked for again at every tick.
const LOOK_AGAIN: TimeDelta = TimeDelta::seconds(30);
/// A prompt line that cannot be checked holds a switch this long before it is said.
const TOLD_AFTER: TimeDelta = TimeDelta::minutes(2);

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
    /// What the engine is told of why it is here, for the next one too.
    why: Why,
    /// The one before worked when its switch was asked for.
    worked: bool,
    /// Nothing was sent to it.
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
    /// Since when the prompt line of a stopped agent could not be checked, and whether that
    /// was said.
    unchecked: HashMap<String, (DateTime<Utc>, bool)>,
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
        kept.unchecked.remove(id);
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
        kept.unchecked.remove(id);
    }

    fn phase(&self, id: &str) -> Option<(DateTime<Utc>, Phase)> {
        self.kept.lock().unwrap().stops.get(id).copied()
    }

    /// Only of the stop of `at`: a newer one has had nothing done about it.
    fn set_phase(&self, id: &str, at: DateTime<Utc>, phase: Phase) {
        let mut kept = self.kept.lock().unwrap();
        if let Some(stop) = kept.stops.get_mut(id).filter(|stop| stop.0 == at) {
            stop.1 = phase;
        }
    }

    /// The engine is not tried again for this agent until its next limit stop.
    pub(super) fn failed_to(&self, id: &str, to: AgentKind, why: &str) {
        let mut kept = self.kept.lock().unwrap();
        let failed = kept.failed.entry(id.to_string()).or_default();
        failed.push((to, why.to_string()));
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

    /// Takes the turn to move, when it is free.
    pub(super) fn take_turn(&self, now: DateTime<Utc>) -> Option<Turn<'_>> {
        let mut kept = self.kept.lock().unwrap();
        let before = kept.moved_at;
        let free = before.is_none_or(|at| now - at >= BETWEEN_AGENTS);
        free.then(|| {
            kept.moved_at = Some(now);
            Turn {
                at_limit: self,
                taken: now,
                before,
                used: false,
            }
        })
    }

    /// Whether it is time to say that the prompt line cannot be checked: once, after a while.
    fn unchecked_for_long(&self, id: &str, now: DateTime<Utc>) -> bool {
        let mut kept = self.kept.lock().unwrap();
        let (since, said) = kept.unchecked.entry(id.to_string()).or_insert((now, false));
        let say = !*said && now - *since >= TOLD_AFTER;
        *said |= say;
        say
    }

    fn checked_again(&self, id: &str) {
        self.kept.lock().unwrap().unchecked.remove(id);
    }
}

/// The turn to move. Given back when it is dropped without a move.
pub(super) struct Turn<'a> {
    at_limit: &'a AtLimit,
    taken: DateTime<Utc>,
    before: Option<DateTime<Utc>>,
    used: bool,
}

impl Turn<'_> {
    pub(super) fn used(mut self) {
        self.used = true;
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut kept = self.at_limit.kept.lock().unwrap();
        // Another may have taken it since, when the app was long to answer.
        if !self.used && kept.moved_at == Some(self.taken) {
            kept.moved_at = self.before;
        }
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

/// The programs that a round has looked at, so that each computer is asked once: whether an
/// engine can start, is signed out, and may start at a later look.
type Checked = HashMap<(String, AgentKind), (bool, bool, bool)>;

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
        let mut checked = Checked::new();
        self.look_at_trying().await;
        for (id, at) in self.limit_stops_by_age() {
            if self.act_at_limit(&id, at, &mut checked).await {
                return;
            }
        }
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for session in sessions {
            if self.go_back(&session, &mut checked).await {
                return;
            }
        }
    }

    /// These engines as they are on the computer, and whether one that cannot start may at a
    /// later look.
    async fn looked_at(
        &self,
        host: &str,
        agents: Vec<AgentKind>,
        checked: &mut Checked,
    ) -> (Vec<Candidate>, bool) {
        let new: Vec<AgentKind> = agents
            .iter()
            .copied()
            .filter(|&agent| !checked.contains_key(&(host.to_string(), agent)))
            .collect();
        if !new.is_empty() {
            for (c, unsure) in self.engine_candidates(host, new).await {
                let found = (c.can_start, c.signed_out, unsure);
                checked.insert((host.to_string(), c.agent), found);
            }
        }
        let mut unsure = false;
        let candidates = agents
            .into_iter()
            .filter_map(|agent| {
                let found = checked.get(&(host.to_string(), agent))?;
                unsure |= found.2;
                Some(Candidate {
                    agent,
                    can_start: found.0,
                    signed_out: found.1,
                    spent_until: self.spent(agent, host).map(|(until, _)| until),
                })
            })
            .collect();
        (candidates, unsure)
    }

    /// The ticked engines of `order` that may be free.
    async fn free_candidates(
        &self,
        session: &Session,
        order: &OnLimit,
        skip: &[(AgentKind, String)],
        checked: &mut Checked,
    ) -> (Vec<Candidate>, bool) {
        let agents: Vec<AgentKind> = ticked(order)
            .filter(|agent| !skip.iter().any(|(failed, _)| failed == agent))
            .filter(|&agent| self.spent(agent, &session.host).is_none())
            .collect();
        self.looked_at(&session.host, agents, checked).await
    }

    fn say(&self, session: &Session, title: &str, body: &str) {
        self.notice(NoticeKind::LimitWaits, session, title, body);
    }

    fn stays(&self, session: &Session, why: &str) {
        if let Some((at, _)) = self.limits.at_limit.phase(&session.id) {
            self.limits
                .at_limit
                .set_phase(&session.id, at, Phase::Handled);
        }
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
            && self.host_connected(&session.host);
        holds.then_some(session)
    }

    /// A dialog or a question is open: it waits for the owner's answer.
    fn dialog_holds(&self, session: &Session) -> bool {
        let terminal = session.state == SessionState::WaitingOnMe
            && session.waiting_reason == Some(WaitingReason::Terminal);
        terminal
            || self.questions.is_open(&session.id)
            || self.questions.dialog_is_open(&session.id)
    }

    /// Whether the agent moved, or was being moved.
    async fn act_at_limit(&self, id: &str, at: DateTime<Utc>, checked: &mut Checked) -> bool {
        let at_limit = &self.limits.at_limit;
        let Some((_, phase)) = at_limit.phase(id).filter(|stop| stop.0 == at) else {
            return false;
        };
        if phase == Phase::Handled || !at_limit.may_look(id, self.now()) {
            return false;
        }
        let Some(session) = self.still_stopped(id, at) else {
            return false;
        };
        let order = self.on_limit_of(&session);
        if !order.on || ticked(&order).next().is_none() {
            return false;
        }
        let working = session.agent;
        let over = self.spent(working, &session.host).is_none();
        if phase == Phase::Continue {
            if !over {
                at_limit.set_phase(id, at, Phase::Waits);
            }
            return false;
        }
        // Turned on late: the engine it has can go on, so it does not move.
        if phase == Phase::Fresh && over {
            at_limit.set_phase(id, at, Phase::Continue);
            self.reset_is_past(id);
            return false;
        }
        if self.dialog_holds(&session) || !at_limit.may_move(self.now()) {
            return false;
        }
        // Its computer was away: its log says whether it went on meanwhile.
        if !self.heard_since_stop(id) {
            match self.went_on(&session, at).await {
                Some(true) => self.end_limit_stop(id),
                Some(false) => self.hear_again(id),
                None => self.stays(
                    &session,
                    "it cannot be told whether it went on while its computer was away",
                ),
            }
            return false;
        }
        // Claude's limit event names no time, and its status line ends with it.
        let unknown = !matches!(self.spent(working, &session.host), Some((_, true)));
        if phase == Phase::Fresh && unknown {
            self.learn_reset(&session).await;
        }
        let (mut all, unsure) = self.free_candidates(&session, &order, &[], checked).await;
        // The one that stopped counts again only once it waits and its limit is over.
        if phase == Phase::Fresh {
            all.retain(|candidate| candidate.agent != working);
        }
        let first = ticked(&order).find(|&agent| is_free(agent, &all, self.now()));
        let Some(to) = first else {
            at_limit.look_later(id, self.now());
            // A check that failed does not say that no engine is left.
            if phase == Phase::Fresh && !unsure {
                at_limit.set_phase(id, at, Phase::Waits);
                self.say_none_left(&session, &order, checked).await;
            }
            return false;
        };
        if to == working {
            at_limit.set_phase(id, at, Phase::Continue);
            self.reset_is_past(id);
            return false;
        }
        if self.owner_wrote_at_limit(id) {
            self.stays(&session, "there may be unsent text at its prompt");
            return false;
        }
        match self.prompt_line(id) {
            PromptLine::App => at_limit.checked_again(id),
            // An app's terminal that is not there now, or a run that is not adopted yet.
            PromptLine::Unknown => {
                at_limit.look_later(id, self.now());
                if at_limit.unchecked_for_long(id, self.now()) {
                    let body = format!(
                        "{} waits to switch to {}: its prompt line cannot be checked.",
                        session.name,
                        name_of(to)
                    );
                    self.say(&session, "waits to switch", &body);
                }
                return false;
            }
            PromptLine::NoApps => {
                self.stays(&session, "the app has no terminal for it");
                return false;
            }
        }
        let Some(session) = self.still_stopped(id, at) else {
            return false;
        };
        if self.dialog_holds(&session) {
            return false;
        }
        let Some(turn) = at_limit.take_turn(self.now()) else {
            return false;
        };
        let submitted = self.last_submitted(id);
        let answer = self.ask_app(id, TYPE_CHECK_EMPTY, Vec::new()).await;
        // What happened while the app was asked.
        let Some(session) = self.still_stopped(id, at) else {
            return true;
        };
        if self.dialog_holds(&session) {
            return true;
        }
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
        // The owner's choice and the limits, as they are after the app answered.
        if !self.may_take_over(&session, to) {
            return true;
        }
        let switched = self.switch_at_limit(id, to, Why::Limit, false).await;
        if matches!(switched, Some(Ok(()) | Err(SwitchFailure::Unavailable(_)))) {
            turn.used();
        }
        match switched {
            // The session was not free: a later round tries.
            None => {}
            Some(Err(SwitchFailure::Unavailable(why))) => {
                at_limit.set_phase(id, at, Phase::Handled);
                // Before anything was stopped there is nothing to watch.
                if !at_limit.kept.lock().unwrap().trying.contains_key(id) {
                    self.stays(&session, &why);
                }
            }
            Some(_) => at_limit.set_phase(id, at, Phase::Handled),
        }
        true
    }

    async fn say_none_left(&self, session: &Session, order: &OnLimit, checked: &mut Checked) {
        let agents: Vec<AgentKind> = ticked(order).collect();
        let (mut all, _) = self.looked_at(&session.host, agents, checked).await;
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

    /// Whether `to` is ticked for this agent, and not at its limit.
    fn may_take_over(&self, session: &Session, to: AgentKind) -> bool {
        let order = self.on_limit_of(session);
        order.on
            && ticked(&order).any(|agent| agent == to)
            && self.spent(to, &session.host).is_none()
    }

    /// Whether a waiting switch by itself to `to` is still wanted and worth it, by the session as
    /// it is now. Without a limit stop it goes back, so `to` must still be higher in the order.
    pub(super) fn still_goes_back(&self, id: &str, to: AgentKind) -> bool {
        let Ok(session) = self.session(id).map(|session| self.shown(session)) else {
            return false;
        };
        self.may_take_over(&session, to)
            && (session.limit_stop.is_some() || self.wants_back(&session, to))
    }

    /// Whether the owner's order puts `to` before the working engine.
    fn wants_back(&self, session: &Session, to: AgentKind) -> bool {
        let order = self.on_limit_of(session);
        let mut higher = ticked(&order).take_while(|&agent| agent != session.agent);
        order.on && higher.any(|agent| agent == to)
    }

    /// The way back to `to` is off. Said when the engine was told to finish for it and the owner
    /// did not change the choice; at a limit of its own, what comes of that is said instead.
    pub(super) fn drop_way_back(&self, id: &str, to: AgentKind) {
        let told = self.waiting(id).told;
        let session = self.session(id).map(|session| self.shown(session));
        if !self.drop_finishing_to(id, Some(to)) || !told {
            return;
        }
        let full = |session: &Session| {
            session.limit_stop.is_none()
                && self.wants_back(session, to)
                && self.spent(to, &session.host).is_some()
        };
        if let Some(session) = session.ok().filter(full) {
            let why = format!("{} is at its limit again", name_of(to));
            self.stays(&session, &why);
        }
    }

    /// The session and its order, when the agent may go back now: it was moved by itself, waits
    /// for nothing else and runs in a terminal.
    fn may_go_back(&self, id: &str) -> Option<(Session, OnLimit)> {
        let session = self.shown(self.session(id).ok()?);
        let by_itself = session
            .engines
            .iter()
            .any(|tab| tab.agent == session.agent && tab.by_itself);
        let order = self.on_limit_of(&session);
        let in_a_terminal = match self.prompt_line(id) {
            PromptLine::App => true,
            // The owner's own terminal: there the end of the turn is waited for.
            PromptLine::NoApps => self.run_may_remain(id) == Some(true),
            PromptLine::Unknown => false,
        };
        let may = by_itself
            && order.on
            && is_live(session.state)
            && session.switching.is_none()
            && session.limit_stop.is_none()
            && session.interruption.is_none()
            && self.host_connected(&session.host)
            && in_a_terminal
            && !self
                .limits
                .at_limit
                .kept
                .lock()
                .unwrap()
                .trying
                .contains_key(id);
        may.then_some((session, order))
    }

    /// Goes back to an engine higher in the order whose limit is over.
    async fn go_back(&self, session: &Session, checked: &mut Checked) -> bool {
        let at_limit = &self.limits.at_limit;
        let id = session.id.as_str();
        // Most agents were never moved: nothing more is looked at for them.
        let moved = session.engines.iter().any(|tab| tab.by_itself);
        if !moved || !at_limit.may_move(self.now()) || !at_limit.may_look(id, self.now()) {
            return false;
        }
        let Some((session, order)) = self.may_go_back(id) else {
            return false;
        };
        let higher = ticked(&order).take_while(|&agent| agent != session.agent);
        let failed = at_limit.failed(id);
        let any = higher
            .filter(|agent| !failed.iter().any(|(other, _)| other == agent))
            .any(|agent| self.spent(agent, &session.host).is_none());
        if !any {
            return false;
        }
        let (all, _) = self
            .free_candidates(&session, &order, &failed, checked)
            .await;
        // The engines were asked: the owner may have done anything meanwhile. No await follows.
        let Some((now, order)) = self.may_go_back(id) else {
            return false;
        };
        let to = preferred(&order, now.agent, &all, self.now());
        let Some(to) = to.filter(|_| now.agent == session.agent) else {
            at_limit.look_later(id, self.now());
            return false;
        };
        if self.mark_busy(id).map(drop).is_err() {
            return false;
        }
        self.finish_then_switch(id, to, true).is_ok()
    }

    /// Called by a switch by itself, before the record names the new engine.
    pub(super) fn begins_by_itself(
        &self,
        before: &Session,
        to: AgentKind,
        why: Why,
        worked: bool,
        quiet: bool,
    ) {
        let trying = Trying {
            to,
            stop: self.kept_stop(&before.id),
            before: before.clone(),
            since: self.now(),
            why,
            worked,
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
                // Codex sends no hook before its first message, so it may ask nothing.
                if !(trying.quiet && trying.to == AgentKind::Codex) {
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
        at_limit.heard(id);
        at_limit.failed_to(id, trying.to, &reason);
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

        let taken_back = |session: &Session| session.interruption.as_ref().map(|i| i.at);
        let Ok(session) = self.session(id) else {
            return;
        };
        let at = taken_back(&session);
        let order = self.on_limit_of(&session);
        let failed = at_limit.failed(id);
        let (all, _) = self
            .free_candidates(&session, &order, &failed, &mut Checked::new())
            .await;
        // Continue, the owner's own switch or turning it off meanwhile ends the tries.
        let Ok(session) = self.session(id) else {
            return;
        };
        let order = self.on_limit_of(&session);
        let untouched = session.agent == before.agent
            && session.switching.is_none()
            && session.waiting_reason == Some(WaitingReason::Interrupted)
            && taken_back(&session) == at
            && self.run_may_remain(id) != Some(true)
            && self.mark_busy(id).map(drop).is_ok();
        if !untouched || !order.on {
            return;
        }
        let now = self.now();
        let to = match at_stop {
            true => next(&order, session.agent, &all, now),
            false => preferred(&order, session.agent, &all, now),
        };
        if let Some(to) = to {
            // Nothing runs, so there is no prompt line to ask about.
            if let Some(Err(SwitchFailure::Unavailable(why))) = self
                .switch_at_limit(id, to, trying.why, trying.worked)
                .await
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

    #[test]
    fn what_was_done_about_an_older_stop_does_not_count_for_a_new_one() {
        let at_limit = AtLimit::default();
        let first = Utc::now();
        let second = first + chrono::Duration::seconds(1);
        at_limit.stopped("a", first);
        at_limit.stopped("a", second);
        at_limit.set_phase("a", first, Phase::Handled);
        assert!(at_limit.phase("a") == Some((second, Phase::Fresh)));
    }
}
