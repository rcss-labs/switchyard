use crate::api_types::UsageHistory;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::*;

/// What `updates.install` ends in.
#[derive(Debug, Clone, PartialEq)]
pub enum InstallOutcome {
    /// Core is replaced: the connection drops and the new version answers after reconnecting.
    Succeeds { new_version: String },
    /// The owner cancelled the password prompt.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq)]
enum ScriptStep {
    Progress(u8),
    Installing,
    Restart(String),
    Fail(String),
}

/// The updater of the fake Core. `updates.install` plays a script: downloading with progress,
/// installing, then the outcome.
#[derive(Debug, Clone)]
pub struct FakeUpdate {
    /// False makes `updates.*` answer method-not-found, like a Core that predates them.
    pub supported: bool,
    pub status: UpdateStatus,
    pub outcome: InstallOutcome,
    /// Pause before each step of the script.
    pub step_delay: Duration,
    /// What `updates.check` finds.
    pub found_by_check: Option<AvailableUpdate>,
    script: Option<Vec<ScriptStep>>,
}

impl Default for FakeUpdate {
    fn default() -> Self {
        FakeUpdate {
            supported: true,
            status: UpdateStatus {
                current_version: "0.1.0".into(),
                ..Default::default()
            },
            outcome: InstallOutcome::Succeeds {
                new_version: "0.2.0".into(),
            },
            step_delay: Duration::from_millis(600),
            found_by_check: None,
            script: None,
        }
    }
}

/// Both programs found through the owner's shell.
pub fn found_programs() -> Vec<AgentProgram> {
    vec![
        AgentProgram {
            agent: AgentKind::Claude,
            source: ProgramSource::Found,
            path: Some("/home/dev/.local/bin/claude".into()),
            problem: None,
        },
        AgentProgram {
            agent: AgentKind::Codex,
            source: ProgramSource::Found,
            path: Some("/usr/local/bin/codex".into()),
            problem: None,
        },
    ]
}

/// Core's rule for `claude_path` and `codex_path`: empty, `~/...` or a full path.
fn path_setting_problem(label: &str, value: &str) -> Option<String> {
    if value.is_empty() || value.starts_with("~/") || value.starts_with('/') {
        None
    } else {
        Some(format!(
            "{label}: \"{value}\" is not a full path to an executable file."
        ))
    }
}

/// How the fake answers one of the new insight methods.
#[derive(Debug, Clone)]
pub enum Insight<T> {
    /// Method not found (-32601), like a Core that predates it.
    Unsupported,
    /// Nothing recorded yet, like a Core that has just started.
    Empty,
    /// Made-up numbers for screenshots; cut to the period asked for.
    Sample,
    /// Exactly this, whatever is asked.
    Fixed(T),
}

/// What the fake says about Docker in `machine.status`.
#[derive(Debug, Clone)]
pub enum FakeDocker {
    /// No `docker` at all, like a Core that predates it.
    Absent,
    /// Docker in this state with nothing else, as Core reports every state but `running`.
    State(DockerState),
    /// Docker running with the containers of the sample, whose history has a point for each of the machine's.
    Sample,
    /// Exactly this.
    Fixed(DockerStatus),
}

/// How the fake answers `workspace.suggest`.
#[derive(Debug, Clone)]
pub enum FakeSuggest {
    /// Method not found (-32601), like a Core that predates it.
    Unsupported,
    /// This answer, after `FakeData::suggest_delay`.
    Answer(WorkspaceSuggestion),
}

/// Everything the fake serves. Tests edit it through `FakeCore::data`.
pub struct FakeData {
    pub sessions: Vec<Session>,
    pub approvals: Vec<Approval>,
    pub inbox: Vec<SourceItem>,
    pub hosts: Vec<Host>,
    pub settings: Settings,
    pub policies: Vec<PolicyProfile>,
    pub repos: Vec<RepoConfig>,
    pub credentials: Vec<CredentialBinding>,
    pub notes: Vec<Note>,
    pub rules: Vec<RuleFile>,
    pub briefs: HashMap<String, String>,
    pub plans: HashMap<String, String>,
    pub diffs: HashMap<String, String>,
    /// `None` makes `connectors.*` answer method-not-found, like a Core that predates them.
    pub connectors: Option<Vec<ConnectorStatus>>,
    pub extensions: Vec<Extension>,
    /// What `agents.programs` finds when no path is set. `None` answers method-not-found.
    pub programs: Option<Vec<AgentProgram>>,
    /// Sandbox gaps per agent ("claude", "codex") for `policies.known_gaps`.
    pub known_gaps: BTreeMap<String, Vec<String>>,
    pub known_gaps_supported: bool,
    pub available: Vec<AvailablePlugin>,
    pub marketplaces: Vec<Marketplace>,
    /// False makes `extensions.*` and `marketplaces.*` answer method-not-found.
    pub extensions_supported: bool,
    /// Extension ids visible to each agent, for `extensions.list` with `session_id`.
    pub extensions_by_session: HashMap<String, Vec<String>>,
    pub unpriced_models: Option<Vec<String>>,
    /// Usage of agents deleted before the upgrade: one without a known tool, one not listed at all.
    pub deleted_agents: bool,
    pub usage_history: Insight<UsageHistory>,
    pub machine: Insight<MachineStatus>,
    /// Docker in the answer of `machine.status`.
    pub docker: FakeDocker,
    /// `settings.get` answers like a Core that predates `remote_control`: without the field.
    pub settings_without_remote_control: bool,
    /// False makes `tool_files.*` answer method-not-found.
    pub tool_files_supported: bool,
    pub tool_files: Vec<super::FakeToolFile>,
    /// `extensions.warnings`; None answers method-not-found.
    pub extension_warnings: Option<Vec<String>>,
    pub update: FakeUpdate,
    /// Serves `direct_terminal`: the capability in `system.ping`, `terminals.register`, `runs.stop_all`
    /// and `sessions.continue`. False answers method-not-found to those, like an older Core.
    pub direct_terminal: bool,
    /// How long `runs.stop_all` takes to answer (outside the data lock).
    pub stop_all_delay: Duration,
    /// What `runs.claim` hands out, once per session (a real `yard run` can be pointed at it).
    pub launches: BTreeMap<String, Launch>,
    pub suggest: FakeSuggest,
    /// How long `workspace.suggest` takes to answer; other calls are not held up.
    pub suggest_delay: Duration,
    pub usage_by_session: BTreeMap<String, TokenUsage>,
    pub admin_token: String,
    /// False makes `sessions.remove` answer method-not-found, like an older Core.
    pub remove_supported: bool,
    /// Agents whose process is still alive: `sessions.remove` keeps them.
    pub live_agents: Vec<String>,
    pub inbox_refresh_errors: Vec<String>,
    /// Every request seen, in order. Parameters are kept so tests can check what was sent.
    pub requests: Vec<(String, Value)>,
    /// Methods that answer with an internal error, to exercise error states.
    pub failing_methods: Vec<String>,
    /// Methods that answer once and then fail, to show old figures kept after a failed poll.
    pub failing_after_first: Vec<String>,
    served_once: Vec<String>,
    next_id: u32,
}

impl Default for FakeData {
    fn default() -> Self {
        FakeData {
            sessions: vec![],
            approvals: vec![],
            inbox: vec![],
            hosts: vec![Host {
                name: LOCAL_HOST.into(),
                ssh_target: String::new(),
                daemon_version: Some("0.1.0".into()),
                status: HostStatus::Connected,
                update_command: None,
                claude_path: None,
                codex_path: None,
            }],
            settings: Settings::default(),
            policies: vec![],
            repos: vec![],
            credentials: vec![],
            notes: vec![],
            rules: vec![],
            briefs: HashMap::new(),
            plans: HashMap::new(),
            diffs: HashMap::new(),
            connectors: None,
            extensions: vec![],
            programs: Some(found_programs()),
            known_gaps: BTreeMap::new(),
            known_gaps_supported: true,
            available: vec![],
            marketplaces: vec![],
            extensions_supported: true,
            extensions_by_session: HashMap::new(),
            unpriced_models: None,
            deleted_agents: false,
            usage_history: Insight::Empty,
            machine: Insight::Empty,
            docker: FakeDocker::Absent,
            settings_without_remote_control: false,
            tool_files_supported: true,
            tool_files: vec![],
            extension_warnings: Some(vec![]),
            update: FakeUpdate::default(),
            direct_terminal: false,
            stop_all_delay: Duration::ZERO,
            launches: BTreeMap::new(),
            suggest: FakeSuggest::Unsupported,
            suggest_delay: Duration::ZERO,
            usage_by_session: BTreeMap::new(),
            admin_token: "fake-admin-token".into(),
            remove_supported: true,
            live_agents: vec![],
            inbox_refresh_errors: vec![],
            requests: vec![],
            failing_methods: vec![],
            failing_after_first: vec![],
            served_once: vec![],
            next_id: 100,
        }
    }
}

pub struct FakeCore {
    path: PathBuf,
    data: Arc<Mutex<FakeData>>,
    clients: Arc<Mutex<Vec<UnixStream>>>,
    subscribers: Arc<Mutex<Vec<UnixStream>>>,
    stopping: Arc<AtomicBool>,
    refusing: Arc<AtomicBool>,
}

impl FakeCore {
    pub fn start(path: &Path, data: FakeData) -> FakeCore {
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).expect("bind fake core socket");
        let core = FakeCore {
            path: path.to_path_buf(),
            data: Arc::new(Mutex::new(data)),
            clients: Arc::new(Mutex::new(vec![])),
            subscribers: Arc::new(Mutex::new(vec![])),
            stopping: Arc::new(AtomicBool::new(false)),
            refusing: Arc::new(AtomicBool::new(false)),
        };
        let runs: Streams = Arc::default();
        let (data, clients, subscribers, stopping, refusing) = (
            core.data.clone(),
            core.clients.clone(),
            core.subscribers.clone(),
            core.stopping.clone(),
            core.refusing.clone(),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                if refusing.load(Ordering::SeqCst) {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    continue;
                }
                if let Ok(clone) = stream.try_clone() {
                    clients.lock().unwrap().push(clone);
                }
                let (data, subscribers, clients, runs) = (
                    data.clone(),
                    subscribers.clone(),
                    clients.clone(),
                    runs.clone(),
                );
                std::thread::spawn(move || {
                    serve_connection(stream, data, subscribers, clients, runs)
                });
            }
        });
        core
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn data(&self) -> std::sync::MutexGuard<'_, FakeData> {
        self.data.lock().unwrap()
    }

    /// Methods called so far, in order.
    pub fn methods_called(&self) -> Vec<String> {
        self.data()
            .requests
            .iter()
            .map(|(m, _)| m.clone())
            .collect()
    }

    /// Parameters of the most recent call to `method`.
    pub fn last_params(&self, method: &str) -> Option<Value> {
        self.data()
            .requests
            .iter()
            .rev()
            .find(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
    }

    pub fn push_event(&self, event: &Event) {
        let line = notification_line(event);
        self.subscribers
            .lock()
            .unwrap()
            .retain_mut(|stream| stream.write_all(line.as_bytes()).is_ok());
    }

    /// Pushes an event exactly as written, for shapes the shared types cannot produce (an event
    /// type or a field from a newer Core).
    pub fn push_raw_event(&self, params: Value) {
        let line = format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "method": "event", "params": params})
        );
        self.subscribers
            .lock()
            .unwrap()
            .retain_mut(|stream| stream.write_all(line.as_bytes()).is_ok());
    }

    /// New connections are closed at once, as while Core is being replaced.
    pub fn stop_accepting(&self) {
        self.refusing.store(true, Ordering::SeqCst);
    }

    /// Drops every client connection, as a crashing Core would.
    pub fn kick_clients(&self) {
        self.subscribers.lock().unwrap().clear();
        for client in self.clients.lock().unwrap().drain(..) {
            let _ = client.shutdown(std::net::Shutdown::Both);
        }
    }

    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.kick_clients();
        let _ = UnixStream::connect(&self.path); // wake the accept loop
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Drop for FakeCore {
    fn drop(&mut self) {
        self.stop();
    }
}

fn notification_line(event: &Event) -> String {
    format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "method": "event", "params": event})
    )
}

type Streams = Arc<Mutex<Vec<UnixStream>>>;

fn broadcast(subscribers: &Streams, event: &Event) {
    let line = notification_line(event);
    subscribers
        .lock()
        .unwrap()
        .retain_mut(|s| s.write_all(line.as_bytes()).is_ok());
}

/// Plays the steps of an install in the background, as the real updater would while the app waits.
fn play_script(
    steps: Vec<ScriptStep>,
    data: Arc<Mutex<FakeData>>,
    subscribers: Streams,
    clients: Streams,
) {
    std::thread::spawn(move || {
        for step in steps {
            let delay = data.lock().unwrap().update.step_delay;
            std::thread::sleep(delay);
            let status = {
                let mut guard = data.lock().unwrap();
                let status = &mut guard.update.status;
                match &step {
                    ScriptStep::Progress(percent) => {
                        status.phase = UpdatePhase::Downloading;
                        status.progress = Some(*percent);
                    }
                    ScriptStep::Installing => {
                        status.phase = UpdatePhase::Installing;
                        status.progress = None;
                    }
                    ScriptStep::Fail(message) => {
                        status.phase = UpdatePhase::Idle;
                        status.progress = None;
                        status.error = Some(message.clone());
                    }
                    ScriptStep::Restart(version) => {
                        *status = UpdateStatus {
                            current_version: version.clone(),
                            last_checked: Some(chrono::Utc::now()),
                            ..Default::default()
                        };
                    }
                }
                status.clone()
            };
            if matches!(step, ScriptStep::Restart(_)) {
                // The installer replaced Core: every connection drops.
                subscribers.lock().unwrap().clear();
                for client in clients.lock().unwrap().drain(..) {
                    let _ = client.shutdown(std::net::Shutdown::Both);
                }
                return;
            }
            broadcast(&subscribers, &Event::UpdateChanged(status));
        }
    });
}

/// How long a stop waits for the runs to report that they ended.
const RUN_STOP_WAIT: Duration = Duration::from_secs(8);

fn exited_count(data: &Mutex<FakeData>) -> usize {
    data.lock()
        .unwrap()
        .requests
        .iter()
        .filter(|(m, _)| m == method::RUNS_EXITED)
        .count()
}

fn serve_connection(
    stream: UnixStream,
    data: Arc<Mutex<FakeData>>,
    subscribers: Streams,
    clients: Streams,
    runs: Streams,
) {
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut writer = stream;
    for line in BufReader::new(read_half).lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            let reply = Response::err(None, error_code::PARSE, "parse error");
            let _ = writeln!(writer, "{}", serde_json::to_string(&reply).unwrap());
            continue;
        };
        // Real runs (a `yard run` that claimed a launch) are told to stop on their own connection,
        // and the answer waits until they have reported, as Core's does.
        let mut stopped_runs = None;
        if request.method == method::RUNS_STOP_ALL {
            let delay = data.lock().unwrap().stop_all_delay;
            std::thread::sleep(delay);
            let live: Vec<UnixStream> = runs.lock().unwrap().drain(..).collect();
            if !live.is_empty() {
                let before = exited_count(&data);
                for mut run in live.iter().filter_map(|r| r.try_clone().ok()) {
                    let _ = writeln!(
                        run,
                        "{}",
                        json!({"jsonrpc": "2.0", "method": "stop", "params": {}})
                    );
                }
                let end = std::time::Instant::now() + RUN_STOP_WAIT;
                while exited_count(&data) < before + live.len() && std::time::Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(20));
                }
                stopped_runs = Some(live.len());
            }
        }
        let delay = {
            let guard = data.lock().unwrap();
            (request.method == method::WORKSPACE_SUGGEST).then_some(guard.suggest_delay)
        };
        if let Some(delay) = delay.filter(|d| !d.is_zero()) {
            // Answered later from its own thread, so the other calls of this connection go on.
            let (data, id, params) = (data.clone(), request.id, request.params.clone());
            if let Ok(mut late) = writer.try_clone() {
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    let (outcome, _) = {
                        let mut guard = data.lock().unwrap();
                        guard
                            .requests
                            .push((method::WORKSPACE_SUGGEST.into(), params.clone()));
                        handle(&mut guard, method::WORKSPACE_SUGGEST, &params)
                    };
                    let reply = match outcome {
                        Ok(value) => Response::ok(id, value),
                        Err((code, message)) => Response::err(Some(id), code, message),
                    };
                    let _ = writeln!(late, "{}", serde_json::to_string(&reply).unwrap());
                });
                continue;
            }
        }
        let (outcome, events) = {
            let mut guard = data.lock().unwrap();
            guard
                .requests
                .push((request.method.clone(), request.params.clone()));
            handle(&mut guard, &request.method, &request.params)
        };
        let outcome = match (outcome, stopped_runs) {
            (Ok(_), Some(n)) => Ok(json!({"stopped": n, "remaining": 0})),
            (other, _) => other,
        };
        let reply = match outcome {
            Ok(value) => Response::ok(request.id, value),
            Err((code, message)) => Response::err(Some(request.id), code, message),
        };
        if request.method == method::RUNS_CLAIM && reply.error.is_none() {
            if let Ok(clone) = writer.try_clone() {
                runs.lock().unwrap().push(clone);
            }
        }
        if request.method == method::EVENTS_SUBSCRIBE && reply.error.is_none() {
            if let Ok(clone) = writer.try_clone() {
                subscribers.lock().unwrap().push(clone);
            }
        }
        // One write: an event pushed by another thread must not land inside the line.
        let line = format!("{}\n", serde_json::to_string(&reply).unwrap());
        if writer.write_all(line.as_bytes()).is_err() {
            break;
        }
        for event in events {
            broadcast(&subscribers, &event);
        }
        let script = data.lock().unwrap().update.script.take();
        if let Some(steps) = script {
            play_script(steps, data.clone(), subscribers.clone(), clients.clone());
        }
    }
}

type Outcome = Result<Value, (i64, String)>;

/// What the fake "agent" terminal prints, so screenshots show a believable session.
const DEMO_TERMINAL: &str = r#"
printf '\033[38;5;208m*\033[0m \033[1mClaude Code\033[0m  \033[2m%s\033[0m\n\n' "$1"
printf '\033[2m> \033[0mMove the dev Mongo cluster to DocumentDB and keep the connection string in Secrets Manager.\n\n'
printf '\033[32m*\033[0m Read(dev/mongo.tf)\n'
printf '\033[32m*\033[0m Read(dev/variables.tf)\n'
printf '\033[32m*\033[0m Write(dev/docdb.tf)  \033[32m+24\033[0m \033[31m-0\033[0m\n\n'
printf 'The cluster definition is in place. Next I will check the subnet group with a read-only call.\n\n'
printf '\033[33m*\033[0m Bash(aws docdb describe-db-subnet-groups --profile dev --region eu-west-1)\n\n'
printf '\033[1m> \033[0m'
exec cat
"#;

fn tool_file_content(found: &super::FakeToolFile) -> Value {
    json!({"file": found.file, "content": found.content, "revision": found.revision})
}

fn usage_history(data: &FakeData, params: &Value) -> Outcome {
    let days = params
        .get("days")
        .and_then(Value::as_i64)
        .filter(|d| (1..=366).contains(d))
        .ok_or((error_code::INVALID_PARAMS, "days must be 1 to 366".into()))?;
    let today = chrono::Local::now().date_naive();
    let history = match &data.usage_history {
        Insight::Unsupported => {
            return Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        Insight::Empty => UsageHistory {
            from: today - chrono::Duration::days(days - 1),
            to: today,
            times_since: None,
            entries: vec![],
            sessions: vec![],
        },
        Insight::Sample => super::cut_usage_history(&super::usage_history_ending(today), days),
        Insight::Fixed(history) => history.clone(),
    };
    let mut history = history;
    if data.deleted_agents {
        add_deleted_agent_usage(&mut history);
    }
    Ok(json!(history))
}

fn add_deleted_agent_usage(history: &mut UsageHistory) {
    let mut day = history.to;
    while day >= history.from {
        for (n, session) in ["old-1", "gone-1"].into_iter().enumerate() {
            history
                .entries
                .push(crate::testing::deleted_agent_entry(day, session, n));
        }
        day -= chrono::Duration::days(3);
    }
    history
        .sessions
        .push(crate::testing::deleted_agent_session("old-1"));
}

fn machine_status(data: &FakeData, params: &Value) -> Outcome {
    let period: MachinePeriod = params
        .get("period")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .ok_or((
            error_code::INVALID_PARAMS,
            "period must be hour or day".into(),
        ))?;
    let status = match &data.machine {
        Insight::Unsupported => {
            return Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        Insight::Empty => MachineStatus {
            cores: 8,
            memory_total_bytes: 16_000_000_000,
            disk_free_bytes: None,
            interval_seconds: 10,
            history: vec![],
            sessions: vec![],
            today: None,
            docker: None,
        },
        Insight::Sample => super::sample_machine(period, chrono::Utc::now()),
        Insight::Fixed(status) => status.clone(),
    };
    let mut status = status;
    if status.docker.is_none() {
        status.docker = match &data.docker {
            FakeDocker::Absent => None,
            FakeDocker::State(state) => Some(DockerStatus {
                state: *state,
                ..Default::default()
            }),
            FakeDocker::Sample => Some(super::sample_docker(status.history.len())),
            FakeDocker::Fixed(docker) => Some(docker.clone()),
        };
    }
    Ok(json!(status))
}

fn not_found(what: &str) -> (i64, String) {
    (error_code::NOT_FOUND, format!("{what} not found"))
}

fn admin_check(data: &FakeData, params: &Value) -> Result<(), (i64, String)> {
    match params.get("admin_token").and_then(Value::as_str) {
        Some(token) if token == data.admin_token => Ok(()),
        _ => Err((error_code::ADMIN_REQUIRED, "admin unlock required".into())),
    }
}

fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, (i64, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or((error_code::INVALID_PARAMS, format!("missing {key}")))
}

fn handle(data: &mut FakeData, method_name: &str, params: &Value) -> (Outcome, Vec<Event>) {
    if data.failing_methods.iter().any(|m| m == method_name) {
        return (
            Err((error_code::INTERNAL, "injected failure".into())),
            vec![],
        );
    }
    if data.failing_after_first.iter().any(|m| m == method_name) {
        if data.served_once.iter().any(|m| m == method_name) {
            return (
                Err((error_code::INTERNAL, "injected failure".into())),
                vec![],
            );
        }
        data.served_once.push(method_name.to_string());
    }
    let mut events = Vec::new();
    let outcome = dispatch(data, method_name, params, &mut events);
    (outcome, events)
}

fn session_mut<'a>(data: &'a mut FakeData, id: &str) -> Result<&'a mut Session, (i64, String)> {
    data.sessions
        .iter_mut()
        .find(|s| s.id == id)
        .ok_or_else(|| not_found("agent"))
}

fn dispatch(data: &mut FakeData, name: &str, params: &Value, events: &mut Vec<Event>) -> Outcome {
    use method::*;
    let ok = |v: Value| -> Outcome { Ok(v) };
    match name {
        SYSTEM_PING => {
            let mut ping = json!({
                "version": format!("{}-fake", data.update.status.current_version)
            });
            if data.direct_terminal {
                ping["capabilities"] = json!([CAPABILITY_DIRECT_TERMINAL]);
            }
            ok(ping)
        }
        TERMINALS_REGISTER | RUNS_STOP_ALL | SESSIONS_CONTINUE | RUNS_CLAIM | RUNS_STARTED
        | RUNS_EXITED
            if !data.direct_terminal =>
        {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        TERMINALS_REGISTER | RUNS_STARTED | RUNS_EXITED => ok(json!({})),
        RUNS_CLAIM => {
            let id = str_param(params, "session_id")?;
            match data.launches.remove(id) {
                Some(launch) => ok(json!(launch)),
                None => Err((
                    error_code::CONFLICT,
                    "nothing is offered for this agent".into(),
                )),
            }
        }
        RUNS_STOP_ALL => {
            let stopped = data
                .sessions
                .iter()
                .filter(|s| matches!(s.terminal, TerminalStatus::Live | TerminalStatus::Elsewhere))
                .count();
            ok(json!({"stopped": stopped, "remaining": 0}))
        }
        SESSIONS_CONTINUE => {
            let id = str_param(params, "id")?.to_string();
            let s = session_mut(data, &id)?;
            if s.waiting_reason != Some(WaitingReason::Interrupted) {
                return Err((error_code::CONFLICT, "the agent was not interrupted".into()));
            }
            s.state = SessionState::Running;
            s.waiting_reason = None;
            s.interruption = None;
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        UPDATES_STATUS | UPDATES_CHECK | UPDATES_INSTALL if !data.update.supported => {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        UPDATES_STATUS => ok(json!(data.update.status)),
        UPDATES_CHECK => {
            let found = data.update.found_by_check.clone();
            let update = &mut data.update;
            update.status.last_checked = Some(chrono::Utc::now());
            if let Some(found) = found {
                update.status.available = Some(found);
            }
            events.push(Event::UpdateChanged(update.status.clone()));
            ok(json!(update.status))
        }
        UPDATES_INSTALL => {
            let version = str_param(params, "version")?.to_string();
            let update = &mut data.update;
            let busy = matches!(
                update.status.phase,
                UpdatePhase::Downloading | UpdatePhase::Installing
            );
            let offered = update.status.available.as_ref().map(|a| a.version.as_str());
            if busy {
                return Err((error_code::CONFLICT, "an update is already running".into()));
            }
            if offered != Some(version.as_str()) || update.status.blocker.is_some() {
                return Err((
                    error_code::CONFLICT,
                    "that version is not on offer any more".into(),
                ));
            }
            update.status.phase = UpdatePhase::Downloading;
            update.status.progress = Some(0);
            update.status.error = None;
            let mut steps: Vec<ScriptStep> = [25, 50, 75, 100]
                .into_iter()
                .map(ScriptStep::Progress)
                .collect();
            steps.push(ScriptStep::Installing);
            steps.push(match &update.outcome {
                InstallOutcome::Succeeds { new_version } => {
                    ScriptStep::Restart(new_version.clone())
                }
                InstallOutcome::Cancelled => {
                    ScriptStep::Fail("The password prompt was cancelled.".into())
                }
            });
            update.script = Some(steps);
            events.push(Event::UpdateChanged(update.status.clone()));
            ok(json!(update.status))
        }
        EVENTS_SUBSCRIBE => ok(json!({})),
        ADMIN_UNLOCK => ok(json!({
            "admin_token": data.admin_token,
            "expires_at": chrono::Utc::now() + chrono::Duration::minutes(5),
        })),
        WORKSPACE_SUGGEST => match &data.suggest {
            FakeSuggest::Unsupported => {
                Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
            }
            FakeSuggest::Answer(answer) => {
                if params.get("source_item_id").is_none() && params.get("text").is_none() {
                    return Err((
                        error_code::INVALID_PARAMS,
                        "give source_item_id or text".into(),
                    ));
                }
                ok(json!(answer))
            }
        },
        SESSIONS_LIST => ok(json!(data.sessions)),
        "policies.known_gaps" if !data.known_gaps_supported => {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        "policies.known_gaps" => {
            let agent = str_param(params, "agent")?;
            ok(json!(data
                .known_gaps
                .get(agent)
                .cloned()
                .unwrap_or_default()))
        }
        SESSIONS_RETRY if session_mut(data, str_param(params, "id")?)?.needs_project_consent => {
            let trust = params.get("trust_project_hooks").and_then(Value::as_bool) == Some(true);
            let isolate = params.get("isolate_project").and_then(Value::as_bool) == Some(true);
            if !trust && !isolate {
                return Err((
                    error_code::INVALID_PARAMS,
                    "the repository has hooks that run outside the policy: choose trust_project_hooks or isolate_project".into(),
                ));
            }
            let id = str_param(params, "id")?.to_string();
            if trust && !session_mut(data, &id)?.unreviewable_files.is_empty() {
                return Err((
                    error_code::CONFLICT,
                    "some project files cannot be reviewed, so they cannot be trusted".into(),
                ));
            }
            let s = session_mut(data, &id)?;
            s.unreviewable_files.clear();
            s.needs_project_consent = false;
            s.state = SessionState::Running;
            s.failure_reason = None;
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        SESSIONS_GET => {
            let id = str_param(params, "id")?;
            let s = data
                .sessions
                .iter()
                .find(|s| s.id == id)
                .ok_or_else(|| not_found("agent"))?;
            ok(json!(s))
        }
        SESSIONS_CREATE => {
            let request: CreateSession = serde_json::from_value(params.clone())
                .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            data.next_id += 1;
            let id = format!("new-{}", data.next_id);
            let (kind, path, repo_path, branch) = match &request.workspace {
                WorkspaceRequest::Worktree {
                    repo_path, branch, ..
                } => (
                    WorkspaceKind::Worktree,
                    format!("{repo_path}-wt"),
                    Some(repo_path.clone()),
                    branch.clone().or(Some("scratch/2026-12-21-1".into())),
                ),
                WorkspaceRequest::Folder { path } => {
                    (WorkspaceKind::Folder, path.clone(), None, None)
                }
                WorkspaceRequest::Scratch => (
                    WorkspaceKind::Scratch,
                    format!("/home/u/switchyard/scratch/{id}"),
                    None,
                    None,
                ),
            };
            let agent = request.agent.unwrap_or(AgentKind::Claude);
            // Like Core: absent is the setting, and Codex cannot do it for one agent.
            let remote_control = agent == AgentKind::Claude
                && request
                    .remote_control
                    .unwrap_or(data.settings.remote_control);
            let session = Session {
                id: id.clone(),
                name: request.name.unwrap_or_else(|| "Untitled agent".into()),
                source_item_id: request.source_item_id,
                agent,
                host: request.host.unwrap_or_else(|| LOCAL_HOST.into()),
                workspace_kind: kind,
                path,
                repo_path,
                branch,
                base_branch: Some("main".into()),
                graduated_to: None,
                tmux_target: String::new(),
                policy: request.policy.unwrap_or_else(|| "balanced".into()),
                overrides: request.overrides,
                state: SessionState::Preparing,
                waiting_reason: None,
                pr_url: None,
                failure_reason: None,
                conversation_id: None,
                needs_project_consent: false,
                agent_started: false,
                plan_first: false,
                remote_control,
                plan_approved: false,
                unreviewable_files: vec![],
                consented_hooks: None,
                known_gaps: vec![],
                outside_policy: vec![],
                uses_lfs: false,
                terminal: TerminalStatus::None,
                interruption: None,
                last_message: None,
                last_event_at: None,
                extra_folders: request.extra_folders,
                extra_folder_git: Default::default(),
                other_agents: vec![],
                folders_in_agent: vec![],
                created_at: chrono::Utc::now(),
                ended_at: None,
                usage: TokenUsage::default(),
            };
            data.sessions.push(session.clone());
            events.push(Event::SessionChanged(session.clone()));
            ok(json!(session))
        }
        SESSIONS_ATTACH_COMMAND => {
            let id = str_param(params, "id")?;
            session_mut(data, id)?;
            let name = data
                .sessions
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            ok(json!({"argv": ["bash", "-c", DEMO_TERMINAL, "demo", name]}))
        }
        SESSIONS_APPROVE_PLAN | SESSIONS_RETRY | SESSIONS_REQUEST_PLAN_CHANGES => {
            let id = str_param(params, "id")?.to_string();
            let s = session_mut(data, &id)?;
            if name == SESSIONS_APPROVE_PLAN {
                s.plan_approved = true;
            }
            s.state = SessionState::Running;
            s.waiting_reason = None;
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        SESSIONS_FINISH => {
            let id = str_param(params, "id")?.to_string();
            let s = session_mut(data, &id)?;
            s.state = SessionState::Review;
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!({"session": s, "warnings": []}))
        }
        SESSIONS_GRADUATE => {
            let id = str_param(params, "id")?.to_string();
            let destination = params
                .get("destination")
                .and_then(Value::as_str)
                .map(str::to_string);
            let s = session_mut(data, &id)?;
            s.workspace_kind = WorkspaceKind::Worktree;
            s.graduated_to = destination.or(Some("/home/u/IdeaProjects/graduated".into()));
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        // Like Core: the agent ends and stays on the list as done until it is removed.
        SESSIONS_DISCARD => {
            let id = str_param(params, "id")?.to_string();
            let s = session_mut(data, &id)?;
            s.state = SessionState::Done;
            s.waiting_reason = None;
            events.push(Event::SessionChanged(s.clone()));
            ok(json!({}))
        }
        SESSIONS_REMOVE if !data.remove_supported => {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        SESSIONS_REMOVE => {
            let ids: Vec<String> = params
                .get("ids")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if ids.is_empty() || ids.len() > 1000 {
                return Err((
                    error_code::INVALID_PARAMS,
                    "ids must hold 1 to 1000 session ids".into(),
                ));
            }
            let mut result = RemoveSessionsResult::default();
            let mut freed = false;
            for id in ids {
                let reason = match data.sessions.iter().find(|s| s.id == id) {
                    None => Some("there is no such agent (it may already be removed)"),
                    Some(s) if !matches!(s.state, SessionState::Done | SessionState::Failed) => {
                        Some("it has not finished yet: finish or discard it first")
                    }
                    Some(_) if data.live_agents.contains(&id) => {
                        Some("its agent process is still running; nothing was stopped")
                    }
                    Some(_) => None,
                };
                if let Some(reason) = reason {
                    result.kept.push(KeptSession {
                        id,
                        reason: reason.into(),
                    });
                    continue;
                }
                data.sessions.retain(|s| s.id != id);
                data.approvals.retain(|a| a.session_id != id);
                for item in data
                    .inbox
                    .iter_mut()
                    .filter(|i| i.session_id.as_deref() == Some(id.as_str()))
                {
                    item.session_id = None;
                    freed = true;
                }
                events.push(Event::SessionRemoved { id: id.clone() });
                result.removed.push(id);
            }
            if freed {
                let unseen = data
                    .inbox
                    .iter()
                    .filter(|i| !i.seen && !i.dismissed)
                    .count() as u32;
                events.push(Event::InboxChanged { unseen });
            }
            ok(json!(result))
        }
        SESSIONS_LINK_SOURCE => {
            let id = str_param(params, "id")?.to_string();
            let item = str_param(params, "source_item_id")?.to_string();
            let s = session_mut(data, &id)?;
            s.source_item_id = Some(item);
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        SESSIONS_SET_OVERRIDES => {
            let id = str_param(params, "id")?.to_string();
            let overrides =
                serde_json::from_value(params.get("overrides").cloned().unwrap_or(json!({})))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            let s = session_mut(data, &id)?;
            s.overrides = overrides;
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        SESSIONS_BRIEF => {
            let id = str_param(params, "id")?;
            ok(json!({"markdown": data.briefs.get(id)}))
        }
        SESSIONS_PLAN => {
            let id = str_param(params, "id")?;
            ok(json!({"markdown": data.plans.get(id)}))
        }
        SESSIONS_DIFF => {
            let id = str_param(params, "id")?;
            ok(
                json!({"base": data.sessions.iter().find(|s| s.id == id).filter(|s| s.workspace_kind == WorkspaceKind::Scratch).map_or("main", |_| "4b825dc642cb6eb9a060e54bf8d69288fbee4904"), "patch": data.diffs.get(id).cloned().unwrap_or_default()}),
            )
        }
        SESSIONS_RULES => ok(json!(data.rules)),
        APPROVALS_LIST => {
            let session = params.get("session_id").and_then(Value::as_str);
            let pending_only = params
                .get("pending_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let list: Vec<&Approval> = data
                .approvals
                .iter()
                .filter(|a| session.is_none_or(|s| a.session_id == s))
                .filter(|a| !pending_only || a.decision.is_none())
                .collect();
            ok(json!(list))
        }
        APPROVALS_DECIDE => {
            let decide: DecideApproval = serde_json::from_value(params.clone())
                .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            if decide.decision == ApprovalDecision::Always {
                admin_check(data, params)?;
            }
            let approval = data
                .approvals
                .iter_mut()
                .find(|a| a.id == decide.id)
                .ok_or_else(|| not_found("approval"))?;
            if approval.decision.is_some() {
                return Err((error_code::CONFLICT, "approval already decided".into()));
            }
            let opened = match (&approval.folder, decide.open_folder) {
                (_, false) => None,
                (Some(folder), true) if decide.decision == ApprovalDecision::Session => {
                    Some(folder.path.clone())
                }
                _ => {
                    return Err((
                        error_code::INVALID_PARAMS,
                        "open_folder needs a session decision and an approval with a folder".into(),
                    ))
                }
            };
            approval.decision = Some(decide.decision);
            approval.answered_from = Some(decide.answered_from);
            approval.note = decide.note;
            approval.decided_at = Some(chrono::Utc::now());
            let approval = approval.clone();
            let session_id = approval.session_id.clone();
            if let (Some(path), Ok(s)) = (opened, session_mut(data, &session_id)) {
                s.extra_folders.push(path);
                events.push(Event::SessionChanged(s.clone()));
            }
            events.push(Event::ApprovalDecided(approval.clone()));
            let still_pending = data
                .approvals
                .iter()
                .any(|a| a.session_id == session_id && a.decision.is_none());
            if !still_pending && approval.decision != Some(ApprovalDecision::Deny) {
                if let Ok(s) = session_mut(data, &session_id) {
                    s.state = SessionState::Running;
                    s.waiting_reason = None;
                    events.push(Event::SessionChanged(s.clone()));
                }
            }
            ok(json!(approval))
        }
        INBOX_LIST => {
            let include = params
                .get("include_dismissed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let list: Vec<&SourceItem> = data
                .inbox
                .iter()
                .filter(|i| include || !i.dismissed)
                .collect();
            ok(json!(list))
        }
        INBOX_REFRESH => ok(json!({"errors": data.inbox_refresh_errors})),
        INBOX_MARK_SEEN | INBOX_DISMISS => {
            let id = str_param(params, "id")?;
            let item = data
                .inbox
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or_else(|| not_found("item"))?;
            if name == INBOX_MARK_SEEN {
                item.seen = true;
                item.changes.clear();
            } else {
                item.dismissed = true;
            }
            let item = item.clone();
            let unseen = data
                .inbox
                .iter()
                .filter(|i| !i.seen && !i.dismissed)
                .count() as u32;
            events.push(Event::InboxChanged { unseen });
            ok(json!(item))
        }
        POLICIES_LIST => ok(json!(data.policies)),
        POLICIES_SAVE => {
            admin_check(data, params)?;
            let profile: PolicyProfile =
                serde_json::from_value(params.get("profile").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            data.policies.retain(|p| p.name != profile.name);
            data.policies.push(profile.clone());
            ok(json!(profile))
        }
        POLICIES_DELETE => {
            admin_check(data, params)?;
            let n = str_param(params, "name")?.to_string();
            data.policies.retain(|p| p.name != n);
            ok(json!({}))
        }
        SETTINGS_GET => {
            let mut answer = json!(data.settings);
            if data.settings_without_remote_control {
                if let Some(map) = answer.as_object_mut() {
                    map.remove("remote_control");
                }
            }
            ok(answer)
        }
        SETTINGS_SAVE => {
            admin_check(data, params)?;
            let new: Settings =
                serde_json::from_value(params.get("settings").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            if let Some(problem) = path_setting_problem("Claude Code", &new.claude_path)
                .or_else(|| path_setting_problem("Codex", &new.codex_path))
            {
                return Err((error_code::INVALID_PARAMS, problem));
            }
            data.settings = new;
            ok(json!(data.settings))
        }
        AGENTS_PROGRAMS => {
            let Some(found) = &data.programs else {
                return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
            };
            let list: Vec<AgentProgram> = found
                .iter()
                .map(|p| {
                    let set = match p.agent {
                        AgentKind::Claude => &data.settings.claude_path,
                        AgentKind::Codex => &data.settings.codex_path,
                    };
                    if set.is_empty() {
                        p.clone()
                    } else {
                        AgentProgram {
                            agent: p.agent,
                            source: ProgramSource::Setting,
                            path: Some(set.replace("~/", "/home/dev/")),
                            problem: None,
                        }
                    }
                })
                .collect();
            ok(json!(list))
        }
        CREDENTIALS_LIST => ok(json!(data.credentials)),
        CREDENTIALS_SAVE => {
            admin_check(data, params)?;
            let binding: CredentialBinding =
                serde_json::from_value(params.get("binding").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            data.credentials.retain(|c| c.name != binding.name);
            data.credentials.push(binding.clone());
            ok(json!(binding))
        }
        CREDENTIALS_DELETE => {
            admin_check(data, params)?;
            let n = str_param(params, "name")?.to_string();
            data.credentials.retain(|c| c.name != n);
            ok(json!({}))
        }
        HOSTS_LIST => ok(json!(data.hosts)),
        HOSTS_ADD => {
            admin_check(data, params)?;
            let name = str_param(params, "name")?;
            let known = data.hosts.iter().position(|h| h.name == name);
            let mut host = match known {
                Some(at) => data.hosts.remove(at),
                None => Host {
                    name: name.into(),
                    ssh_target: str_param(params, "ssh_target")?.into(),
                    daemon_version: None,
                    status: HostStatus::Connecting,
                    update_command: None,
                    claude_path: Some(String::new()),
                    codex_path: Some(String::new()),
                },
            };
            if let Ok(path) = str_param(params, "claude_path") {
                host.claude_path = Some(path.into());
            }
            if let Ok(path) = str_param(params, "codex_path") {
                host.codex_path = Some(path.into());
            }
            data.hosts.push(host.clone());
            events.push(Event::HostChanged(host.clone()));
            ok(json!(host))
        }
        HOSTS_REMOVE => {
            admin_check(data, params)?;
            let n = str_param(params, "name")?.to_string();
            data.hosts.retain(|h| h.name != n);
            ok(json!({}))
        }
        REPOS_LIST => ok(json!(data.repos)),
        REPOS_SAVE => {
            let repo: RepoConfig =
                serde_json::from_value(params.get("repo").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            data.repos.retain(|r| r.path != repo.path);
            data.repos.push(repo.clone());
            ok(json!(repo))
        }
        NOTES_LIST => {
            let id = str_param(params, "session_id")?;
            let list: Vec<&Note> = data.notes.iter().filter(|n| n.session_id == id).collect();
            ok(json!(list))
        }
        NOTES_EXPORT => {
            ok(json!({"path": "/home/u/Second Brain/Switchyard Logs/2026-12-21 agent.md"}))
        }
        USAGE_SUMMARY => {
            let mut total = TokenUsage::default();
            for u in data.usage_by_session.values() {
                total.input_tokens += u.input_tokens;
                total.output_tokens += u.output_tokens;
                total.cache_read_tokens += u.cache_read_tokens;
                total.cache_write_tokens += u.cache_write_tokens;
                total.estimated_cost_usd += u.estimated_cost_usd;
            }
            let mut value = json!(UsageSummary {
                total,
                by_session: data.usage_by_session.clone(),
                unpriced_models: vec![],
            });
            match &data.unpriced_models {
                Some(models) => value["unpriced_models"] = json!(models),
                None => {
                    value.as_object_mut().unwrap().remove("unpriced_models");
                }
            }
            ok(value)
        }
        USAGE_HISTORY => usage_history(data, params),
        MACHINE_STATUS => machine_status(data, params),
        n if n.starts_with("tool_files.") && !data.tool_files_supported => {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        TOOL_FILES_LIST => ok(json!(data
            .tool_files
            .iter()
            .map(|f| &f.file)
            .collect::<Vec<_>>())),
        TOOL_FILES_READ => {
            let id = str_param(params, "id")?;
            let found = data
                .tool_files
                .iter()
                .find(|f| f.file.id == id)
                .ok_or_else(|| not_found("file"))?;
            if let Some(problem) = &found.file.problem {
                return Err((error_code::INVALID_PARAMS, problem.clone()));
            }
            ok(tool_file_content(found))
        }
        TOOL_FILES_SAVE => {
            admin_check(data, params)?;
            let id = str_param(params, "id")?.to_string();
            let content = str_param(params, "content")?.to_string();
            let revision = params
                .get("revision")
                .and_then(Value::as_str)
                .map(str::to_string);
            let found = data
                .tool_files
                .iter_mut()
                .find(|f| f.file.id == id)
                .ok_or_else(|| not_found("file"))?;
            if let Some(problem) = &found.file.problem {
                return Err((error_code::INVALID_PARAMS, problem.clone()));
            }
            if found.revision != revision {
                return Err((
                    error_code::CONFLICT,
                    format!("{} changed on disk after you opened it.", found.file.name),
                ));
            }
            if found.file.name.ends_with(".json")
                && serde_json::from_str::<Value>(&content).is_err()
            {
                return Err((
                    error_code::INVALID_PARAMS,
                    format!(
                        "{} is not valid JSON, so nothing was saved.",
                        found.file.name
                    ),
                ));
            }
            let number = found
                .revision
                .as_deref()
                .and_then(|r| r.strip_prefix("rev-"))
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(0)
                + 1;
            found.revision = Some(format!("rev-{number}"));
            found.content = content;
            found.file.exists = true;
            found.file.size = found.content.len() as u64;
            found.file.modified_at = Some(chrono::Utc::now());
            ok(tool_file_content(found))
        }
        EXTENSIONS_WARNINGS => match &data.extension_warnings {
            Some(list) => ok(json!(list)),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        n if (n.starts_with("extensions.") || n.starts_with("marketplaces."))
            && !data.extensions_supported =>
        {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        EXTENSIONS_LIST => {
            let agent: Option<AgentKind> = params
                .get("agent")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let visible = params.get("session_id").and_then(Value::as_str).map(|id| {
                data.extensions_by_session
                    .get(id)
                    .cloned()
                    .unwrap_or_default()
            });
            let list: Vec<&Extension> = data
                .extensions
                .iter()
                .filter(|e| agent.is_none_or(|a| e.agent == a))
                .filter(|e| visible.as_ref().is_none_or(|ids| ids.contains(&e.id)))
                .collect();
            ok(json!(list))
        }
        EXTENSIONS_GET => {
            let id = str_param(params, "id")?;
            let extension = data
                .extensions
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| not_found("extension"))?
                .clone();
            let skills: Vec<Extension> = data
                .extensions
                .iter()
                .filter(|e| e.plugin_id.as_deref() == Some(id))
                .cloned()
                .collect();
            ok(json!(ExtensionDetail {
                markdown: format!(
                    "# {}\n\n{}\n\n- one **bold** idea\n- `code` span\n",
                    extension.name, extension.description
                ),
                files: vec!["SKILL.md".into(), "scripts/run.sh".into()],
                skills,
                extension,
            }))
        }
        EXTENSIONS_SET_ENABLED => {
            admin_check(data, params)?;
            let id = str_param(params, "id")?.to_string();
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let e = data
                .extensions
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or_else(|| not_found("extension"))?;
            if !e.can_toggle {
                return Err((error_code::POLICY_DENIED, "cannot be toggled".into()));
            }
            e.enabled = enabled;
            let e = e.clone();
            events.push(Event::ExtensionsChanged {});
            ok(json!(e))
        }
        EXTENSIONS_AVAILABLE => ok(json!(data.available)),
        EXTENSIONS_INSTALL => {
            admin_check(data, params)?;
            let name = str_param(params, "name")?.to_string();
            let a = data
                .available
                .iter_mut()
                .find(|a| a.name == name)
                .ok_or_else(|| not_found("plugin"))?;
            a.installed = true;
            let ext = Extension {
                id: format!("plugin:{name}"),
                kind: ExtensionKind::Plugin,
                agent: a.agent,
                scope: ExtensionScope::User,
                name: name.clone(),
                description: a.description.clone(),
                version: a.version.clone(),
                source: Some(a.marketplace.clone()),
                path: format!("/home/u/.claude/plugins/{name}"),
                enabled: true,
                can_toggle: true,
                can_remove: true,
                plugin_id: None,
                runs_code: vec!["hooks".into()],
            };
            data.extensions.push(ext.clone());
            events.push(Event::ExtensionsChanged {});
            ok(json!(ext))
        }
        EXTENSIONS_UPDATE => {
            admin_check(data, params)?;
            let id = str_param(params, "id")?;
            let e = data
                .extensions
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| not_found("extension"))?;
            ok(json!(e))
        }
        EXTENSIONS_REMOVE => {
            admin_check(data, params)?;
            let id = str_param(params, "id")?.to_string();
            let e = data
                .extensions
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| not_found("extension"))?;
            if !e.can_remove {
                return Err((error_code::POLICY_DENIED, "cannot be removed".into()));
            }
            data.extensions.retain(|e| e.id != id);
            events.push(Event::ExtensionsChanged {});
            ok(json!({}))
        }
        MARKETPLACES_LIST => ok(json!(data.marketplaces)),
        MARKETPLACES_ADD => {
            admin_check(data, params)?;
            let agent: AgentKind =
                serde_json::from_value(params.get("agent").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            let source = str_param(params, "source")?.to_string();
            let m = Marketplace {
                agent,
                name: source.rsplit('/').next().unwrap_or("market").to_string(),
                source,
            };
            data.marketplaces.push(m.clone());
            events.push(Event::ExtensionsChanged {});
            ok(json!(m))
        }
        MARKETPLACES_REMOVE => {
            admin_check(data, params)?;
            let name = str_param(params, "name")?.to_string();
            data.marketplaces.retain(|m| m.name != name);
            events.push(Event::ExtensionsChanged {});
            ok(json!({}))
        }
        "connectors.list" => match &data.connectors {
            Some(list) => ok(json!(list)),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        "connectors.set_token" => {
            if data.connectors.is_none() {
                return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
            }
            admin_check(data, params)?;
            let n = str_param(params, "name")?.to_string();
            str_param(params, "token")?;
            if let Some(entry) = data
                .connectors
                .as_mut()
                .and_then(|l| l.iter_mut().find(|c| c.name == n))
            {
                entry.is_set = true;
            }
            ok(json!({}))
        }
        _ => Err((
            error_code::METHOD_NOT_FOUND,
            format!("method not found: {name}"),
        )),
    }
}
