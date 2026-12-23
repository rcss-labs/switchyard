//! The limits of the owner's plans, as the tools themselves tell them: Claude Code to its status
//! line, Codex in its logs. Nothing is estimated from tokens. Only when the owner switched it on,
//! an app types one line into an agent that a limit had stopped.

use super::questions::agent_of;
use super::*;
use chrono::{Local, TimeDelta};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use switchyard_proto::{
    AgentKind, HookEvent, LimitOutlook, LimitSource, LimitStop, LimitWait, LimitWindow,
    LimitWindowId, Limits, NoticeKind, ProgramSource, StatusLineReport, Step, TerminalStatus,
    ToolLimits, WaitingReason, LOCAL_HOST, TYPE_LIMIT_RESET,
};
use switchyard_usage::CodexLimits;

/// What Switchyard types, when the owner switched that on.
const CONTINUE: &str = "Continue where you stopped.";
const MOST_IN_A_ROW: u32 = 3;
/// After the reset.
const CONTINUE_AFTER: TimeDelta = TimeDelta::minutes(1);
/// Claude Code goes on by itself; it gets this long first.
const CLAUDE_FIRST: TimeDelta = TimeDelta::minutes(3);
const BETWEEN_AGENTS: TimeDelta = TimeDelta::seconds(20);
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
    ) {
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
        if same && used < figure.used {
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
            window.full_at = Some(full);
            window.outlook = LimitOutlook::FullBeforeReset;
        }
    }
    window
}

#[derive(Clone, serde::Serialize, Deserialize)]
struct Stop {
    stop: LimitStop,
    at: DateTime<Utc>,
    /// The line was sent to an app.
    sent: bool,
    /// Claude Code said that it will not go on by itself.
    own_refused: bool,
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
}

#[derive(Default)]
struct Passing {
    /// Claude Code said that it goes on now: its next message is not the owner's.
    resuming: std::collections::HashSet<String>,
    codex_read_at: Option<DateTime<Utc>>,
    published_at: Option<DateTime<Utc>>,
    changed: bool,
    /// What is in the file.
    saved: Vec<u8>,
    typed_at: Option<DateTime<Utc>>,
    /// The names of the agents continued in this round.
    continued: Vec<String>,
}

pub(super) struct LimitsWatch {
    file: PathBuf,
    state: Mutex<State>,
    passing: Mutex<Passing>,
}

impl LimitsWatch {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("limits.json");
        let state = std::fs::read(&file)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default();
        Self {
            file,
            state: Mutex::new(state),
            passing: Mutex::default(),
        }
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
            let new = self.file.with_extension("json.new");
            let saved =
                std::fs::write(&new, &text).and_then(|()| std::fs::rename(&new, &self.file));
            if let Err(e) = saved {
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

/// The window that a stopped agent waits for, once the figures say which is full.
fn resolve(state: &mut State, hosts: &HashMap<String, String>, now: DateTime<Utc>) {
    let State { tools, stops, .. } = state;
    for (session, stop) in stops {
        if stop.stop.resets_at.is_some() {
            continue;
        }
        let Some(host) = hosts.get(session) else {
            continue;
        };
        let full = tools
            .iter()
            .filter(|t| t.agent == stop.stop.agent && (t.host == *host || t.host == LOCAL_HOST))
            .flat_map(|t| &t.windows)
            .filter(|(_, f)| f.used >= 99.5 && f.resets_at.is_some_and(|at| at > now))
            // Every full window has to reset.
            .max_by_key(|(_, f)| f.resets_at);
        if let Some((minutes, figure)) = full {
            stop.stop.window = Some(window_id(*minutes));
            stop.stop.resets_at = figure.resets_at;
        }
    }
}

fn delay(stop: &Stop) -> TimeDelta {
    match stop.stop.agent == AgentKind::Claude && !stop.own_refused {
        true => CLAUDE_FIRST,
        false => CONTINUE_AFTER,
    }
}

fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%H:%M").to_string()
}

fn tool_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "Claude Code",
        AgentKind::Codex => "Codex",
    }
}

fn window_name(minutes: u32) -> String {
    match window_id(minutes) {
        LimitWindowId::FiveHours => "5 hours".into(),
        LimitWindowId::Week => "week".into(),
        LimitWindowId::Other => format!("{minutes} minutes"),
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
                tool.take(minutes, used, resets_at, now);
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
                tool.take(window.minutes, window.used_percent, window.resets_at, as_of);
            }
            resolve(state, &hosts, now);
        });
        self.limit_notices();
    }

    /// What one hook event of an agent says about limits.
    pub(super) fn watch_limits(&self, session: &Session, event: &HookEvent) {
        if agent_of(&event.payload).is_some() {
            return;
        }
        let id = session.id.as_str();
        match event.event.as_str() {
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
                let owners = !resumed && event.payload["prompt"] != CONTINUE;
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

    /// Something of the owner waits at the agent's prompt, unsent: a line that Switchyard types
    /// would send it along.
    pub(super) fn limits_owner_wrote(&self, id: &str) {
        if !self.limits.state.lock().unwrap().stops.contains_key(id) {
            return;
        }
        self.limits.change(|state| {
            if let Some(stop) = state.stops.get_mut(id) {
                stop.sent = true;
            }
        });
    }

    fn stopped_for_limit(&self, session: &Session, at: DateTime<Utc>) {
        let hosts = self.limit_hosts();
        let now = self.now();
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
                sent: false,
                own_refused: false,
            };
            state.stops.insert(session.id.clone(), stop);
            resolve(state, &hosts, now);
            state.stops[&session.id].stop.clone()
        });
        let _ = self.update_session(&session.id, |_| true);
        let window = stop.window.map_or(String::new(), |w| format!("{w:?}"));
        let key = format!("reached|{:?}|{window}|{:?}", session.agent, stop.resets_at);
        let body = match stop.resets_at {
            Some(resets) => format!("{}: new at {}", tool_name(session.agent), clock(resets)),
            None => tool_name(session.agent).to_string(),
        };
        self.say_limit(NoticeKind::LimitReached, key, "Limit reached", body);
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
                let soon = window.full_at.is_some_and(|at| at - now <= FULL_SOON);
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
        for agent in [AgentKind::Claude, AgentKind::Codex] {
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
        let mut waiting: Vec<LimitWait> = state
            .stops
            .iter()
            .filter(|(id, _)| working.contains(id.as_str()))
            .map(|(id, stop)| LimitWait {
                session_id: id.clone(),
                continues_at: stop
                    .stop
                    .resets_at
                    .filter(|_| !stop.sent && stop.stop.continued < MOST_IN_A_ROW)
                    .map(|at| at + delay(stop)),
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
        let claude = fullest(AgentKind::Claude)?;
        let codex = fullest(AgentKind::Codex)?;
        match (claude - codex).abs() >= 10.0 {
            true if claude < codex => Some(AgentKind::Claude),
            true => Some(AgentKind::Codex),
            false => None,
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
            .filter(|s| s.agent == AgentKind::Codex && !is_over(s.state))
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
            if let Some(conversation) = &session.conversation_id {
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

    /// Codex tells no hook that a limit ended its turn; its log does.
    fn codex_stopped(&self, id: &str, at: DateTime<Utc>) {
        let Ok(session) = self.session(id) else {
            return;
        };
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
    fn continue_after_limit(&self) {
        if !self.settings().continue_after_limit {
            return;
        }
        let now = self.now();
        let mut due: Vec<(DateTime<Utc>, String)> = {
            let state = self.limits.state.lock().unwrap();
            state
                .stops
                .iter()
                .filter(|(_, s)| !s.sent && s.stop.continued < MOST_IN_A_ROW)
                .filter_map(|(id, s)| {
                    let at = s.stop.resets_at? + delay(s);
                    (at <= now).then(|| (at, id.clone()))
                })
                .collect()
        };
        due.sort();
        // Those that still wait at their prompt, in a terminal of an app.
        let next = due.iter().find_map(|(_, id)| {
            let session = self.session(id).ok()?;
            let waits = session.state == SessionState::WaitingOnMe
                && session.waiting_reason == Some(WaitingReason::Question)
                && !self.questions.dialog_is_open(id)
                && matches!(
                    session.terminal,
                    TerminalStatus::Live | TerminalStatus::Elsewhere
                );
            let terminal = self.terminal_of(id).filter(|_| waits)?;
            Some((session, terminal))
        });
        let Some((session, (conn, client_id))) = next else {
            let names = std::mem::take(&mut self.limits.passing.lock().unwrap().continued);
            if !names.is_empty() && self.settings().limit_notices {
                let body = format!("Switchyard typed \"{CONTINUE}\" for {}", names.join(", "));
                self.publish_limit_notice(NoticeKind::LimitContinued, "Agents continued", body);
            }
            return;
        };
        {
            let passing = self.limits.passing.lock().unwrap();
            if passing.typed_at.is_some_and(|at| now - at < BETWEEN_AGENTS) {
                return;
            }
        }
        let event = Event::TerminalType {
            type_id: String::new(),
            submitted_at: None,
            session_id: session.id.clone(),
            client_id,
            steps: vec![Step::Paste(CONTINUE.into()), Step::Key("enter".into())],
            reason: TYPE_LIMIT_RESET.into(),
        };
        // The app types only if the session still shows the mark.
        if !self.bus.publish_to(conn, &event) {
            return;
        }
        self.limits.change(|state| {
            let count = state.continued.entry(session.id.clone()).or_default();
            *count += 1;
            if let Some(stop) = state.stops.get_mut(&session.id) {
                stop.sent = true;
                stop.stop.continued = *count;
            }
        });
        let mut passing = self.limits.passing.lock().unwrap();
        passing.typed_at = Some(now);
        passing.continued.push(session.name.clone());
        drop(passing);
        let _ = self.update_session(&session.id, |_| true);
    }

    fn publish_limits(&self) {
        let now = self.now();
        {
            let mut passing = self.limits.passing.lock().unwrap();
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
        engine.continue_after_limit();
        engine.publish_limits();
    }
}
