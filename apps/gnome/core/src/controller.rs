//! Owns the connection and the state. Loads everything when the connection is ready and applies pushed
//! events.
//!
//! Callbacks and the listener run on the connection thread. The GTK app hops them onto the main loop.

use crate::agent_kinds::{self, HostRows, Kind, ProgramRow, Rows};
use crate::api_types::Template;
use crate::api_types::{
    Credential, FinishResult, ToolFile, ToolFileContent, UsageHistory, CONNECTOR_NAMES,
};
use crate::aws::AwsChange;
use crate::client::{Client, ClientConfig, ClientEvent};
use crate::connectors::{settings_to_save, tolerate_states, ConnectRequest, Service};
use crate::error::{RpcError, RpcResult};
use crate::secret::Secret;
use crate::state::{AppState, Area, Connection, Connectors, Notice, Programs, Remote};
use crate::updates;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use std::time::Instant;
use switchyard_proto::*;

/// What changed, for whoever renders.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Anything in `AppState` may have changed: re-read a snapshot.
    State,
    Notice(Notice),
    /// Core asks this app for a terminal for the agent (shown or not), and to run `yard run` in it.
    TerminalWanted(String),
    /// Core asks this app to type the line after a limit reset, and to say what it did.
    TerminalType(crate::limits::TypeRequest),
    /// A bundle this app added to a running agent is ready: the agent is told (`bundles.told`).
    TellBundle {
        session_id: String,
        id: String,
    },
}

/// How `runs.stop_all` ended, from the app's side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopAll {
    Stopped {
        stopped: u32,
        remaining: u32,
    },
    /// Core did not answer within the limit; the app goes on without it.
    TimedOut,
    Failed(String),
}

/// The longest period `usage.history` answers for.
const MAX_HISTORY_DAYS: u32 = 366;

/// Keeps Core's settings, and notes whether the answer had the field `remote_control`: an older Core has no
/// such setting, and decoding fills the default in.
fn apply_settings(state: &mut AppState, answer: Value) -> Result<(), String> {
    let known = answer.get("remote_control").is_some();
    let runs_known = answer.get("yumdrake_everyone").is_some();
    let (settings, unnamed) = agent_kinds::settings(answer).map_err(|e| e.to_string())?;
    state.kind_defaults.settings = unnamed;
    state.settings = Some(settings);
    state.remote_control_known = known;
    state.yumdrake_everyone_known = runs_known;
    Ok(())
}

/// Stores an answer in a `Remote`. A dropped connection leaves what was there.
fn apply_remote<T>(slot: &mut Remote<T>, result: RpcResult<T>) {
    match result {
        Ok(value) => *slot = Remote::Loaded(Arc::new(value)),
        Err(e) if e.is_method_not_found() => *slot = Remote::Unsupported,
        Err(RpcError::Disconnected) => {}
        // One failed poll must not replace figures that were read: keep them and say why they are old.
        Err(e) => {
            let reason = e.user_message();
            *slot = match slot {
                Remote::Loaded(value) | Remote::Stale(value, _) => {
                    Remote::Stale(value.clone(), reason)
                }
                _ => Remote::Failed(reason),
            };
        }
    }
}

/// A failed `agents.kinds` is asked again so many times, after this long each.
const KINDS_AGAIN: u32 = 3;
const KINDS_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// Unique per run of the app: a process id and the clock, enough to tell two windows apart.
fn new_client_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("gnome-{}-{:x}", std::process::id(), nanos)
}

pub type Listener = Arc<dyn Fn(Change) + Send + Sync>;

struct Inner {
    client: Client,
    state: Mutex<AppState>,
    listener: Mutex<Option<Listener>>,
    /// Names this app to Core as a host of agent terminals.
    client_id: String,
    on_screen: Mutex<Option<String>>,
    /// How long `connectors.connect` may take before this app gives up.
    connect_timeout: Mutex<Duration>,
    answer_timeout: Mutex<Duration>,
    write_timeout: Mutex<Duration>,
    /// Numbers the questions about connectors: an older answer does not win over a newer one.
    connectors_asked: AtomicU64,
    /// Numbers the `inbox.list` calls.
    lists_asked: AtomicU64,
    /// Numbers the `collisions.list` calls.
    collisions_asked: AtomicU64,
    /// The plan screen is on show.
    plan_shown: std::sync::atomic::AtomicBool,
    boards_shown: std::sync::atomic::AtomicBool,
    /// Board and key of the tickets whose send, retry or removal is on its way.
    boards_busy: Mutex<HashSet<(u64, String)>>,
    /// How long `boards.move` may take: Core ends it within 25 seconds.
    move_timeout: Mutex<Duration>,
    /// The window is minimised.
    plan_paused: std::sync::atomic::AtomicBool,
    plan_mark: Mutex<plan::Mark>,
    /// Settings shows the text that comes with the plan.
    plan_in_settings: std::sync::atomic::AtomicBool,
    /// The window is closed or suspended.
    away: std::sync::atomic::AtomicBool,
    /// The tunnels changed while it was.
    tunnels_stale: std::sync::atomic::AtomicBool,
    /// Numbers the searches of logs.
    filters_asked: AtomicU64,
    /// Numbers the questions for the plan, and the newest answered one.
    /// The last reading for the screen was answered: it shows what there is.
    plan_looked: std::sync::atomic::AtomicBool,
    /// The number of the plan that is on the screen whole; 0 when it is not.
    plan_whole: std::sync::atomic::AtomicU64,
    /// The one that was, with what was read on this visit.
    plan_whole_seen: std::sync::atomic::AtomicU64,
    /// The first that holds the newest changes.
    plan_changes_from: std::sync::atomic::AtomicU64,
    plan_asked: AtomicU64,
    plan_taken: AtomicU64,
    /// The `terminal_type` requests that were taken up; a repeated one is ignored.
    typed_ids: Mutex<HashSet<String>>,
    // Calendar and held notifications
    sign_in: Mutex<Option<Arc<calendar::SignIn>>>,
    /// The switches of the calendar, stored one at a time.
    calendar_saves: Mutex<calendar::Saves>,
    /// Between two looks at a sign-in that was closed.
    sign_in_step: Mutex<Duration>,
}

type Done = Box<dyn FnOnce(RpcResult<()>) + Send>;

/// One `connectors.connect` and the connection it runs on.
struct Attempt {
    client: Client,
    done: Mutex<Option<Done>>,
}

/// Closing joins the connection thread, so it is never done on that thread or the main loop.
fn close(attempt: Arc<Attempt>) {
    std::thread::spawn(move || attempt.client.stop());
}

mod boards;
mod calendar;
mod copies;
mod engine_switch;
mod insight;
mod plan;
mod routines;
mod servers;
mod tickets;
mod tools;

/// A running `connectors.connect`. An older Core has nothing to cancel.
pub struct ConnectHandle(Option<Arc<Attempt>>);

impl ConnectHandle {
    /// Closes the connection, which makes Core drop the check; nothing is answered after this.
    pub fn cancel(&self) {
        if let Some(attempt) = &self.0 {
            attempt.done.lock().unwrap().take();
            close(attempt.clone());
        }
    }
}

#[derive(Clone)]
pub struct Controller {
    inner: Arc<Inner>,
}

impl Controller {
    pub fn new(config: ClientConfig) -> Controller {
        let inner = Arc::new_cyclic(|weak: &Weak<Inner>| {
            let weak = weak.clone();
            let handler = Arc::new(move |event: ClientEvent| {
                if let Some(inner) = weak.upgrade() {
                    Controller { inner }.on_client_event(event);
                }
            });
            Inner {
                client: Client::new(config, handler),
                state: Mutex::new(AppState::default()),
                listener: Mutex::new(None),
                client_id: new_client_id(),
                on_screen: Mutex::new(None),
                connect_timeout: Mutex::new(Duration::from_secs(90)),
                answer_timeout: Mutex::new(Duration::from_secs(30)),
                write_timeout: Mutex::new(Duration::from_secs(90)),
                connectors_asked: AtomicU64::new(0),
                lists_asked: AtomicU64::new(0),
                collisions_asked: AtomicU64::new(0),
                plan_shown: Default::default(),
                boards_shown: Default::default(),
                boards_busy: Default::default(),
                move_timeout: Mutex::new(Duration::from_secs(30)),
                plan_paused: Default::default(),
                plan_mark: Default::default(),
                plan_in_settings: Default::default(),
                away: Default::default(),
                tunnels_stale: Default::default(),
                filters_asked: AtomicU64::new(0),
                plan_looked: Default::default(),
                plan_whole: Default::default(),
                plan_whole_seen: Default::default(),
                plan_changes_from: Default::default(),
                plan_asked: AtomicU64::new(0),
                plan_taken: AtomicU64::new(0),
                typed_ids: Mutex::default(),
                sign_in: Mutex::default(),
                calendar_saves: Mutex::default(),
                sign_in_step: Mutex::new(Duration::from_millis(100)),
            }
        });
        Controller { inner }
    }

    /// The id this app gave `terminals.register`; `yard run` reads it from `SWITCHYARD_CLIENT_ID`.
    pub fn client_id(&self) -> String {
        self.inner.client_id.clone()
    }

    /// What became of a `terminal_type`.
    pub fn typed(&self, type_id: &str, result: Result<(), crate::limits::NotTyped>) {
        let mut params = json!({"type_id": type_id, "typed": result.is_ok()});
        if let Err(why) = result {
            params["reason"] = why.word().into();
        }
        // Core has its own limit on the wait: nothing is done with its answer.
        self.request::<Value>(method::TERMINALS_TYPED, params, |_| {});
    }

    /// The agent the owner is looking at, told to Core so it is resumed first.
    pub fn set_on_screen(&self, id: Option<String>) {
        {
            let mut on_screen = self.inner.on_screen.lock().unwrap();
            if *on_screen == id {
                return;
            }
            *on_screen = id;
        }
        self.register_terminals();
    }

    /// Tells Core this app can host agent terminals. Only for a Core that offers launches; the
    /// registration ends with the connection, so it is made again after every reconnect.
    fn register_terminals(&self) {
        {
            let state = self.inner.state.lock().unwrap();
            // An app that is being replaced hosts nothing new: Core would offer it an agent that starts
            // just before the restart.
            if !state.direct_terminal() || state.being_replaced() {
                return;
            }
        }
        let on_screen = self.inner.on_screen.lock().unwrap().clone();
        self.inner.client.call_typed(
            method::TERMINALS_REGISTER,
            json!({"client_id": self.inner.client_id, "on_screen": on_screen}),
            |_: RpcResult<Value>| {},
        );
    }

    /// `sessions.continue`: restart an interrupted agent with its conversation.
    pub fn continue_agent(&self, id: &str, done: impl FnOnce(RpcResult<Session>) + Send + 'static) {
        self.inner
            .client
            .call_typed(method::SESSIONS_CONTINUE, json!({"id": id}), done);
    }

    /// `runs.stop_all`, answered at most after `limit` whatever Core does. `done` runs exactly once.
    pub fn stop_all_runs(
        &self,
        reason: crate::terminalhost::QuitReason,
        limit: std::time::Duration,
        done: impl FnOnce(StopAll) + Send + 'static,
    ) {
        type Done = Box<dyn FnOnce(StopAll) + Send>;
        let once: Arc<Mutex<Option<Done>>> = Arc::new(Mutex::new(Some(Box::new(done))));
        let finish = {
            let once = once.clone();
            move |answer: StopAll| {
                if let Some(done) = once.lock().unwrap().take() {
                    done(answer);
                }
            }
        };
        let on_time = finish.clone();
        std::thread::spawn(move || {
            std::thread::sleep(limit);
            on_time(StopAll::TimedOut);
        });
        self.inner.client.call_typed(
            method::RUNS_STOP_ALL,
            json!({"reason": reason.wire()}),
            move |result: RpcResult<Value>| {
                finish(match result {
                    Ok(value) => StopAll::Stopped {
                        stopped: value["stopped"].as_u64().unwrap_or(0) as u32,
                        remaining: value["remaining"].as_u64().unwrap_or(0) as u32,
                    },
                    Err(e) => StopAll::Failed(e.user_message()),
                })
            },
        );
    }

    pub fn set_listener(&self, listener: Listener) {
        *self.inner.listener.lock().unwrap() = Some(listener);
    }

    pub fn start(&self) {
        self.inner.client.start();
    }

    pub fn stop(&self) {
        self.inner.client.stop();
    }

    pub fn socket_path(&self) -> std::path::PathBuf {
        self.inner.client.socket_path().to_path_buf()
    }

    /// One agent, without a copy of the whole state.
    pub fn agent(&self, id: &str) -> Option<Session> {
        self.inner.state.lock().unwrap().agents.get(id).cloned()
    }

    pub fn pull_view(&self, id: &str) -> Option<PullView> {
        self.inner.state.lock().unwrap().pulls.get(id).cloned()
    }

    pub fn snapshot(&self) -> AppState {
        self.inner.state.lock().unwrap().clone()
    }

    fn emit(&self, change: Change) {
        let listener = self.inner.listener.lock().unwrap().clone();
        if let Some(listener) = listener {
            listener(change);
        }
    }

    fn update(&self, f: impl FnOnce(&mut AppState)) {
        f(&mut self.inner.state.lock().unwrap());
        self.emit(Change::State);
    }

    fn on_client_event(&self, event: ClientEvent) {
        match event {
            ClientEvent::Connecting => {
                self.update(|s| {
                    // Keep showing why the last attempt failed while retrying.
                    if !matches!(s.connection, Connection::Disconnected { .. }) {
                        s.connection = Connection::Connecting;
                    }
                });
            }
            ClientEvent::Ready {
                version,
                capabilities,
            } => {
                self.update(|s| {
                    s.connection = Connection::Connected { version };
                    s.connections += 1;
                    s.disk.supported = capabilities.iter().any(|c| c == CAPABILITY_COPIES);
                    s.capabilities = capabilities;
                    s.update_ui.restarting_since = None;
                    // Another Core may be there now, and what was read may be out of date.
                    s.open_supported = true;
                    for reading in s.readings.values_mut() {
                        reading.stale = true;
                    }
                });
                self.register_terminals();
                self.load_agent_kinds();
                self.load_all();
                self.load_aws();
                // Calendar and held notifications
                self.load_calendar();
                self.load_hold();
                self.load_servers();
                // A change that was on its way went with the old connection.
                self.update(|s| s.routines.busy.clear());
                self.load_routines();
                if self.snapshot().routines.shown {
                    self.load_saved_connections();
                }
                self.read_copies_again();
                self.read_insight_again();
                self.probe_answer_support();
                self.probe_connect_support();
                self.load_projects();
                // The answer to a send went with the old connection.
                self.inner.boards_busy.lock().unwrap().clear();
                self.boards_changed();
            }
            ClientEvent::Disconnected { error } => {
                self.update(|s| {
                    s.connection_lost(Instant::now());
                    s.disk.connection_lost();
                    s.connection = Connection::Disconnected { error };
                });
                // Calendar: the sign-in's connection goes with Core.
                self.lose_sign_in();
            }
            ClientEvent::Event(event) => {
                if let Event::TerminalWanted { session_id } = &event {
                    self.emit(Change::TerminalWanted(session_id.clone()));
                    return;
                }
                if let Event::CopiesChanged(copies) = event {
                    self.copies_changed(*copies);
                    return;
                }
                if let Event::TerminalType {
                    type_id,
                    submitted_at,
                    session_id,
                    client_id,
                    steps,
                    reason,
                } = event
                {
                    // Another app's request is not answered, and a reason this app does not
                    // know is not typed.
                    let own = (client_id == self.inner.client_id)
                        .then(|| crate::limits::TypeReason::parse(&reason))
                        .flatten();
                    if let Some(reason) = own {
                        if self.inner.typed_ids.lock().unwrap().insert(type_id.clone()) {
                            self.emit(Change::TerminalType(crate::limits::TypeRequest {
                                type_id,
                                session_id,
                                steps,
                                submitted_at,
                                reason,
                            }));
                        }
                    }
                    return;
                }
                let reload_running = matches!(event, Event::RunningChanged {});
                let reload_branches = matches!(event, Event::BranchesChanged {});
                let tools_of = match &event {
                    Event::ToolboxChanged { session_id } => Some(session_id.clone()),
                    _ => None,
                };
                // Looked at after the event is applied.
                let tell_of = match &event {
                    Event::BundleChanged { session_id, .. } => Some(session_id.clone()),
                    Event::SessionChanged(session) => Some(session.id.clone()),
                    _ => None,
                };
                let reload_collisions = matches!(event, Event::CollisionsChanged {});
                let reload_inbox = matches!(event, Event::InboxChanged { .. });
                // Calendar and held notifications
                let reload_calendar = matches!(event, Event::CalendarChanged {});
                let reload_hold = matches!(event, Event::HoldChanged {});
                // A project that was opened is listed again.
                let reload_plan = matches!(event, Event::PlanChanged {});
                let reload_tunnels = matches!(event, Event::TunnelsChanged {});
                let reload_boards = self.moves_a_board(&event);
                let reload_routines = matches!(event, Event::RoutinesChanged {});
                let reload_saved = matches!(event, Event::SavedServersChanged {});
                let servers_of = match &event {
                    Event::ServersChanged { session_id } => Some(session_id.clone()),
                    Event::SavedServersChanged {} => Some(SAVED_OWNER.to_string()),
                    _ => None,
                };
                let reload_teach = match &event {
                    Event::TeachChanged { project, .. } => {
                        Some(project.clone()).filter(|p| self.snapshot().teach.contains_key(p))
                    }
                    _ => None,
                };
                let reload_extensions = matches!(event, Event::ExtensionsChanged {});
                let reload_connectors = matches!(event, Event::ConnectorsChanged {});
                let reload_projects = matches!(event, Event::ProjectsChanged {});
                let reload_templates = matches!(event, Event::TemplatesChanged {});
                let was_replaced = self.snapshot().being_replaced();
                let notice = self.inner.state.lock().unwrap().apply_event(event);
                self.emit(Change::State);
                // An install that ended without a newer Core: this app stays and hosts terminals again.
                if was_replaced && !self.snapshot().being_replaced() {
                    self.register_terminals();
                }
                if let Some(notice) = notice {
                    self.pass_on(notice);
                }
                if reload_inbox {
                    self.load_inbox();
                }
                if reload_calendar {
                    self.load_calendar();
                    // Another app may have switched something.
                    if self.snapshot().has(CAPABILITY_CALENDAR) {
                        self.load_settings();
                    }
                }
                if reload_hold {
                    self.load_hold();
                }
                if let Some(session) = tell_of {
                    self.tell_waiting(&session);
                }
                if reload_running {
                    self.load_running();
                }
                if reload_branches {
                    self.load_branches();
                }
                if tools_of.is_some()
                    && self.inner.state.lock().unwrap().insight.toolbox.shown() == tools_of.as_ref()
                {
                    self.load_toolbox(false);
                }
                if reload_collisions {
                    self.load_collisions();
                }
                if reload_plan {
                    self.plan_changed();
                }
                if reload_tunnels {
                    self.load_tunnels();
                }
                if reload_boards {
                    self.boards_changed();
                }
                if reload_routines {
                    self.load_routines();
                }
                if reload_saved {
                    let part = self.snapshot().routines;
                    if part.shown || part.saved.is_some() {
                        self.load_saved_connections();
                    }
                }
                if servers_of.is_some() && self.snapshot().servers.shown == servers_of {
                    self.load_servers();
                }
                if let Some(project) = reload_teach {
                    self.load_teach(&project, false);
                }
                if reload_projects {
                    self.load_projects();
                }
                if reload_templates {
                    self.load_templates();
                }
                if reload_extensions {
                    self.load_extensions();
                }
                if reload_connectors {
                    self.load_connectors();
                    self.load_settings();
                    self.load_aws();
                }
            }
        }
    }

    // ----- aws -----

    /// Reads `aws.profiles` from a Core that has it: when connected, when the connectors or the
    /// settings changed, and when the card is opened.
    pub fn load_aws(&self) {
        self.load_aws_then(|| {});
    }

    fn load_aws_then(&self, then: impl FnOnce() + Send + 'static) {
        if !self.snapshot().has(switchyard_proto::CAPABILITY_AWS_INBOX) {
            return then();
        }
        let this = self.clone();
        let ticket = self.ticket();
        self.inner.client.call_typed(
            method::AWS_PROFILES,
            json!({}),
            move |result: RpcResult<AwsProfiles>| {
                this.update(|s| s.take_aws(ticket, result));
                then();
            },
        );
    }

    /// Saves changes to `Settings.aws`. Core replaces the whole object, so it is sent what is
    /// stored now with the changes on top. Done once what Core makes of it has been read.
    pub fn save_aws(
        &self,
        changes: Vec<AwsChange>,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::SETTINGS_GET,
            json!({}),
            move |result: RpcResult<Value>| {
                let stored = match result {
                    Ok(stored) => stored,
                    Err(e) => return done(Err(e)),
                };
                let mut aws = stored.get("aws").cloned();
                for change in &changes {
                    aws = Some(crate::aws::apply(aws.as_ref(), change));
                }
                let after = this.clone();
                this.request(
                    method::SETTINGS_SAVE,
                    json!({"settings": {"aws": aws}}),
                    move |result: RpcResult<Value>| {
                        let saved = match result {
                            Ok(saved) => saved,
                            Err(e) => return done(Err(e)),
                        };
                        let ticket = after.ticket();
                        after.update(|s| {
                            s.aws_saved_at = ticket;
                            let _ = apply_settings(s, saved);
                        });
                        after.load_aws_then(move || done(Ok(())));
                    },
                );
            },
        );
    }

    // ----- connectors -----

    /// `connectors.connect` on a connection of its own: cancelling closes it, which makes Core drop
    /// the check and save nothing. An older Core is sent the calls there were before.
    pub fn connect(
        &self,
        request: ConnectRequest,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) -> ConnectHandle {
        if !self.snapshot().connect_supported {
            self.connect_as_before(request, Box::new(done));
            return ConnectHandle(None);
        }
        let config = ClientConfig::new(self.inner.client.socket_path());
        let params = Mutex::new(Some(request.params()));
        let this = self.clone();
        let attempt = Arc::new_cyclic(|weak: &Weak<Attempt>| {
            let weak = weak.clone();
            let handler = Arc::new(move |event: ClientEvent| {
                let Some(attempt) = weak.upgrade() else {
                    return;
                };
                match event {
                    ClientEvent::Ready { .. } => {
                        let Some(params) = params.lock().unwrap().take() else {
                            return;
                        };
                        let (this, weak) = (this.clone(), weak.clone());
                        attempt
                            .client
                            .call(method::CONNECTORS_CONNECT, params, move |result| {
                                this.connect_answered(&weak, result)
                            });
                    }
                    ClientEvent::Disconnected { .. } => {
                        this.connect_answered(&weak, Err(RpcError::Disconnected));
                    }
                    _ => {}
                }
            });
            Attempt {
                client: Client::new(config, handler),
                done: Mutex::new(Some(Box::new(done))),
            }
        });
        attempt.client.start();
        let (this, weak) = (self.clone(), Arc::downgrade(&attempt));
        let limit = *self.inner.connect_timeout.lock().unwrap();
        std::thread::spawn(move || {
            let end = Instant::now() + limit;
            let waiting = || {
                weak.upgrade()
                    .is_some_and(|a| a.done.lock().unwrap().is_some())
            };
            while waiting() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
            let late = RpcError::Local("Switchyard Core did not answer in time.".into());
            this.connect_answered(&weak, Err(late));
        });
        ConnectHandle(Some(attempt))
    }

    /// The first answer counts; the connection of the check is closed with it.
    fn connect_answered(&self, attempt: &Weak<Attempt>, result: RpcResult<Value>) {
        let Some(attempt) = attempt.upgrade() else {
            return;
        };
        let Some(done) = attempt.done.lock().unwrap().take() else {
            return;
        };
        close(attempt);
        if let Ok(entry) = &result {
            self.took_connector(entry);
        }
        done(result.map(|_| ()));
    }

    /// With a Core without `connectors.connect`: the token, then the settings, then the list.
    fn connect_as_before(&self, request: ConnectRequest, done: Done) {
        let this = self.clone();
        let service = request.service;
        let (site, email) = (request.site, request.email);
        let save_settings = move |done: Done| {
            let Some(source) = service.source() else {
                return this.list_after(done);
            };
            let Some(base) = this.snapshot().settings else {
                let message = "Settings have not loaded yet.";
                return done(Err(RpcError::Local(message.into())));
            };
            let mut draft = base.clone();
            if let Some(site) = site {
                draft.jira_base_url = format!("https://{site}");
            }
            if let Some(email) = email {
                draft.jira_email = email;
            }
            if !draft.enabled_sources.contains(&source) {
                draft.enabled_sources.push(source);
            }
            let after = this.clone();
            this.save_settings(draft, base, move |result| match result {
                Ok(()) => after.list_after(done),
                Err(e) => done(Err(e)),
            });
        };
        let Some(token) = request.token else {
            return save_settings(done);
        };
        self.request(
            method::CONNECTORS_SET_TOKEN,
            json!({"name": service.name(), "token": token.expose()}),
            move |result: RpcResult<Value>| match result {
                Ok(_) => save_settings(done),
                Err(e) => done(Err(e)),
            },
        );
    }

    fn list_after(&self, done: Done) {
        self.load_connectors_then(move || done(Ok(())));
    }

    pub fn set_connect_timeout(&self, limit: Duration) {
        *self.inner.connect_timeout.lock().unwrap() = limit;
    }

    /// How long `sessions.answer` may take.
    pub fn set_write_timeout(&self, limit: Duration) {
        *self.inner.write_timeout.lock().unwrap() = limit;
    }

    pub fn set_answer_timeout(&self, limit: Duration) {
        *self.inner.answer_timeout.lock().unwrap() = limit;
    }

    pub fn check_connector(
        &self,
        service: Service,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        self.change_connector(method::CONNECTORS_CHECK, service, done);
    }

    pub fn disconnect_connector(
        &self,
        service: Service,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        self.change_connector(method::CONNECTORS_DISCONNECT, service, done);
    }

    fn change_connector(
        &self,
        method: &str,
        service: Service,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let this = self.clone();
        self.inner
            .client
            .call(method, json!({"name": service.name()}), move |result| {
                if let Ok(entry) = &result {
                    this.took_connector(entry);
                }
                done(result.map(|_| ()));
            });
    }

    /// An entry Core just answered with: shown at once, and everything it changes is read again.
    fn took_connector(&self, entry: &Value) {
        let mut list = json!([entry]);
        tolerate_states(&mut list);
        if let Ok(mut list) = serde_json::from_value::<Vec<ConnectorStatus>>(list) {
            let ticket = self.ticket();
            if let Some(entry) = list.pop() {
                self.update(|s| s.take_connector(ticket, entry));
            }
        }
        self.load_connectors();
        self.load_settings();
        self.load_inbox();
        self.load_aws();
    }

    pub fn test_query(&self, jql: &str, done: impl FnOnce(RpcResult<u64>) + Send + 'static) {
        self.inner.client.call_typed(
            method::CONNECTORS_TEST_QUERY,
            json!({"jql": jql}),
            move |result: RpcResult<Value>| {
                done(result.and_then(|v| {
                    v.get("count")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| RpcError::Decode("no count".into()))
                }));
            },
        );
    }

    /// Saves what `draft` changed from `base`, on top of the settings as they are stored now.
    pub fn save_settings(
        &self,
        draft: Settings,
        base: Settings,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        self.save_settings_with_agent(draft, base, None, done);
    }

    /// The same, with a default agent the owner chose: by its word, which `draft` may not be
    /// able to name.
    pub fn save_settings_with_agent(
        &self,
        draft: Settings,
        base: Settings,
        agent: Option<Kind>,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::SETTINGS_GET,
            json!({}),
            move |result: RpcResult<Value>| {
                let read = result.and_then(|v| {
                    let (fresh, unnamed) = agent_kinds::settings(v.clone())
                        .map_err(|e| RpcError::Decode(e.to_string()))?;
                    Ok((v, (fresh, unnamed)))
                });
                let (mut stored, (fresh, unnamed)) = match read {
                    Ok(read) => read,
                    Err(e) => return done(Err(e)),
                };
                let mut changes = settings_to_save(&draft, &base, &fresh);
                // Only the calendar's switches store `calendar`.
                changes.remove("calendar");
                if let (Some(on_limit), Some(had)) = (
                    changes.get_mut("on_limit"),
                    this.inner.client.limit_order(crate::limit_choice::SETTINGS),
                ) {
                    crate::limit_choice::keep_unknown(&had, on_limit);
                }
                // Left out of the settings when empty, so clearing it is not a difference.
                if draft.opencode_path.is_empty() && !base.opencode_path.is_empty() {
                    changes.insert("opencode_path".into(), json!(""));
                }
                if let Some(agent) = agent {
                    let stands = unnamed.unwrap_or_else(|| fresh.default_agent.into());
                    if agent != stands {
                        changes.insert("default_agent".into(), json!(agent));
                    }
                }
                if changes.is_empty() {
                    this.load_settings();
                    return done(Ok(()));
                }
                // A Core without `connectors.connect` may store what it is sent as all of the
                // settings (0.1.2 did), so it gets what it has with the changes on top.
                let settings = match stored.as_object_mut() {
                    Some(all) if !this.snapshot().connect_supported => {
                        all.extend(changes);
                        all.remove("calendar");
                        stored
                    }
                    _ => Value::Object(changes),
                };
                this.request(method::SETTINGS_SAVE, json!({"settings": settings}), {
                    let after = this.clone();
                    move |result: RpcResult<Value>| {
                        after.load_aws();
                        done(result.map(|_| ()))
                    }
                });
            },
        );
    }

    // ----- loading -----

    fn load<T: DeserializeOwned + 'static>(
        &self,
        method: &'static str,
        params: Value,
        area: Area,
        apply: impl FnOnce(&mut AppState, T) + Send + 'static,
    ) {
        let this = self.clone();
        self.inner
            .client
            .call_typed(method, params, move |result: RpcResult<T>| {
                this.update(|s| match result {
                    Ok(value) => {
                        s.load_errors.remove(&area);
                        apply(s, value);
                    }
                    Err(RpcError::Disconnected) => {}
                    Err(e) => {
                        s.load_errors.insert(area, e.user_message());
                    }
                });
            });
    }

    pub fn load_settings(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::SETTINGS_GET,
            json!({}),
            move |result: RpcResult<Value>| {
                this.update(|s| match result {
                    Ok(answer) => match apply_settings(s, answer) {
                        Ok(()) => {
                            s.load_errors.remove(&Area::Settings);
                        }
                        Err(e) => {
                            s.load_errors
                                .insert(Area::Settings, RpcError::Decode(e).user_message());
                        }
                    },
                    Err(RpcError::Disconnected) => {}
                    Err(e) => {
                        s.load_errors.insert(Area::Settings, e.user_message());
                    }
                })
            },
        );
    }

    /// The owner looks at this item: it is marked seen and read whole. What is there already stays
    /// on screen meanwhile.
    pub fn open_item(&self, id: &str) {
        let mut asked = None;
        let mut unseen = false;
        self.update(|s| {
            let supported = s.open_supported;
            let Some(item) = s.inbox.iter_mut().find(|i| i.id == id) else {
                return;
            };
            unseen = !item.seen;
            let reading = s.readings.entry(id.to_string()).or_default();
            reading.listed.get_or_insert_with(|| (&*item).into());
            reading.stale = false;
            if !item.changes.is_empty() {
                reading.changes = item.changes.clone();
            } else if !item.seen {
                reading.changes.clear();
            }
            item.seen = true;
            s.inbox_edits += 1;
            reading.asked += 1;
            reading.opening = supported;
            asked = supported.then_some(reading.asked);
        });
        let Some(number) = asked else {
            if unseen {
                self.mark_seen(id);
            }
            return;
        };
        let (this, key) = (self.clone(), id.to_string());
        self.inner
            .client
            .call(method::INBOX_OPEN, json!({"id": id}), move |result| {
                this.opened(&key, number, unseen, result)
            });
    }

    fn opened(&self, id: &str, number: u64, unseen: bool, result: RpcResult<Value>) {
        let older_core = matches!(&result, Err(e) if e.is_method_not_found());
        self.update(|s| {
            if older_core {
                s.open_supported = false;
            }
            let Some(reading) = s.readings.get_mut(id).filter(|r| r.asked == number) else {
                return;
            };
            reading.opening = false;
            reading.error = None;
            match result {
                Ok(value) => {
                    reading.error = value
                        .get("detail_error")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    match serde_json::from_value::<SourceItem>(value) {
                        Ok(item) => s.keep_opened(item),
                        Err(e) => reading.error = Some(RpcError::Decode(e.to_string()).to_string()),
                    }
                }
                Err(e) if older_core => drop(e),
                Err(e) => reading.error = Some(e.user_message()),
            }
        });
        if older_core && unseen {
            self.mark_seen(id);
        }
    }

    /// For a Core that cannot open an item.
    fn mark_seen(&self, id: &str) {
        self.request::<Value>(method::INBOX_MARK_SEEN, json!({"id": id}), |_| {});
    }

    /// Has a Slack conversation read and summarized again.
    pub fn retry_digest(&self, id: &str) {
        self.update(|s| {
            let reading = s.readings.entry(id.to_string()).or_default();
            reading.error = None;
            if let Some(detail) = reading.detail.as_mut() {
                detail.digest = Some(Digest::default());
            }
        });
        let (this, key) = (self.clone(), id.to_string());
        self.inner
            .client
            .call(method::INBOX_DIGEST, json!({"id": id}), move |result| {
                this.update(|s| {
                    let answer = result.and_then(|v| {
                        serde_json::from_value::<SourceItem>(v)
                            .map_err(|e| RpcError::Decode(e.to_string()))
                    });
                    match answer {
                        Ok(item) => s.keep_opened(item),
                        Err(e) => {
                            if let Some(reading) = s.readings.get_mut(&key) {
                                reading.error = Some(e.user_message());
                            }
                        }
                    }
                });
            });
    }

    pub fn load_inbox(&self) {
        let number = self.inner.lists_asked.fetch_add(1, Ordering::SeqCst) + 1;
        let edits = self.snapshot().inbox_edits;
        let this = self.clone();
        self.inner.client.call_typed(
            method::INBOX_LIST,
            json!({"include_dismissed": true}),
            move |result: RpcResult<Vec<SourceItem>>| {
                let mut again = false;
                this.update(|s| {
                    // An older answer than one already taken says nothing.
                    if number < s.inbox_list {
                        return;
                    }
                    match result {
                        // Something was dismissed or opened meanwhile: this list may not know.
                        Ok(_) if s.inbox_edits != edits => again = true,
                        Ok(list) => {
                            s.inbox_list = number;
                            s.load_errors.remove(&Area::Inbox);
                            s.set_inbox(list);
                        }
                        Err(RpcError::Disconnected) => {}
                        Err(e) => {
                            s.load_errors.insert(Area::Inbox, e.user_message());
                        }
                    }
                });
                if again {
                    this.load_inbox();
                }
            },
        );
    }

    // ----- ticket check and what agents should know -----

    /// "Ready for an agent?" of an item; `refresh` is "Check again". An older Core is not asked.
    pub fn check_ticket(&self, id: &str, refresh: bool) {
        let state = self.snapshot();
        if !state.has(CAPABILITY_TICKET_CHECK) {
            return;
        }
        let events = state.check_events.get(id).copied();
        let (this, key) = (self.clone(), id.to_string());
        let params = InboxReady {
            id: id.to_string(),
            refresh,
        };
        self.inner.client.call_typed(
            method::INBOX_READY,
            json!(params),
            move |result: RpcResult<TicketCheck>| {
                this.update(|s| {
                    // An event since the question knows more than this answer.
                    if let Ok(check) = result {
                        if s.check_events.get(&key).copied() == events && check.item_id == key {
                            s.ticket_checks.insert(key, check);
                        }
                    }
                });
            },
        );
    }

    /// The question of this item was asked in the ticket.
    pub fn ticket_asked(&self, id: &str) {
        self.update(|s| {
            if let Some(check) = s.ticket_checks.get_mut(id) {
                check.asked_at.get_or_insert_with(chrono::Utc::now);
            }
        });
    }

    /// `teach.list` or `teach.look` (`look`) of a project.
    pub fn load_teach(&self, project: &str, look: bool) {
        let method = match look {
            true => method::TEACH_LOOK,
            false => method::TEACH_LIST,
        };
        self.call_teach(method, project, json!({"project": project}), |_| {});
    }

    /// `teach.add` or `teach.refuse`.
    pub fn change_teach(
        &self,
        method: &'static str,
        params: Value,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        let project = params["project"].as_str().unwrap_or_default().to_string();
        self.call_teach(method, &project, params, done);
    }

    /// Every `teach.*` call answers with the whole view: the newest asked for is kept.
    fn call_teach(
        &self,
        method: &'static str,
        project: &str,
        params: Value,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !self.snapshot().has(CAPABILITY_TEACH) {
            return;
        }
        let mut number = 0;
        self.update(|s| {
            let calls = s.teach_calls.entry(project.to_string()).or_default();
            calls.0 += 1;
            number = calls.0;
        });
        let (this, key) = (self.clone(), project.to_string());
        let listing = matches!(method, method::TEACH_LIST | method::TEACH_LOOK);
        self.inner
            .client
            .call_typed(method, params, move |result: RpcResult<TeachView>| {
                // An Add or a No that took long, answered after a newer list: read once more.
                let mut overtaken = false;
                this.update(|s| match &result {
                    Ok(view) => {
                        let calls = s.teach_calls.entry(key.clone()).or_default();
                        if number > calls.1 && view.project == key {
                            calls.1 = number;
                            let open = view
                                .entries
                                .iter()
                                .filter(|e| e.state == TeachEntryState::Open)
                                .count();
                            s.teach_open.insert(key.clone(), open as u32);
                            s.teach.insert(key.clone(), view.clone());
                            s.teach_problems.remove(&key);
                        } else {
                            overtaken = !listing;
                        }
                    }
                    Err(e) if listing => {
                        s.teach_problems.insert(key.clone(), e.to_string());
                    }
                    Err(_) => {}
                });
                if overtaken {
                    this.load_teach(&key, false);
                }
                done(result.map(|_| ()));
            });
    }

    /// The colours of the projects. An older Core knows neither them nor pins.
    pub fn load_projects(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::PROJECTS_LIST,
            json!({}),
            move |result: RpcResult<Vec<Project>>| match result {
                Ok(list) => this.update(|s| s.take_projects(list)),
                Err(e) if e.is_method_not_found() => this.update(|s| s.projects_supported = false),
                Err(_) => {}
            },
        );
    }

    /// An older Core answers method-not-found; a current one refuses a call without parameters, so
    /// asking changes nothing.
    fn probe_answer_support(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::SESSIONS_ANSWER,
            json!({}),
            move |result: RpcResult<Value>| {
                let supported = match result {
                    Ok(_) => true,
                    Err(e @ RpcError::Rpc { .. }) => !e.is_method_not_found(),
                    Err(_) => return,
                };
                this.update(|s| s.answers_supported = supported);
            },
        );
    }

    pub fn load_usage(&self) {
        self.load(
            method::USAGE_SUMMARY,
            json!({}),
            Area::Usage,
            |s, v: UsageSummary| s.usage = Some(v),
        );
    }

    pub fn load_extensions(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::EXTENSIONS_LIST,
            json!({}),
            move |result: RpcResult<Rows<Extension>>| {
                this.update(|s| match result {
                    Ok(Rows(list)) => {
                        s.load_errors.remove(&Area::Extensions);
                        s.extensions_unsupported = false;
                        s.extensions = list;
                    }
                    Err(e) if e.is_method_not_found() => s.extensions_unsupported = true,
                    Err(RpcError::Disconnected) => {}
                    Err(e) => {
                        s.load_errors.insert(Area::Extensions, e.user_message());
                    }
                });
            },
        );
        let this = self.clone();
        self.inner.client.call_typed(
            method::MARKETPLACES_LIST,
            json!({}),
            move |result: RpcResult<Vec<Marketplace>>| {
                // A Core without marketplaces is covered by the extensions list above.
                if let Ok(list) = result {
                    this.update(|s| s.marketplaces = list);
                }
                // Core's warnings describe the most recent list, so they are read after both.
                this.load_extension_warnings();
            },
        );
    }

    /// Asks for the last `days` days of usage. The answer is dropped if another period was asked since.
    pub fn load_usage_history(&self, days: u32) {
        self.update(|s| s.history_days = days);
        let this = self.clone();
        self.inner.client.call_typed(
            method::USAGE_HISTORY,
            json!({"days": days}),
            move |result: RpcResult<UsageHistory>| {
                this.update(|s| {
                    if s.history_days == days {
                        apply_remote(&mut s.history, result);
                    }
                })
            },
        );
        // Twice the days, to compare with the period before. A separate answer, so the figures of the page
        // are the same with or without it, and a failure of it only takes the comparison away.
        let this = self.clone();
        self.inner.client.call_typed(
            method::USAGE_HISTORY,
            json!({"days": (days * 2).min(MAX_HISTORY_DAYS)}),
            move |result: RpcResult<UsageHistory>| {
                this.update(|s| {
                    if s.history_days == days {
                        apply_remote(&mut s.history_with_before, result);
                    }
                })
            },
        );
    }

    /// Asks for the machine's load. The screen calls this every ten seconds while it is shown.
    pub fn load_machine(&self, period: MachinePeriod) {
        self.update(|s| s.machine_period = period);
        let this = self.clone();
        self.inner.client.call_typed(
            method::MACHINE_STATUS,
            json!({"period": period}),
            move |result: RpcResult<MachineStatus>| {
                this.update(|s| {
                    if s.machine_period == period {
                        apply_remote(&mut s.machine, result);
                    }
                })
            },
        );
    }

    pub fn load_tool_files(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::TOOL_FILES_LIST,
            json!({}),
            move |result: RpcResult<Vec<ToolFile>>| {
                this.update(|s| apply_remote(&mut s.tool_files, result))
            },
        );
    }

    pub fn read_tool_file(
        &self,
        id: &str,
        done: impl FnOnce(RpcResult<ToolFileContent>) + Send + 'static,
    ) {
        self.inner
            .client
            .call_typed(method::TOOL_FILES_READ, json!({"id": id}), done);
    }

    /// Saves a file of the AI tools. `revision` is the one that was read (None
    /// for a file that did not exist). On success the list is read again, so sizes and dates are current.
    pub fn save_tool_file(
        &self,
        id: &str,
        content: &str,
        revision: Option<String>,
        done: impl FnOnce(RpcResult<ToolFileContent>) + Send + 'static,
    ) {
        let this = self.clone();
        self.request::<ToolFileContent>(
            method::TOOL_FILES_SAVE,
            json!({"id": id, "content": content, "revision": revision}),
            move |result| {
                if result.is_ok() {
                    this.load_tool_files();
                }
                done(result);
            },
        );
    }

    fn load_extension_warnings(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::EXTENSIONS_WARNINGS,
            json!({}),
            move |result: RpcResult<Vec<String>>| match result {
                Ok(list) => this.update(|s| s.extension_warnings = list),
                // An older Core has no warnings to show; that is not an error.
                Err(RpcError::Disconnected) => {}
                Err(_) => this.update(|s| s.extension_warnings.clear()),
            },
        );
    }

    fn ticket(&self) -> u64 {
        self.inner.connectors_asked.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn load_connectors(&self) {
        self.load_connectors_then(|| {});
    }

    fn load_connectors_then(&self, then: impl FnOnce() + Send + 'static) {
        let this = self.clone();
        let ticket = self.ticket();
        self.inner.client.call_typed(
            method::CONNECTORS_LIST,
            json!({}),
            move |result: RpcResult<Value>| {
                let result = result.and_then(|mut v| {
                    tolerate_states(&mut v);
                    serde_json::from_value::<Vec<ConnectorStatus>>(v)
                        .map_err(|e| RpcError::Decode(e.to_string()))
                });
                this.update(|s| match result {
                    Ok(list) => {
                        s.load_errors.remove(&Area::Connectors);
                        s.take_connectors(ticket, Connectors::Loaded(list));
                    }
                    // A Core that predates the method is not an error, just a feature it lacks.
                    Err(e) if e.is_method_not_found() => {
                        s.load_errors.remove(&Area::Connectors);
                        s.take_connectors(ticket, Connectors::Unsupported);
                    }
                    Err(RpcError::Disconnected) => {}
                    Err(e) => {
                        s.load_errors.insert(Area::Connectors, e.user_message());
                    }
                });
                then();
            },
        );
    }

    /// An older Core answers method-not-found; a current one refuses a call without a name, so
    /// asking changes nothing.
    fn probe_connect_support(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::CONNECTORS_CONNECT,
            json!({}),
            move |result: RpcResult<Value>| {
                let supported = match result {
                    Ok(_) => true,
                    Err(e @ RpcError::Rpc { .. }) => !e.is_method_not_found(),
                    Err(_) => return,
                };
                this.update(|s| s.connect_supported = supported);
            },
        );
    }

    /// Asks which `claude` and `codex` are used. The answer can take seconds, so the state says
    /// `Loading` until it comes.
    pub fn load_programs(&self) {
        self.update(|s| s.programs = Programs::Loading);
        let this = self.clone();
        self.inner.client.call_typed(
            method::AGENTS_PROGRAMS,
            json!({}),
            move |result: RpcResult<Rows<ProgramRow>>| {
                this.update(|s| match result {
                    Ok(Rows(list)) => s.programs = Programs::Loaded(list),
                    Err(e) if e.is_method_not_found() => s.programs = Programs::Unsupported,
                    Err(RpcError::Disconnected) => s.programs = Programs::Unknown,
                    Err(e) => s.programs = Programs::Failed(e.user_message()),
                });
            },
        );
        self.check_local();
    }

    /// Versions and providers of the programs here, which only `hosts.check` knows. A Core
    /// without OpenCode is not asked: its page has nothing to show of them.
    fn check_local(&self) {
        if !self.snapshot().has(CAPABILITY_AGENT_OPENCODE) {
            return self.update(|s| s.local_check = None);
        }
        let this = self.clone();
        self.check_host(LOCAL_HOST, move |result| {
            this.update(|s| s.local_check = result.ok().map(|check| check.clis));
        });
    }

    pub fn check_host(&self, name: &str, done: impl FnOnce(RpcResult<HostRows>) + Send + 'static) {
        let params = json!({ "name": name });
        self.inner
            .client
            .call_typed(method::HOSTS_CHECK, params, done);
    }

    /// Asks for the table again when the last asking got none.
    pub fn ask_kinds_again(&self) {
        if self.snapshot().agent_kinds.is_empty() {
            self.read_agent_kinds(0);
        }
    }

    /// The table of kinds, from a Core that has one.
    fn load_agent_kinds(&self) {
        self.read_agent_kinds(KINDS_AGAIN);
    }

    /// `again`: how many times a failure is followed by another asking.
    fn read_agent_kinds(&self, again: u32) {
        if !self.snapshot().has(CAPABILITY_AGENT_OPENCODE) {
            return self.update(|s| s.agent_kinds.clear());
        }
        let this = self.clone();
        self.inner.client.call_typed(
            method::AGENTS_KINDS,
            json!({}),
            move |result: RpcResult<agent_kinds::Table>| {
                let table = match result {
                    Ok(table) => table,
                    // A new connection asks by itself.
                    Err(RpcError::Disconnected) => return,
                    Err(_) if again == 0 => return,
                    Err(_) => {
                        std::thread::spawn(move || {
                            std::thread::sleep(KINDS_AGAIN_AFTER);
                            if this.snapshot().agent_kinds.is_empty() {
                                this.read_agent_kinds(again - 1);
                            }
                        });
                        return;
                    }
                };
                agent_kinds::learn(&table.kinds);
                let kinds = table.kinds.iter().map(|r| Kind::from_word(&r.wire));
                let kinds = kinds.collect();
                this.update(|s| s.agent_kinds = kinds);
            },
        );
    }

    /// Loads the updater's status. A Core without the method means no update UI, not an error.
    pub fn load_update_status(&self) {
        self.update_call(method::UPDATES_STATUS, json!({}), |_| {});
    }

    /// Asks Core to look for a new release now.
    pub fn check_for_updates(&self, done: impl FnOnce(RpcResult<UpdateStatus>) + Send + 'static) {
        self.update_call(method::UPDATES_CHECK, json!({}), done);
    }

    /// "Update Now": Core downloads and installs `version`; progress arrives as `update_changed`.
    /// The app remembers that the owner asked, so it restarts itself when Core came back newer.
    /// `stop_agents` is the owner's agreement that agents running in terminals are stopped by the
    /// update (Core refuses while runs are live otherwise); it is sent only when true.
    pub fn install_update(
        &self,
        version: &str,
        stop_agents: bool,
        done: impl FnOnce(RpcResult<UpdateStatus>) + Send + 'static,
    ) {
        self.update(|s| s.update_ui.pressed_install = true);
        let this = self.clone();
        self.update_call(
            method::UPDATES_INSTALL,
            if stop_agents {
                json!({ "version": version, "stop_agents": true })
            } else {
                json!({ "version": version })
            },
            move |result| {
                if let Err(e) = &result {
                    this.update(|s| s.update_ui.pressed_install = false);
                    this.register_terminals();
                    if e.is_conflict() {
                        // Not the version on offer any more: show what is.
                        this.load_update_status();
                    }
                }
                done(result);
            },
        );
    }

    fn update_call(
        &self,
        method_name: &'static str,
        params: Value,
        done: impl FnOnce(RpcResult<UpdateStatus>) + Send + 'static,
    ) {
        let this = self.clone();
        self.inner.client.call(method_name, params, move |result| {
            let result = result.and_then(|v| updates::decode_status(v).map_err(RpcError::Decode));
            match &result {
                Ok(status) => {
                    let status = status.clone();
                    let was_replaced = this.snapshot().being_replaced();
                    this.update(|s| s.apply_update_status(status));
                    // The install ended without a newer Core: this app stays and hosts terminals again.
                    if was_replaced && !this.snapshot().being_replaced() {
                        this.register_terminals();
                    }
                }
                Err(e) if e.is_method_not_found() => this.update(|s| {
                    s.updates_unsupported = true;
                    s.update = None;
                }),
                // A failed read leaves the last known status, and says nothing: the banner is optional.
                Err(_) => {}
            }
            done(result);
        });
    }

    /// "Later": hide the offered version until the app is started again or a newer one appears.
    pub fn dismiss_update(&self) {
        self.update(|s| {
            s.update_ui.dismissed = s
                .update
                .as_ref()
                .and_then(|u| u.available.as_ref())
                .map(|a| a.version.clone());
        });
    }

    /// Undoes "Later", when the owner asks for the update again (the tray, Settings).
    pub fn show_update_again(&self) {
        self.update(|s| s.update_ui.dismissed = None);
    }

    /// The Core version the app already restarted itself for, read from the saved view state.
    pub fn set_relaunched_for(&self, version: Option<String>) {
        self.update(|s| s.update_ui.relaunched_for = version);
    }

    /// Only for tests: pretend this app was built as another version.
    pub fn set_app_version(&self, version: &str) {
        self.update(|s| s.update_ui.app_version = version.to_string());
    }

    /// Re-lists everything. Called on every (re)connect, since missed events are not replayed.
    pub fn load_all(&self) {
        self.load(
            method::SESSIONS_LIST,
            json!({}),
            Area::Agents,
            move |s, v: Vec<Session>| {
                s.set_agents(v);
                s.loaded_once = true;
            },
        );
        self.load_inbox();
        self.load_templates();
        self.load(
            method::HOSTS_LIST,
            json!({}),
            Area::Hosts,
            |s, v: Vec<Host>| s.hosts = v,
        );
        self.load_settings();
        self.load(
            method::REPOS_LIST,
            json!({}),
            Area::Repos,
            |s, v: Vec<Value>| {
                let mut defaults = std::mem::take(&mut s.kind_defaults);
                defaults.repos.clear();
                s.repos = v
                    .into_iter()
                    .filter_map(|repo| defaults.take_repo(repo).ok())
                    .collect();
                s.kind_defaults = defaults;
            },
        );
        self.load(
            method::CREDENTIALS_LIST,
            json!({}),
            Area::Credentials,
            |s, v: Vec<Credential>| s.credentials = v,
        );
        self.load_connectors();
        self.load_usage();
        self.load_extensions();
        self.load_update_status();
        self.probe_remove_support();
        self.load_watch();
        self.plan_after_connect();
        self.tools_after_connect();
    }

    /// The cards of two agents and the limits, from a Core that has them.
    fn load_watch(&self) {
        let state = self.snapshot();
        if crate::limits::supported(&state) {
            self.request::<Value>(method::LIMITS_GET, json!({}), |_| {});
        } else {
            self.update(|s| s.limits = None);
        }
        if crate::collisions::supported(&state) {
            self.load_collisions();
        } else {
            self.update(|s| {
                s.collisions.clear();
                s.collision_notes.clear();
            });
        }
    }

    fn load_collisions(&self) {
        self.request::<Value>(method::COLLISIONS_LIST, json!({}), |_| {});
        self.request::<Value>(method::COLLISIONS_NOTES, json!({}), |_| {});
    }

    /// Older Cores answer -32601; a current one refuses an empty list with -32602, so asking with
    /// none changes nothing and tells which Core this is.
    fn probe_remove_support(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            method::SESSIONS_REMOVE,
            json!({"ids": []}),
            move |result: RpcResult<Value>| match result {
                Err(RpcError::Disconnected) => {}
                Err(e) if e.is_method_not_found() => {
                    this.update(|s| s.remove_supported = Some(false))
                }
                _ => this.update(|s| s.remove_supported = Some(true)),
            },
        );
    }

    /// Takes finished agents off the list. Core keeps any it may not remove and says why in the
    /// result; the local list follows what Core answered.
    pub fn remove_agents(
        &self,
        ids: Vec<String>,
        done: impl FnOnce(RpcResult<RemoveSessionsResult>) + Send + 'static,
    ) {
        let this = self.clone();
        self.request(
            method::SESSIONS_REMOVE,
            json!({"ids": ids}),
            move |result: RpcResult<RemoveSessionsResult>| {
                if matches!(&result, Err(e) if e.is_method_not_found()) {
                    this.update(|s| s.remove_supported = Some(false));
                }
                done(result)
            },
        );
    }

    /// A notice may come before the change of the session it is about. Its answers are offered
    /// for the question it names, so the session is asked for first.
    fn pass_on(&self, notice: Notice) {
        let stale = notice.kind == NoticeKind::WaitingOnYou
            && notice.session_id.as_ref().is_some_and(|id| {
                self.snapshot().agents.get(id).is_none_or(|s| {
                    s.state != SessionState::WaitingOnMe
                        || notice.question_id.as_ref().is_some_and(|wanted| {
                            s.question.as_ref().is_none_or(|q| &q.id != wanted)
                        })
                })
            });
        let Some(id) = notice.session_id.clone().filter(|_| stale) else {
            return self.emit(Change::Notice(notice));
        };
        let this = self.clone();
        self.request::<Session>(method::SESSIONS_GET, json!({"id": id}), move |result| {
            if let Ok(session) = result {
                this.update(|s| {
                    s.agents.insert(session.id.clone(), session);
                });
                this.emit(Change::State);
            }
            this.emit(Change::Notice(notice));
        });
    }

    // ----- calls -----

    /// A call to Core. On success the local state is updated before `done` runs.
    pub fn request<T: DeserializeOwned + Send + 'static>(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<T>) + Send + 'static,
    ) {
        let this = self.clone();
        let method_name = method.to_string();
        let key = params
            .get("name")
            .or_else(|| params.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // What was known when the question left, to drop an answer that a change has overtaken.
        let asked = {
            let state = self.inner.state.lock().unwrap();
            match method {
                method::PULLS_GET => key.as_deref().map_or(0, |id| state.pull_version(id)),
                method::SEARCH_STATUS => state.search_version(),
                method::LIMITS_GET => state.limits_version,
                method::COLLISIONS_LIST | method::COLLISIONS_QUIET => {
                    self.inner.collisions_asked.fetch_add(1, Ordering::SeqCst) + 1
                }
                _ => 0,
            }
        };
        let limit = match method {
            method::SESSIONS_ANSWER => Some(*self.inner.answer_timeout.lock().unwrap()),
            // Sent to GitHub once: without an answer the owner is told to look, not left waiting.
            method::PULLS_SEND | method::PULLS_READY | method::PULLS_MERGE => {
                Some(*self.inner.write_timeout.lock().unwrap())
            }
            _ => None,
        };
        let done = move |result: RpcResult<Value>| {
            if let Ok(value) = &result {
                this.apply_result(&method_name, key.as_deref(), asked, value);
                // The sources in the settings decide what Core lists.
                if method_name == method::SETTINGS_SAVE {
                    this.load_inbox();
                }
            }
            done(result.and_then(|v| {
                serde_json::from_value(v).map_err(|e| RpcError::Decode(e.to_string()))
            }));
        };
        match limit {
            Some(limit) => self.inner.client.call_within(method, params, limit, done),
            None => self.inner.client.call(method, params, done),
        }
    }

    /// Keeps the local lists in step with what Core just confirmed, without waiting for an event.
    fn apply_result(&self, method_name: &str, key: Option<&str>, asked: u64, value: &Value) {
        use method::*;
        let decode = |v: &Value| v.clone();
        self.update(|s| match method_name {
            SESSIONS_RETRY
            | SESSIONS_GRADUATE
            | SESSIONS_LINK_SOURCE
            | SESSIONS_CREATE
            | SESSIONS_PIN
            | SESSIONS_SWITCH_ENGINE
            | SESSIONS_SWITCH_CANCEL
            | SESSIONS_ON_LIMIT
            | SEARCH_CONTINUE
            | SESSIONS_CIRCLES_QUIET => {
                if let Ok(session) = serde_json::from_value::<Session>(decode(value)) {
                    s.agents.insert(session.id.clone(), session);
                }
            }
            LIMITS_GET => {
                if let Ok(limits) = serde_json::from_value::<Limits>(decode(value)) {
                    // An event said something newer while this was on its way.
                    if asked == s.limits_version {
                        s.limits = Some(limits);
                    }
                }
            }
            COLLISIONS_LIST | COLLISIONS_QUIET => {
                if let Ok(list) = serde_json::from_value::<Vec<Collision>>(decode(value)) {
                    if asked > s.collisions_at {
                        s.collisions_at = asked;
                        s.collisions = list;
                    }
                }
            }
            COLLISIONS_NOTES => {
                if let Ok(notes) = serde_json::from_value::<Vec<String>>(decode(value)) {
                    s.collision_notes = notes;
                }
            }
            PULLS_GET => {
                if let Ok(view) = serde_json::from_value::<PullView>(decode(value)) {
                    s.take_pull_answer(view, asked);
                }
            }
            PULLS_SET_URL | PULLS_READY | PULLS_MERGE => {
                if let Ok(view) = serde_json::from_value::<PullView>(decode(value)) {
                    s.take_pull(view);
                }
            }
            SEARCH_STATUS => {
                if let Ok(status) = serde_json::from_value::<SearchStatus>(decode(value)) {
                    s.take_search_answer(status, asked);
                }
            }
            SEARCH_REBUILD => {
                if let Ok(status) = serde_json::from_value::<SearchStatus>(decode(value)) {
                    s.take_search_status(status);
                }
            }
            PROJECTS_SET_COLOR => {
                if let Ok(list) = serde_json::from_value::<Vec<Project>>(decode(value)) {
                    s.take_projects(list);
                }
            }
            SESSIONS_FINISH => {
                if let Ok(result) = serde_json::from_value::<FinishResult>(decode(value)) {
                    s.agents.insert(result.session.id.clone(), result.session);
                }
            }
            // The agent ends and stays on the list as done, as Core has it; removing is a step of its own.
            SESSIONS_DISCARD => {
                if let Some(agent) = key.and_then(|id| s.agents.get_mut(id)) {
                    agent.state = SessionState::Done;
                    agent.waiting_reason = None;
                }
            }
            SESSIONS_REMOVE => {
                if let Ok(result) = serde_json::from_value::<RemoveSessionsResult>(decode(value)) {
                    for id in &result.removed {
                        s.agents.remove(id);
                    }
                }
            }
            INBOX_MARK_SEEN | INBOX_DISMISS => {
                s.inbox_edits += 1;
                if let Ok(item) = serde_json::from_value::<SourceItem>(decode(value)) {
                    if let Some(slot) = s.inbox.iter_mut().find(|i| i.id == item.id) {
                        *slot = item;
                    }
                }
            }
            TEMPLATES_SAVE => {
                if let Ok(saved) = serde_json::from_value::<Template>(decode(value)) {
                    s.change_templates(|list| match list.iter_mut().find(|t| t.id == saved.id) {
                        Some(known) => *known = saved,
                        None => list.push(saved),
                    });
                }
            }
            TEMPLATES_DELETE => {
                if let Some(id) = key {
                    s.change_templates(|list| list.retain(|t| t.id != id));
                }
            }
            TEMPLATES_SORT => {
                if let Ok(sorted) = serde_json::from_value::<Vec<Template>>(decode(value)) {
                    s.change_templates(|list| *list = sorted);
                }
            }
            SETTINGS_SAVE => {
                let _ = apply_settings(s, decode(value));
            }
            CREDENTIALS_SAVE => {
                if let Ok(b) = serde_json::from_value::<Credential>(decode(value)) {
                    s.credentials.retain(|x| x.name != b.name);
                    s.credentials.push(b);
                    s.credentials.sort_by(|a, b| a.name.cmp(&b.name));
                }
            }
            CREDENTIALS_DELETE => {
                if let Some(name) = key {
                    s.credentials.retain(|c| c.name != name);
                }
            }
            HOSTS_ADD => {
                if let Ok(h) = serde_json::from_value::<Host>(decode(value)) {
                    s.upsert_host(h);
                }
            }
            HOSTS_REMOVE => {
                if let Some(name) = key {
                    s.hosts.retain(|h| h.name != name);
                }
            }
            EXTENSIONS_SET_ENABLED | EXTENSIONS_INSTALL | EXTENSIONS_UPDATE => {
                if let Ok(e) = serde_json::from_value::<Extension>(decode(value)) {
                    s.extensions.retain(|x| x.id != e.id);
                    s.extensions.push(e);
                }
            }
            EXTENSIONS_REMOVE => {
                if let Some(id) = key {
                    s.extensions.retain(|e| e.id != id);
                }
            }
            MARKETPLACES_ADD => {
                if let Ok(m) = serde_json::from_value::<Marketplace>(decode(value)) {
                    s.marketplaces
                        .retain(|x| !(x.agent == m.agent && x.name == m.name));
                    s.marketplaces.push(m);
                }
            }
            REPOS_SAVE => {
                if let Ok(r) = s.kind_defaults.take_repo(decode(value)) {
                    s.repos.retain(|x| x.path != r.path);
                    s.repos.push(r);
                }
            }
            _ => {}
        });
        // A new path changes which program is in use.
        if method_name == SETTINGS_SAVE {
            self.load_programs();
        }
    }

    // ----- typed helpers used by several screens -----

    /// Which repository a new agent needs. The caller treats -32601 (an older Core) and any other
    /// failure as "no suggestion", never as an error to show.
    pub fn suggest_workspace(
        &self,
        source_item_id: Option<String>,
        text: Option<String>,
        agent: Option<Kind>,
        done: impl FnOnce(RpcResult<WorkspaceSuggestion>) + Send + 'static,
    ) {
        let mut params = json!({});
        if let Some(id) = source_item_id {
            params["source_item_id"] = json!(id);
        }
        if let Some(text) = text {
            params["text"] = json!(text);
        }
        if let Some(agent) = agent {
            params["agent"] = json!(agent);
        }
        self.request(method::WORKSPACE_SUGGEST, params, done);
    }

    /// Starts a stopped agent again.
    pub fn retry_agent(&self, id: &str, done: impl FnOnce(RpcResult<Session>) + Send + 'static) {
        self.request(method::SESSIONS_RETRY, json!({"id": id}), done);
    }

    /// `credentials.save`. `credential` is already checked (`forms::credential_to_save`). The value goes
    /// into the request only, and only when one was typed: it is not kept, logged or echoed anywhere.
    pub fn save_credential(
        &self,
        credential: &Credential,
        secret: Option<Secret>,
        done: impl FnOnce(RpcResult<Credential>) + Send + 'static,
    ) {
        let mut params = json!({"binding": credential});
        if let Some(secret) = secret.filter(|s| !s.is_empty()) {
            params["secret"] = json!(secret.expose());
        }
        self.request(method::CREDENTIALS_SAVE, params, done);
    }

    /// Stores a connector token in Core. The token goes into the request body only; it is not kept,
    /// logged or echoed anywhere.
    pub fn set_connector_token(
        &self,
        name: &str,
        token: Secret,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !CONNECTOR_NAMES.contains(&name) {
            return done(Err(RpcError::Local(format!("Unknown connector {name}"))));
        }
        if token.is_empty() {
            return done(Err(RpcError::Local("Enter a token first.".into())));
        }
        let this = self.clone();
        let params = json!({"name": name, "token": token.expose()});
        drop(token);
        self.request::<Value>("connectors.set_token", params, move |result| {
            if result.is_ok() {
                this.load_connectors();
            }
            done(result.map(|_| ()));
        });
    }
}
