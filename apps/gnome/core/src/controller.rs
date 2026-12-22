//! Owns the connection and the state. Loads everything when the connection is ready, applies pushed
//! events, and wraps the admin unlock so a screen can just say "this call needs admin".
//!
//! Callbacks and the listener run on the connection thread. The GTK app hops them onto the main loop.

use crate::api_types::{
    AdminUnlock, FinishResult, ToolFile, ToolFileContent, UsageHistory, CONNECTOR_NAMES,
};
use crate::client::{Client, ClientConfig, ClientEvent};
use crate::error::{RpcError, RpcResult};
use crate::secret::Secret;
use crate::state::{AppState, Area, Connection, Connectors, Notice, Programs, Remote};
use crate::updates;
use chrono::{DateTime, Duration, Utc};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, Weak};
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
    let settings: Settings = serde_json::from_value(answer).map_err(|e| e.to_string())?;
    state.settings = Some(settings);
    state.remote_control_known = known;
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

/// Unique per run of the app: a process id and the clock, enough to tell two windows apart.
fn new_client_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("gnome-{}-{:x}", std::process::id(), nanos)
}

pub type Listener = Arc<dyn Fn(Change) + Send + Sync>;

/// Asks the person to confirm it is them before admin changes (polkit `auth_self` on GNOME).
/// How to answer the question about a repository's own Claude hooks when starting an agent again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryChoice {
    Plain,
    /// Allow the repository's hooks and MCP servers to run outside the policy.
    Trust,
    /// Start without the repository's Claude settings, CLAUDE.md and skills.
    Isolate,
}

pub trait AdminGate: Send + Sync {
    fn authenticate(&self, done: Box<dyn FnOnce(Result<(), String>) + Send>);
}

type TokenWaiter = Box<dyn FnOnce(RpcResult<String>) + Send>;

#[derive(Default)]
struct AdminCache {
    token: Option<(String, DateTime<Utc>)>,
    unlocking: bool,
    waiters: Vec<TokenWaiter>,
}

impl AdminCache {
    fn valid_token(&self) -> Option<String> {
        self.token
            .as_ref()
            .filter(|(_, expires)| *expires > Utc::now() + Duration::seconds(10))
            .map(|(t, _)| t.clone())
    }
}

struct Inner {
    client: Client,
    state: Mutex<AppState>,
    listener: Mutex<Option<Listener>>,
    admin: Mutex<AdminCache>,
    gate: Mutex<Option<Arc<dyn AdminGate>>>,
    /// Names this app to Core as a host of agent terminals.
    client_id: String,
    on_screen: Mutex<Option<String>>,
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
                admin: Mutex::new(AdminCache::default()),
                gate: Mutex::new(None),
                client_id: new_client_id(),
                on_screen: Mutex::new(None),
            }
        });
        Controller { inner }
    }

    /// The id this app gave `terminals.register`; `yard run` reads it from `SWITCHYARD_CLIENT_ID`.
    pub fn client_id(&self) -> String {
        self.inner.client_id.clone()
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

    pub fn set_admin_gate(&self, gate: Arc<dyn AdminGate>) {
        *self.inner.gate.lock().unwrap() = Some(gate);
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

    pub fn snapshot(&self) -> AppState {
        self.inner.state.lock().unwrap().clone()
    }

    /// True while a fresh admin token is cached, so the UI can show "unlocked".
    pub fn admin_unlocked(&self) -> bool {
        self.inner.admin.lock().unwrap().valid_token().is_some()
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
                    s.capabilities = capabilities;
                    s.update_ui.restarting_since = None;
                });
                self.register_terminals();
                self.load_all();
            }
            ClientEvent::Disconnected { error } => {
                self.update(|s| {
                    s.connection_lost(Instant::now());
                    s.connection = Connection::Disconnected { error };
                });
            }
            ClientEvent::Event(event) => {
                if let Event::TerminalWanted { session_id } = &event {
                    self.emit(Change::TerminalWanted(session_id.clone()));
                    return;
                }
                let reload_inbox = matches!(event, Event::InboxChanged { .. });
                let reload_extensions = matches!(event, Event::ExtensionsChanged {});
                let was_replaced = self.snapshot().being_replaced();
                let notice = self.inner.state.lock().unwrap().apply_event(event);
                self.emit(Change::State);
                // An install that ended without a newer Core: this app stays and hosts terminals again.
                if was_replaced && !self.snapshot().being_replaced() {
                    self.register_terminals();
                }
                if let Some(notice) = notice {
                    self.emit(Change::Notice(notice));
                }
                if reload_inbox {
                    self.load_inbox();
                }
                if reload_extensions {
                    self.load_extensions();
                }
            }
        }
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

    pub fn load_inbox(&self) {
        self.load(
            method::INBOX_LIST,
            json!({"include_dismissed": true}),
            Area::Inbox,
            |s, v: Vec<SourceItem>| s.inbox = v,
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
            move |result: RpcResult<Vec<Extension>>| {
                this.update(|s| match result {
                    Ok(list) => {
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

    /// Saves a file of the AI tools. Needs the admin unlock; `revision` is the one that was read (None
    /// for a file that did not exist). On success the list is read again, so sizes and dates are current.
    pub fn save_tool_file(
        &self,
        id: &str,
        content: &str,
        revision: Option<String>,
        done: impl FnOnce(RpcResult<ToolFileContent>) + Send + 'static,
    ) {
        let this = self.clone();
        self.request_admin::<ToolFileContent>(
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

    pub fn load_connectors(&self) {
        let this = self.clone();
        self.inner.client.call_typed(
            "connectors.list",
            json!({}),
            move |result: RpcResult<Vec<ConnectorStatus>>| {
                this.update(|s| match result {
                    Ok(list) => {
                        s.load_errors.remove(&Area::Connectors);
                        s.connectors = Connectors::Loaded(list);
                    }
                    // A Core that predates the method is not an error, just a feature it lacks.
                    Err(e) if e.is_method_not_found() => {
                        s.load_errors.remove(&Area::Connectors);
                        s.connectors = Connectors::Unsupported;
                    }
                    Err(RpcError::Disconnected) => {}
                    Err(e) => {
                        s.load_errors.insert(Area::Connectors, e.user_message());
                    }
                });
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
            move |result: RpcResult<Vec<AgentProgram>>| {
                this.update(|s| match result {
                    Ok(list) => s.programs = Programs::Loaded(list),
                    Err(e) if e.is_method_not_found() => s.programs = Programs::Unsupported,
                    Err(RpcError::Disconnected) => s.programs = Programs::Unknown,
                    Err(e) => s.programs = Programs::Failed(e.user_message()),
                });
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
        self.load(
            method::APPROVALS_LIST,
            json!({}),
            Area::Approvals,
            |s, v: Vec<Approval>| s.approvals = v,
        );
        self.load_inbox();
        self.load(
            method::HOSTS_LIST,
            json!({}),
            Area::Hosts,
            |s, v: Vec<Host>| s.hosts = v,
        );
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
        self.load(
            method::POLICIES_LIST,
            json!({}),
            Area::Policies,
            |s, v: Vec<PolicyProfile>| s.policies = v,
        );
        self.load(
            method::REPOS_LIST,
            json!({}),
            Area::Repos,
            |s, v: Vec<RepoConfig>| s.repos = v,
        );
        self.load(
            method::CREDENTIALS_LIST,
            json!({}),
            Area::Credentials,
            |s, v: Vec<CredentialBinding>| s.credentials = v,
        );
        self.load_connectors();
        self.load_usage();
        self.load_extensions();
        self.load_update_status();
        self.probe_remove_support();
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

    // ----- calls -----

    /// A call that needs no admin token. On success the local state is updated before `done` runs.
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
        self.inner.client.call(method, params, move |result| {
            if let Ok(value) = &result {
                this.apply_result(&method_name, key.as_deref(), value);
            }
            done(result.and_then(|v| {
                serde_json::from_value(v).map_err(|e| RpcError::Decode(e.to_string()))
            }));
        });
    }

    /// A call that needs an admin token: unlocks first if needed, retries once if Core says the token
    /// went stale.
    pub fn request_admin<T: DeserializeOwned + Send + 'static>(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<T>) + Send + 'static,
    ) {
        self.admin_attempt(method.to_string(), params, true, Box::new(done));
    }

    fn admin_attempt<T: DeserializeOwned + Send + 'static>(
        &self,
        method: String,
        params: Value,
        may_retry: bool,
        done: Box<dyn FnOnce(RpcResult<T>) + Send>,
    ) {
        let this = self.clone();
        self.with_admin_token(move |token| {
            let token = match token {
                Ok(token) => token,
                Err(e) => return done(Err(e)),
            };
            let mut with_token = params.clone();
            if let Some(object) = with_token.as_object_mut() {
                object.insert("admin_token".into(), Value::String(token));
            }
            let retry = this.clone();
            this.request::<Value>(&method.clone(), with_token, move |result| match result {
                Err(e) if e.is_admin_required() && may_retry => {
                    retry.inner.admin.lock().unwrap().token = None;
                    retry.admin_attempt(method, params, false, done);
                }
                other => done(other.and_then(|v| {
                    serde_json::from_value(v).map_err(|e| RpcError::Decode(e.to_string()))
                })),
            });
        });
    }

    /// Delivers a valid admin token, asking for confirmation first when none is cached.
    pub fn with_admin_token(&self, done: impl FnOnce(RpcResult<String>) + Send + 'static) {
        {
            let mut cache = self.inner.admin.lock().unwrap();
            if let Some(token) = cache.valid_token() {
                drop(cache);
                return done(Ok(token));
            }
            cache.waiters.push(Box::new(done));
            if cache.unlocking {
                return;
            }
            cache.unlocking = true;
        }
        let gate = self.inner.gate.lock().unwrap().clone();
        let this = self.clone();
        let after_auth = move |auth: Result<(), String>| match auth {
            Err(message) => this.finish_unlock(Err(RpcError::Local(message))),
            Ok(()) => {
                let finisher = this.clone();
                this.inner.client.call_typed(
                    method::ADMIN_UNLOCK,
                    json!({}),
                    move |r: RpcResult<AdminUnlock>| {
                        finisher.finish_unlock(r.map(|u| (u.admin_token, u.expires_at)));
                    },
                );
            }
        };
        match gate {
            Some(gate) => gate.authenticate(Box::new(after_auth)),
            None => after_auth(Ok(())),
        }
    }

    fn finish_unlock(&self, result: RpcResult<(String, DateTime<Utc>)>) {
        let waiters = {
            let mut cache = self.inner.admin.lock().unwrap();
            cache.unlocking = false;
            if let Ok((token, expires)) = &result {
                cache.token = Some((token.clone(), *expires));
            }
            std::mem::take(&mut cache.waiters)
        };
        self.emit(Change::State);
        for waiter in waiters {
            waiter(result.clone().map(|(token, _)| token));
        }
    }

    /// Keeps the local lists in step with what Core just confirmed, without waiting for an event.
    fn apply_result(&self, method_name: &str, key: Option<&str>, value: &Value) {
        use method::*;
        let decode = |v: &Value| v.clone();
        self.update(|s| match method_name {
            SESSIONS_APPROVE_PLAN
            | SESSIONS_REQUEST_PLAN_CHANGES
            | SESSIONS_RETRY
            | SESSIONS_GRADUATE
            | SESSIONS_LINK_SOURCE
            | SESSIONS_SET_OVERRIDES
            | SESSIONS_CREATE => {
                if let Ok(session) = serde_json::from_value::<Session>(decode(value)) {
                    s.agents.insert(session.id.clone(), session);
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
                    s.approvals
                        .retain(|a| !result.removed.contains(&a.session_id));
                }
            }
            APPROVALS_DECIDE => {
                if let Ok(a) = serde_json::from_value::<Approval>(decode(value)) {
                    s.upsert_approval(a);
                }
            }
            INBOX_MARK_SEEN | INBOX_DISMISS => {
                if let Ok(item) = serde_json::from_value::<SourceItem>(decode(value)) {
                    if let Some(slot) = s.inbox.iter_mut().find(|i| i.id == item.id) {
                        *slot = item;
                    }
                }
            }
            SETTINGS_SAVE => {
                let _ = apply_settings(s, decode(value));
            }
            POLICIES_SAVE => {
                if let Ok(p) = serde_json::from_value::<PolicyProfile>(decode(value)) {
                    s.policies.retain(|x| x.name != p.name);
                    s.policies.push(p);
                    s.policies.sort_by(|a, b| a.name.cmp(&b.name));
                }
            }
            POLICIES_DELETE => {
                if let Some(name) = key {
                    s.policies.retain(|p| p.name != name);
                }
            }
            CREDENTIALS_SAVE => {
                if let Ok(b) = serde_json::from_value::<CredentialBinding>(decode(value)) {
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
                if let Ok(r) = serde_json::from_value::<RepoConfig>(decode(value)) {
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

    /// What the sandbox cannot cover for this agent (and host), one short sentence each. A Core that
    /// predates the method, or any failure, gives an empty list: the note is simply not shown.
    pub fn known_gaps(
        &self,
        agent: AgentKind,
        host: Option<&str>,
        done: impl FnOnce(Vec<String>) + Send + 'static,
    ) {
        self.inner.client.call_typed(
            "policies.known_gaps",
            json!({"agent": agent, "host": host}),
            move |result: RpcResult<Vec<String>>| done(result.unwrap_or_default()),
        );
    }

    /// Which repository a new agent needs. The caller treats -32601 (an older Core) and any other
    /// failure as "no suggestion", never as an error to show.
    pub fn suggest_workspace(
        &self,
        source_item_id: Option<String>,
        text: Option<String>,
        agent: Option<AgentKind>,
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

    /// Starts a stopped agent again. `RetryChoice` answers the repository-hooks question when asked.
    pub fn retry_agent(
        &self,
        id: &str,
        choice: RetryChoice,
        done: impl FnOnce(RpcResult<Session>) + Send + 'static,
    ) {
        let mut params = json!({"id": id});
        match choice {
            RetryChoice::Plain => {}
            RetryChoice::Trust => params["trust_project_hooks"] = json!(true),
            RetryChoice::Isolate => params["isolate_project"] = json!(true),
        }
        self.request(method::SESSIONS_RETRY, params, done);
    }

    pub fn decide_approval(
        &self,
        approval_id: &str,
        decision: ApprovalDecision,
        answered_from: AnsweredFrom,
        note: Option<String>,
        done: impl FnOnce(RpcResult<Approval>) + Send + 'static,
    ) {
        self.decide_approval_opening(approval_id, decision, answered_from, note, false, done);
    }

    /// `open_folder` opens the approval's folder for the rest of the session. It is only sent when
    /// true, so a Core that predates it, and every other decision, see exactly what they always saw.
    pub fn decide_approval_opening(
        &self,
        approval_id: &str,
        decision: ApprovalDecision,
        answered_from: AnsweredFrom,
        note: Option<String>,
        open_folder: bool,
        done: impl FnOnce(RpcResult<Approval>) + Send + 'static,
    ) {
        let mut params = json!({
            "id": approval_id,
            "decision": decision,
            "answered_from": answered_from,
            "note": note,
        });
        if open_folder {
            params["open_folder"] = json!(true);
        }
        // "Always" changes the policy, so it needs the admin token (design 8.3).
        if decision == ApprovalDecision::Always {
            self.request_admin(method::APPROVALS_DECIDE, params, done);
        } else {
            self.request(method::APPROVALS_DECIDE, params, done);
        }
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
        self.request_admin::<Value>("connectors.set_token", params, move |result| {
            if result.is_ok() {
                this.load_connectors();
            }
            done(result.map(|_| ()));
        });
    }
}
