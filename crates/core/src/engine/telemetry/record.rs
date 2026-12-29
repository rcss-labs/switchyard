//! The recorder: what `emit_session` and `hook.event` tell, added up in memory. No `await`,
//! file or network here; the callers never wait.

use super::{
    builtin, AgentState, Copy, FailureKind, Histogram, Key, SessionFacts, Total, TurnOutcome,
    WaitReason, OTHER_NAME, SECONDS_BOUNDS, TOOL_CALL_BOUNDS,
};
use crate::engine::kinds::can;
use crate::engine::questions::agent_of;
use chrono::{DateTime, TimeDelta, Utc};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};
use switchyard_proto::kinds::Answers;
use switchyard_proto::{HookEvent, Session, SessionState, WaitingReason};

/// How many different names that are not built in are kept, of tools and of subagent types each.
const MOST_NAMES: usize = 200;
/// The characters of a name that are kept.
const MOST_NAME_CHARS: usize = 200;
/// A smaller step back of the clock is a time that was taken just before another call's.
const CLOCK_RESET: TimeDelta = TimeDelta::minutes(1);

pub(crate) struct Recorder {
    started_at: DateTime<Utc>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// By session id.
    agents: HashMap<String, Agent>,
    /// What agents that no longer exist added, under their key without `session`.
    gone: BTreeMap<Key, Gone>,
    tool_names: HashSet<String>,
    subagent_types: HashSet<String>,
}

struct Agent {
    /// With the latest facts.
    key: Key,
    /// When the last `observe` or `hook` of it was.
    touched: DateTime<Utc>,
    /// None until the first `observe`.
    seen: Option<Seen>,
    /// The states it has been in: each stays in the gauge.
    visited: BTreeSet<AgentState>,
    wait: Option<(DateTime<Utc>, WaitReason)>,
    turn: Option<Turn>,
    figures: Figures,
}

/// An agent at the last `observe`.
#[derive(Clone, std::marker::Copy)]
struct Seen {
    session: SessionState,
    state: AgentState,
    /// Up to here the time in `state` is counted.
    counted_to: DateTime<Utc>,
}

struct Turn {
    from: DateTime<Utc>,
    tool_calls: u32,
}

#[derive(Default)]
struct Gone {
    states: BTreeSet<AgentState>,
    figures: Figures,
}

/// The running totals of [`Copy`] without their keys. Every duration is in whole milliseconds, so
/// that folding is exact: Prometheus takes a fall of a sum for a restart. The seconds in [`Copy`]
/// are floats again, and sums of them over several keys are exact only once the renderer has
/// rounded them to milliseconds.
#[derive(Default)]
struct Figures {
    time: BTreeMap<AgentState, Total<u64>>,
    waits: BTreeMap<WaitReason, Histogram>,
    turns: BTreeMap<TurnOutcome, Histogram>,
    turn_tool_calls: Option<Histogram>,
    /// By name: the calls that succeeded, then those that failed.
    tool_calls: BTreeMap<String, [Option<Total<u64>>; 2]>,
    subagents: BTreeMap<String, Total<u64>>,
    failures: BTreeMap<FailureKind, Total<u64>>,
    limit_stops: Option<Total<u64>>,
}

impl Recorder {
    pub(crate) fn new(started_at: DateTime<Utc>) -> Self {
        Self {
            started_at,
            inner: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Telemetry never takes a hook down with it.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A session as it was told to the apps.
    pub(crate) fn observe(&self, session: &Session, now: DateTime<Utc>) {
        let state = state_of(session);
        let mut inner = self.lock();
        let agent = inner.agent(session, now);
        let before = agent.seen;
        agent.count_time(now);
        agent.seen = Some(Seen {
            session: session.state,
            state,
            // Less than a millisecond may be left to count.
            counted_to: agent.seen.map_or(now, |seen| seen.counted_to),
        });
        agent.visited.insert(state);
        if has_time(state) {
            let time = &mut agent.figures.time;
            time.entry(state).or_insert(Total {
                since: now,
                value: 0,
            });
        }
        // False for an agent that a limit stopped: that is no wait.
        let waits = state == AgentState::Waiting;
        if !waits {
            if let Some((from, reason)) = agent.wait.take() {
                // Core shows the agent as waiting a moment before it names the limit.
                let limit_named = state == AgentState::Limit && (now - from).num_seconds() < 1;
                if !limit_named {
                    record_duration(&mut agent.figures.waits, reason, from, now);
                }
            }
        }
        // What an agent does at its first sight began before: nothing is counted of it.
        let Some(before) = before else {
            return;
        };
        if waits {
            if before.state != AgentState::Waiting {
                agent.wait = Some((now, reason_of(session)));
            } else if let (Some(wait), true) = (&mut agent.wait, session.question.is_some()) {
                wait.1 = WaitReason::Question;
            }
        }
        if session.state == SessionState::Failed && before.session != SessionState::Failed {
            add_one(&mut agent.figures.failures, FailureKind::Agent, now);
        }
        if state == AgentState::Limit && before.state != AgentState::Limit {
            count(&mut agent.figures.limit_stops, now);
        }
    }

    /// A hook event of the session, or of one of its subagents.
    pub(crate) fn hook(&self, session: &Session, event: &HookEvent, now: DateTime<Utc>) {
        let name = event.event.as_str();
        let own = agent_of(&event.payload).is_none();
        // `yard run` tells the state of such an agent again after a missed event or a restart.
        let told_again = can(session.agent).answers == Answers::Api;
        let mut inner = self.lock();
        if let Some(agent) = inner.agents.get_mut(&session.id) {
            agent.touched = now;
        }
        match name {
            "UserPromptSubmit" if own => {
                let agent = inner.agent(session, now);
                if agent.turn.is_none() || !told_again {
                    agent.turn = Some(Turn {
                        from: now,
                        tool_calls: 0,
                    });
                }
            }
            "SessionEnd" if own => {
                if let Some(agent) = inner.agents.get_mut(&session.id) {
                    agent.turn = None;
                }
            }
            "Stop" if own => inner.agent(session, now).end_turn(TurnOutcome::Ok, now),
            "Interrupt" if own => inner
                .agent(session, now)
                .end_turn(TurnOutcome::Interrupted, now),
            "StopFailure" if own => {
                let agent = inner.agent(session, now);
                if agent.turn.is_some() || !told_again {
                    add_one(&mut agent.figures.failures, FailureKind::Turn, now);
                }
                agent.end_turn(TurnOutcome::Error, now);
            }
            "PostToolUse" | "PostToolUseFailure" => {
                let tool = event.payload["tool_name"].as_str().unwrap_or(OTHER_NAME);
                let tool = kept(&mut inner.tool_names, tool, builtin::is_tool);
                let agent = inner.agent(session, now);
                if let (Some(turn), true) = (&mut agent.turn, own) {
                    turn.tool_calls += 1;
                }
                let failed = usize::from(name == "PostToolUseFailure");
                let calls = &mut agent.figures.tool_calls;
                if !calls.contains_key(tool) {
                    calls.insert(tool.to_string(), [None, None]);
                }
                if let Some(of_tool) = calls.get_mut(tool) {
                    count(&mut of_tool[failed], now);
                }
            }
            "SubagentStart" => {
                // The timeline's word for a subagent without a type.
                let kind = event.payload["agent_type"].as_str().unwrap_or("subagent");
                let kind = kept(&mut inner.subagent_types, kind, builtin::is_subagent);
                let subagents = &mut inner.agent(session, now).figures.subagents;
                match subagents.get_mut(kind) {
                    Some(total) => total.value += 1,
                    None => {
                        let first = Total {
                            since: now,
                            value: 1,
                        };
                        subagents.insert(kind.to_string(), first);
                    }
                }
            }
            _ => {}
        }
    }

    /// The figures of now. `alive` are the ids of the agents that still exist; what the others
    /// added stays in the totals without their names.
    pub(crate) fn copy(&self, now: DateTime<Utc>, alive: &[String]) -> Copy {
        let alive: HashSet<&str> = alive.iter().map(String::as_str).collect();
        let mut copy = Copy {
            at: now,
            started_at: self.started_at,
            ..Default::default()
        };
        let mut inner = self.lock();
        let Inner { agents, gone, .. } = &mut *inner;
        agents.retain(|id, agent| {
            // One seen since `now` may be newer than the list.
            let stays = alive.contains(id.as_str()) || agent.touched >= now;
            if stays {
                agent.count_time(now);
            } else {
                // Its time since the last look is not counted: it may be long gone.
                agent.fold_into(gone);
            }
            stays
        });
        for (key, gone) in gone.iter() {
            for state in &gone.states {
                copy.agents.insert((key.clone(), *state), 0);
            }
            gone.figures.put_into(&mut copy, key);
        }
        for agent in agents.values() {
            for state in &agent.visited {
                let is_now = agent.seen.is_some_and(|seen| seen.state == *state);
                copy.agents
                    .insert((agent.key.clone(), *state), u64::from(is_now));
            }
            agent.figures.put_into(&mut copy, &agent.key);
        }
        copy
    }
}

impl Inner {
    /// The agent of the session, with the facts of now.
    fn agent(&mut self, session: &Session, now: DateTime<Utc>) -> &mut Agent {
        if !self.agents.contains_key(&session.id) {
            let agent = Agent {
                key: key_of(session),
                touched: now,
                seen: None,
                visited: BTreeSet::new(),
                wait: None,
                turn: None,
                figures: Figures::default(),
            };
            self.agents.insert(session.id.clone(), agent);
        }
        let agent = self
            .agents
            .get_mut(&session.id)
            .expect("inserted when missing");
        agent.touched = now;
        let key = &mut agent.key;
        if key.agent != session.agent
            || key.host != session.host
            || key.repository.as_deref() != repository_of(session)
            || key.session.as_ref().is_some_and(|f| f.name != session.name)
        {
            // What it added stays in the series it was counted in: none of them may fall.
            agent.count_time(now);
            agent.fold_into(&mut self.gone);
            agent.key = key_of(session);
            agent.visited = agent.seen.iter().map(|seen| seen.state).collect();
        }
        agent
    }
}

impl Agent {
    fn count_time(&mut self, now: DateTime<Utc>) {
        let Some(seen) = &mut self.seen else { return };
        if now < seen.counted_to {
            // The clock went back: from here it is counted again. After a small step the mark
            // stays, so that nothing is counted twice.
            if seen.counted_to - now >= CLOCK_RESET {
                seen.counted_to = now;
            }
            return;
        }
        let passed = milliseconds(seen.counted_to, now);
        if has_time(seen.state) {
            let total = self.figures.time.entry(seen.state).or_insert(Total {
                since: seen.counted_to,
                value: 0,
            });
            total.value += passed;
        }
        // Only by what was counted: the rest of a millisecond is counted the next time.
        seen.counted_to += TimeDelta::milliseconds(passed as i64);
    }

    fn end_turn(&mut self, outcome: TurnOutcome, now: DateTime<Utc>) {
        let Some(turn) = self.turn.take() else { return };
        record_duration(&mut self.figures.turns, outcome, turn.from, now);
        let calls = f64::from(turn.tool_calls);
        self.figures
            .turn_tool_calls
            .get_or_insert_with(|| histogram(&TOOL_CALL_BOUNDS, now))
            .add(&TOOL_CALL_BOUNDS, calls, calls);
    }

    /// Moves what was added to the figures without names.
    fn fold_into(&mut self, gone: &mut BTreeMap<Key, Gone>) {
        let key = Key {
            session: None,
            ..self.key.clone()
        };
        let into = gone.entry(key).or_default();
        into.states.append(&mut self.visited);
        into.figures.add(std::mem::take(&mut self.figures));
    }
}

impl Figures {
    fn add(&mut self, other: Figures) {
        add_totals(&mut self.time, other.time);
        add_histograms(&mut self.waits, other.waits);
        add_histograms(&mut self.turns, other.turns);
        if let Some(more) = other.turn_tool_calls {
            match &mut self.turn_tool_calls {
                Some(had) => had.merge(&more),
                none => *none = Some(more),
            }
        }
        for (name, more) in other.tool_calls {
            let had = self.tool_calls.entry(name).or_default();
            for (had, more) in had.iter_mut().zip(more) {
                add_total(had, more);
            }
        }
        add_totals(&mut self.subagents, other.subagents);
        add_totals(&mut self.failures, other.failures);
        add_total(&mut self.limit_stops, other.limit_stops);
    }

    fn put_into(&self, copy: &mut Copy, key: &Key) {
        for (state, total) in &self.time {
            let in_seconds = Total {
                since: total.since,
                value: total.value as f64 / 1000.0,
            };
            copy.time.insert((key.clone(), *state), in_seconds);
        }
        for (reason, histogram) in &self.waits {
            copy.waits
                .insert((key.clone(), *reason), sum_in_seconds(histogram));
        }
        for (outcome, histogram) in &self.turns {
            copy.turns
                .insert((key.clone(), *outcome), sum_in_seconds(histogram));
        }
        if let Some(histogram) = &self.turn_tool_calls {
            copy.turn_tool_calls.insert(key.clone(), histogram.clone());
        }
        for (name, totals) in &self.tool_calls {
            for (failed, total) in [false, true].into_iter().zip(totals) {
                if let Some(total) = total {
                    copy.tool_calls
                        .insert((key.clone(), name.clone(), failed), *total);
                }
            }
        }
        for (kind, total) in &self.subagents {
            copy.subagents.insert((key.clone(), kind.clone()), *total);
        }
        for (kind, total) in &self.failures {
            copy.failures.insert((key.clone(), *kind), *total);
        }
        if let Some(total) = self.limit_stops {
            copy.limit_stops.insert(key.clone(), total);
        }
    }
}

impl Histogram {
    /// `value` says the bucket, in the unit of the bounds; `added` goes into the sum.
    fn add(&mut self, bounds: &[f64], value: f64, added: f64) {
        let bucket = bounds.iter().take_while(|bound| value > **bound).count();
        self.buckets[bucket] += 1;
        self.sum += added;
        self.count += 1;
    }
}

fn histogram(bounds: &[f64], now: DateTime<Utc>) -> Histogram {
    Histogram {
        since: now,
        buckets: vec![0; bounds.len() + 1],
        sum: 0.0,
        count: 0,
    }
}

/// Adds a wait or a turn. Its sum is kept in milliseconds: see [`Figures`].
fn record_duration<K: Ord>(
    of: &mut BTreeMap<K, Histogram>,
    key: K,
    from: DateTime<Utc>,
    now: DateTime<Utc>,
) {
    let passed = milliseconds(from, now) as f64;
    of.entry(key)
        .or_insert_with(|| histogram(&SECONDS_BOUNDS, now))
        .add(&SECONDS_BOUNDS, passed / 1000.0, passed);
}

fn sum_in_seconds(of: &Histogram) -> Histogram {
    Histogram {
        sum: of.sum / 1000.0,
        ..of.clone()
    }
}

/// One more, in a series that may appear now.
fn count(total: &mut Option<Total<u64>>, now: DateTime<Utc>) {
    total
        .get_or_insert(Total {
            since: now,
            value: 0,
        })
        .value += 1;
}

fn add_one<K: Ord>(of: &mut BTreeMap<K, Total<u64>>, key: K, now: DateTime<Utc>) {
    of.entry(key)
        .or_insert(Total {
            since: now,
            value: 0,
        })
        .value += 1;
}

fn add_total<T>(into: &mut Option<Total<T>>, more: Option<Total<T>>)
where
    T: std::ops::AddAssign + std::marker::Copy,
{
    match (into, more) {
        (Some(into), Some(more)) => into.add(&more),
        (into @ None, more) => *into = more,
        (Some(_), None) => {}
    }
}

fn add_totals<K: Ord, T>(into: &mut BTreeMap<K, Total<T>>, more: BTreeMap<K, Total<T>>)
where
    T: std::ops::AddAssign + std::marker::Copy,
{
    for (key, more) in more {
        into.entry(key)
            .and_modify(|had| had.add(&more))
            .or_insert(more);
    }
}

fn add_histograms<K: Ord>(into: &mut BTreeMap<K, Histogram>, more: BTreeMap<K, Histogram>) {
    for (key, more) in more {
        into.entry(key)
            .and_modify(|had| had.merge(&more))
            .or_insert(more);
    }
}

/// The name to count under: its own, or `other` once enough different ones are kept.
fn kept<'a>(names: &mut HashSet<String>, name: &'a str, built_in: fn(&str) -> bool) -> &'a str {
    let name = match name.char_indices().nth(MOST_NAME_CHARS) {
        Some((end, _)) => &name[..end],
        None => name,
    };
    if built_in(name) || name == OTHER_NAME || names.contains(name) {
        name
    } else if names.len() < MOST_NAMES {
        names.insert(name.to_string());
        name
    } else {
        OTHER_NAME
    }
}

/// Whole milliseconds, and never negative: the clock can go back.
fn milliseconds(from: DateTime<Utc>, to: DateTime<Utc>) -> u64 {
    (to - from).num_milliseconds().max(0) as u64
}

fn state_of(session: &Session) -> AgentState {
    if session.limit_stop.is_some() {
        return AgentState::Limit;
    }
    match session.state {
        SessionState::Preparing => AgentState::Preparing,
        SessionState::Running => AgentState::Working,
        SessionState::WaitingOnMe => AgentState::Waiting,
        SessionState::Review => AgentState::Review,
        SessionState::Done => AgentState::Done,
        SessionState::Failed => AgentState::Failed,
    }
}

/// `Done` and `Failed` are in the gauge only.
fn has_time(state: AgentState) -> bool {
    !matches!(state, AgentState::Done | AgentState::Failed)
}

fn reason_of(session: &Session) -> WaitReason {
    if session.question.is_some() {
        return WaitReason::Question;
    }
    match session.waiting_reason {
        Some(WaitingReason::Terminal) => WaitReason::Terminal,
        Some(WaitingReason::Interrupted) => WaitReason::Interrupted,
        _ => WaitReason::YourTurn,
    }
}

/// The last part of the repository's path, never more of it.
fn repository_of(session: &Session) -> Option<&str> {
    let path = session.repo_path.as_deref()?;
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|part| !part.is_empty())
}

fn key_of(session: &Session) -> Key {
    Key {
        agent: session.agent,
        host: session.host.clone(),
        repository: repository_of(session).map(str::to_string),
        session: Some(SessionFacts {
            id: session.id.clone(),
            name: session.name.clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::Key;
    use super::super::{AgentState as S, FailureKind, TurnOutcome, WaitReason, OTHER_NAME};
    use super::*;
    use serde_json::{json, Value};
    use std::collections::BTreeMap;
    use switchyard_proto::AgentKind;

    fn at(second: i64) -> DateTime<Utc> {
        "2026-12-26T10:00:00Z".parse::<DateTime<Utc>>().unwrap()
            + chrono::TimeDelta::seconds(second)
    }

    fn session(id: &str, state: &str) -> Session {
        serde_json::from_value(json!({
            "id": id, "name": "n", "agent": "claude", "host": "local",
            "workspace_kind": "worktree", "path": "/wt/x", "repo_path": "/code/secret/api",
            "tmux_target": "t", "state": state,
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    fn limited(id: &str, state: &str) -> Session {
        let mut limited = session(id, state);
        let stop = json!({"agent": "claude", "continued": 0});
        limited.limit_stop = Some(serde_json::from_value(stop).unwrap());
        limited
    }

    fn waiting(id: &str, reason: &str, question: bool) -> Session {
        let mut waiting = session(id, "waiting_on_me");
        waiting.waiting_reason = Some(serde_json::from_value(json!(reason)).unwrap());
        if question {
            waiting.question = Some(
                serde_json::from_value(json!({
                    "id": "q", "kind": "choice", "title": "t", "text": "t", "yes_no": true, "position": 1, "count": 1,
                    "asked_at": "2026-01-01T00:00:00Z"
                }))
                .unwrap(),
            );
        }
        waiting
    }

    fn recorder() -> Recorder {
        Recorder::new(at(0))
    }

    fn event(recorder: &Recorder, name: &str, payload: Value, second: i64) {
        let session = session("a", "running");
        let event = HookEvent {
            session_id: session.id.clone(),
            event: name.into(),
            payload,
            run_id: None,
        };
        recorder.hook(&session, &event, at(second));
    }

    fn copy(recorder: &Recorder, second: i64) -> Copy {
        recorder.copy(at(second), &["a".into()])
    }

    /// `yard run` tells Core again what an OpenCode agent does, after a missed event or a restart.
    #[test]
    fn a_turn_that_opencode_tells_again_is_one_turn() {
        let recorder = recorder();
        let mut agent = session("a", "running");
        agent.agent = AgentKind::Opencode;
        let tell = |name: &str, second| {
            let event = HookEvent {
                session_id: "a".into(),
                event: name.into(),
                payload: json!({"tool_name": "shell"}),
                run_id: None,
            };
            recorder.hook(&agent, &event, at(second));
        };
        tell("UserPromptSubmit", 0);
        tell("PostToolUse", 10);
        tell("UserPromptSubmit", 20);
        tell("StopFailure", 30);
        tell("StopFailure", 40);
        let copy = copy(&recorder, 50);
        let turns: Vec<_> = copy.turns.values().collect();
        assert_eq!((turns.len(), turns[0].count, turns[0].sum), (1, 1, 30.0));
        let calls: f64 = copy.turn_tool_calls.values().map(|h| h.sum).sum();
        assert_eq!(calls, 1.0);
        assert_eq!(failures(&copy, FailureKind::Turn), 1);
    }

    fn seconds(copy: &Copy, state: S) -> f64 {
        let of = copy.time.iter().filter(|((_, s), _)| *s == state);
        of.map(|(_, total)| total.value).sum()
    }

    fn calls(copy: &Copy, name: &str, failed: bool) -> u64 {
        let of = copy.tool_calls.iter();
        of.filter(|((_, n, f), _)| n == name && *f == failed)
            .map(|(_, total)| total.value)
            .sum()
    }

    fn failures(copy: &Copy, kind: FailureKind) -> u64 {
        let of = copy.failures.iter().filter(|((_, k), _)| *k == kind);
        of.map(|(_, total)| total.value).sum()
    }

    /// The key of the only agent.
    fn key(copy: &Copy) -> Key {
        copy.agents.keys().next().unwrap().0.clone()
    }

    #[test]
    fn time_goes_to_the_state_an_agent_was_in() {
        let recorder = recorder();
        recorder.observe(&session("a", "preparing"), at(10));
        recorder.observe(&session("a", "running"), at(15));
        recorder.observe(&session("a", "review"), at(45));
        let got = copy(&recorder, 52);
        assert_eq!(seconds(&got, S::Preparing), 5.0);
        assert_eq!(seconds(&got, S::Working), 30.0);
        assert_eq!(seconds(&got, S::Review), 7.0);
        assert_eq!(got.time[&(key(&got), S::Working)].since, at(15));
        assert_eq!((got.at, got.started_at), (at(52), at(0)));
        let key_now = key(&got);
        assert_eq!(key_now.host, "local");
        assert_eq!(key_now.repository.as_deref(), Some("api"));
        assert_eq!(key_now.session.unwrap().name, "n");

        recorder.observe(&session("a", "done"), at(60));
        let got = copy(&recorder, 90);
        assert_eq!(seconds(&got, S::Review), 15.0);
        assert!(!got.time.keys().any(|(_, s)| *s == S::Done));
        assert_eq!(got.agents[&(key(&got), S::Done)], 1);
    }

    #[test]
    fn a_limit_stop_is_its_own_state() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        recorder.observe(&limited("a", "running"), at(10));
        recorder.observe(&limited("a", "running"), at(20));
        let got = copy(&recorder, 30);
        assert_eq!(seconds(&got, S::Working), 10.0);
        assert_eq!(seconds(&got, S::Limit), 20.0);
        assert_eq!(got.agents[&(key(&got), S::Limit)], 1);
        assert_eq!(got.limit_stops[&key(&got)].value, 1);
        assert_eq!(got.limit_stops[&key(&got)].since, at(10));
    }

    #[test]
    fn a_wait_is_measured_by_its_reason() {
        for (told, question, reason) in [
            ("question", true, WaitReason::Question),
            ("question", false, WaitReason::YourTurn),
            ("terminal", false, WaitReason::Terminal),
            ("interrupted", false, WaitReason::Interrupted),
        ] {
            let recorder = recorder();
            recorder.observe(&session("a", "running"), at(0));
            recorder.observe(&waiting("a", told, question), at(10));
            recorder.observe(&waiting("a", told, question), at(20));
            recorder.observe(&session("a", "running"), at(75));
            let got = copy(&recorder, 80);
            let wait = &got.waits[&(key(&got), reason)];
            assert_eq!((wait.count, wait.sum, wait.since), (1, 65.0, at(75)));
            // 65 s is above 60 and not above 120.
            assert_eq!(wait.buckets[5], 1);
            assert_eq!(wait.buckets.len(), 13);
            assert_eq!(got.waits.len(), 1);
        }
    }

    #[test]
    fn a_wait_from_before_the_start_is_not_measured() {
        let recorder = recorder();
        recorder.observe(&waiting("a", "terminal", false), at(0));
        recorder.observe(&session("a", "running"), at(30));
        assert!(copy(&recorder, 40).waits.is_empty());
    }

    #[test]
    fn a_turn_is_from_the_message_to_the_stop() {
        for (end, outcome) in [
            ("Stop", TurnOutcome::Ok),
            ("StopFailure", TurnOutcome::Error),
            ("Interrupt", TurnOutcome::Interrupted),
        ] {
            let recorder = recorder();
            recorder.observe(&session("a", "running"), at(0));
            event(&recorder, "UserPromptSubmit", json!({}), 1);
            event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 2);
            // Begins anew: nothing of the first is recorded.
            event(&recorder, "UserPromptSubmit", json!({}), 10);
            event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 11);
            event(
                &recorder,
                "PostToolUseFailure",
                json!({"tool_name": "Bash"}),
                12,
            );
            let of_subagent = json!({"tool_name": "Read", "agent_id": "s"});
            event(&recorder, "PostToolUse", of_subagent, 13);
            event(&recorder, end, json!({}), 40);
            event(&recorder, end, json!({}), 50);
            let got = copy(&recorder, 60);
            let turn = &got.turns[&(key(&got), outcome)];
            assert_eq!((turn.count, turn.sum), (1, 30.0));
            assert_eq!(got.turns.len(), 1);
            let tools = &got.turn_tool_calls[&key(&got)];
            assert_eq!((tools.count, tools.sum, tools.buckets.len()), (1, 2.0, 10));
            assert_eq!(tools.buckets[2], 1);
        }
    }

    #[test]
    fn a_subagents_stop_ends_no_turn() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        event(&recorder, "UserPromptSubmit", json!({}), 1);
        for name in ["UserPromptSubmit", "Stop", "StopFailure", "Interrupt"] {
            event(&recorder, name, json!({"agent_id": "s"}), 5);
        }
        event(&recorder, "SubagentStop", json!({"agent_type": "x"}), 6);
        let got = copy(&recorder, 7);
        assert!(got.turns.is_empty() && got.failures.is_empty());
        event(&recorder, "Stop", json!({}), 9);
        assert_eq!(copy(&recorder, 10).turns.values().next().unwrap().sum, 8.0);
    }

    #[test]
    fn tool_calls_are_counted_by_name_and_failure() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 1);
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 2);
        event(
            &recorder,
            "PostToolUseFailure",
            json!({"tool_name": "Read"}),
            3,
        );
        event(
            &recorder,
            "SubagentStart",
            json!({"agent_type": "Explore"}),
            4,
        );
        let got = copy(&recorder, 5);
        assert_eq!(calls(&got, "Read", false), 2);
        assert_eq!(calls(&got, "Read", true), 1);
        let read = &got.tool_calls[&(key(&got), "Read".into(), false)];
        assert_eq!(read.since, at(1));
        assert_eq!(got.subagents[&(key(&got), "Explore".into())].value, 1);
    }

    #[test]
    fn the_201st_custom_name_is_other() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        for n in 0..202 {
            let name = format!("custom-{n}");
            event(&recorder, "PostToolUse", json!({ "tool_name": name }), 1);
            event(&recorder, "SubagentStart", json!({ "agent_type": name }), 1);
        }
        event(
            &recorder,
            "PostToolUse",
            json!({"tool_name": "custom-0"}),
            2,
        );
        let got = copy(&recorder, 3);
        assert_eq!(calls(&got, "custom-199", false), 1);
        assert_eq!(calls(&got, "custom-200", false), 0);
        assert_eq!(calls(&got, "custom-0", false), 2);
        assert_eq!(calls(&got, OTHER_NAME, false), 2);
        assert_eq!(got.subagents.len(), 201);
        assert_eq!(got.subagents[&(key(&got), OTHER_NAME.into())].value, 2);
    }

    #[test]
    fn a_failed_agent_and_a_failed_turn_are_two_kinds() {
        let recorder = recorder();
        // Failed before Core started: not a failure of now.
        recorder.observe(&session("b", "failed"), at(0));
        recorder.observe(&session("a", "running"), at(0));
        event(&recorder, "StopFailure", json!({}), 1);
        recorder.observe(&session("a", "failed"), at(2));
        recorder.observe(&session("a", "failed"), at(3));
        let got = recorder.copy(at(4), &["a".into(), "b".into()]);
        assert_eq!(failures(&got, FailureKind::Turn), 1);
        assert_eq!(failures(&got, FailureKind::Agent), 1);
    }

    /// Everything of a copy without the names, added up as rendering does it.
    fn series(copy: &Copy) -> BTreeMap<String, f64> {
        fn of(key: &Key) -> String {
            format!("{:?}/{}/{:?}", key.agent, key.host, key.repository)
        }
        let mut all = BTreeMap::new();
        let mut add = |name: String, value: f64| *all.entry(name).or_insert(0.0) += value;
        for ((k, s), t) in &copy.time {
            add(format!("time {} {s:?}", of(k)), t.value);
        }
        for ((k, r), h) in &copy.waits {
            add(format!("wait {} {r:?}", of(k)), h.count as f64);
            add(format!("wait-sum {} {r:?}", of(k)), h.sum);
        }
        for ((k, o), h) in &copy.turns {
            add(format!("turn {} {o:?}", of(k)), h.count as f64);
        }
        for (k, h) in &copy.turn_tool_calls {
            add(format!("turn-calls {}", of(k)), h.sum);
        }
        for ((k, n, f), t) in &copy.tool_calls {
            add(format!("tool {} {n} {f}", of(k)), t.value as f64);
        }
        for ((k, n), t) in &copy.subagents {
            add(format!("sub {} {n}", of(k)), t.value as f64);
        }
        for ((k, f), t) in &copy.failures {
            add(format!("failure {} {f:?}", of(k)), t.value as f64);
        }
        for (k, t) in &copy.limit_stops {
            add(format!("limit {}", of(k)), t.value as f64);
        }
        all
    }

    #[test]
    fn a_removed_agents_part_stays_in_the_totals() {
        let recorder = recorder();
        // Two agents with the same rest of the key, and one of another host and repository.
        let elsewhere = |state: &str| {
            let mut other = session("c", state);
            other.host = "box".into();
            other.repo_path = Some("/srv/web/".into());
            other
        };
        for (id, from) in [("a", 5), ("b", 1)] {
            recorder.observe(&session(id, "running"), at(from));
            recorder.observe(&waiting(id, "terminal", false), at(10));
            recorder.observe(&session(id, "running"), at(20));
        }
        recorder.observe(&elsewhere("running"), at(2));
        recorder.observe(&elsewhere("failed"), at(12));
        event(&recorder, "UserPromptSubmit", json!({}), 20);
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 21);
        event(
            &recorder,
            "SubagentStart",
            json!({"agent_type": "Explore"}),
            22,
        );
        event(&recorder, "StopFailure", json!({}), 23);
        recorder.observe(&limited("b", "running"), at(25));

        let all = ["a".into(), "b".into(), "c".into()];
        let before = recorder.copy(at(30), &all);
        let after = recorder.copy(at(30), &[]);
        assert_eq!(series(&after), series(&before));
        assert!(after.time.keys().all(|(k, _)| k.session.is_none()));

        let here = Key {
            agent: AgentKind::Claude,
            host: "local".into(),
            repository: Some("api".into()),
            session: None,
        };
        let there = Key {
            host: "box".into(),
            repository: Some("web".into()),
            ..here.clone()
        };
        assert_eq!(after.time[&(here.clone(), S::Working)].since, at(1));
        assert_eq!(after.waits[&(here.clone(), WaitReason::Terminal)].count, 2);
        assert_eq!(after.agents[&(here.clone(), S::Working)], 0);
        assert_eq!(after.agents[&(here, S::Limit)], 0);
        assert_eq!(after.agents[&(there.clone(), S::Failed)], 0);
        assert_eq!(after.time[&(there, S::Working)].value, 10.0);

        // A late event of a removed agent takes nothing away.
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 41);
        recorder.observe(&session("a", "running"), at(42));
        let late = recorder.copy(at(50), &[]);
        assert_eq!(calls(&late, "Read", false), 2);
        for (name, value) in series(&after) {
            assert!(series(&late)[&name] >= value, "{name}");
        }
        assert!(late.tool_calls.keys().all(|(k, _, _)| k.session.is_none()));
    }

    #[test]
    fn a_state_no_agent_is_in_any_more_is_zero() {
        let recorder = recorder();
        recorder.observe(&session("a", "preparing"), at(0));
        recorder.observe(&session("a", "running"), at(1));
        let got = copy(&recorder, 2);
        assert_eq!(got.agents[&(key(&got), S::Preparing)], 0);
        assert_eq!(got.agents[&(key(&got), S::Working)], 1);
        let gone = recorder.copy(at(3), &[]);
        assert_eq!(gone.agents.len(), 2);
        assert!(gone.agents.values().all(|n| *n == 0));
    }

    #[test]
    fn a_clock_that_goes_back_adds_no_negative_time() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(100));
        event(&recorder, "UserPromptSubmit", json!({}), 100);
        assert_eq!(seconds(&copy(&recorder, 110), S::Working), 10.0);
        assert_eq!(seconds(&copy(&recorder, 50), S::Working), 10.0);
        event(&recorder, "Stop", json!({}), 40);
        let got = copy(&recorder, 60);
        assert_eq!(seconds(&got, S::Working), 20.0);
        assert_eq!(got.turns.values().next().unwrap().sum, 0.0);
    }

    #[test]
    fn a_renamed_agent_leaves_its_part_under_the_old_name() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        event(&recorder, "UserPromptSubmit", json!({}), 1);
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 2);
        let mut renamed = session("a", "running");
        renamed.name = "new".into();
        recorder.observe(&renamed, at(10));
        let got = recorder.copy(at(25), &["a".into()]);
        // What it did before has no name any more: with names on, rendering leaves it out, so
        // the new name's series does not begin with it and nothing is counted twice.
        let by_name: Vec<_> = got
            .time
            .iter()
            .map(|((k, _), t)| (k.session.as_ref().map(|s| s.name.clone()), t.value))
            .collect();
        assert_eq!(by_name, [(None, 10.0), (Some("new".into()), 15.0)]);
        assert!(got.tool_calls.keys().all(|(k, _, _)| k.session.is_none()));

        // Removed, it is all one again, however often it was renamed.
        let mut again = session("a", "running");
        again.name = "third".into();
        recorder.observe(&again, at(30));
        let gone = recorder.copy(at(40), &[]);
        assert_eq!(gone.time.len(), 1);
        assert_eq!(seconds(&gone, S::Working), 30.0);
        assert_eq!(calls(&gone, "Read", false), 1);
    }

    #[test]
    fn an_agent_that_moves_leaves_its_part_where_it_was() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        let mut moved = session("a", "running");
        moved.repo_path = Some("/code/web".into());
        recorder.observe(&moved, at(10));
        let got = copy(&recorder, 25);
        let by_repository: Vec<_> = got
            .time
            .iter()
            .map(|((k, _), t)| (k.repository.clone().unwrap(), k.session.is_some(), t.value))
            .collect();
        assert_eq!(
            by_repository,
            [("api".into(), false, 10.0), ("web".into(), true, 15.0)]
        );
    }

    #[test]
    fn a_copy_changes_nothing() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        event(&recorder, "UserPromptSubmit", json!({}), 1);
        assert_eq!(copy(&recorder, 10), copy(&recorder, 10));
    }

    #[test]
    fn an_unknown_event_and_an_unknown_kind_are_taken() {
        let recorder = recorder();
        for (n, kind) in AgentKind::ALL.iter().enumerate() {
            let mut session = session(&n.to_string(), "running");
            session.agent = *kind;
            recorder.observe(&session, at(0));
        }
        event(&recorder, "SomethingNew", json!("not an object"), 1);
        event(&recorder, "PostToolUse", Value::Null, 2);
        event(&recorder, "SubagentStart", json!({"agent_type": 7}), 3);
        let got = recorder.copy(at(4), &["0".into(), "1".into(), "a".into()]);
        assert_eq!(calls(&got, OTHER_NAME, false), 1);
        assert_eq!(got.subagents.len(), 1);
        assert_eq!(got.time.len(), AgentKind::ALL.len());
    }

    #[test]
    fn no_sum_falls_when_agents_with_odd_fractions_are_removed() {
        let odd = |micros: i64| at(0) + chrono::TimeDelta::microseconds(micros);
        let recorder = recorder();
        let ids: Vec<String> = (0..60).map(|n| format!("agent-{n}")).collect();
        for (n, id) in (0i64..).zip(&ids) {
            let from = n * 104_729 + 7;
            recorder.observe(&session(id, "running"), odd(from));
            let mut waits = waiting(id, "terminal", false);
            recorder.observe(&waits, odd(from + 333_337 * (n + 1)));
            waits.state = SessionState::Running;
            waits.waiting_reason = None;
            recorder.observe(&waits, odd(from + 1_000_003 * (n + 1)));
        }
        let now = odd(100_000_111);
        let mut before = series(&recorder.copy(now, &ids));
        for gone in 1..=ids.len() {
            let after = series(&recorder.copy(now, &ids[gone..]));
            for (name, value) in &before {
                let thousandths = |v: f64| (v * 1000.0).round();
                assert!(thousandths(after[name]) >= thousandths(*value), "{name}");
                assert!(
                    (value * 1000.0 - thousandths(*value)).abs() < 1e-6,
                    "{name}: {value}"
                );
            }
            before = after;
        }
    }

    #[test]
    fn looks_between_milliseconds_lose_no_time() {
        let odd = |micros: i64| at(0) + chrono::TimeDelta::microseconds(micros);
        let recorder = recorder();
        recorder.observe(&session("a", "running"), odd(0));
        for n in 1..=1000 {
            recorder.copy(odd(n * 1_700), &["a".into()]);
            recorder.observe(&session("a", "running"), odd(n * 1_700 + 400));
        }
        let got = recorder.copy(odd(2_000_000), &["a".into()]);
        assert_eq!(seconds(&got, S::Working), 2.0);
    }

    #[test]
    fn a_look_taken_just_before_an_observe_counts_nothing_twice() {
        let millis = |ms: i64| at(0) + chrono::TimeDelta::milliseconds(ms);
        let recorder = recorder();
        recorder.observe(&session("a", "running"), millis(0));
        recorder.observe(&session("a", "running"), millis(10_500));
        recorder.copy(millis(10_000), &["a".into()]);
        let got = recorder.copy(millis(20_000), &["a".into()]);
        assert_eq!(seconds(&got, S::Working), 20.0);
    }

    #[test]
    fn an_agent_seen_after_the_list_was_read_is_not_folded() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(10));
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 11);
        // Both are not older than the look, which does not list it.
        for now in [10, 11] {
            let got = recorder.copy(at(now), &[]);
            assert!(key(&got).session.is_some(), "at {now}");
        }
        let got = recorder.copy(at(12), &[]);
        assert!(key(&got).session.is_none());

        recorder.observe(&session("b", "running"), at(20));
        event(&recorder, "SessionStart", json!({}), 30);
        recorder.observe(&session("a", "running"), at(30));
        event(&recorder, "SomethingNew", json!({}), 40);
        let got = recorder.copy(at(40), &[]);
        assert!(got.agents.keys().any(|(k, _)| k.session.is_some()));
    }

    #[test]
    fn a_limit_stop_is_no_wait() {
        let recorder = recorder();
        let mut stopped = waiting("a", "question", false);
        stopped.limit_stop = limited("a", "running").limit_stop;
        recorder.observe(&session("a", "running"), at(0));
        recorder.observe(&waiting("a", "question", false), at(10));
        recorder.observe(&stopped, at(15));
        recorder.observe(&stopped, at(100));
        let got = copy(&recorder, 100);
        let wait = &got.waits[&(key(&got), WaitReason::YourTurn)];
        assert_eq!((wait.count, wait.sum), (1, 5.0));

        recorder.observe(&waiting("a", "question", false), at(200));
        recorder.observe(&session("a", "running"), at(207));
        let got = copy(&recorder, 210);
        let wait = &got.waits[&(key(&got), WaitReason::YourTurn)];
        assert_eq!((wait.count, wait.sum), (2, 12.0));

        // A stop that begins while it works opens none.
        recorder.observe(&stopped, at(220));
        recorder.observe(&session("a", "running"), at(230));
        assert_eq!(copy(&recorder, 240).waits.values().next().unwrap().count, 2);
    }

    #[test]
    fn the_wait_that_core_shows_just_before_a_limit_stop_is_none() {
        // As the engine tells it after a `StopFailure`: waiting first, the stop a moment later.
        let recorder = recorder();
        let mut stopped = waiting("a", "question", false);
        stopped.limit_stop = limited("a", "running").limit_stop;
        recorder.observe(&session("a", "running"), at(0));
        recorder.observe(&waiting("a", "question", false), at(10));
        let moment = at(10) + chrono::TimeDelta::milliseconds(4);
        recorder.observe(&stopped, moment);
        recorder.observe(&session("a", "running"), at(100));
        assert!(copy(&recorder, 100).waits.is_empty());
    }

    #[test]
    fn the_agents_own_end_drops_an_open_turn() {
        for (end, payload, turns) in [
            ("SessionEnd", json!({}), 0),
            ("SessionEnd", json!({"agent_id": "s"}), 1),
            ("SessionStart", json!({}), 1),
        ] {
            let recorder = recorder();
            recorder.observe(&session("a", "running"), at(0));
            event(&recorder, "UserPromptSubmit", json!({}), 1);
            event(&recorder, end, payload, 2);
            event(&recorder, "Stop", json!({}), 3);
            assert_eq!(copy(&recorder, 4).turns.len(), turns, "{end}");
        }
    }

    #[test]
    fn a_long_name_is_cut_at_200_characters() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        let long = "é".repeat(300);
        event(&recorder, "PostToolUse", json!({ "tool_name": long }), 1);
        event(&recorder, "SubagentStart", json!({ "agent_type": long }), 1);
        let got = copy(&recorder, 2);
        assert_eq!(calls(&got, &"é".repeat(200), false), 1);
        assert_eq!(got.subagents[&(key(&got), "é".repeat(200))].value, 1);
    }

    #[test]
    fn a_stop_after_the_turn_ended_records_no_other_turn() {
        for end in ["Interrupt", "StopFailure"] {
            let recorder = recorder();
            recorder.observe(&session("a", "running"), at(0));
            event(&recorder, "UserPromptSubmit", json!({}), 1);
            event(&recorder, end, json!({}), 5);
            event(&recorder, "Stop", json!({}), 9);
            let got = copy(&recorder, 10);
            assert_eq!(got.turns.len(), 1, "{end}");
            assert!(!got.turns.contains_key(&(key(&got), TurnOutcome::Ok)));
            assert_eq!(got.turn_tool_calls[&key(&got)].count, 1);
        }
    }

    #[test]
    fn a_message_while_the_agent_waits_begins_a_turn_and_leaves_the_wait() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        recorder.observe(&waiting("a", "question", false), at(10));
        event(&recorder, "UserPromptSubmit", json!({}), 20);
        recorder.observe(&session("a", "running"), at(25));
        event(&recorder, "Stop", json!({}), 50);
        let got = copy(&recorder, 60);
        assert_eq!(got.waits[&(key(&got), WaitReason::YourTurn)].sum, 15.0);
        assert_eq!(got.turns[&(key(&got), TurnOutcome::Ok)].sum, 30.0);
    }

    #[test]
    fn a_question_that_appears_during_a_wait_is_its_reason() {
        let recorder = recorder();
        recorder.observe(&session("a", "running"), at(0));
        recorder.observe(&waiting("a", "terminal", false), at(10));
        recorder.observe(&waiting("a", "question", true), at(20));
        recorder.observe(&session("a", "running"), at(30));
        let got = copy(&recorder, 40);
        assert_eq!(got.waits.len(), 1);
        assert_eq!(got.waits[&(key(&got), WaitReason::Question)].sum, 20.0);
    }

    #[test]
    fn a_poisoned_lock_stops_nothing() {
        let recorder = recorder();
        let poison = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _inner = recorder.inner.lock().unwrap();
            panic!("poisons the lock");
        }));
        assert!(poison.is_err() && recorder.inner.is_poisoned());
        recorder.observe(&session("a", "running"), at(0));
        event(&recorder, "PostToolUse", json!({"tool_name": "Read"}), 1);
        let got = copy(&recorder, 5);
        assert_eq!(seconds(&got, S::Working), 5.0);
        assert_eq!(calls(&got, "Read", false), 1);
    }
}
