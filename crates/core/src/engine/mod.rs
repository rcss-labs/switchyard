//! The orchestration engine: implements the [`Api`] over the store, workspace operations,
//! secrets broker and intake. Split by concern; this file holds shared state and helpers.

mod account;
mod actions;
mod admin;
mod agent_env;
mod agent_usage;
mod agents;
mod askers;
mod attach;
mod aws;
mod boards;
mod branches;
mod bundles;
mod calendar;
pub use calendar::{CalendarError, LoginEnd};
mod circles;
mod collisions;
mod connectors;
mod copies;
mod creds;
pub use creds::{YumdrakeEnv, YumdrakeGap};
mod digest;
mod ext;
mod files_seen;
mod handover;
mod hold;
pub use hold::MeetingHold;
mod hooks;
mod inbox;
mod kinds;
mod launcher;
mod limits;
mod logs;
mod machine;
mod monitor;
mod oldtmux;
mod on_limit;
mod opencode;
mod own_file;
mod paused;
mod plan;
mod procs;
mod programs;
mod progress;
mod projects;
mod pulls;
mod questions;
mod ready;
mod remove;
mod routines;
mod running;
pub(crate) mod runs;
mod search;
pub(crate) mod servers;
mod sessions;
mod slack_marks;
mod suggest;
mod switch;
mod taught;
mod teach;
mod teach_files;
mod telemetry;
mod tell;
mod templates;
mod timeline;
mod timeline_log;
mod tool_files;
mod toolbox;
mod tunnels;
pub mod updates;
mod usage;
mod usage_history;
mod wind_down;
mod yumdrake;

use crate::api::{Api, Scope};
use crate::bus::EventBus;
use crate::call::Call;
use crate::config::CoreConfig;
use crate::remote::{HostCaller, HostLinks};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use switchyard_intake::HttpClient;
use switchyard_proto::SessionState;
use switchyard_proto::{error_code, Event, RpcError, Session, Settings};
use switchyard_runner::ops::{Backend, LocalBackend, RemoteBackend, Workspace};
use switchyard_runner::workers::WorkerCache;
use switchyard_secrets::Broker;
use switchyard_store::{Store, StoreError};
use tokio::sync::watch;

pub type ApiResult = Result<Value, RpcError>;

pub(crate) fn rpc(code: i64, message: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: message.into(),
        data: None,
    }
}
pub(crate) fn internal(e: impl std::fmt::Display) -> RpcError {
    rpc(error_code::INTERNAL, e.to_string())
}
pub(crate) fn invalid(m: impl Into<String>) -> RpcError {
    rpc(error_code::INVALID_PARAMS, m)
}
pub(crate) fn conflict(m: impl Into<String>) -> RpcError {
    rpc(error_code::CONFLICT, m)
}
pub(crate) fn not_found(what: &str) -> RpcError {
    rpc(error_code::NOT_FOUND, format!("{what} not found"))
}
pub(crate) fn to_value<T: Serialize>(v: &T) -> ApiResult {
    serde_json::to_value(v).map_err(internal)
}

pub(crate) fn store_err(e: StoreError) -> RpcError {
    match e {
        StoreError::NotFound(what) => rpc(error_code::NOT_FOUND, format!("{what} not found")),
        StoreError::Conflict(m) => conflict(m),
        e @ StoreError::NotUnderstood(_) => conflict(e.to_string()),
        other => internal(other),
    }
}

/// The agent has ended (or the owner is reviewing its result).
fn is_over(state: SessionState) -> bool {
    matches!(
        state,
        SessionState::Done | SessionState::Failed | SessionState::Review
    )
}

/// By computer and repository.
type WorktreeLocks = HashMap<(String, String), Arc<tokio::sync::Mutex<()>>>;

pub struct Engine {
    /// What each agent was given (agent_env.rs).
    agent_envs: agent_env::AgentEnvs,
    accounts: account::Accounts,
    toolboxes: toolbox::Toolboxes,
    branches: branches::BranchesState,
    files_seen: files_seen::FilesSeen,
    running: running::RunningState,
    timeline: timeline_log::TimelineLog,
    tunnels: tunnels::TunnelsState,
    servers: servers::State,
    // Calendar and held notifications
    calendar: calendar::CalendarState,
    hold: hold::Holder,
    telemetry: telemetry::Telemetry,
    pub(crate) cfg: CoreConfig,
    pub(crate) store: Arc<Store>,
    pub(crate) bus: EventBus,
    pub(crate) broker: Arc<Broker>,
    pub(crate) http: Arc<dyn HttpClient>,
    pub(crate) extensions: Arc<switchyard_extensions::Extensions>,
    pub(crate) links: OnceLock<Arc<HostLinks>>,
    /// Last hook event name per session, for state inference.
    pub(crate) last_events: Mutex<HashMap<String, String>>,
    /// Which directly run agents have said their first hook event since their run started.
    pub(crate) direct_watch: Mutex<hooks::DirectWatch>,
    /// Sessions being resumed right now, and recent resume times (to stop a crash loop).
    pub(crate) resuming: Mutex<std::collections::HashSet<String>>,
    /// What became of the tmux server of an earlier version when Core started.
    old_tmux: Mutex<switchyard_proto::oldtmux::OldServer>,
    pub(crate) runs: runs::RunTable,
    /// Set once Core knows again what it knew before its start.
    recovered: tokio::sync::watch::Sender<bool>,
    /// Credentials (session, name) whose failure the owner was told and that did not work since.
    told_credentials: Mutex<std::collections::HashSet<(String, String)>>,
    /// What `hosts.check` last found on each host.
    host_clis: Mutex<HashMap<String, Vec<switchyard_proto::CliCheck>>>,
    /// Sessions whose computer is being checked for the notice of the hosted model.
    hosted_checks: Mutex<std::collections::HashSet<String>>,
    pub(crate) resume_log: Mutex<HashMap<String, Vec<std::time::Instant>>>,
    pub(crate) resume_notes: Mutex<HashMap<String, String>>,
    /// What the agents ask and the owner has not answered.
    questions: questions::Questions,
    progress: progress::Board,
    plan: plan::Planner,
    /// What each connector's service last said.
    connectors: connectors::Connectors,
    project_colors: projects::ProjectColors,
    templates: templates::Templates,
    routines: routines::State,
    /// The inbox items a change of which is being sent.
    acting: Mutex<std::collections::HashSet<String>>,
    /// One lock for each repository on each computer: its worktrees are made one at a time.
    worktree_locks: Mutex<WorktreeLocks>,
    /// What agents of each host opened lately (agents.rs).
    openings: agents::Openings,
    /// What is kept of the taught text (taught.rs).
    taught: taught::Kept,
    /// Serialises read-modify-write of the settings.
    settings_lock: Mutex<()>,
    /// Serialises read-modify-write of session rows.
    pub(crate) session_lock: Mutex<()>,
    pub(crate) stop: watch::Sender<bool>,
    /// The calendar the usage days are cut in, and what each session's logs looked like at the last read.
    pub(crate) usage_ingest: usage::IngestState,
    pub(crate) updates: updates::UpdateState,
    machine: machine::MachineState,
    /// What was read of this computer's logs for the workers diagram.
    workers: Arc<WorkerCache>,
    /// The memory and private folders of `workspace.suggest`.
    suggest: suggest::Suggester,
    /// The summaries of marked Slack conversations.
    digests: digest::Digests,
    slack_marks: slack_marks::SlackMarks,
    /// One look at Yumdrake at a time: an older answer must not undo what a newer one settled.
    yumdrake_looking: tokio::sync::Mutex<()>,
    boards: boards::Boards,
    rounds: aws::Rounds,
    checks: ready::Checks,
    teach: teach::Teach,
    copies: copies::OldCopies,
    /// One copy of attached files at a time for an agent.
    attaching: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The log bundles that are unpacked now.
    bundles: bundles::Bundles,
    /// The big logs that are open.
    logs: logs::State,
    /// What is known of the agents' pull requests.
    pulls: pulls::Pulls,
    /// The index of old conversations.
    search: search::Searcher,
    switches: switch::Switches,
    circles: circles::Watcher,
    collisions: collisions::Collisions,
    limits: limits::LimitsWatch,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    me: std::sync::Weak<Engine>,
}

impl Engine {
    pub fn new(
        cfg: CoreConfig,
        store: Arc<Store>,
        broker: Arc<Broker>,
        http: Arc<dyn HttpClient>,
        bus: EventBus,
    ) -> Arc<Engine> {
        let extensions = Arc::new(switchyard_extensions::Extensions::new(
            Arc::new(switchyard_extensions::SystemRunner),
            cfg.home.clone(),
        ));
        let machine = machine::MachineState::new(cfg.machine_interval, cfg.docker.clone());
        let suggest = suggest::Suggester::new(cfg.data_dir.join("suggest"), suggest::RUN_LIMIT);
        let digests = digest::Digests::new(cfg.data_dir.join("digest"));
        let slack_marks = slack_marks::SlackMarks::load(&cfg.data_dir);
        let checks = ready::Checks::load(&cfg.data_dir);
        let teach = teach::Teach::load(&cfg.data_dir);
        let copies = copies::OldCopies::load(&cfg.data_dir);
        let connectors = connectors::Connectors::load(&cfg.data_dir);
        let pulls = pulls::Pulls::load(&cfg.data_dir);
        let search = search::Searcher::new(&cfg.data_dir);
        let project_colors = projects::ProjectColors::load(&cfg.data_dir);
        let templates = templates::Templates::load(&cfg.data_dir);
        let plan = plan::Planner::load(&cfg.data_dir);
        let routines = routines::State::load(&cfg.data_dir);
        let collisions = collisions::Collisions::load(&cfg.data_dir);
        let limits = limits::LimitsWatch::load(&cfg.data_dir);
        let tunnels = tunnels::TunnelsState::load(&cfg.data_dir);
        // Calendar and held notifications
        let calendar = calendar::CalendarState::default();
        let hold = hold::Holder::load(&cfg.data_dir);
        Arc::new_cyclic(|me| Engine {
            me: me.clone(),
            machine,
            suggest,
            digests,
            slack_marks,
            yumdrake_looking: Default::default(),
            boards: Default::default(),
            rounds: Default::default(),
            checks,
            teach,
            copies,
            agent_envs: Default::default(),
            accounts: Default::default(),
            toolboxes: Default::default(),
            branches: Default::default(),
            files_seen: Default::default(),
            running: Default::default(),
            timeline: timeline_log::TimelineLog::new(&cfg.data_dir),
            attaching: Mutex::default(),
            bundles: Default::default(),
            logs: Default::default(),
            pulls,
            search,
            switches: Default::default(),
            workers: Arc::default(),
            cfg,
            store,
            bus,
            broker,
            extensions,
            http,
            links: OnceLock::new(),
            last_events: Mutex::new(HashMap::new()),
            direct_watch: Mutex::new(Default::default()),
            resuming: Mutex::new(Default::default()),
            old_tmux: Mutex::new(switchyard_proto::oldtmux::OldServer::None),
            servers: Default::default(),
            telemetry: telemetry::Telemetry::new(Utc::now()),
            runs: runs::RunTable::new(),
            told_credentials: Mutex::default(),
            recovered: tokio::sync::watch::channel(false).0,
            host_clis: Mutex::new(HashMap::new()),
            hosted_checks: Default::default(),
            resume_log: Mutex::new(HashMap::new()),
            resume_notes: Mutex::new(HashMap::new()),
            questions: Default::default(),
            progress: Default::default(),
            plan,
            session_lock: Mutex::new(()),
            connectors,
            project_colors,
            templates,
            routines,
            acting: Mutex::default(),
            worktree_locks: Mutex::default(),
            openings: Default::default(),
            taught: Default::default(),
            settings_lock: Mutex::new(()),
            stop: watch::channel(false).0,
            usage_ingest: usage::IngestState::default(),
            updates: Default::default(),
            circles: Default::default(),
            collisions,
            limits,
            tunnels,
            calendar,
            hold,
            tasks: Mutex::new(Vec::new()),
        })
    }

    /// Connects the host links (built from the server's dispatcher) to the engine.
    pub fn set_links(&self, links: Arc<HostLinks>) {
        let _ = self.links.set(links);
    }

    /// The name that agents in tmux had, which only depends on the session.
    pub(crate) fn old_agent_socket_path(&self, session_id: &str) -> PathBuf {
        let short: String = session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(16)
            .collect();
        self.cfg.agent_socket_dir.join(format!("{short}.sock"))
    }

    /// What a host says about its runs right after a Core start waits until Core knows them again.
    async fn wait_recovered(&self) {
        let mut recovered = self.recovered.subscribe();
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(20),
            recovered.wait_for(|done| *done),
        )
        .await;
    }

    pub(crate) fn arc(&self) -> Arc<Engine> {
        self.me.upgrade().expect("engine is alive while serving")
    }

    pub fn links(&self) -> Option<&Arc<HostLinks>> {
        self.links.get()
    }

    /// Seeds defaults on first start, registers stored hosts, recovers sessions and starts the
    /// background loops. Call once, after `set_links`.
    pub async fn start(self: &Arc<Self>) -> Result<(), RpcError> {
        self.seed().map_err(store_err)?;
        // Calendar and held notifications: before anything can send a notice.
        self.hold_recover();
        self.aws_keep_source_at_start().map_err(store_err)?;
        self.suggest.clear_leftovers();
        self.drop_bundle_downloads();
        logs::clear_cache(&self.cfg.data_dir);
        self.digests.clear_leftovers();
        self.checks.headless.clear_leftovers();
        self.teach.headless.clear_leftovers();
        self.teach_leftovers();
        if let Some(links) = self.links.get() {
            for host in self.store.list_hosts().map_err(store_err)? {
                links.set_programs(&host);
                if let Err(e) = links.add(&host.name, &host.ssh_target) {
                    tracing::warn!(host = %host.name, "not reconnecting host: {e}");
                }
            }
        }
        self.tunnels_sweep().await;
        self.end_old_tmux().await;
        self.recover().await;
        self.recovered.send_replace(true);
        self.boards_recover();
        self.follow_bundles();
        self.settle_removals();
        self.settle_routine_runs();
        self.timeline.trim(self.now());
        // Taken before the loop runs: a setting changed after this is told by the loop's first pass.
        let taught_told = self.local_taught_text();
        let mut tasks = self.tasks.lock().unwrap();
        tasks.push(tokio::spawn(runs::runs_loop(self.clone())));
        tasks.push(tokio::spawn(monitor::monitor_loop(self.clone())));
        tasks.push(tokio::spawn(usage::usage_loop(self.clone())));
        tasks.push(tokio::spawn(machine::machine_loop(self.clone())));
        tasks.push(tokio::spawn(machine::docker_loop(self.clone())));
        tasks.push(tokio::spawn(running::running_loop(self.clone())));
        tasks.push(tokio::spawn(inbox::poll_loop(self.clone())));
        tasks.push(tokio::spawn(boards::boards_loop(self.clone())));
        tasks.push(tokio::spawn(aws::aws_loop(self.clone())));
        tasks.push(tokio::spawn(self.clone().watch_yumdrake_agents()));
        tasks.push(tokio::spawn(taught::taught_loop(self.clone(), taught_told)));
        tasks.push(tokio::spawn(updates::update_loop(self.clone())));
        tasks.push(tokio::spawn(pulls::follow_loop(self.clone())));
        tasks.push(tokio::spawn(search::index_loop(self.clone())));
        tasks.push(tokio::spawn(collisions::collisions_loop(self.clone())));
        tasks.push(tokio::spawn(limits::limits_loop(self.clone())));
        tasks.push(tokio::spawn(teach::weekly_loop(self.clone())));
        tasks.push(tokio::spawn(plan::plan_loop(self.clone())));
        tasks.push(tokio::spawn(routines::routines_loop(self.clone())));
        // Calendar and held notifications
        tasks.push(tokio::spawn(hold::hold_loop(self.clone())));
        tasks.push(tokio::spawn(calendar::rounds::calendar_loop(self.clone())));
        tasks.push(tokio::spawn(telemetry::send_loop(self.clone())));
        let engine = self.clone();
        tasks.push(tokio::spawn(async move { engine.servers_sweep().await }));
        // A summary that the last stop cut off.
        self.summarize_waiting();
        Ok(())
    }

    fn seed(&self) -> Result<(), StoreError> {
        // One of a later version is there and stays; it is not replaced by the default.
        fn missing<T>(got: Result<Option<T>, StoreError>) -> Result<bool, StoreError> {
            match got {
                Err(StoreError::NotUnderstood(_)) => Ok(false),
                other => Ok(other?.is_none()),
            }
        }
        if missing(self.store.get_settings())? {
            self.store.put_settings(&Settings::default())?;
        }
        Ok(())
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        let ahead = self.cfg.clock_ahead.load(Ordering::SeqCst);
        Utc::now() + chrono::TimeDelta::seconds(ahead)
    }

    pub(crate) fn settings(&self) -> Settings {
        self.store.get_settings().ok().flatten().unwrap_or_default()
    }

    pub(crate) fn session(&self, id: &str) -> Result<Session, RpcError> {
        self.store
            .get_session(id)
            .map_err(store_err)?
            .ok_or_else(|| not_found("session"))
    }

    /// Tells the apps about a session, and the owner about a question it waits with that was
    /// not announced yet. Gives the session as it was told.
    pub(crate) fn emit_session(&self, session: &Session) -> Session {
        let shown = self.shown(session.clone());
        self.timeline.observe(&shown, self.now());
        self.telemetry.recorder.observe(&shown, self.now());
        self.plan.touch();
        self.bus.publish(&Event::SessionChanged(shown.clone()));
        self.servers_session_changed(&shown);
        self.routine_session_changed(&shown);
        if shown.state == SessionState::WaitingOnMe {
            if let Some(question) = &shown.question {
                if self.questions.first_notice(&shown.id, &question.id) {
                    self.publish_waiting(&shown, None);
                }
            }
        }
        shown
    }

    /// Read-modify-write of a session row, then publish. `change` returns false for "no change".
    pub(crate) fn update_session(
        &self,
        id: &str,
        change: impl FnOnce(&mut Session) -> bool,
    ) -> Result<Session, RpcError> {
        self.update_session_asking(id, None, change)
    }

    /// The same for a change that may make the session wait for the owner, with what it asks.
    pub(crate) fn update_session_asking(
        &self,
        id: &str,
        question: Option<String>,
        change: impl FnOnce(&mut Session) -> bool,
    ) -> Result<Session, RpcError> {
        let _guard = self.session_lock.lock().unwrap();
        let mut session = self.session(id)?;
        let waited = session.state == SessionState::WaitingOnMe;
        let was_finished = servers::life::finished(session.state);
        if change(&mut session) {
            self.store.upsert_session(&session).map_err(store_err)?;
            if !was_finished && servers::life::finished(session.state) {
                self.servers_session_finished(id);
            }
            let shown = self.emit_session(&session);
            // With a question, `emit_session` has said what has to be said.
            if session.state == SessionState::WaitingOnMe && !waited && shown.question.is_none() {
                self.publish_waiting(&shown, question);
            }
        }
        Ok(session)
    }

    pub(crate) fn save_new_session(&self, session: &Session) -> Result<(), RpcError> {
        let _guard = self.session_lock.lock().unwrap();
        self.store.upsert_session(session).map_err(store_err)?;
        self.emit_session(session);
        Ok(())
    }

    /// Workspace operations for the host a session runs on.
    pub(crate) fn workspace(&self, host: &str) -> Result<Workspace, RpcError> {
        if host == switchyard_proto::LOCAL_HOST {
            let backend = LocalBackend::new(self.cfg.home.clone())
                .with_data_dir(self.cfg.data_dir.clone())
                .with_workers(self.workers.clone())
                .with_logs(self.logs.reader.clone())
                .with_programs(self.cfg.programs.clone())
                .with_agent_socket(self.cfg.socket_path.clone())
                .with_yard(self.cfg.yard_binary.clone());
            return Ok(Workspace(Arc::new(backend) as Arc<dyn Backend>));
        }
        let links = self
            .links
            .get()
            .ok_or_else(|| internal("remote hosts are not available"))?;
        let caller =
            HostCaller::new(links.clone(), host).with_remove_limit(self.cfg.copy_remove_limit);
        Ok(Workspace(Arc::new(RemoteBackend(Arc::new(caller)))))
    }

    /// Stops background work. Running agents are left alone: they outlive Core by design.
    pub fn stop_background(&self) {
        self.stop.send_replace(true);
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

#[async_trait]
impl Api for Engine {
    fn capabilities(&self) -> Vec<String> {
        [
            switchyard_proto::CAPABILITY_DIRECT_TERMINAL,
            switchyard_proto::CAPABILITY_ENGINE_SWITCH,
            switchyard_proto::CAPABILITY_PULLS,
            switchyard_proto::CAPABILITY_SEARCH,
            switchyard_proto::CAPABILITY_CIRCLES,
            switchyard_proto::CAPABILITY_COLLISIONS,
            switchyard_proto::CAPABILITY_LIMITS,
            switchyard_proto::CAPABILITY_PROGRESS,
            switchyard_proto::CAPABILITY_TICKET_CHECK,
            switchyard_proto::CAPABILITY_TEACH,
            switchyard_proto::CAPABILITY_ATTACHMENTS,
            switchyard_proto::CAPABILITY_COPIES,
            switchyard_proto::CAPABILITY_ACCOUNT,
            switchyard_proto::CAPABILITY_TOOLBOX,
            switchyard_proto::CAPABILITY_BRANCHES,
            switchyard_proto::CAPABILITY_FILES_SEEN,
            switchyard_proto::CAPABILITY_RUNNING,
            switchyard_proto::CAPABILITY_PLAN,
            switchyard_proto::CAPABILITY_TIMELINE,
            switchyard_proto::CAPABILITY_BUNDLES,
            switchyard_proto::CAPABILITY_TUNNELS,
            switchyard_proto::CAPABILITY_LOGS,
            switchyard_proto::CAPABILITY_YUMDRAKE,
            switchyard_proto::CAPABILITY_AWS_INBOX,
            switchyard_proto::CAPABILITY_SERVERS,
            switchyard_proto::CAPABILITY_SAVED_SERVERS,
            switchyard_proto::CAPABILITY_AGENT_OPENCODE,
            switchyard_proto::CAPABILITY_CALENDAR,
            switchyard_proto::CAPABILITY_HOLD,
            switchyard_proto::CAPABILITY_DATABASES,
            switchyard_proto::CAPABILITY_TELEMETRY,
            switchyard_proto::CAPABILITY_LAUNCHER,
            switchyard_proto::CAPABILITY_ROUTINES,
            switchyard_proto::CAPABILITY_JIRA_BOARDS,
            switchyard_proto::CAPABILITY_BOARD_MOVES,
        ]
        .map(str::to_string)
        .to_vec()
    }

    async fn connection_call(&self, conn: &crate::dispatch::Conn, call: Call) -> ApiResult {
        match call {
            Call::ConnectorsConnect(p) => self.connectors_connect(conn, p).await,
            // Calendar and held notifications
            Call::CalendarSignIn => self.calendar_sign_in(conn).await,
            call => self.runs_call(conn, call).await,
        }
    }

    fn host_changed(&self, name: &str) {
        // Off the link's own task, which may hold what the answer needs.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let (engine, name) = (self.arc(), name.to_string());
            runtime.spawn(async move { engine.servers_host_changed(&name) });
        }
    }

    fn disconnected(&self, conn: &crate::dispatch::Conn, core_is_stopping: bool) {
        self.connection_ended(conn, core_is_stopping);
    }

    async fn call(&self, scope: &Scope, call: Call) -> ApiResult {
        // A remote link only reaches its own methods (the dispatcher sees to it).
        match call {
            Call::SessionsList => self.sessions_list(None),
            Call::ServersList(p) => to_value(&self.servers_list(&p.session_id).await?),
            Call::ServersSave(p) => to_value(&self.servers_save(p).await?),
            Call::ServersRemove(p) => to_value(&self.servers_remove(p).await?),
            Call::ServersAccept(p) => to_value(&self.servers_accept_key(p).await?),
            Call::ServersTry(p) => to_value(&self.servers_try(p).await?),
            Call::ServersOpen(p) => self.servers_open(p).await,
            Call::ServersSecret(p) => self.servers_secret(p).await,
            Call::ServersHostKey(p) => self.servers_host_key(p).await,
            Call::ServersResult(p) => self.servers_result(p).await,
            Call::SavedServersList => to_value(&self.saved_servers_list()?),
            Call::SavedServersSave(p) => to_value(&self.saved_servers_save(p).await?),
            Call::SavedServersRemove(p) => to_value(&self.saved_servers_remove(&p.id).await?),
            Call::SavedServersAccept(p) => to_value(&self.saved_servers_accept_key(p)?),
            Call::SavedServersTry(p) => to_value(&self.saved_servers_try(&p.id).await?),
            Call::TelemetryStatus => self.telemetry_status().await,
            Call::TelemetryPreview => self.telemetry_preview().await,
            Call::TelemetryTest => self.telemetry_test().await,
            Call::AgentsOpen(p) => self.agents_open(scope, p).await,
            Call::AgentsList(p) => self.agents_list(scope, &p.opener),
            Call::SessionsGet(p) => to_value(&self.shown(self.session(&p.id)?)),
            Call::SessionsAnswer(p) => self.sessions_answer(p),
            Call::SessionsTell(p) => self.sessions_tell(&p),
            Call::LimitsGet => self.limits_get().await,
            Call::PlanGet(p) => self.plan_get(p),
            Call::PlanSeen => self.plan_seen(),
            Call::TimelineGet(p) => self.timeline_get(p).await,
            Call::PlanAsk(p) => self.plan_ask(&p.session_id).await,
            Call::PlanEdit(p) => self.plan_edit(p),
            Call::PlanReport(p) => self.plan_report(p),
            Call::PlanStep(p) => self.plan_step(p),
            Call::PlanShow(p) => self.plan_show(&p.session_id),
            Call::HookStatusLine(p) => self.limits_status_line(p),
            Call::TerminalsTyped(p) => self.terminals_typed(p),
            Call::CollisionsList => self.collisions_list(),
            Call::CollisionsNotes => self.collisions_notes(),
            Call::CollisionsDiff(p) => self.collisions_diff(&p.id).await,
            Call::CollisionsQuiet(p) => self.collisions_quiet(&p.id, p.scope),
            Call::SessionsCircles(p) => self.sessions_circles(&p.id),
            Call::SessionsCirclesQuiet(p) => self.sessions_circles_quiet(&p.id, p.quiet),
            Call::SessionsProgress(p) => self.sessions_progress(&p.id),
            Call::SessionsAccount(p) => self.sessions_account(p).await,
            Call::AccountsPreview(p) => self.accounts_preview(p).await,
            Call::SessionsToolbox(p) => self.sessions_toolbox(p),
            Call::AgentsRefreshPath(p) => self.agents_refresh_path(p).await,
            Call::BranchesList => self.branches_list().await,
            Call::SessionsFiles(p) => self.sessions_files(p).await,
            Call::RunningList => self.running_list().await,
            Call::RunningStop(p) => self.running_stop(p).await,
            Call::BranchesFetch(p) => self.branches_fetch(p).await,
            Call::SessionsPin(p) => self.sessions_pin(&p.id, p.pinned),
            Call::ProjectsList => self.projects_list(),
            Call::CopiesList(p) => self.copies_list(p.measure).await,
            Call::CopiesFree(p) => self.copies_free(p.ids).await,
            Call::CopiesStop => self.copies_stop(),
            Call::CopiesRestore(p) => self.copies_restore(&p.id).await,
            Call::CopiesBuildNames(p) => self.copies_build_names(p.project, p.names).await,
            Call::ProjectsSetColor(p) => self.projects_set_color(&p.path, p.color),
            Call::HookAnswer(p) => self.hook_answer(scope, p).await,
            Call::SessionsCreate(req) => self.create_for_caller(scope, req, None).await,
            Call::SessionsAttachCommand(p) => self.sessions_attach_command(&p.id),
            Call::SessionsContinue(p) => self.sessions_continue(&p.id).await,
            // From a Runner's link: the dispatcher checked that the session is on that host.
            Call::RunsExited(p) => {
                self.wait_recovered().await;
                self.note_hosts_word(&p);
                self.runs_exited(p)
            }
            Call::RunsStarted(p) => match scope {
                Scope::Host(host) => {
                    self.wait_recovered().await;
                    self.runs_started(None, p, Some(host.as_str())).await
                }
                _ => Err(invalid("this call needs a connection")),
            },
            Call::RunsAdopt(p) => {
                self.wait_recovered().await;
                self.runs_adopt_on_host(p)
            }
            Call::HostsCheck(p) => self.hosts_check(&p.name).await,
            Call::RunsClaim(_)
            | Call::RunsStopAll(_)
            | Call::TerminalsRegister(_)
            | Call::ConnectorsConnect(_) => Err(unknown_method(&call)),
            Call::SessionsConversation(p) => self.conversation_page(p).await,
            Call::SessionsSwitchOptions(p) => self.switch_options(&p.id).await,
            Call::SessionsSwitchEngine(p) => self.switch_engine(p).await,
            Call::SessionsSwitchCancel(p) => self.switch_cancel(&p.id),
            Call::SessionsOnLimit(p) => self.sessions_on_limit(p),
            Call::SessionsRetry(p) => self.sessions_retry(p).await,
            Call::SessionsFinish(p) => self.sessions_finish(&p.id, p.steps).await,
            Call::SessionsGraduate(p) => self.sessions_graduate(&p.id, p.destination).await,
            Call::SessionsDiscard(p) => self.sessions_discard(&p.id).await,
            Call::SessionsRemove(p) => self.sessions_remove(p.ids).await,
            Call::SessionsLinkSource(p) => self.sessions_link_source(&p.id, &p.source_item_id),
            Call::SessionsBrief(p) => self.session_markdown(&p.id, "brief.md").await,
            Call::SessionsDiff(p) => self.sessions_diff(&p.id).await,
            Call::SessionsRules(p) => self.sessions_rules(&p.id).await,
            Call::SessionsWorkers(p) => self.sessions_workers(&p.id).await,
            Call::SessionsWorker(p) => self.sessions_worker(&p.id, &p.worker).await,
            Call::HookEvent(event) => self.hook_event(event).await,
            Call::CredsAws(p) => self.creds_aws(p).await,
            Call::CredsGit(p) => self.creds_git(p).await,
            Call::InboxList(p) => self.inbox_list(p.include_dismissed.unwrap_or(false)),
            Call::InboxRefresh => self.inbox_refresh().await,
            Call::AwsProfiles => to_value(&self.aws_profiles()),
            Call::InboxDigest(p) => self.inbox_digest(&p.id),
            Call::InboxReady(p) => self.inbox_ready(p),
            Call::TeachList(p) => self.teach_list(p.project).await,
            Call::TeachLook(p) => self.teach_look(p.project),
            Call::TeachAdd(p) => self.teach_add(p).await,
            Call::TeachRefuse(p) => self.teach_refuse(p),
            Call::SessionsAttach(p) => self.sessions_attach(p).await,
            Call::BundlesAdd(p) => self.bundles_add(p).await,
            Call::BundlesFromTicket(p) => self.bundles_from_ticket(p).await,
            Call::BundlesList(p) => self.bundles_list(&p).await,
            Call::BundlesCancel(p) | Call::BundlesRemove(p) => self.bundles_remove(&p).await,
            Call::BundlesTold(p) => self.bundles_told(&p),
            Call::LogsOpen(p) => self.logs_open(p).await,
            Call::LogsGet(p) => self.logs_get(p).await,
            Call::LogsLines(p) => self.logs_lines(p).await,
            Call::LogsFilter(p) => self.logs_filter(p).await,
            Call::LogsAt(p) => self.logs_at(p).await,
            Call::LogsGive(p) => self.logs_give(p).await,
            Call::LogsClose(p) => self.logs_close(p).await,
            Call::InboxOpen(p) => self.inbox_open(&p.id).await,
            Call::InboxAct(p) => self.inbox_act(p).await,
            Call::InboxPeople(p) => self.inbox_people(p).await,
            Call::InboxDraftComment(p) => self.inbox_draft_comment(&p.id).await,
            Call::RoutinesList => self.routines_list(),
            Call::RoutinesSave(p) => self.routines_save(p).await,
            Call::RoutinesDelete(p) => self.routines_delete(&p.id).await,
            Call::RoutinesEnable(p) => self.routines_enable(p).await,
            Call::RoutinesRunNow(p) => self.routines_run_now(&p.id).await,
            Call::RoutinesRuns(p) => self.routines_runs(&p.id),
            Call::RoutinesPropose(p) => self.routines_propose(scope, p).await,
            Call::RoutinesApprove(p) => self.routines_approve(p).await,
            Call::RoutinesReject(p) => self.routines_reject(p).await,
            Call::RoutinesConnections => self.routines_connections(),
            Call::RoutinesProblem => self.routines_problem(),
            Call::BoardsAvailable(p) => self.boards_available(p).await,
            Call::BoardsList => self.boards_list(),
            Call::BoardsRefresh(p) => self.boards_refresh(p.id).await,
            Call::BoardsStatuses(p) => self.boards_statuses(p.id).await,
            Call::BoardsSend(p) => self.boards_send(p).await,
            Call::BoardsRetry(p) => self.boards_retry(p).await,
            Call::BoardsRemove(p) => self.boards_remove(p).await,
            Call::BoardsMove(p) => self.boards_move(p).await,
            Call::TemplatesList => self.templates_list(),
            Call::TemplatesSave(p) => self.templates_save(p.template),
            Call::TemplatesDelete(p) => self.templates_delete(&p.id),
            Call::TemplatesSort(p) => self.templates_sort(&p.ids),
            Call::TemplatesFromSession(p) => self.templates_from_session(&p.id),
            Call::InboxMarkSeen(p) => self.inbox_flags(&p.id, Some(true), None),
            Call::InboxDismiss(p) => self.inbox_flags(&p.id, None, Some(true)),
            Call::InboxDismissMany(p) => self.inbox_dismiss_many(&p.ids),
            Call::SettingsGet => to_value(&self.settings()),
            Call::SettingsSave(p) => self.settings_save(p.settings, &p.sent),
            Call::CredentialsList => to_value(&self.store.list_credentials().map_err(store_err)?),
            Call::CredentialsSave(p) => self.credentials_save(p.binding, p.secret).await,
            Call::CredentialsDelete(p) => self.credentials_delete(&p.name),
            Call::HostsList => self.hosts_list(),
            Call::HostsAdd(p) => self.hosts_add(p).await,
            Call::HostsRemove(p) => self.hosts_remove(&p.name, p.drop_agents).await,
            Call::ReposList => to_value(&self.store.list_repos().map_err(store_err)?),
            Call::ReposSave(p) => self.repos_save(p.repo),
            Call::NotesList(p) => {
                to_value(&self.store.list_notes(&p.session_id).map_err(store_err)?)
            }
            Call::NotesExport(p) => self.notes_export(&p.session_id),
            Call::UsageSummary(p) => self.usage_summary(p.day.as_deref()),
            Call::UsageHistory(p) => self.usage_history(p.days).await,
            Call::MachineStatus(p) => self.machine_status(p.period).await,
            Call::ToolFilesList => self.tool_files_list().await,
            Call::ToolFilesRead(p) => self.tool_files_read(p.id).await,
            Call::ToolFilesSave(p) => self.tool_files_save(p).await,
            Call::ConnectorsList => self.connectors_list().await,
            Call::ConnectorsSetToken(p) => self.connectors_set_token(p).await,
            Call::ConnectorsCheck(p) => self.connectors_check(&p.name).await,
            Call::ConnectorsDisconnect(p) => self.connectors_disconnect(&p.name).await,
            Call::ConnectorsTestQuery(p) => self.connectors_test_query(&p.jql).await,
            Call::ExtensionsList(p) => self.extensions_list(p).await,
            Call::ExtensionsWarnings => self.extensions_warnings().await,
            Call::ExtensionsGet(p) => self.extensions_call(move |x| x.get(&p.id)).await,
            Call::ExtensionsSetEnabled(p) => {
                self.extensions_change(move |x| x.set_enabled(&p.id, p.enabled))
                    .await
            }
            Call::ExtensionsAvailable(p) => {
                self.extensions_call(move |x| x.available(p.agent, p.query.as_deref()))
                    .await
            }
            Call::ExtensionsInstall(p) => {
                self.extensions_change(move |x| x.install(p.agent, &p.name, &p.marketplace))
                    .await
            }
            Call::ExtensionsUpdate(p) => self.extensions_change(move |x| x.update(&p.id)).await,
            Call::ExtensionsRemove(p) => self.extensions_change(move |x| x.remove(&p.id)).await,
            Call::MarketplacesList => self.extensions_call(|x| x.marketplaces()).await,
            Call::MarketplacesAdd(p) => {
                self.extensions_change(move |x| x.add_marketplace(p.agent, &p.source))
                    .await
            }
            Call::MarketplacesRemove(p) => {
                self.extensions_change(move |x| x.remove_marketplace(p.agent, &p.name))
                    .await
            }
            Call::AgentsPrograms => self.agents_programs().await,
            Call::AgentsKinds => self.agents_kinds(),
            Call::UpdatesStatus => to_value(&self.update_status()),
            Call::UpdatesCheck => {
                self.check_for_update(false).await;
                to_value(&self.update_status())
            }
            Call::WorkspaceSuggest(p) => self.workspace_suggest(p).await,
            Call::PullsGet(p) => self.pulls_get(p).await,
            Call::PullsSetUrl(p) => self.pulls_set_url(p).await,
            Call::PullsLog(p) => self.pulls_log(p).await,
            Call::PullsSend(p) => self.pulls_send(p).await,
            Call::PullsReady(p) => self.pulls_ready(p).await,
            Call::PullsMerge(p) => self.pulls_merge(p).await,
            Call::SearchQuery(p) => self.search_query(p).await,
            Call::SearchConversation(p) => self.search_conversation(p).await,
            Call::SearchContinue(p) => self.search_continue(scope, p).await,
            Call::LauncherQuery(p) => self.launcher_query(p).await,
            Call::SearchStatus => self.search_status().await,
            Call::SearchRebuild => self.search_rebuild().await,
            Call::UpdatesInstall(p) => self.arc().install_update(&p.version, p.stop_agents),
            // Tunnels.
            Call::TunnelsList => self.tunnels_list(),
            Call::TunnelsOpen(p) => self.tunnels_open(p),
            Call::TunnelsClose(p) => self.tunnels_close(&p.id).await,
            Call::TunnelsForget(p) => self.tunnels_forget(&p.id),
            Call::SystemPing | Call::EventsSubscribe => Err(internal("handled by the dispatcher")),
            // Calendar and held notifications
            Call::CalendarSetClient(p) => self.calendar_set_client(p).await,
            Call::CalendarSignIn => Err(unknown_method(&Call::CalendarSignIn)),
            Call::CalendarAccounts => self.calendar_accounts().await,
            Call::CalendarRemoveAccount(p) => self.calendar_remove_account(p).await,
            Call::CalendarNow => to_value(&self.calendar_now()),
            Call::HoldGet => to_value(&self.hold_get()),
            Call::HoldStart(p) => self.hold_start(p.minutes),
            Call::HoldRelease => self.hold_release(),
        }
    }

    async fn session_host(&self, session_id: &str) -> Option<String> {
        self.store
            .get_session(session_id)
            .ok()
            .flatten()
            .map(|s| s.host)
    }

    async fn shutdown(&self) {
        self.switches.stop();
        self.suggest.stop();
        self.digests.stop();
        self.checks.headless.stop();
        self.teach.headless.stop();
        self.search.stop();
        self.tunnels_shutdown().await;
        self.stop_background();
        self.progress_flush();
        self.plan_flush();
        self.files_flush();
    }
}

fn unknown_method(call: &Call) -> RpcError {
    rpc(
        error_code::METHOD_NOT_FOUND,
        format!("unknown method {}", call.method()),
    )
}

pub(crate) fn empty() -> ApiResult {
    Ok(json!({}))
}

#[derive(Debug)]
pub(crate) struct BlockingError(String);

impl std::fmt::Display for BlockingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Runs blocking work (keychain, processes, files) off the async threads, with a time limit. The
/// blocking thread is not interrupted, but nothing waits for it any longer.
pub(crate) async fn blocking<T, F>(limit: std::time::Duration, f: F) -> Result<T, BlockingError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    match tokio::time::timeout(limit, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(BlockingError(e.to_string())),
        Err(_) => Err(BlockingError(
            "the secret store did not answer in time".into(),
        )),
    }
}
