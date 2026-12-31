use crate::api_types::{Credential, UsageHistory};
use crate::connectors::Service;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
/// In one piece: several threads answer on one connection, and their lines must not mix.
fn write_line(stream: &mut impl Write, line: String) -> std::io::Result<()> {
    stream.write_all((line + "\n").as_bytes())
}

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
    pub inbox: Vec<SourceItem>,
    pub hosts: Vec<Host>,
    pub settings: Settings,
    pub repos: Vec<RepoConfig>,
    pub credentials: Vec<Credential>,
    pub notes: Vec<Note>,
    pub rules: Vec<RuleFile>,
    pub briefs: HashMap<String, String>,
    pub diffs: HashMap<String, String>,
    /// `None` makes `connectors.*` answer method-not-found, like a Core that predates them.
    pub connectors: Option<Vec<ConnectorStatus>>,
    /// False answers method-not-found to the calls about connectors that are newer than
    /// `connectors.list` and `connectors.set_token`, like an older Core.
    pub connect_supported: bool,
    /// Token and server of each Yumdrake login: the very same token is not taken twice, and a
    /// saved one is refused at another address.
    pub tokens: HashMap<String, (String, String)>,
    /// How long the check of `connectors.connect` takes. A connection that closes meanwhile saves
    /// nothing.
    pub connect_delay: Duration,
    /// What `aws.profiles` answers. None: a Core without `aws_inbox`.
    pub aws: Option<AwsProfiles>,
    /// `calendar.*` and `hold.*`. None: a Core without `calendar` and `hold`.
    pub calendar: Option<super::FakeCalendar>,
    /// The `aws` object of every `settings.save`, as it was sent.
    pub aws_saved: Vec<Value>,
    /// Methods that are taken and never answered.
    pub silent: Vec<String>,
    pub extensions: Vec<Extension>,
    /// What `agents.programs` finds when no path is set. `None` answers method-not-found.
    pub programs: Option<Vec<AgentProgram>>,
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
    /// `settings.get` answers like a Core that predates `yumdrake_everyone`: without the field.
    pub settings_without_yumdrake_everyone: bool,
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
    /// False makes `sessions.remove` answer method-not-found, like an older Core.
    pub remove_supported: bool,
    /// Agents whose process is still alive: `sessions.remove` keeps them.
    pub live_agents: Vec<String>,
    pub inbox_refresh_errors: Vec<String>,
    /// False makes `inbox.open` and `inbox.digest` answer method-not-found, like an older Core.
    pub open_supported: bool,
    /// Items whose source does not answer: `inbox.open` adds `detail_error`.
    pub open_errors: HashMap<String, String>,
    /// How long `inbox.open` takes for an item; other calls are not held up.
    pub open_delays: HashMap<String, Duration>,
    /// How late `inbox.list` is answered, with the list as it was when it was asked.
    pub list_delay: Duration,
    /// False makes `sessions.workers` and `sessions.worker` answer method-not-found, like an older Core.
    pub workers_supported: bool,
    /// What `sessions.workers` answers for an agent. Made on the first question, so that asked again
    /// it is the same; a test changes it here.
    pub workers: BTreeMap<String, Workers>,
    /// False makes `sessions.answer` answer method-not-found, like an older Core.
    pub answers_supported: bool,
    /// False makes `sessions.pin` and `projects.*` answer method-not-found, like an older Core.
    pub projects_supported: bool,
    pub project_colors: BTreeMap<String, ProjectColor>,
    /// Every answer taken: the agent, the question and what was answered.
    pub answers: Vec<(String, Option<String>, Value)>,
    /// What the next `sessions.answer` calls fail with.
    pub answer_failure: Option<(i64, String)>,
    /// Agents whose answers cannot be delivered.
    pub failing_answers: Vec<String>,
    /// The questions of an agent that follow the open one.
    pub queued_questions: BTreeMap<String, Vec<Question>>,
    /// True: an agent that was told no does not come back to its prompt by itself.
    pub holds_prompt: bool,
    /// Agents whose terminal Core asks for as soon as an app registers.
    pub wanted_on_register: Vec<String>,
    /// `pulls.*`; None answers method-not-found and says no such capability, like an older Core.
    pub pulls: Option<super::FakePulls>,
    /// `None` answers method-not-found to `copies.*`, like an older Core.
    pub copies: Option<super::FakeCopies>,
    /// `search.*`; None is an older Core.
    pub search: Option<super::FakeSearch>,
    /// How long a method takes to answer; other calls are not held up.
    pub method_delays: HashMap<String, Duration>,
    /// Circles, collisions and limits; None is an older Core.
    pub watch: Option<super::FakeWatch>,
    /// `boards.*`. `None`: a Core without `jira_boards`.
    pub boards: Option<super::FakeBoards>,
    /// The plan screen. `None`: a Core without it.
    pub plan: Option<switchyard_proto::Plan>,
    /// Timeline, tunnels and logs. `None`: a Core without them.
    pub tools: Option<super::FakeTools>,
    /// Changing items and templates.
    pub tickets: super::FakeTickets,
    /// `servers.*`; `None` is an older Core.
    pub servers: Option<super::FakeServers>,
    /// `routines.*` and `saved_servers.*`. `None`: a Core without them.
    pub routines: Option<super::FakeRoutines>,
    /// Switching the engine (`sessions.switch_*`, `sessions.conversation`, `sessions.on_limit`);
    /// `None` is an older Core.
    pub switch: Option<super::FakeSwitch>,
    /// `telemetry.*`; `None` is an older Core.
    pub telemetry: Option<super::FakeTelemetry>,
    pub later: super::FakeLater,
    /// Every request seen, in order. Parameters are kept so tests can check what was sent.
    pub kinds: super::FakeKinds,
    pub requests: Vec<(String, Value)>,
    /// Methods that answer with an internal error, to exercise error states.
    pub failing_methods: Vec<String>,
    /// Methods that answer once and then fail, to show old figures kept after a failed poll.
    pub failing_after_first: Vec<String>,
    served_once: Vec<String>,
    next_id: u32,
    pub insight: super::fake_insight::FakeInstruments,
}

impl Default for FakeData {
    fn default() -> Self {
        FakeData {
            sessions: vec![],
            inbox: vec![],
            hosts: vec![Host {
                name: LOCAL_HOST.into(),
                ssh_target: String::new(),
                daemon_version: Some("0.1.0".into()),
                status: HostStatus::Connected,
                update_command: None,
                claude_path: None,
                codex_path: None,
                opencode_path: None,
            }],
            settings: Settings::default(),
            repos: vec![],
            credentials: vec![],
            notes: vec![],
            rules: vec![],
            briefs: HashMap::new(),
            diffs: HashMap::new(),
            connectors: None,
            connect_supported: true,
            tokens: HashMap::new(),
            connect_delay: Duration::ZERO,
            silent: vec![],
            extensions: vec![],
            programs: Some(found_programs()),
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
            settings_without_yumdrake_everyone: false,
            tool_files_supported: true,
            workers_supported: true,
            answers_supported: true,
            projects_supported: true,
            project_colors: BTreeMap::new(),
            answers: vec![],
            answer_failure: None,
            failing_answers: vec![],
            queued_questions: BTreeMap::new(),
            holds_prompt: false,
            wanted_on_register: vec![],
            tickets: Default::default(),
            servers: None,
            routines: None,
            switch: None,
            telemetry: None,
            later: Default::default(),
            insight: Default::default(),
            kinds: Default::default(),
            workers: BTreeMap::new(),
            tool_files: vec![],
            extension_warnings: Some(vec![]),
            update: FakeUpdate::default(),
            direct_terminal: false,
            stop_all_delay: Duration::ZERO,
            launches: BTreeMap::new(),
            suggest: FakeSuggest::Unsupported,
            suggest_delay: Duration::ZERO,
            usage_by_session: BTreeMap::new(),
            remove_supported: true,
            live_agents: vec![],
            inbox_refresh_errors: vec![],
            open_supported: true,
            open_errors: HashMap::new(),
            open_delays: HashMap::new(),
            pulls: None,
            copies: None,
            search: None,
            watch: None,
            boards: None,
            plan: None,
            tools: None,
            method_delays: HashMap::new(),
            list_delay: Duration::ZERO,
            aws: None,
            calendar: None,
            aws_saved: vec![],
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
    open: Arc<AtomicUsize>,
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
            open: Arc::default(),
        };
        let runs: Streams = Arc::default();
        let open = core.open.clone();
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
                let open = open.clone();
                std::thread::spawn(move || {
                    open.fetch_add(1, Ordering::SeqCst);
                    serve_connection(stream, data, subscribers, clients, runs);
                    open.fetch_sub(1, Ordering::SeqCst);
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

    /// Connections that are open now.
    pub fn open_connections(&self) -> usize {
        self.open.load(Ordering::SeqCst)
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

    /// Drops only the connection that was opened last, such as that of a sign-in.
    pub fn kick_newest_client(&self) {
        if let Some(client) = self.clients.lock().unwrap().pop() {
            let _ = client.shutdown(std::net::Shutdown::Both);
        }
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
    let gone = Arc::new(AtomicBool::new(false));
    // Closing the connection of a sign-in cancels it.
    let mut signs_in = false;
    for line in BufReader::new(read_half).lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            let reply = Response::err(None, error_code::PARSE, "parse error");
            let _ = write_line(&mut writer, serde_json::to_string(&reply).unwrap());
            continue;
        };
        signs_in |= request.method == "calendar.sign_in";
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
                    let _ = write_line(
                        &mut run,
                        json!({"jsonrpc": "2.0", "method": "stop", "params": {}}).to_string(),
                    );
                }
                let end = std::time::Instant::now() + RUN_STOP_WAIT;
                while exited_count(&data) < before + live.len() && std::time::Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(20));
                }
                stopped_runs = Some(live.len());
            }
        }
        {
            let mut guard = data.lock().unwrap();
            if guard.silent.contains(&request.method) {
                guard
                    .requests
                    .push((request.method.clone(), request.params.clone()));
                continue;
            }
        }
        let late = {
            let mut guard = data.lock().unwrap();
            match request.method.as_str() {
                method::TEMPLATES_LIST => guard.tickets.late_list.take(),
                name => guard.later.late.remove(name),
            }
        };
        if let (Some(delay), Ok(mut late)) = (late, writer.try_clone()) {
            let outcome = {
                let mut guard = data.lock().unwrap();
                guard
                    .requests
                    .push((request.method.clone(), request.params.clone()));
                handle(&mut guard, &request.method, &request.params).0
            };
            let reply = response(request.id, outcome);
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                let _ = write_line(&mut late, serde_json::to_string(&reply).unwrap());
            });
            continue;
        }
        let delay = {
            let guard = data.lock().unwrap();
            match request.method.as_str() {
                method::WORKSPACE_SUGGEST => Some(guard.suggest_delay),
                method::INBOX_OPEN => request.params["id"]
                    .as_str()
                    .and_then(|id| guard.open_delays.get(id).copied()),
                other => guard
                    .method_delays
                    .get(other)
                    .copied()
                    .or_else(|| guard.tickets.delay(other, &request.params)),
            }
        };
        if let Some(delay) = delay.filter(|d| !d.is_zero()) {
            // Answered later from its own thread, so the other calls of this connection go on.
            let (data, id, params) = (data.clone(), request.id, request.params.clone());
            // Seen when it arrives, not when it is answered.
            data.lock()
                .unwrap()
                .requests
                .push((request.method.clone(), params.clone()));
            if let Ok(mut late) = writer.try_clone() {
                let name = request.method.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    let (outcome, _) = handle(&mut data.lock().unwrap(), &name, &params);
                    let reply = match outcome {
                        Ok(value) => Response::ok(id, value),
                        Err((code, message)) => Response::err(Some(id), code, message),
                    };
                    let _ = write_line(&mut late, serde_json::to_string(&reply).unwrap());
                });
                continue;
            }
        }
        let late_list = {
            let mut guard = data.lock().unwrap();
            let delay = guard.list_delay;
            (request.method == method::INBOX_LIST && !delay.is_zero()).then(|| {
                guard
                    .requests
                    .push((request.method.clone(), request.params.clone()));
                (
                    delay,
                    handle(&mut guard, &request.method, &request.params).0,
                )
            })
        };
        if let Some((delay, outcome)) = late_list {
            if let Ok(mut late) = writer.try_clone() {
                let id = request.id;
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    let reply = match outcome {
                        Ok(value) => Response::ok(id, value),
                        Err((code, message)) => Response::err(Some(id), code, message),
                    };
                    let _ = write_line(&mut late, serde_json::to_string(&reply).unwrap());
                });
                continue;
            }
        }
        let delay = {
            let guard = data.lock().unwrap();
            (request.method == method::CONNECTORS_CONNECT && request.params.get("name").is_some())
                .then_some(guard.connect_delay)
        };
        if let Some(delay) = delay.filter(|d| !d.is_zero()) {
            let (data, id, params, gone) = (
                data.clone(),
                request.id,
                request.params.clone(),
                gone.clone(),
            );
            let subscribers = subscribers.clone();
            data.lock()
                .unwrap()
                .requests
                .push((request.method.clone(), request.params.clone()));
            if let Ok(mut late) = writer.try_clone() {
                std::thread::spawn(move || {
                    std::thread::sleep(delay);
                    if gone.load(Ordering::SeqCst) {
                        return;
                    }
                    let (outcome, events) =
                        handle(&mut data.lock().unwrap(), &request.method, &params);
                    let _ = write_line(
                        &mut late,
                        serde_json::to_string(&response(id, outcome)).unwrap(),
                    );
                    for event in events {
                        broadcast(&subscribers, &event);
                    }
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
        let reply = response(request.id, outcome);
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
    gone.store(true, Ordering::SeqCst);
    if signs_in && super::fake_calendar::sign_in_closed(&mut data.lock().unwrap()) {
        broadcast(&subscribers, &Event::CalendarChanged {});
    }
}

pub(crate) type Outcome = Result<Value, (i64, String)>;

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

/// An item as `inbox.list` sends it: of the layout only what a row shows.
fn slim(item: &SourceItem) -> SourceItem {
    let mut item = item.clone();
    item.detail = item.detail.map(|d| ItemDetail {
        type_label: d.type_label,
        chips: d.chips,
        digest: d.digest,
        ..ItemDetail::default()
    });
    item
}

pub(super) fn inbox_changed(data: &FakeData) -> Event {
    let unseen = data
        .inbox
        .iter()
        .filter(|i| !i.seen && !i.dismissed)
        .count() as u32;
    Event::InboxChanged { unseen }
}

fn not_found(what: &str) -> (i64, String) {
    (error_code::NOT_FOUND, format!("{what} not found"))
}

fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, (i64, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or((error_code::INVALID_PARAMS, format!("missing {key}")))
}

/// A refusal of a connector or of a server carries its field: the handler writes it in front of the message.
fn response(id: u64, outcome: Outcome) -> Response {
    match outcome {
        Ok(value) => Response::ok(id, value),
        Err((code, message)) => match message.split_once(DATA_MARK) {
            Some((data, reason)) => Response::failure(
                Some(id),
                switchyard_proto::RpcError {
                    code,
                    message: reason.into(),
                    data: serde_json::from_str(data).ok(),
                },
            ),
            None => match message.split_once(FIELD_MARK) {
                Some((field, reason)) => Response::failure(
                    Some(id),
                    switchyard_proto::RpcError {
                        code,
                        message: reason.into(),
                        data: Some(json!({"field": field, "reason": reason})),
                    },
                ),
                _ => match message.split_once(COMMAND_MARK) {
                    Some((command, reason)) if code == error_code::CONNECTOR_REFUSED => {
                        Response::failure(
                            Some(id),
                            switchyard_proto::RpcError {
                                code,
                                message: reason.into(),
                                data: Some(json!({"reason": reason, "command": command})),
                            },
                        )
                    }
                    _ => Response::err(Some(id), code, message),
                },
            },
        },
    }
}

pub(super) const FIELD_MARK: char = '\u{1}';
/// The same for what a refusal says to run.
pub(super) const COMMAND_MARK: char = '\u{2}';
/// Comes after the `data` of a refusal, as JSON, and before its message.
pub(super) const DATA_MARK: char = '\u{3}';

fn refused(field: &str, reason: impl std::fmt::Display) -> (i64, String) {
    (
        error_code::CONNECTOR_REFUSED,
        format!("{field}{FIELD_MARK}{reason}"),
    )
}

/// The services as the Mac's tests have them: a token with "bad" is refused, one with "offline"
/// finds no service, one with "limited" lacks a permission, and there is no site "nosuch".
fn connect(data: &mut FakeData, params: &Value, events: &mut Vec<Event>) -> Outcome {
    let name = str_param(params, "name")?.to_string();
    let Some(service) = Service::from_name(&name) else {
        return Err((error_code::INVALID_PARAMS, "no such connector".into()));
    };
    let title = service.title();
    let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_string);
    let unchecked = params.get("unchecked") == Some(&json!(true));
    let token = text("token").unwrap_or_default();
    let saved = data
        .connectors
        .iter()
        .flatten()
        .any(|c| c.name == name && c.is_set);
    if token.is_empty() && !saved {
        return Err(refused("token", "Paste a token first."));
    }
    let site = text("site").map(|s| format!("https://{s}"));
    if site.as_deref().is_some_and(|s| s.contains("nosuch")) {
        let host = text("site").unwrap_or_default();
        return Err(refused("site", format!("There is no Jira site at {host}.")));
    }
    if !unchecked && token.starts_with("xoxb") {
        return Err(refused(
            "token",
            "This is a bot token. Copy the User OAuth Token.",
        ));
    }
    if !unchecked && token.contains("bad") {
        let words = if service == Service::Jira {
            "Jira did not accept this email and token.".to_string()
        } else {
            format!("{title} did not accept this token.")
        };
        return Err(refused("token", words));
    }
    if !unchecked && token.contains("offline") {
        return Err((
            error_code::CONNECTOR_UNREACHABLE,
            format!("{title} cannot be reached."),
        ));
    }
    let yumdrake = matches!(service, Service::Yumdrake | Service::YumdrakeAgents);
    if yumdrake {
        let other = if service == Service::Yumdrake {
            Service::YumdrakeAgents
        } else {
            Service::Yumdrake
        };
        if !token.is_empty() && data.tokens.get(other.name()).is_some_and(|t| t.0 == token) {
            return Err(refused("token", "Agents need a token of their own."));
        }
        let server = text("site").unwrap_or_else(|| data.settings.yumdrake_url.clone());
        // Logins that the data came with belong to the address it came with.
        for login in data.connectors.iter().flatten() {
            if login.is_set && login.name.starts_with("yumdrake") {
                let old = (String::new(), data.settings.yumdrake_url.clone());
                data.tokens.entry(login.name.clone()).or_insert(old);
            }
        }
        // A saved token never goes to another address.
        let elsewhere = data.tokens.get(&name).is_some_and(|t| t.1 != server);
        if token.is_empty() && elsewhere {
            return Err(refused("token", "Enter the token again for this address."));
        }
        data.settings.yumdrake_url = server.clone();
        if !token.is_empty() {
            data.tokens.insert(name.clone(), (token.clone(), server));
        }
    }
    if service == Service::Jira {
        if let Some(site) = site {
            data.settings.jira_base_url = site;
        }
        if let Some(email) = text("email") {
            data.settings.jira_email = email;
        }
    }
    if let Some(source) = service.source() {
        if !data.settings.enabled_sources.contains(&source) {
            data.settings.enabled_sources.push(source);
        }
    }
    let limited = !unchecked && token.contains("limited");
    let mut entry = ConnectorStatus {
        name: name.clone(),
        is_set: true,
        ..ConnectorStatus::default()
    };
    if limited {
        entry.state = ConnectorState::Incomplete;
        entry.missing = match service {
            Service::Github => vec!["repo".into()],
            Service::Yumdrake => vec!["view_logs".into()],
            _ => vec!["channels:history".into()],
        };
    } else if !unchecked {
        entry.state = ConnectorState::Connected;
    }
    if !unchecked {
        let (account, place) = match service {
            Service::Jira => (
                "Sam Example",
                data.settings
                    .jira_base_url
                    .trim_start_matches("https://")
                    .to_string(),
            ),
            Service::Github => ("sam-example", "github.com".into()),
            Service::Slack => ("sam", "Acme workspace".into()),
            Service::Onepassword => ("service account", "3 vaults".into()),
            Service::Yumdrake => ("Sam Example", yumdrake_host(data)),
            Service::YumdrakeAgents => ("switchyard-agents", yumdrake_host(data)),
            Service::Aws => unreachable!("aws has a connect of its own"),
        };
        entry.account = Some(account.into());
        entry.place = Some(place);
        entry.access = yumdrake.then_some(ConnectorAccess::ReadOnly);
    }
    put_connector(data, entry.clone());
    events.push(Event::ConnectorsChanged {});
    Ok(json!(entry))
}

fn yumdrake_host(data: &FakeData) -> String {
    let server = &data.settings.yumdrake_url;
    let host = server.split_once("://").map_or(&**server, |(_, host)| host);
    host.to_string()
}

fn put_connector(data: &mut FakeData, entry: ConnectorStatus) {
    let list = data.connectors.get_or_insert_with(Vec::new);
    match list.iter_mut().find(|c| c.name == entry.name) {
        Some(slot) => *slot = entry,
        None => list.push(entry),
    }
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
    let mut outcome = super::fake_plan::answer(data, method_name, params)
        .or_else(|| super::fake_tools::answer(data, method_name, params, &mut events))
        .or_else(|| super::fake_boards::answer(data, method_name, params, &mut events))
        .or_else(|| super::fake_routines::answer(data, method_name, params, &mut events))
        .or_else(|| super::fake_servers::answer(data, method_name, params, &mut events))
        .or_else(|| super::fake_switch::answer(data, method_name, params, &mut events))
        .or_else(|| super::fake_calendar::answer(data, method_name, params, &mut events))
        .or_else(|| super::fake_telemetry::answer(data, method_name, params))
        .unwrap_or_else(|| dispatch(data, method_name, params, &mut events));
    if let Ok(value) = &mut outcome {
        data.kinds.say(value);
    }
    (outcome, events)
}

fn projects(data: &FakeData) -> Value {
    let list: Vec<Project> = data
        .project_colors
        .iter()
        .map(|(path, color)| Project {
            path: path.clone(),
            color: *color,
        })
        .collect();
    json!(list)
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
            // An older Core, without the terminals, says nothing of what it can.
            let mut can = vec![];
            if data.direct_terminal {
                can.extend([CAPABILITY_DIRECT_TERMINAL, crate::state::CAPABILITY_FAKE]);
            }
            if data.kinds.on {
                can.push(switchyard_proto::CAPABILITY_AGENT_OPENCODE);
            }
            let mut connectors = data.connectors.iter().flatten();
            if data.direct_terminal && connectors.any(|c| c.name == "yumdrake") {
                can.push(switchyard_proto::CAPABILITY_YUMDRAKE);
            }
            if data.aws.is_some() {
                can.push(switchyard_proto::CAPABILITY_AWS_INBOX);
            }
            if let Some(calendar) = &data.calendar {
                if calendar.offers_calendar {
                    can.push(switchyard_proto::CAPABILITY_CALENDAR);
                }
                if calendar.offers_hold {
                    can.push(switchyard_proto::CAPABILITY_HOLD);
                }
            }
            if data.servers.is_some() {
                can.push(CAPABILITY_SERVERS);
            }
            if let Some(routines) = &data.routines {
                if routines.offers_saved {
                    can.push(switchyard_proto::CAPABILITY_SAVED_SERVERS);
                }
                if routines.offers_routines {
                    can.push(switchyard_proto::CAPABILITY_ROUTINES);
                }
            }
            if data.switch.is_some() {
                can.push(CAPABILITY_ENGINE_SWITCH);
            }
            if data.telemetry.is_some() {
                can.push(switchyard_proto::CAPABILITY_TELEMETRY);
            }
            if data.servers.as_ref().is_some_and(|s| s.databases) {
                can.push(switchyard_proto::CAPABILITY_DATABASES);
            }
            if data.pulls.is_some() {
                can.push(CAPABILITY_PULLS);
            }
            if data.watch.is_some() {
                for c in [
                    switchyard_proto::CAPABILITY_CIRCLES,
                    switchyard_proto::CAPABILITY_COLLISIONS,
                    switchyard_proto::CAPABILITY_LIMITS,
                ] {
                    can.push(c);
                }
            }
            if data.search.is_some() {
                can.push(CAPABILITY_SEARCH);
            }
            if data.copies.is_some() {
                can.push(CAPABILITY_COPIES);
            }
            can.extend(data.later.capabilities());
            can.extend(data.insight.capabilities());
            if data.boards.is_some() {
                can.push(switchyard_proto::CAPABILITY_JIRA_BOARDS);
            }
            if data.boards.as_ref().is_some_and(|b| b.moves) {
                can.push(switchyard_proto::CAPABILITY_BOARD_MOVES);
            }
            if data.plan.is_some() {
                can.push(switchyard_proto::CAPABILITY_PLAN);
            }
            if data.tools.is_some() {
                can.extend([
                    switchyard_proto::CAPABILITY_TIMELINE,
                    switchyard_proto::CAPABILITY_TUNNELS,
                    switchyard_proto::CAPABILITY_LOGS,
                ]);
            }
            if !can.is_empty() {
                ping["capabilities"] = json!(can);
            }
            ok(ping)
        }
        TERMINALS_REGISTER | RUNS_STOP_ALL | SESSIONS_CONTINUE | RUNS_CLAIM | RUNS_STARTED
        | RUNS_EXITED
            if !data.direct_terminal =>
        {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        TERMINALS_REGISTER => {
            events.extend(
                data.wanted_on_register
                    .iter()
                    .map(|id| Event::TerminalWanted {
                        session_id: id.clone(),
                    }),
            );
            ok(json!({}))
        }
        RUNS_STARTED | RUNS_EXITED => ok(json!({})),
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
            let mut params = params.clone();
            let word = super::fake_kinds::set_aside(&mut params, "agent");
            let request: CreateSession = serde_json::from_value(params)
                .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            if !request.attachments.is_empty() {
                if let Some(failure) = data.later.attach_failure.clone() {
                    return Err(failure);
                }
            }
            let asked = request.source_item_id.clone().unwrap_or_default();
            if let Some(message) = data.tickets.create_failures.remove(&asked) {
                return Err((-32000, message));
            }
            data.next_id += 1;
            let id = format!("new-{}", data.next_id);
            if let Some(word) = word {
                data.kinds.words.insert(id.clone(), word);
            }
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
                progress: None,
                engines: Vec::new(),
                switching: None,
                on_limit: None,
                circles: None,
                circles_quiet: false,
                routine: None,
                collisions: 0,
                limit_stop: None,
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
                state: SessionState::Preparing,
                waiting_reason: None,
                pr_url: None,
                pull_needs_you: false,
                failure_reason: None,
                conversation_id: None,
                earlier_conversations: vec![],
                agent_started: false,
                remote_control,
                terminal: TerminalStatus::None,
                interruption: None,
                last_message: None,
                question: None,
                pinned: false,
                last_event_at: None,
                other_agents: vec![],
                opened_by: None,
                created_at: chrono::Utc::now(),
                ended_at: None,
                usage: TokenUsage::default(),
                copy_removed_at: Default::default(),
                files: None,
                running: 0,
                account: None,
            };
            data.sessions.push(session.clone());
            if let Some(message) = data.tickets.create_lost.remove(&asked) {
                return Err((-32000, message));
            }
            events.push(Event::SessionChanged(session.clone()));
            // Core answers at once and sets the agent up afterwards.
            if let Some(reason) = data.tickets.setup_failures.remove(&asked) {
                let mut failed = session.clone();
                failed.state = SessionState::Failed;
                failed.failure_reason = Some(reason);
                if let Some(last) = data.sessions.last_mut() {
                    *last = failed.clone();
                }
                events.push(Event::SessionChanged(failed));
            }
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
        SESSIONS_RETRY => {
            let id = str_param(params, "id")?.to_string();
            let s = session_mut(data, &id)?;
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
            s.pinned = false;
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
        SESSIONS_PIN if data.projects_supported => {
            let id = str_param(params, "id")?.to_string();
            let pinned = params.get("pinned").and_then(Value::as_bool);
            let s = session_mut(data, &id)?;
            s.pinned = pinned.ok_or((error_code::INVALID_PARAMS, "missing pinned".into()))?;
            let s = s.clone();
            events.push(Event::SessionChanged(s.clone()));
            ok(json!(s))
        }
        PROJECTS_LIST if data.projects_supported => ok(projects(data)),
        PROJECTS_SET_COLOR if data.projects_supported => {
            let path = str_param(params, "path")?.to_string();
            match params.get("color").filter(|c| !c.is_null()) {
                Some(color) => {
                    let color = serde_json::from_value(color.clone())
                        .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
                    data.project_colors.insert(path, color);
                }
                None => {
                    data.project_colors.remove(&path);
                }
            }
            events.push(Event::ProjectsChanged {});
            ok(projects(data))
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
        SESSIONS_ANSWER if data.answers_supported => answer_question(data, params, events),
        SESSIONS_BRIEF => {
            let id = str_param(params, "id")?;
            ok(json!({"markdown": data.briefs.get(id)}))
        }
        SESSIONS_DIFF => {
            let id = str_param(params, "id")?;
            ok(
                json!({"base": data.sessions.iter().find(|s| s.id == id).filter(|s| s.workspace_kind == WorkspaceKind::Scratch).map_or("main", |_| "4b825dc642cb6eb9a060e54bf8d69288fbee4904"), "patch": data.diffs.get(id).cloned().unwrap_or_default()}),
            )
        }
        SESSIONS_RULES => ok(json!(data.rules)),
        SESSIONS_WORKERS | SESSIONS_WORKER => {
            if !data.workers_supported {
                return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
            }
            let id = str_param(params, "id")?.to_string();
            let session = data.sessions.iter().find(|s| s.id == id);
            let session = session.ok_or_else(|| not_found("session"))?;
            let answer = data
                .workers
                .entry(id)
                .or_insert_with(|| super::sample_workers(session, chrono::Utc::now()));
            if name == SESSIONS_WORKERS {
                return ok(json!(answer));
            }
            let wanted = str_param(params, "worker")?;
            // Like Core: a worker that is not there has no task and no steps.
            ok(json!(answer
                .workers
                .iter()
                .find(|w| w.id == wanted)
                .map(super::sample_worker_detail)
                .unwrap_or_default()))
        }
        INBOX_LIST => {
            let include = params
                .get("include_dismissed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let list: Vec<SourceItem> = data
                .inbox
                .iter()
                .filter(|i| include || !i.dismissed)
                .map(slim)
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
            let item = slim(item);
            events.push(inbox_changed(data));
            ok(json!(item))
        }
        INBOX_OPEN | INBOX_DIGEST if !data.open_supported => {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        INBOX_OPEN | INBOX_DIGEST => {
            let id = str_param(params, "id")?;
            let item = data
                .inbox
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or_else(|| not_found("item"))?;
            let answer = if name == INBOX_DIGEST {
                if item.source != SourceKind::Slack {
                    return Err((error_code::INVALID_PARAMS, "not a Slack item".into()));
                }
                let detail = item.detail.get_or_insert_with(Default::default);
                detail.digest = Some(Digest::default());
                json!(item)
            } else {
                item.seen = true;
                item.changes.clear();
                let mut answer = json!(item);
                if let Some(why) = data.open_errors.get(id) {
                    answer["detail_error"] = json!(why);
                }
                answer
            };
            events.push(inbox_changed(data));
            ok(answer)
        }
        INBOX_DISMISS_MANY => {
            let ids: Vec<String> =
                serde_json::from_value(params.get("ids").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            let mut dismissed = 0;
            for item in &mut data.inbox {
                if !item.dismissed && ids.contains(&item.id) {
                    item.dismissed = true;
                    dismissed += 1;
                }
            }
            if !ids.is_empty() {
                events.push(inbox_changed(data));
            }
            ok(json!({"dismissed": dismissed}))
        }
        n if n.starts_with("templates.") => super::fake_tickets::dispatch(data, n, params, events),
        n if n.starts_with("copies.") => super::fake_copies::dispatch(data, n, params, events),
        BRANCHES_LIST | BRANCHES_FETCH | SESSIONS_FILES | SESSIONS_TOOLBOX
        | AGENTS_REFRESH_PATH | SESSIONS_ACCOUNT | ACCOUNTS_PREVIEW | RUNNING_LIST
        | RUNNING_STOP | BUNDLES_LIST | BUNDLES_ADD | BUNDLES_FROM_TICKET | BUNDLES_CANCEL
        | BUNDLES_REMOVE | BUNDLES_TOLD => super::fake_insight::dispatch(data, name, params),
        INBOX_ACT | INBOX_PEOPLE | INBOX_DRAFT_COMMENT => {
            super::fake_tickets::dispatch(data, name, params, events)
        }
        SESSIONS_PROGRESS | SESSIONS_ATTACH | INBOX_READY | TEACH_LIST | TEACH_LOOK | TEACH_ADD
        | TEACH_REFUSE => super::fake_012::dispatch(data, name, params, events),
        SETTINGS_GET => {
            let mut answer = json!(data.settings);
            if let Some(order) = data.switch.as_ref().and_then(|s| s.limit_order.clone()) {
                answer["on_limit"]["order"] = json!(order);
            }
            if data.settings_without_remote_control {
                if let Some(map) = answer.as_object_mut() {
                    map.remove("remote_control");
                }
            }
            if data.settings_without_yumdrake_everyone {
                if let Some(map) = answer.as_object_mut() {
                    map.remove("yumdrake_everyone");
                }
            }
            if let Some(word) = &data.kinds.default_agent {
                answer["default_agent"] = json!(word);
            }
            ok(answer)
        }
        SETTINGS_SAVE => {
            // A Core without `connectors.connect` may store what it is sent as all of the settings.
            let mut merged = if data.connect_supported {
                json!(data.settings)
            } else {
                json!({})
            };
            if let (Some(all), Some(sent)) = (
                merged.as_object_mut(),
                params.get("settings").and_then(Value::as_object),
            ) {
                all.extend(sent.clone());
            }
            if params.pointer("/settings/default_agent").is_some() {
                data.kinds.default_agent =
                    super::fake_kinds::set_aside(&mut merged, "default_agent");
            }
            let new: Settings = serde_json::from_value(merged)
                .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            if let Some(problem) = path_setting_problem("Claude Code", &new.claude_path)
                .or_else(|| path_setting_problem("Codex", &new.codex_path))
            {
                return Err((error_code::INVALID_PARAMS, problem));
            }
            data.settings = new;
            if let Some(sent) = params.pointer("/settings/aws") {
                data.aws_saved.push(sent.clone());
                super::aws_sample::apply_settings(data);
                events.push(Event::ConnectorsChanged {});
            }
            if params.pointer("/settings/calendar").is_some() {
                super::fake_calendar::apply_settings(data);
                events.push(Event::CalendarChanged {});
            }
            let mut answer = json!(data.settings);
            if let Some(word) = &data.kinds.default_agent {
                answer["default_agent"] = json!(word);
            }
            ok(answer)
        }
        AGENTS_KINDS if data.kinds.on => {
            let mut answer = json!(data.kinds.kinds());
            if let Some(list) = answer["kinds"].as_array_mut() {
                list.extend(data.kinds.raw.clone());
            }
            ok(answer)
        }
        HOSTS_CHECK => {
            let host = str_param(params, "name")?;
            let rows = data.kinds.checks.get(host).cloned();
            ok(json!({"host": host, "connected": rows.is_some(),
                "clis": rows.unwrap_or_default()}))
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
                        AgentKind::Opencode => &data.settings.opencode_path,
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
            let mut list = json!(list);
            if let Some(list) = list.as_array_mut() {
                list.extend(data.kinds.programs.iter().cloned());
            }
            ok(list)
        }
        CREDENTIALS_LIST => ok(json!(data.credentials)),
        CREDENTIALS_SAVE => {
            let binding: Credential =
                serde_json::from_value(params.get("binding").cloned().unwrap_or(Value::Null))
                    .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
            data.credentials.retain(|c| c.name != binding.name);
            data.credentials.push(binding.clone());
            ok(json!(binding))
        }
        CREDENTIALS_DELETE => {
            let n = str_param(params, "name")?.to_string();
            data.credentials.retain(|c| c.name != n);
            ok(json!({}))
        }
        HOSTS_LIST => ok(json!(data.hosts)),
        HOSTS_ADD => {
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
                    opencode_path: None,
                },
            };
            if let Ok(path) = str_param(params, "claude_path") {
                host.claude_path = Some(path.into());
            }
            if let Ok(path) = str_param(params, "codex_path") {
                host.codex_path = Some(path.into());
            }
            if let Ok(path) = str_param(params, "opencode_path") {
                host.opencode_path = Some(path.into()).filter(|p: &String| !p.is_empty());
            }
            data.hosts.push(host.clone());
            events.push(Event::HostChanged(host.clone()));
            ok(json!(host))
        }
        HOSTS_REMOVE => {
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
                return Err((error_code::CONFLICT, "cannot be toggled".into()));
            }
            e.enabled = enabled;
            let e = e.clone();
            events.push(Event::ExtensionsChanged {});
            ok(json!(e))
        }
        EXTENSIONS_AVAILABLE => ok(json!(data.available)),
        EXTENSIONS_INSTALL => {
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
            let id = str_param(params, "id")?;
            let e = data
                .extensions
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| not_found("extension"))?;
            ok(json!(e))
        }
        EXTENSIONS_REMOVE => {
            let id = str_param(params, "id")?.to_string();
            let e = data
                .extensions
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| not_found("extension"))?;
            if !e.can_remove {
                return Err((error_code::CONFLICT, "cannot be removed".into()));
            }
            data.extensions.retain(|e| e.id != id);
            events.push(Event::ExtensionsChanged {});
            ok(json!({}))
        }
        MARKETPLACES_LIST => ok(json!(data.marketplaces)),
        MARKETPLACES_ADD => {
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
            let name = str_param(params, "name")?.to_string();
            data.marketplaces.retain(|m| m.name != name);
            events.push(Event::ExtensionsChanged {});
            ok(json!({}))
        }
        n if n.starts_with("pulls.") => match &mut data.pulls {
            Some(pulls) => pulls.answer(n, params, &mut data.sessions, events),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        n @ (SESSIONS_TELL
        | SESSIONS_CIRCLES
        | SESSIONS_CIRCLES_QUIET
        | COLLISIONS_LIST
        | COLLISIONS_NOTES
        | COLLISIONS_DIFF
        | COLLISIONS_QUIET
        | LIMITS_GET
        | TERMINALS_TYPED) => match &mut data.watch {
            Some(watch) => watch.answer(n, params, &mut data.sessions, events),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        n if n.starts_with("search.") => match &mut data.search {
            Some(search) => search.answer(n, params, &mut data.sessions, events),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        "connectors.list" => match &data.connectors {
            Some(list) => ok(json!(list)),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        "connectors.connect"
        | "connectors.check"
        | "connectors.disconnect"
        | "connectors.test_query"
            if data.connectors.is_none() || !data.connect_supported =>
        {
            Err((error_code::METHOD_NOT_FOUND, "method not found".into()))
        }
        "connectors.connect" if params.get("name") == Some(&json!("aws")) => {
            super::aws_sample::connect(data, params, events)
        }
        "connectors.connect" => connect(data, params, events),
        "aws.profiles" => match &data.aws {
            Some(aws) => ok(json!(aws)),
            None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        },
        "connectors.check" | "connectors.disconnect" => {
            let n = str_param(params, "name")?.to_string();
            let Some(mut entry) = data
                .connectors
                .iter()
                .flatten()
                .find(|c| c.name == n)
                .cloned()
            else {
                return Err((error_code::INVALID_PARAMS, "no such connector".into()));
            };
            if name == "connectors.check" {
                entry.state = ConnectorState::Connected;
            } else {
                entry = ConnectorStatus {
                    name: n.clone(),
                    state: ConnectorState::NotSet,
                    ..ConnectorStatus::default()
                };
                data.tokens.remove(&n);
                if let Some(source) = Service::from_name(&n).and_then(Service::source) {
                    data.settings.enabled_sources.retain(|s| *s != source);
                }
            }
            put_connector(data, entry.clone());
            events.push(Event::ConnectorsChanged {});
            ok(json!(entry))
        }
        "connectors.test_query" => {
            let jql = str_param(params, "jql")?;
            if jql.contains("nonsense") || jql.contains("===") {
                Err(refused(
                    "jql",
                    "Error in the JQL query: expecting an operator but got '='.",
                ))
            } else {
                ok(json!({"count": 23}))
            }
        }
        "connectors.set_token" => {
            if data.connectors.is_none() {
                return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
            }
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

/// `sessions.answer` as the design's contract has it.
fn answer_question(
    data: &mut FakeData,
    params: &Value,
    events: &mut Vec<Event>,
) -> Result<Value, (i64, String)> {
    let asked: switchyard_proto::rpc::AnswerQuestion = serde_json::from_value(params.clone())
        .map_err(|e| (error_code::INVALID_PARAMS, e.to_string()))?;
    if let Some(failure) = &data.answer_failure {
        return Err(failure.clone());
    }
    if data.failing_answers.contains(&asked.id) {
        return Err((
            error_code::INTERNAL,
            "the Runner of this agent did not answer".into(),
        ));
    }
    let holds_prompt = data.holds_prompt;
    let queue = data.queued_questions.get_mut(&asked.id);
    let next = queue.and_then(|q| (!q.is_empty()).then(|| q.remove(0)));
    let session = session_mut(data, &asked.id)?;
    let open = session.question.as_ref().map(|q| q.id.clone());
    if asked.question_id != open || session.state != SessionState::WaitingOnMe {
        return Err((
            error_code::QUESTION_GONE,
            "that question is not open any more".into(),
        ));
    }
    let dialog = session
        .question
        .as_ref()
        .is_some_and(|q| q.kind != QuestionKind::Message);
    let codex = session.agent == AgentKind::Codex;
    let key = |k: &str| Step::Key(k.into());
    let typed = |text: &String| vec![Step::Paste(text.clone()), key("enter")];
    let mut steps = vec![];
    let mut stops = false;
    match &asked.answer {
        Answer::InTerminal {} => {}
        Answer::Text(text) if dialog => {
            if codex {
                steps.push(key("escape"));
            }
            steps.push(Step::Wait("prompt".into()));
            steps.extend(typed(text));
            stops = true;
        }
        Answer::Text(text) => steps = typed(text),
        Answer::Yes { .. } if !dialog => steps = typed(&"yes".into()),
        Answer::No {} if !dialog => steps = typed(&"no".into()),
        Answer::Yes { .. } if codex => steps.push(key("y")),
        Answer::No {} => {
            if codex {
                steps.push(key("escape"));
            }
            stops = dialog;
        }
        _ => {}
    }
    let answer = params.get("answer").cloned().unwrap_or(Value::Null);
    match next {
        Some(next) => {
            session.waiting_reason = Some(if next.kind == QuestionKind::Message {
                WaitingReason::Question
            } else {
                WaitingReason::Terminal
            });
            session.question = Some(next);
        }
        None => {
            session.question = None;
            session.state = SessionState::Running;
            session.waiting_reason = None;
        }
    }
    events.push(Event::SessionChanged(session.clone()));
    // Told no, the agent stops and is back at its prompt.
    if stops && !holds_prompt && session.question.is_none() {
        session.state = SessionState::WaitingOnMe;
        session.waiting_reason = Some(WaitingReason::Question);
        session.last_message = Some("Stopped, as you asked.".into());
        events.push(Event::SessionChanged(session.clone()));
    }
    data.answers.push((asked.id, asked.question_id, answer));
    Ok(json!({ "type": steps }))
}
