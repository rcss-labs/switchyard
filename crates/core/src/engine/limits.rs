//! The limits of the owner's plans, as the tools themselves tell them: Claude Code to its status
//! line, Codex in its logs. Nothing is estimated from tokens. Only when the owner switched it on,
//! an app types one line into an agent that a limit had stopped.

use super::kinds::{can, limit_kinds};
use super::on_limit::{AtLimit, Typing};
use super::questions::agent_of;
use super::wind_down::{is_wind_down, Typed};
use super::*;
use chrono::{Local, TimeDelta};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use switchyard_proto::{
    AgentKind, HookEvent, LimitOutlook, LimitSource, LimitStop, LimitWait, LimitWindow,
    LimitWindowId, Limits, NoticeKind, ProgramSource, StatusLineReport, Step, TerminalStatus,
    TerminalTyped, ToolLimits, WaitingReason, LOCAL_HOST, NOT_TYPED_NO_MARK, TYPE_LIMIT_RESET,
};
use switchyard_runner::ops::{OpResult, NEEDS_UPDATE};
use switchyard_usage::CodexLimits;

/// What Switchyard types, when the owner switched that on.
const CONTINUE: &str = "Continue where you stopped.";
const MOST_IN_A_ROW: u32 = 3;
/// After the reset.
const CONTINUE_AFTER: TimeDelta = TimeDelta::minutes(1);
/// Claude Code goes on by itself; it gets this long first.
const CLAUDE_FIRST: TimeDelta = TimeDelta::minutes(3);
pub(super) const BETWEEN_AGENTS: TimeDelta = TimeDelta::seconds(20);
/// The app answers a `terminal_type` within this, or it did not type.
const ANSWER_WITHIN: TimeDelta = TimeDelta::seconds(30);
/// A log written this long after a limit stopped the agent says that it went on.
const WENT_ON: TimeDelta = TimeDelta::minutes(1);
/// A reset may be this much further away than its window is long: clocks differ.
const RESET_SLACK: TimeDelta = TimeDelta::minutes(5);
/// A figure is kept this often, for a day.
const SAMPLE: TimeDelta = TimeDelta::minutes(5);
const KEPT: TimeDelta = TimeDelta::hours(24);
/// The speed is the rise over this long, and needs two figures at least this far apart.
const SPEED_OVER: TimeDelta = TimeDelta::minutes(30);
const SPEED_SPAN: TimeDelta = TimeDelta::minutes(10);
const NEARLY_FULL: f64 = 90.0;
const FULL_SOON: TimeDelta = TimeDelta::minutes(30);
/// `limits_changed` no more often than this.
const BETWEEN_EVENTS: TimeDelta = TimeDelta::seconds(30);
/// Codex's logs are read this often, and oftener while an agent of it works.
const CODEX_IDLE: TimeDelta = TimeDelta::minutes(5);
const CODEX_BUSY: TimeDelta = TimeDelta::seconds(15);
const HOST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const FIVE_HOURS: u32 = 300;
const WEEK: u32 = 7 * 24 * 60;
/// A window used this far is full.
const FULL: f64 = 99.5;
/// A limit that no reset is known of counts this long from the stop.
const GUESS: TimeDelta = TimeDelta::hours(5);
/// A reset of a window of unsaid length is believed this far ahead: the longest is a year.
const FURTHEST_UNSAID: TimeDelta = TimeDelta::days(366);
/// Claude's log is read again this often while its reset is not known.
const LOG_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

#[derive(Default, Clone, serde::Serialize, Deserialize)]
struct Figure {
    used: f64,
    resets_at: Option<DateTime<Utc>>,
    as_of: DateTime<Utc>,
    history: Vec<(DateTime<Utc>, f64)>,
}

#[derive(Clone, serde::Serialize, Deserialize)]
struct Tool {
    agent: AgentKind,
    host: String,
    source: LimitSource,
    plan: Option<String>,
    problem: Option<String>,
    credits: Option<bool>,
    continues_itself: bool,
    windows: BTreeMap<u32, Figure>,
}

impl Tool {
    fn new(agent: AgentKind, host: &str) -> Self {
        Self {
            agent,
            host: host.into(),
            source: LimitSource::None,
            plan: None,
            problem: None,
            credits: None,
            continues_itself: false,
            windows: BTreeMap::new(),
        }
    }

    fn take(
        &mut self,
        minutes: u32,
        used: f64,
        resets_at: Option<DateTime<Utc>>,
        as_of: DateTime<Utc>,
        stamped: bool,
    ) {
        // What cannot be is not told.
        let length = TimeDelta::minutes(minutes.into());
        let too_far = |at: DateTime<Utc>| minutes > 0 && at - as_of > length + RESET_SLACK;
        if !(0.0..=100.0).contains(&used) || resets_at.is_some_and(too_far) {
            return;
        }
        let known = self.windows.contains_key(&minutes);
        let figure = self.windows.entry(minutes).or_default();
        let same = match (figure.resets_at, resets_at) {
            (Some(a), Some(b)) => same_reset(a, b),
            (a, b) => a == b,
        };
        if !same {
            // An older log does not take back a newer window.
            if figure.resets_at > resets_at {
                return;
            }
            *figure = Figure::default();
        }
        // Within one window the figure only rises; an idle agent repeats an old one.
        if known && same && used < figure.used {
            return;
        }
        // The same figure again is new only when its source says when it was made (`stamped`).
        if known && same && used == figure.used && !(stamped && as_of > figure.as_of) {
            return;
        }
        figure.used = used;
        figure.resets_at = resets_at;
        figure.as_of = as_of;
        if figure
            .history
            .last()
            .is_none_or(|(at, _)| as_of - *at >= SAMPLE)
        {
            figure.history.push((as_of, used));
            figure.history.retain(|(at, _)| as_of - *at <= KEPT);
        }
    }
}

fn same_reset(a: DateTime<Utc>, b: DateTime<Utc>) -> bool {
    (a - b).abs() <= TimeDelta::minutes(1)
}

fn window_id(minutes: u32) -> LimitWindowId {
    match minutes {
        FIVE_HOURS => LimitWindowId::FiveHours,
        WEEK => LimitWindowId::Week,
        _ => LimitWindowId::Other,
    }
}

fn shown_window(minutes: u32, figure: &Figure, now: DateTime<Utc>) -> LimitWindow {
    let passed = figure.resets_at.is_some_and(|at| at <= now);
    let mut window = LimitWindow {
        id: window_id(minutes),
        minutes,
        used_percent: (!passed).then_some(figure.used),
        resets_at: figure.resets_at,
        as_of: figure.as_of,
        full_at: None,
        outlook: LimitOutlook::Unknown,
        reached: !passed && figure.used >= 100.0,
    };
    let earlier = figure
        .history
        .iter()
        .find(|(at, _)| figure.as_of - *at <= SPEED_OVER)
        .filter(|(at, _)| figure.as_of - *at >= SPEED_SPAN);
    let Some((at, used)) = earlier.filter(|_| !passed) else {
        return window;
    };
    window.outlook = LimitOutlook::Enough;
    let rise = figure.used - used;
    if rise >= 1.0 && figure.used < 100.0 {
        let seconds = (figure.as_of - *at).num_seconds() as f64 * (100.0 - figure.used) / rise;
        let full = figure.as_of + TimeDelta::seconds(seconds as i64);
        if figure.resets_at.is_none_or(|resets| full < resets) {
            // One that has passed is not named, and nothing else is said in its place.
            window.outlook = LimitOutlook::Unknown;
            if full > now {
                window.full_at = Some(full);
                window.outlook = LimitOutlook::FullBeforeReset;
            }
        }
    }
    window
}

/// The limit stop of an agent as it is kept, for a switch that may have to be taken back.
pub(super) type KeptStop = Stop;

#[derive(Clone, serde::Serialize, Deserialize)]
pub(super) struct Stop {
    stop: LimitStop,
    at: DateTime<Utc>,
    /// An app was asked to type, or the owner was told: nothing more is tried.
    done: bool,
    /// Something of the owner was put into the prompt line.
    #[serde(default)]
    owner_wrote: bool,
    /// The agent's program was started again since: it may still be loading, or ask something.
    #[serde(default)]
    relaunched: bool,
    /// Claude Code said that it will not go on by itself.
    own_refused: bool,
    /// When the agent last took a message.
    #[serde(default)]
    submitted_at: Option<DateTime<Utc>>,
}

/// A limit of an engine on a computer, which counts for all its agents there. The figures name no
/// account, so there is one for each computer.
#[derive(Clone, serde::Serialize, Deserialize)]
struct Spent {
    agent: AgentKind,
    host: String,
    until: DateTime<Utc>,
    /// False: nothing told the reset, and `until` is a guess.
    known: bool,
    /// How long the window is that the reset came from, in minutes; 0: not said.
    #[serde(default)]
    length: u32,
}

impl Spent {
    fn believable(&self, now: DateTime<Utc>) -> bool {
        // Further off than its window is long: the clock was set back, or the figure is bad.
        let furthest = match (self.known, self.length) {
            (false, _) => GUESS,
            (true, 0) => FURTHEST_UNSAID,
            (true, minutes) => TimeDelta::minutes(minutes.into()) + RESET_SLACK,
        };
        self.until - now <= furthest
    }

    /// Over only a while after the reset: nobody goes back too early.
    fn counts(&self, now: DateTime<Utc>) -> bool {
        self.until + CONTINUE_AFTER > now && self.believable(now)
    }
}

/// A known time takes the place of a guess, however early; else only a later time counts. One
/// that is past or not believed takes no part.
fn learn(spent: &mut Vec<Spent>, new: Spent, now: DateTime<Utc>) {
    if !new.believable(now) {
        return;
    }
    let of_it = |s: &&mut Spent| s.agent == new.agent && s.host == new.host;
    match spent.iter_mut().find(of_it) {
        None => spent.push(new),
        Some(old) => {
            let better = match (old.known, new.known) {
                (false, true) => true,
                (true, false) => false,
                _ => new.until > old.until,
            };
            if better || old.until <= now || !old.believable(now) {
                *old = new;
            }
        }
    }
}

/// A `terminal_type` that no app has answered yet.
struct Asked {
    session: String,
    name: String,
    at: DateTime<Utc>,
}

/// What a restart of Core must not forget, in a file of its own.
#[derive(Default, serde::Serialize, Deserialize)]
#[serde(default)]
struct State {
    tools: Vec<Tool>,
    stops: HashMap<String, Stop>,
    /// How often in a row each agent was continued.
    continued: HashMap<String, u32>,
    /// Notices that were said.
    told: BTreeSet<String>,
    /// The newest stop of each Codex agent that its log told.
    seen: HashMap<String, DateTime<Utc>>,
    spent: Vec<Spent>,
}

#[derive(Default)]
struct Passing {
    /// Claude Code said that it goes on now: its next message is not the owner's.
    resuming: std::collections::HashSet<String>,
    codex_read_at: Option<DateTime<Utc>>,
    published_at: Option<DateTime<Utc>>,
    changed: bool,
    /// The first `full_at` that was told: once it passes, the apps are told again.
    full_at: Option<DateTime<Utc>>,
    /// What is in the file.
    saved: Vec<u8>,
    typed_at: Option<DateTime<Utc>>,
    /// The names of the agents continued in this round.
    continued: Vec<String>,
    /// When each agent last took a message.
    submitted: HashMap<String, DateTime<Utc>>,
    /// The stopped agents whose log was asked for the reset, while their computer is there.
    log_asked: std::collections::HashSet<String>,
    /// The stops whose hooks Core has all heard since: not after a restart, nor after the
    /// agent's computer was away.
    sure: std::collections::HashSet<String>,
    /// When the reset of each stop was first seen as past.
    passed: HashMap<String, DateTime<Utc>>,
    /// By `type_id`.
    asked: HashMap<String, Asked>,
}

pub(super) struct LimitsWatch {
    file: PathBuf,
    state: Mutex<State>,
    passing: Mutex<Passing>,
    pub(super) at_limit: AtLimit,
}

impl LimitsWatch {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("limits.json");
        let state = super::own_file::read(&file);
        Self {
            file,
            state: Mutex::new(state),
            passing: Mutex::default(),
            at_limit: AtLimit::default(),
        }
    }

    /// An agent that was removed.
    pub(super) fn forget(&self, id: &str) {
        self.at_limit.forget(id);
        {
            let mut passing = self.passing.lock().unwrap();
            passing.submitted.remove(id);
            passing.sure.remove(id);
            passing.log_asked.remove(id);
            passing.passed.remove(id);
            passing.resuming.remove(id);
            passing.asked.retain(|_, asked| asked.session != id);
        }
        self.change(|state| {
            state.stops.remove(id);
            state.continued.remove(id);
            state.seen.remove(id);
        });
    }

    /// A limit has stopped this agent, and it has not gone on since.
    pub(super) fn is_stopped(&self, id: &str) -> bool {
        self.state.lock().unwrap().stops.contains_key(id)
    }

    /// Changes what is kept, writes it, and has the apps told.
    fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> T {
        let mut state = self.state.lock().unwrap();
        let done = change(&mut state);
        let text = match serde_json::to_vec(&*state) {
            Ok(text) => text,
            Err(e) => {
                tracing::warn!("limits.json not written: {e}");
                return done;
            }
        };
        let mut passing = self.passing.lock().unwrap();
        // An agent's status line often says what is known already.
        if passing.saved != text {
            if let Err(e) = super::own_file::write(&self.file, &text) {
                tracing::warn!("limits.json not saved: {e}");
            }
            passing.saved = text;
            passing.changed = true;
        }
        done
    }
}

fn tool_of<'a>(tools: &'a mut Vec<Tool>, agent: AgentKind, host: &str) -> &'a mut Tool {
    let at = tools
        .iter()
        .position(|t| t.agent == agent && t.host == host)
        .unwrap_or_else(|| {
            tools.push(Tool::new(agent, host));
            tools.len() - 1
        });
    &mut tools[at]
}

/// Of the full windows the one that resets last: its length and its reset.
fn last_full<'a>(
    windows: impl IntoIterator<Item = (&'a u32, &'a Figure)>,
    now: DateTime<Utc>,
) -> Option<(u32, DateTime<Utc>)> {
    let full = |(&minutes, f): (&u32, &Figure)| {
        let at = f.resets_at.filter(|&at| f.used >= FULL && at > now)?;
        Some((minutes, at))
    };
    windows
        .into_iter()
        .filter_map(full)
        .max_by_key(|&(_, at)| at)
}

/// A guess ends when a figure from after its stop shows a window that began after it, and none
/// is full.
fn end_guesses(spent: &mut Vec<Spent>, tools: &[Tool], now: DateTime<Utc>) {
    spent.retain(|s| {
        let of_it = |t: &&Tool| t.agent == s.agent && t.host == s.host;
        let Some(tool) = tools.iter().find(of_it).filter(|_| !s.known) else {
            return true;
        };
        let stopped = s.until - GUESS;
        let began_since = tool.windows.iter().any(|(&minutes, f)| {
            let length = TimeDelta::minutes(minutes.into());
            minutes > 0 && f.as_of > stopped && f.resets_at.is_some_and(|at| at - length > stopped)
        });
        !began_since || last_full(&tool.windows, now).is_some()
    });
}

/// The window that a stopped agent waits for, once the figures say which is full. What is full
/// or stopped is also noted for its computer.
fn resolve(state: &mut State, hosts: &HashMap<String, String>, now: DateTime<Utc>) {
    let State {
        tools,
        stops,
        spent,
        ..
    } = state;
    end_guesses(spent, tools, now);
    let mut note = |agent, host: &str, full: Option<(u32, DateTime<Utc>)>| {
        if let Some((length, until)) = full {
            let new = Spent {
                agent,
                host: host.into(),
                until,
                known: true,
                length,
            };
            learn(spent, new, now);
        }
    };
    // With bought credits Codex works on at a full window.
    for tool in tools.iter().filter(|t| t.credits != Some(true)) {
        note(tool.agent, &tool.host, last_full(&tool.windows, now));
    }
    for (session, stop) in stops {
        let Some(host) = hosts.get(session) else {
            continue;
        };
        // A stopped agent's own computer says it, credits or not. Another's figures do not.
        let own = |t: &&Tool| t.agent == stop.stop.agent && t.host == *host;
        if let Some(tool) = tools.iter().find(own) {
            // Only of windows that ran when it stopped: a later one says nothing of this stop.
            let ran = |(&minutes, f): &(&u32, &Figure)| {
                let length = TimeDelta::minutes(minutes.into());
                minutes == 0
                    || f.resets_at
                        .is_some_and(|at| at - length <= stop.at + RESET_SLACK)
            };
            let full = last_full(tool.windows.iter().filter(ran), now);
            note(stop.stop.agent, host, full);
        }
        if stop.stop.resets_at.is_some() {
            continue;
        }
        let full = tools
            .iter()
            .filter(|t| t.agent == stop.stop.agent && (t.host == *host || t.host == LOCAL_HOST))
            .flat_map(|t| &t.windows)
            .filter(|&(minutes, f)| last_full([(minutes, f)], now).is_some())
            // Every full window has to reset.
            .max_by_key(|(_, f)| f.resets_at);
        if let Some((minutes, figure)) = full {
            stop.stop.window = Some(window_id(*minutes));
            stop.stop.resets_at = figure.resets_at;
        }
    }
}

fn delay(stop: &Stop) -> TimeDelta {
    match stop.stop.agent {
        // Claude can go on by itself, so it is given longer before Switchyard does it.
        AgentKind::Claude if !stop.own_refused => CLAUDE_FIRST,
        AgentKind::Claude | AgentKind::Codex | AgentKind::Opencode => CONTINUE_AFTER,
    }
}

pub(super) fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%H:%M").to_string()
}

fn tool_name(agent: AgentKind) -> &'static str {
    switchyard_proto::kinds::of(agent).name
}

fn window_name(minutes: u32) -> String {
    match window_id(minutes) {
        LimitWindowId::FiveHours => "5 hours".into(),
        LimitWindowId::Week => "week".into(),
        LimitWindowId::Other => format!("{minutes} minutes"),
    }
}

/// Reads until the log names a reset, or one is told otherwise. A Runner too old to read the
/// log is asked once.
async fn ask_until_known<F>(
    mut read: impl FnMut() -> F,
    told: impl Fn() -> bool,
) -> Option<DateTime<Utc>>
where
    F: std::future::Future<Output = OpResult<Option<DateTime<Utc>>>>,
{
    let mut can_read = true;
    loop {
        if can_read {
            match read().await {
                Ok(Some(until)) => return Some(until),
                Err(e) if e.0 == NEEDS_UPDATE => can_read = false,
                _ => {}
            }
        }
        if told() {
            return None;
        }
        tokio::time::sleep(LOG_AGAIN).await;
    }
}

impl Engine {
    fn limit_hosts(&self) -> HashMap<String, String> {
        let sessions = self.store.list_sessions().unwrap_or_default();
        sessions.into_iter().map(|s| (s.id, s.host)).collect()
    }

    /// `hook.status_line`.
    pub(super) fn limits_status_line(&self, report: StatusLineReport) -> ApiResult {
        let session = self.session(&report.session_id)?;
        if !can(session.agent).limits {
            return empty();
        }
        let now = self.now();
        let hosts = self.limit_hosts();
        self.limits.change(|state| {
            let tool = tool_of(&mut state.tools, AgentKind::Claude, &session.host);
            tool.problem = report.problem;
            tool.continues_itself = report.auto_continue;
            for (name, minutes) in [("five_hour", FIVE_HOURS), ("seven_day", WEEK)] {
                let window = &report.rate_limits[name];
                let Some(used) = window["used_percentage"].as_f64() else {
                    continue;
                };
                let resets_at = window["resets_at"]
                    .as_i64()
                    .and_then(|s| DateTime::from_timestamp(s, 0));
                tool.source = LimitSource::StatusLine;
                tool.take(minutes, used, resets_at, now, false);
            }
            resolve(state, &hosts, now);
        });
        self.limit_notices();
        empty()
    }

    fn take_codex(&self, host: &str, limits: CodexLimits) {
        let hosts = self.limit_hosts();
        let now = self.now();
        self.limits.change(|state| {
            let tool = tool_of(&mut state.tools, AgentKind::Codex, host);
            tool.source = LimitSource::Log;
            tool.problem = None;
            tool.plan = limits.plan;
            tool.credits = limits.credits;
            for window in limits.windows {
                let as_of = limits.as_of.min(now);
                tool.take(
                    window.minutes,
                    window.used_percent,
                    window.resets_at,
                    as_of,
                    true,
                );
            }
            resolve(state, &hosts, now);
        });
        self.limit_notices();
    }

    /// What one hook event of an agent says about limits.
    pub(super) fn watch_limits(&self, session: &Session, event: &HookEvent) {
        // An engine that was started by itself has begun.
        if agent_of(&event.payload).is_none() {
            self.limits.at_limit.heard(&session.id);
        }
        // Of every engine: a switch asks the app about the prompt line since this.
        if event.event == "UserPromptSubmit" && agent_of(&event.payload).is_none() {
            let now = self.now();
            let mut passing = self.limits.passing.lock().unwrap();
            passing.submitted.insert(session.id.clone(), now);
            drop(passing);
            self.keep_submitted(&session.id, now);
        }
        if !can(session.agent).limits || agent_of(&event.payload).is_some() {
            return;
        }
        let id = session.id.as_str();
        match event.event.as_str() {
            // It works, or its turn ended well: it went on, whoever made it.
            "PostToolUse" | "PostToolUseFailure" | "Stop" => self.end_limit_stop(id),
            "StopFailure" if event.payload["error"] == "rate_limit" => {
                self.stopped_for_limit(session, self.now());
            }
            "Notification" => {
                let kind = event.payload["notification_type"].as_str();
                match kind {
                    Some("quota_auto_resume_fired") => {
                        let mut passing = self.limits.passing.lock().unwrap();
                        passing.resuming.insert(id.to_string());
                    }
                    Some("quota_auto_resume_stale" | "quota_auto_resume_disabled") => {
                        self.limits.change(|state| {
                            if let Some(stop) = state.stops.get_mut(id) {
                                stop.own_refused = true;
                            }
                        });
                    }
                    _ => {}
                }
            }
            "UserPromptSubmit" => {
                let resumed = self.limits.passing.lock().unwrap().resuming.remove(id);
                let prompt = &event.payload["prompt"];
                let ours = *prompt == CONTINUE || prompt.as_str().is_some_and(is_wind_down);
                let owners = !resumed && !ours;
                let known = {
                    let state = self.limits.state.lock().unwrap();
                    state.stops.contains_key(id) || state.continued.contains_key(id)
                };
                if known {
                    self.limits.change(|state| {
                        state.stops.remove(id);
                        if owners {
                            state.continued.remove(id);
                        }
                    });
                    let _ = self.update_session(id, |_| true);
                }
            }
            _ => {}
        }
    }

    /// When the agent last took a message, as far as this Core has heard.
    pub(super) fn last_submitted(&self, id: &str) -> Option<DateTime<Utc>> {
        let heard = self
            .limits
            .passing
            .lock()
            .unwrap()
            .submitted
            .get(id)
            .copied();
        heard.or_else(|| self.kept_submitted(id))
    }

    /// Something of the owner waits at the agent's prompt, unsent: a line that Switchyard types
    /// would send it along.
    pub(super) fn limits_owner_wrote(&self, id: &str) {
        if !self.limits.state.lock().unwrap().stops.contains_key(id) {
            return;
        }
        self.limits.change(|state| {
            if let Some(stop) = state.stops.get_mut(id) {
                stop.owner_wrote = true;
            }
        });
    }

    /// A run of the agent began.
    pub(super) fn limits_relaunched(&self, id: &str) {
        if !self.limits.state.lock().unwrap().stops.contains_key(id) {
            return;
        }
        self.limits.change(|state| {
            if let Some(stop) = state.stops.get_mut(id) {
                stop.relaunched = true;
            }
        });
    }

    pub(super) fn end_limit_stop(&self, id: &str) {
        if !self.limits.state.lock().unwrap().stops.contains_key(id) {
            return;
        }
        self.limits.change(|state| {
            state.stops.remove(id);
        });
        let _ = self.update_session(id, |_| true);
    }

    fn stopped_for_limit(&self, session: &Session, at: DateTime<Utc>) {
        let hosts = self.limit_hosts();
        let now = self.now();
        let submitted_at = self.last_submitted(&session.id);
        {
            let mut passing = self.limits.passing.lock().unwrap();
            passing.sure.insert(session.id.clone());
            passing.passed.remove(&session.id);
        }
        let stop = self.limits.change(|state| {
            let continued = state.continued.get(&session.id).copied().unwrap_or(0);
            let stop = Stop {
                stop: LimitStop {
                    agent: session.agent,
                    window: None,
                    resets_at: None,
                    continued,
                },
                at,
                done: false,
                owner_wrote: false,
                relaunched: false,
                own_refused: false,
                submitted_at,
            };
            state.stops.insert(session.id.clone(), stop);
            resolve(state, &hosts, now);
            let stop = state.stops[&session.id].stop.clone();
            // A stop that a log dates ahead of Core's clock is one of now.
            let guess = at.min(now) + GUESS;
            if guess > now {
                let new = Spent {
                    agent: session.agent,
                    host: session.host.clone(),
                    until: guess,
                    known: false,
                    length: 0,
                };
                learn(&mut state.spent, new, now);
            }
            stop
        });
        // After the guess is kept: the round must find the engine at its limit.
        self.limits.at_limit.stopped(&session.id, at);
        let _ = self.update_session(&session.id, |_| true);
        if session.agent == AgentKind::Claude {
            let mut passing = self.limits.passing.lock().unwrap();
            passing.log_asked.insert(session.id.clone());
            drop(passing);
            self.ask_log(session.clone());
        }
        let window = stop.window.map_or(String::new(), |w| format!("{w:?}"));
        // With no reset to tell one limit from the next, the day does.
        let which = match stop.resets_at {
            Some(resets) => resets.to_rfc3339(),
            None => now.date_naive().to_string(),
        };
        let key = format!("reached|{:?}|{window}|{which}", session.agent);
        let body = match stop.resets_at {
            Some(resets) => format!("{}: new at {}", tool_name(session.agent), clock(resets)),
            None => tool_name(session.agent).to_string(),
        };
        self.say_limit(NoticeKind::LimitReached, key, "Limit reached", body);
    }

    /// When this engine's limit on this computer is over, and whether that was told or is a
    /// guess; None: it is not at one, as far as is known.
    pub(super) fn spent(&self, agent: AgentKind, host: &str) -> Option<(DateTime<Utc>, bool)> {
        let now = self.now();
        let state = self.limits.state.lock().unwrap();
        let of_it = |s: &&Spent| s.agent == agent && s.host == host && s.counts(now);
        state.spent.iter().find(of_it).map(|s| (s.until, s.known))
    }

    /// The agents that a limit stopped, the longest stopped first.
    pub(super) fn limit_stops_by_age(&self) -> Vec<(String, DateTime<Utc>)> {
        let state = self.limits.state.lock().unwrap();
        let mut all: Vec<(String, DateTime<Utc>)> = state
            .stops
            .iter()
            .map(|(id, stop)| (id.clone(), stop.at))
            .collect();
        all.sort_by_key(|(id, at)| (*at, id.clone()));
        all
    }

    /// Something of the owner is at the prompt, or the program was started again since.
    pub(super) fn owner_wrote_at_limit(&self, id: &str) -> bool {
        let state = self.limits.state.lock().unwrap();
        state
            .stops
            .get(id)
            .is_some_and(|stop| stop.owner_wrote || stop.relaunched)
    }

    /// Core has heard all of the agent since its stop: not after its computer was away.
    pub(super) fn heard_since_stop(&self, id: &str) -> bool {
        self.limits.passing.lock().unwrap().sure.contains(id)
    }

    /// As after a time in which the agent's computer was away.
    #[doc(hidden)]
    pub fn lose_sight_for_test(&self, id: &str) {
        self.limits.passing.lock().unwrap().sure.remove(id);
    }

    pub(super) fn hear_again(&self, id: &str) {
        let mut passing = self.limits.passing.lock().unwrap();
        passing.sure.insert(id.to_string());
    }

    pub(super) fn kept_stop(&self, id: &str) -> Option<KeptStop> {
        self.limits.state.lock().unwrap().stops.get(id).cloned()
    }

    pub(super) fn restore_stop(&self, id: &str, stop: KeptStop) {
        self.limits.change(|state| {
            state.stops.insert(id.to_string(), stop);
        });
        let _ = self.update_session(id, |_| true);
    }

    /// The limit of a waiting agent is over, though its stop may name no reset.
    pub(super) fn reset_is_past(&self, id: &str) {
        let now = self.now();
        let mut passing = self.limits.passing.lock().unwrap();
        if !passing.passed.contains_key(id) {
            passing.passed.insert(id.to_string(), now);
            passing.changed = true;
        }
    }

    /// Claude Code's limit event names no time: it is read from the end of its log, which may be
    /// written a little later, and else the status line of the failed turn is waited for. One
    /// limit of time holds for all of it. Codex's log tells both at once.
    pub(super) async fn learn_reset(&self, session: &Session) {
        if session.agent != AgentKind::Claude {
            return;
        }
        let read = || self.reset_in_log(session);
        let told = || matches!(self.spent(session.agent, &session.host), Some((_, true)));
        let asked = ask_until_known(read, told);
        let Ok(Some(until)) = tokio::time::timeout(HOST_TIMEOUT, asked).await else {
            return;
        };
        let new = Spent {
            agent: session.agent,
            host: session.host.clone(),
            until,
            known: true,
            length: WEEK,
        };
        let now = self.now();
        self.limits
            .change(|state| learn(&mut state.spent, new, now));
    }

    /// `learn_reset` in the background, ended when Core stops.
    fn ask_log(&self, session: Session) {
        let engine = self.arc();
        let mut stop = self.stop.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = engine.learn_reset(&session) => {}
                _ = stop.wait_for(|stopped| *stopped) => {}
            }
        });
    }

    /// Asks once more for the Claude agents that only a guess is known for: when Core starts, and
    /// when their computer is back.
    fn ask_logs_for_guesses(&self) {
        let stopped: Vec<String> = {
            let state = self.limits.state.lock().unwrap();
            let claude = state
                .stops
                .iter()
                .filter(|(_, s)| s.stop.agent == AgentKind::Claude);
            claude.map(|(id, _)| id.clone()).collect()
        };
        for id in stopped {
            let Ok(session) = self.session(&id) else {
                continue;
            };
            let there = self.host_connected(&session.host);
            {
                let mut passing = self.limits.passing.lock().unwrap();
                if !there {
                    passing.log_asked.remove(&id);
                    continue;
                }
                if !passing.log_asked.insert(id) {
                    continue;
                }
            }
            if matches!(self.spent(session.agent, &session.host), Some((_, false))) {
                self.ask_log(session);
            }
        }
    }

    /// Only a time that is still to come.
    async fn reset_in_log(&self, session: &Session) -> OpResult<Option<DateTime<Utc>>> {
        let Ok(workspace) = self.workspace(&session.host) else {
            return Ok(None);
        };
        // Claude's first conversation has the agent's own id.
        let conversation = session.conversation_id.as_ref().unwrap_or(&session.id);
        let read = workspace.claude_reset(conversation).await?;
        let now = self.now();
        Ok(read.filter(|&at| at > now))
    }

    /// Codex tells no hook of its limit, so its log is looked at when it leaves by itself.
    pub(super) async fn read_codex_log_of(&self, session: &Session) {
        let Some(conversation) = session.conversation_id.clone() else {
            return;
        };
        let Ok(workspace) = self.workspace(&session.host) else {
            return;
        };
        let asked = workspace.limits(vec![(session.id.clone(), conversation)]);
        let Ok(Ok(read)) = tokio::time::timeout(HOST_TIMEOUT, asked).await else {
            return;
        };
        if let Some(codex) = read.codex {
            self.take_codex(&session.host, codex);
        }
        for (id, at) in read.stopped {
            self.codex_stopped(&id, at);
        }
    }

    /// Once for each key.
    fn say_limit(&self, kind: NoticeKind, key: String, title: &str, body: String) {
        let new = self.limits.change(|state| state.told.insert(key));
        if new && self.settings().limit_notices {
            self.publish_limit_notice(kind, title, body);
        }
    }

    fn publish_limit_notice(&self, kind: NoticeKind, title: &str, body: String) {
        self.bus.publish(&Event::Notice {
            kind,
            title: title.into(),
            body,
            session_id: None,
            connector: None,
            question_id: None,
        });
    }

    fn limit_notices(&self) {
        let now = self.now();
        let mut near = Vec::new();
        for tool in &self.limits.state.lock().unwrap().tools {
            for (minutes, figure) in &tool.windows {
                let window = shown_window(*minutes, figure, now);
                // A speed that was measured a while ago says nothing of now.
                let fresh = now - figure.as_of <= SPEED_SPAN;
                let soon = fresh && window.full_at.is_some_and(|at| at - now <= FULL_SOON);
                let full = window
                    .used_percent
                    .is_some_and(|u| (NEARLY_FULL..100.0).contains(&u));
                if !soon && !full {
                    continue;
                }
                let key = format!(
                    "near|{:?}|{}|{minutes}|{:?}",
                    tool.agent, tool.host, figure.resets_at
                );
                let mut body = format!("{}, {}", tool_name(tool.agent), window_name(*minutes));
                if let Some(at) = window.full_at {
                    body.push_str(&format!(": full at {}", clock(at)));
                }
                if let Some(at) = figure.resets_at {
                    body.push_str(&format!(", new at {}", clock(at)));
                }
                near.push((key, body));
            }
        }
        for (key, body) in near {
            self.say_limit(NoticeKind::LimitNear, key, "Limit nearly reached", body);
        }
    }

    pub(super) fn show_limit_stop_on(&self, session: &mut Session) {
        let working = !is_over(session.state);
        let state = self.limits.state.lock().unwrap();
        session.limit_stop = state
            .stops
            .get(&session.id)
            .filter(|_| working)
            .map(|s| s.stop.clone());
    }

    fn limits_now(&self) -> Limits {
        let now = self.now();
        let sessions = self.store.list_sessions().unwrap_or_default();
        let working: BTreeSet<&str> = sessions
            .iter()
            .filter(|s| !is_over(s.state))
            .map(|s| s.id.as_str())
            .collect();
        let state = self.limits.state.lock().unwrap();
        let mut tools = Vec::new();
        for agent in limit_kinds() {
            let mut known: Vec<&Tool> = state.tools.iter().filter(|t| t.agent == agent).collect();
            // This computer first: a host with the same reset times has the same login.
            known.sort_by_key(|t| (t.host != LOCAL_HOST, t.host.clone()));
            let empty = Tool::new(agent, LOCAL_HOST);
            if known.first().is_none_or(|t| t.host != LOCAL_HOST) {
                known.insert(0, &empty);
            }
            let mut rows: Vec<(Tool, bool)> = Vec::new();
            for tool in known {
                let mut own = tool.clone();
                own.windows.clear();
                for (minutes, figure) in &tool.windows {
                    let other = rows.iter_mut().find_map(|(row, _)| {
                        let theirs = row.windows.get_mut(minutes)?;
                        let same = same_reset(theirs.resets_at?, figure.resets_at?);
                        same.then_some(theirs)
                    });
                    match other {
                        Some(theirs) if figure.used > theirs.used => *theirs = figure.clone(),
                        Some(_) => {}
                        None => {
                            own.windows.insert(*minutes, figure.clone());
                        }
                    }
                }
                let local = own.host == LOCAL_HOST;
                if local || !own.windows.is_empty() || own.problem.is_some() {
                    rows.push((own, local));
                }
            }
            tools.extend(rows.into_iter().map(|(tool, local)| {
                let mut windows: Vec<LimitWindow> = tool
                    .windows
                    .iter()
                    .map(|(minutes, figure)| shown_window(*minutes, figure, now))
                    .collect();
                // An agent stopped, and no figure says of which window.
                let stopped = state
                    .stops
                    .iter()
                    .filter(|(id, s)| s.stop.agent == agent && working.contains(id.as_str()))
                    .map(|(_, s)| s);
                for stop in stopped.filter(|_| local) {
                    let at = windows.iter().position(|w| Some(w.id) == stop.stop.window);
                    if let Some(window) = at.map(|at| &mut windows[at]) {
                        window.reached |= window.used_percent.is_some();
                    } else if windows.iter().all(|w| !w.reached) {
                        windows.push(LimitWindow {
                            id: LimitWindowId::Other,
                            minutes: 0,
                            used_percent: None,
                            resets_at: None,
                            as_of: stop.at,
                            full_at: None,
                            outlook: LimitOutlook::Unknown,
                            reached: true,
                        });
                    }
                }
                ToolLimits {
                    agent,
                    host: (!local).then(|| tool.host.clone()),
                    plan: tool.plan,
                    source: tool.source,
                    problem: tool.problem,
                    credits: tool.credits,
                    continues_itself: tool.continues_itself,
                    windows,
                }
            }));
        }
        let passed = self.limits.passing.lock().unwrap().passed.clone();
        let mut waiting: Vec<LimitWait> = state
            .stops
            .iter()
            .filter(|(id, _)| working.contains(id.as_str()))
            .map(|(id, stop)| LimitWait {
                session_id: id.clone(),
                continues_at: stop
                    .stop
                    .resets_at
                    .filter(|_| {
                        !stop.done
                            && !stop.owner_wrote
                            && !stop.relaunched
                            && stop.stop.continued < MOST_IN_A_ROW
                    })
                    .map(|at| passed.get(id).copied().unwrap_or(at) + delay(stop)),
            })
            .collect();
        waiting.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        Limits {
            tools,
            waiting,
            suggested_agent: None,
        }
    }

    /// The tool with clearly more left, when the owner wants it chosen for new agents.
    fn suggested_agent(&self, limits: &Limits) -> Option<AgentKind> {
        if !self.settings().suggest_agent_by_limits {
            return None;
        }
        let fullest = |agent| {
            let tool = limits
                .tools
                .iter()
                .find(|t| t.agent == agent && t.host.is_none())?;
            let used = tool.windows.iter().filter_map(|w| w.used_percent);
            let used = used.reduce(f64::max)?;
            (self.program(agent).source != ProgramSource::Missing).then_some(used)
        };
        // Every tool's figure is needed to say that one has more left.
        let mut used = Vec::new();
        for agent in limit_kinds() {
            used.push((fullest(agent)?, agent));
        }
        used.sort_by(|a, b| a.0.total_cmp(&b.0));
        match used[..] {
            [(least, agent), (next, _), ..] if next - least >= 10.0 => Some(agent),
            _ => None,
        }
    }

    pub(super) async fn limits_get(&self) -> ApiResult {
        let engine = self.arc();
        let limits = tokio::task::spawn_blocking(move || {
            let mut limits = engine.limits_now();
            limits.suggested_agent = engine.suggested_agent(&limits);
            limits
        });
        to_value(&limits.await.map_err(internal)?)
    }

    /// Reads Codex's logs, here and on the hosts that have its agents, when that is due.
    async fn read_codex_limits(&self) {
        let now = self.now();
        let sessions: Vec<Session> = self
            .store
            .list_sessions()
            .unwrap_or_default()
            .into_iter()
            .filter(|s| {
                // A paused Codex engine is an agent of its host too, so its logs are read.
                let has_codex = s.agent == AgentKind::Codex
                    || s.engines.iter().any(|tab| tab.agent == AgentKind::Codex);
                has_codex && !is_over(s.state)
            })
            .collect();
        {
            let mut passing = self.limits.passing.lock().unwrap();
            let every = match sessions.is_empty() {
                true => CODEX_IDLE,
                false => CODEX_BUSY,
            };
            if passing.codex_read_at.is_some_and(|at| now - at < every) {
                return;
            }
            passing.codex_read_at = Some(now);
        }
        let mut hosts: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
        hosts.entry(LOCAL_HOST).or_default();
        for session in &sessions {
            let agents = hosts.entry(&session.host).or_default();
            // Only the working engine's conversation is asked: a stop found in a paused one's log
            // would be taken for the session's.
            if let (AgentKind::Codex, Some(conversation)) =
                (session.agent, &session.conversation_id)
            {
                agents.push((session.id.clone(), conversation.clone()));
            }
        }
        for (host, agents) in hosts {
            if !self.host_connected(host) {
                continue;
            }
            let Ok(workspace) = self.workspace(host) else {
                continue;
            };
            match tokio::time::timeout(HOST_TIMEOUT, workspace.limits(agents)).await {
                Ok(Ok(read)) => {
                    if let Some(codex) = read.codex {
                        self.take_codex(host, codex);
                    }
                    for (id, at) in read.stopped {
                        self.codex_stopped(&id, at);
                    }
                }
                Ok(Err(e)) if e.0 == switchyard_runner::ops::NEEDS_UPDATE => {
                    self.limits.change(|state| {
                        tool_of(&mut state.tools, AgentKind::Codex, host).problem = Some(e.0);
                    });
                }
                // A log that cannot be read changes nothing.
                _ => {}
            }
        }
    }

    #[doc(hidden)]
    pub fn codex_stopped_for_test(&self, id: &str) {
        self.codex_stopped(id, self.now());
    }

    /// Codex tells no hook that a limit ended its turn; its log does.
    fn codex_stopped(&self, id: &str, at: DateTime<Utc>) {
        let Ok(session) = self.session(id) else {
            return;
        };
        // Switched while the logs were read.
        if session.agent != AgentKind::Codex {
            return;
        }
        let new = {
            let state = self.limits.state.lock().unwrap();
            state.seen.get(id).is_none_or(|seen| *seen < at)
        };
        // One from before the agent's last report is of an earlier turn.
        let current = session
            .last_event_at
            .is_none_or(|heard| at >= heard - TimeDelta::seconds(5));
        if !new || !current {
            return;
        }
        self.limits
            .change(|state| state.seen.insert(id.to_string(), at));
        if session.state == SessionState::Running {
            let message = "The turn ended: a limit of the plan is reached.".to_string();
            self.set_waiting(&session, WaitingReason::Question, Some(message));
        }
        self.stopped_for_limit(&session, at);
    }

    /// Has an app type the line into the next agent that is due, if the owner wants that.
    async fn continue_after_limit(&self) {
        let now = self.now();
        self.note_passed_and_unheard(now);
        self.drop_unanswered(now);
        let mut due: Vec<(DateTime<Utc>, String)> = {
            let state = self.limits.state.lock().unwrap();
            let passing = self.limits.passing.lock().unwrap();
            state
                .stops
                .iter()
                .filter(|(_, s)| !s.done && s.stop.continued < MOST_IN_A_ROW)
                .filter_map(|(id, s)| {
                    let at = *passing.passed.get(id)? + delay(s);
                    (at <= now).then(|| (at, id.clone()))
                })
                .collect()
        };
        due.sort();
        let all_of_them = self.settings().continue_after_limit;
        due.retain(|(_, id)| match self.typing_after_limit(id) {
            Typing::AsBefore => all_of_them,
            Typing::Continue => true,
            Typing::Hold => false,
        });
        // Nothing is typed into a program that was started again, whatever it does now.
        let again: Vec<String> = {
            let state = self.limits.state.lock().unwrap();
            let relaunched = |id: &&String| state.stops.get(*id).is_some_and(|s| s.relaunched);
            due.iter()
                .map(|(_, id)| id)
                .filter(relaunched)
                .cloned()
                .collect()
        };
        for id in &again {
            if let Ok(session) = self.session(id) {
                self.leave_to_owner(id, &session.name);
            }
        }
        due.retain(|(_, id)| !again.contains(id));
        // Those that still wait at their prompt, in a terminal of an app.
        let next = due.iter().find_map(|(_, id)| {
            let session = self.session(id).ok()?;
            let waits = session.state == SessionState::WaitingOnMe
                && session.waiting_reason == Some(WaitingReason::Question)
                && !self.questions.dialog_is_open(id)
                && self.host_connected(&session.host)
                && matches!(
                    session.terminal,
                    TerminalStatus::Live | TerminalStatus::Elsewhere
                );
            let terminal = self.terminal_of(id).filter(|_| waits)?;
            Some((session, terminal))
        });
        let Some((session, (conn, client_id))) = next else {
            self.say_continued();
            return;
        };
        let id = session.id.as_str();
        let stop = self.limits.state.lock().unwrap().stops.get(id).cloned();
        let Some(stop) = stop else { return };
        if stop.owner_wrote {
            self.leave_to_owner(id, &session.name);
            return;
        }
        if !self.limits.passing.lock().unwrap().sure.contains(id) {
            match self.went_on(&session, stop.at).await {
                Some(true) => return self.end_limit_stop(id),
                Some(false) => {
                    let mut passing = self.limits.passing.lock().unwrap();
                    passing.sure.insert(id.to_string());
                }
                None => return self.leave_to_owner(id, &session.name),
            }
        }
        let type_id = uuid::Uuid::new_v4().to_string();
        {
            let passing = self.limits.passing.lock().unwrap();
            if passing.typed_at.is_some_and(|at| now - at < BETWEEN_AGENTS) {
                return;
            }
        }
        let event = Event::TerminalType {
            type_id: type_id.clone(),
            submitted_at: stop.submitted_at,
            session_id: session.id.clone(),
            client_id,
            steps: vec![Step::Paste(CONTINUE.into()), Step::Key("enter".into())],
            reason: TYPE_LIMIT_RESET.into(),
        };
        // Known before the app can answer.
        {
            let mut passing = self.limits.passing.lock().unwrap();
            let asked = Asked {
                session: session.id.clone(),
                name: session.name.clone(),
                at: now,
            };
            passing.asked.insert(type_id.clone(), asked);
        }
        if !self.bus.publish_to(conn, &event) {
            self.limits.passing.lock().unwrap().asked.remove(&type_id);
            return;
        }
        self.limits.passing.lock().unwrap().typed_at = Some(now);
        self.limits.change(|state| {
            if let Some(stop) = state.stops.get_mut(id) {
                stop.done = true;
            }
        });
    }

    /// Notes when each reset was first seen as past, and which computers were away.
    fn note_passed_and_unheard(&self, now: DateTime<Utc>) {
        let stops: Vec<(String, bool)> = {
            let state = self.limits.state.lock().unwrap();
            let past = |s: &Stop| s.stop.resets_at.is_some_and(|at| at <= now);
            let of = |(id, s): (&String, &Stop)| (id.clone(), past(s));
            state.stops.iter().map(of).collect()
        };
        for (id, past) in stops {
            let away = self
                .session(&id)
                .is_ok_and(|s| !self.host_connected(&s.host));
            let mut passing = self.limits.passing.lock().unwrap();
            if away {
                passing.sure.remove(&id);
            }
            if past && !passing.passed.contains_key(&id) {
                passing.passed.insert(id, now);
                passing.changed = true;
            }
        }
    }

    /// Whether the agent's own log was written since the limit stopped it; None: cannot look.
    pub(super) async fn went_on(
        &self,
        session: &Session,
        stopped_at: DateTime<Utc>,
    ) -> Option<bool> {
        let workspace = self.workspace(&session.host).ok()?;
        let mut conversations = vec![session.id.clone()];
        conversations.extend(session.conversation_id.clone());
        let asked = workspace.log_written(session.agent, conversations);
        let written = tokio::time::timeout(HOST_TIMEOUT, asked)
            .await
            .ok()?
            .ok()??;
        Some(written > stopped_at + WENT_ON)
    }

    /// Nothing is typed for this stop: the owner is told that the agent waits.
    fn leave_to_owner(&self, id: &str, name: &str) {
        if !self.limits.state.lock().unwrap().stops.contains_key(id) {
            return;
        }
        self.limits.change(|state| {
            if let Some(stop) = state.stops.get_mut(id) {
                stop.done = true;
            }
        });
        if self.settings().limit_notices {
            self.bus.publish(&Event::Notice {
                kind: NoticeKind::LimitWaits,
                title: "Limit over".into(),
                body: format!("The limit is over. {name} waits for you."),
                session_id: Some(id.to_string()),
                connector: None,
                question_id: None,
            });
        }
        let _ = self.update_session(id, |_| true);
    }

    fn drop_unanswered(&self, now: DateTime<Utc>) {
        let late: Vec<Asked> = {
            let mut passing = self.limits.passing.lock().unwrap();
            let ids: Vec<String> = passing
                .asked
                .iter()
                .filter(|(_, asked)| now - asked.at > ANSWER_WITHIN)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter()
                .filter_map(|id| passing.asked.remove(id))
                .collect()
        };
        for asked in late {
            self.leave_to_owner(&asked.session, &asked.name);
        }
    }

    /// `terminals.typed`.
    pub(super) fn terminals_typed(&self, answer: TerminalTyped) -> ApiResult {
        // A waiting switch asked: nothing is counted or said for a limit.
        {
            // Sent under the lock: who gives the question up finds the answer.
            let mut typing = self.switches.typing.lock().unwrap();
            if let Some(waits) = typing.remove(&answer.type_id) {
                let _ = waits.send(Typed::of(&answer));
                return empty();
            }
        }
        let now = self.now();
        let asked = {
            let mut passing = self.limits.passing.lock().unwrap();
            let in_time = passing
                .asked
                .get(&answer.type_id)
                .is_some_and(|asked| now - asked.at <= ANSWER_WITHIN);
            in_time
                .then(|| passing.asked.remove(&answer.type_id))
                .flatten()
        };
        let asked = asked.ok_or_else(|| not_found("question"))?;
        let id = asked.session.as_str();
        if answer.typed {
            // The typed line may have ended the mark before this answer came.
            self.limits.change(|state| {
                let count = state.continued.entry(id.to_string()).or_default();
                *count += 1;
                let count = *count;
                if let Some(stop) = state.stops.get_mut(id) {
                    stop.stop.continued = count;
                }
            });
            self.limits
                .passing
                .lock()
                .unwrap()
                .continued
                .push(asked.name);
            let _ = self.update_session(id, |_| true);
        } else if answer.reason.as_deref() != Some(NOT_TYPED_NO_MARK) {
            self.leave_to_owner(id, &asked.name);
        }
        empty()
    }

    /// One notice for the agents of a round, once no app owes an answer.
    fn say_continued(&self) {
        let names = {
            let mut passing = self.limits.passing.lock().unwrap();
            if !passing.asked.is_empty() {
                return;
            }
            std::mem::take(&mut passing.continued)
        };
        if !names.is_empty() && self.settings().limit_notices {
            let body = format!("Switchyard typed \"{CONTINUE}\" for {}", names.join(", "));
            self.publish_limit_notice(NoticeKind::LimitContinued, "Agents continued", body);
        }
    }

    /// What the apps show depends on a setting that was just saved: told at once.
    pub(super) fn publish_limits_now(&self) {
        {
            let mut passing = self.limits.passing.lock().unwrap();
            passing.changed = true;
            passing.published_at = None;
        }
        self.publish_limits();
    }

    fn publish_limits(&self) {
        let now = self.now();
        {
            let mut passing = self.limits.passing.lock().unwrap();
            if passing.full_at.is_some_and(|at| at <= now) {
                passing.full_at = None;
                passing.changed = true;
            }
            let rested = passing
                .published_at
                .is_none_or(|at| now - at >= BETWEEN_EVENTS);
            if !passing.changed || !rested {
                return;
            }
            passing.changed = false;
            passing.published_at = Some(now);
        }
        let mut limits = self.limits_now();
        limits.suggested_agent = self.suggested_agent(&limits);
        let windows = limits.tools.iter().flat_map(|t| &t.windows);
        self.limits.passing.lock().unwrap().full_at = windows.filter_map(|w| w.full_at).min();
        self.bus.publish(&Event::LimitsChanged(limits));
    }
}

pub(super) async fn limits_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.monitor_interval);
    let mut stop = engine.stop.subscribe();
    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = stop.changed() => return,
        }
        engine.read_codex_limits().await;
        engine.ask_logs_for_guesses();
        engine.on_limit_step();
        engine.continue_after_limit().await;
        engine.watch_waiting_switches();
        engine.publish_limits();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use switchyard_runner::ops::OpError;

    #[tokio::test]
    async fn a_runner_too_old_to_read_the_log_is_asked_once() {
        let asked = AtomicU32::new(0);
        let read = || {
            asked.fetch_add(1, Ordering::SeqCst);
            async { Err(OpError(NEEDS_UPDATE.into())) }
        };
        let waiting = ask_until_known(read, || false);
        let waited = tokio::time::timeout(LOG_AGAIN * 3, waiting).await;
        // It goes on waiting for a status line.
        assert!(waited.is_err());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }
}
