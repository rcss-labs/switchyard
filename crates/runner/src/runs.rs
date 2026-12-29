//! Launches and runs on this host (docs/direct-terminal.md, section 7).
//!
//! Core offers a launch over the link (`offer_launch`); the `yard run --host` that ssh started
//! claims it on `run.sock`, becomes the CLI's parent, and reports `runs.started` and
//! `runs.exited`, which the Runner relays up the link. The Runner never starts a CLI itself. What
//! it owns is the rules around that:
//!
//! - An offer lives 30 s, in memory only, and is claimed once. A launch offered again is refused
//!   unless its generation is newer (it then replaces the old offer), or it is the same offer
//!   repeated (answered again, nothing extended).
//! - A new launch for a session first stops what is left of the old one: the old run is told to
//!   `stop` and waited for, then its leftovers are swept, and only then is the launch handed out.
//! - Offers and runs belong to the Core that made them (`core_id` of the hello). A different Core
//!   never inherits them and never hears about them.
//! - When the link has been down for 60 s every run is stopped. A link that comes back while that
//!   stop runs does not undo it.
//! - A Runner that was restarted knows no run. Those whose `yard run --host` finds it again are
//!   held until Core is back, which then says for each whether it goes on.
//! - Nothing here logs, formats or keeps a launch's environment longer than the offer's life.

use crate::peer::{rpc_error, Peer, WeakPeer};
use crate::programs::ProgramFinder;
use crate::server::Controller;
use crate::LINK_PROTOCOL;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{
    error_code, AdoptRun, ClaimRun, ExitCause, Launch, LaunchKind, RpcError, RunExit, RunExited,
    RunStarted, StopPlan,
};
use tokio::sync::watch;
use tokio::task::AbortHandle;

const RELAY_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_QUEUED_REPORTS: usize = 256;

/// Ends what a session left behind. Blocking; it may wait a few seconds for processes to end.
/// `live` holds the session ids that have a live run: those are never touched.
pub trait Sweeper: Send + Sync + 'static {
    fn sweep_session(&self, session_id: &str, live: &HashSet<String>) -> usize;
    fn sweep_all(&self, live: &HashSet<String>) -> usize;
    /// Is something of the session still there?
    fn remains(&self, _session_id: &str) -> bool {
        false
    }
}

/// The real sweep. It ends only what is provably this Runner's own: the marker AND a
/// `SWITCHYARD_SOCKET` in the Runner's directory. A Mac that is also a remote
/// host, or a second Core of the same user, has agents with the same marker that are not ours.
pub struct MarkerSweeper {
    scope: PathBuf,
}

impl MarkerSweeper {
    /// `runner_dir` holds the Runner's sockets.
    pub fn new(runner_dir: impl Into<PathBuf>) -> Self {
        Self {
            scope: runner_dir.into(),
        }
    }
}

fn run_keys(live: &HashSet<String>) -> HashSet<switchyard_proto::sweep::RunKey> {
    live.iter()
        .map(|session_id| switchyard_proto::sweep::RunKey {
            session_id: session_id.clone(),
        })
        .collect()
}

impl Sweeper for MarkerSweeper {
    fn sweep_session(&self, session_id: &str, live: &HashSet<String>) -> usize {
        // An id that is not a session id is refused by the sweep, and nothing is touched.
        switchyard_proto::sweep::sweep_session(session_id, &run_keys(live), &self.scope)
            .map(|killed| killed.len())
            .unwrap_or(0)
    }
    fn sweep_all(&self, live: &HashSet<String>) -> usize {
        switchyard_proto::sweep::sweep_all(&run_keys(live), &self.scope)
            .map(|killed| killed.len())
            .unwrap_or(0)
    }
    fn remains(&self, session_id: &str) -> bool {
        switchyard_proto::sweep::session_remains(session_id, &self.scope)
    }
}

/// Sweeps nothing. The default of a Runner built without a sweeper (tests).
pub struct NoSweeper;

impl Sweeper for NoSweeper {
    fn sweep_session(&self, _: &str, _: &HashSet<String>) -> usize {
        0
    }
    fn sweep_all(&self, _: &HashSet<String>) -> usize {
        0
    }
}

#[derive(Debug, Clone)]
pub struct RunTimings {
    /// How long a launch can wait to be claimed.
    pub offer_ttl: Duration,
    /// How long the link may be down before every run is stopped.
    pub link_loss_stop: Duration,
    /// A controller that has sent nothing for this long no longer holds the host against another
    /// Core (Core pings every 15 s).
    pub stale_controller: Duration,
    /// After a Runner start or a lost `yard run` connection: how long a run has to be adopted.
    pub adoption_window: Duration,
    /// Added to a stop plan when waiting for an old run to end.
    pub stop_margin: Duration,
}

impl Default for RunTimings {
    fn default() -> Self {
        Self {
            offer_ttl: Duration::from_secs(30),
            link_loss_stop: Duration::from_secs(60),
            stale_controller: Duration::from_secs(45),
            adoption_window: Duration::from_secs(15),
            stop_margin: Duration::from_secs(3),
        }
    }
}

struct ControllerInfo {
    conn: u64,
    core_id: Option<String>,
    last_seen: Instant,
}

/// A launch waiting to be claimed. Holds secrets: no `Debug`, no `Clone`.
struct Offer {
    token: u64,
    launch: Launch,
    claiming: bool,
}

/// A run's CLI, as its `yard run --host` reported it.
#[derive(Clone, Copy)]
struct RunProcess {
    pid: u32,
    pgid: u32,
}

struct Run {
    session_id: String,
    generation: u64,
    /// `None`: found again after a Runner restart, and no Core has been here since.
    owner: Option<String>,
    conn: Option<u64>,
    peer: Option<WeakPeer>,
    process: Option<(RunProcess, u64)>,
    stop_plan: StopPlan,
    stopping: Option<ExitCause>,
    ended: watch::Sender<bool>,
    detached_timer: Option<AbortHandle>,
}

#[derive(Default)]
struct State {
    controller: Option<ControllerInfo>,
    /// The Core whose offers and runs these are.
    owner: Option<String>,
    offers: HashMap<String, Offer>,
    runs: HashMap<String, Run>,
    reports: VecDeque<(&'static str, Value)>,
    /// The newest generation seen for each session: an older or equal one is not accepted again.
    generations: HashMap<String, u64>,
    loss_timer: Option<AbortHandle>,
    /// Without a Core, until when runs may go on.
    may_wait_until: Option<Instant>,
    next_conn: u64,
    /// The pid of the process at the other end of each connection that the system named.
    /// Dropped with its connection, so no entry outlives the process it names.
    conn_pids: HashMap<u64, u32>,
    next_token: u64,
    first_sweep_done: bool,
}

pub struct Hub {
    timings: RunTimings,
    controller: Controller,
    sweeper: Arc<dyn Sweeper>,
    programs: Option<Arc<ProgramFinder>>,
    state: Mutex<State>,
    /// Held while leftovers are swept and while a claim registers its run, so a sweep can never
    /// run against a session whose new run it did not see.
    sweep_gate: tokio::sync::Mutex<()>,
}

fn conflict(message: impl Into<String>) -> RpcError {
    rpc_error(error_code::CONFLICT, message)
}

fn bad_params(message: &str) -> RpcError {
    rpc_error(error_code::INVALID_PARAMS, message)
}

/// The helper of a launch (OpenCode's server) starts the same program as the launch: its first
/// word becomes the path found for the launch's program, the rest passes unchanged.
fn with_helper_program(mut launch: Launch, program: &str) -> Result<Launch, RpcError> {
    if let Some(helper) = launch.helper.as_mut() {
        let first = helper
            .argv
            .first_mut()
            .ok_or_else(|| bad_params("the helper has no program"))?;
        *first = program.to_owned();
    }
    Ok(launch)
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256
}

fn valid_core_id(id: &str) -> bool {
    (16..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Hub {
    pub fn new(
        controller: Controller,
        sweeper: Arc<dyn Sweeper>,
        programs: Option<Arc<ProgramFinder>>,
        timings: RunTimings,
    ) -> Arc<Hub> {
        Arc::new(Hub {
            timings,
            controller,
            sweeper,
            programs,
            state: Mutex::default(),
            sweep_gate: tokio::sync::Mutex::new(()),
        })
    }

    /// After a restart: when Core has not come back within the link-loss time, the runs that were
    /// found again are stopped, and what nobody adopted is swept.
    pub fn start(self: &Arc<Self>) {
        let hub = self.clone();
        let wait = self.timings.link_loss_stop;
        self.state.lock().unwrap().may_wait_until = Some(Instant::now() + wait);
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let mut to_finish = Vec::new();
            let due = {
                let mut st = hub.state.lock().unwrap();
                let due = !std::mem::replace(&mut st.first_sweep_done, true);
                if due && st.controller.is_none() {
                    hub.stop_all_locked(&mut st, ExitCause::Connection, &mut to_finish);
                }
                due
            };
            hub.finish_detached(to_finish);
            if due {
                hub.sweep_all().await;
            }
        });
    }

    pub fn new_conn(&self) -> u64 {
        let mut st = self.state.lock().unwrap();
        st.next_conn += 1;
        st.next_conn
    }

    /// Is this connection the Core of this host? Counts as a sign of life.
    pub fn controller_calls(&self, conn: u64) -> bool {
        let mut st = self.state.lock().unwrap();
        match st.controller.as_mut() {
            Some(c) if c.conn == conn => {
                c.last_seen = Instant::now();
                true
            }
            _ => false,
        }
    }

    pub fn is_controller(&self, conn: u64) -> bool {
        let st = self.state.lock().unwrap();
        st.controller.as_ref().is_some_and(|c| c.conn == conn)
    }

    /// Does this connection hold a run, or has it adopted one?
    pub fn holds_run(&self, conn: u64) -> bool {
        let st = self.state.lock().unwrap();
        st.runs.values().any(|r| r.conn == Some(conn))
    }

    /// Remembers the process at the other end of `conn`, when the system said which one it is.
    pub fn conn_started_by(&self, conn: u64, pid: Option<u32>) {
        if let Some(pid) = pid {
            self.state.lock().unwrap().conn_pids.insert(conn, pid);
        }
    }

    /// The `yard run` of this session, when the connection that holds its run is open and its
    /// pid is known; the newest where a run makes way for the next. `None` otherwise.
    pub fn run_pid(&self, session_id: &str) -> Option<u32> {
        let st = self.state.lock().unwrap();
        let of_session = st.runs.values().filter(|r| r.session_id == session_id);
        of_session
            .filter_map(|r| Some((r.generation, *st.conn_pids.get(&r.conn?)?)))
            .max()
            .map(|(_, pid)| pid)
    }

    // ----- the link -------------------------------------------------------------------------

    /// `runner.hello`. `peer` is the connection that said it.
    pub fn hello(
        self: &Arc<Self>,
        conn: u64,
        peer: Option<Peer>,
        params: &Value,
    ) -> Result<u32, RpcError> {
        let asked = params.get("protocol").and_then(Value::as_u64).unwrap_or(1);
        if asked < u64::from(LINK_PROTOCOL) {
            return Err(rpc_error(
                error_code::INVALID_PARAMS,
                "this host has a newer version of Switchyard; update Switchyard on your computer",
            ));
        }
        let core_id = params
            .get("core_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if !core_id.as_deref().is_some_and(valid_core_id) {
            return Err(bad_params(
                "core_id is required (16 to 128 letters, digits, - or _)",
            ));
        }
        let peer = peer.ok_or_else(|| rpc_error(error_code::INTERNAL, "connection is closing"))?;
        let owner = core_id.clone();

        let mut to_finish = Vec::new();
        {
            let mut st = self.state.lock().unwrap();
            let current_alive = self
                .controller
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|p| !p.is_closed());
            if let (true, Some(cur)) = (current_alive, st.controller.as_ref()) {
                let same_core = cur.core_id.is_some() && cur.core_id == core_id;
                let stale = cur.last_seen.elapsed() > self.timings.stale_controller;
                if !(same_core || stale) {
                    return Err(conflict("another Core is connected to this host"));
                }
            }
            // Whose they are is not known after a restart: this Core is asked about them.
            for run in st.runs.values_mut().filter(|r| r.owner.is_none()) {
                run.owner = owner.clone();
            }
            if st.owner.is_none() || st.owner != owner {
                // A different Core, so nothing here is its own.
                st.offers.clear();
                st.reports.clear();
                self.stop_others_locked(&mut st, &owner, &mut to_finish);
            }
            st.owner = owner;
            if let Some(timer) = st.loss_timer.take() {
                timer.abort();
            }
            st.controller = Some(ControllerInfo {
                conn,
                core_id,
                last_seen: Instant::now(),
            });
            *self.controller.lock().unwrap() = Some(peer);
        }
        self.finish_detached(to_finish);
        let hub = self.clone();
        tokio::spawn(async move {
            hub.after_link_up().await;
        });
        Ok(LINK_PROTOCOL)
    }

    async fn after_link_up(self: &Arc<Self>) {
        self.flush_reports().await;
        self.announce_live_runs().await;
        let first = {
            let mut st = self.state.lock().unwrap();
            !std::mem::replace(&mut st.first_sweep_done, true)
        };
        if first {
            tokio::time::sleep(self.timings.adoption_window).await;
        }
        self.sweep_all().await;
    }

    /// A connection ended. Never call with the state locked.
    pub fn connection_closed(self: &Arc<Self>, conn: u64) {
        let mut to_finish = Vec::new();
        {
            let mut st = self.state.lock().unwrap();
            st.conn_pids.remove(&conn);
            if st.controller.as_ref().is_some_and(|c| c.conn == conn) {
                st.controller = None;
                {
                    let mut shared = self.controller.lock().unwrap();
                    if shared.as_ref().is_some_and(Peer::is_closed) {
                        *shared = None;
                    }
                }
                // A launch nobody can be told about is not kept: it holds secrets.
                st.offers.clear();
                self.arm_loss_timer(&mut st);
            }
            let window = self.timings.adoption_window;
            let ids: Vec<String> = st
                .runs
                .iter()
                .filter(|(_, r)| r.conn == Some(conn))
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                let Some(run) = st.runs.get_mut(&id) else {
                    continue;
                };
                run.conn = None;
                run.peer = None;
                if run.stopping.is_some() {
                    to_finish.push((id, ExitCause::TerminalClosed));
                } else {
                    let hub = self.clone();
                    let run_id = id.clone();
                    run.detached_timer = Some(
                        tokio::spawn(async move {
                            tokio::time::sleep(window).await;
                            let still = hub
                                .state
                                .lock()
                                .unwrap()
                                .runs
                                .get_mut(&run_id)
                                .filter(|r| r.conn.is_none())
                                // This task is that timer; `finish_run` must not end it.
                                .map(|r| r.detached_timer = None)
                                .is_some();
                            if still {
                                hub.finish_run(&run_id, exit_with(ExitCause::TerminalClosed))
                                    .await;
                            }
                        })
                        .abort_handle(),
                    );
                }
            }
        }
        self.finish_detached(to_finish);
    }

    fn arm_loss_timer(self: &Arc<Self>, st: &mut State) {
        if let Some(t) = st.loss_timer.take() {
            t.abort();
        }
        let hub = self.clone();
        let wait = self.timings.link_loss_stop;
        st.may_wait_until = Some(Instant::now() + wait);
        st.loss_timer = Some(
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                let mut to_finish = Vec::new();
                {
                    let mut st = hub.state.lock().unwrap();
                    if st.controller.is_some() {
                        return; // came back in time
                    }
                    hub.stop_all_locked(&mut st, ExitCause::Connection, &mut to_finish);
                }
                hub.finish_detached(to_finish);
            })
            .abort_handle(),
        );
    }

    /// Tells every run to stop. From here a run is ending; nothing takes that back. Runs that
    /// have no connection to tell are added to `detached` to be finished by the caller.
    fn stop_all_locked(
        &self,
        st: &mut State,
        cause: ExitCause,
        detached: &mut Vec<(String, ExitCause)>,
    ) {
        self.stop_where(st, |_| true, cause, detached);
    }

    /// Stops the runs of every Core but this one.
    fn stop_others_locked(
        &self,
        st: &mut State,
        owner: &Option<String>,
        detached: &mut Vec<(String, ExitCause)>,
    ) {
        self.stop_where(st, |r| &r.owner != owner, ExitCause::Connection, detached);
    }

    fn stop_where(
        &self,
        st: &mut State,
        which: impl Fn(&Run) -> bool,
        cause: ExitCause,
        detached: &mut Vec<(String, ExitCause)>,
    ) {
        for (id, run) in st.runs.iter_mut() {
            if run.stopping.is_some() || !which(run) {
                continue;
            }
            run.stopping = Some(cause);
            match run.peer.as_ref().and_then(WeakPeer::upgrade) {
                Some(peer) => {
                    peer.notify(switchyard_proto::method::RUN_STOP, json!({}));
                }
                None => detached.push((id.clone(), cause)),
            }
        }
    }

    fn finish_detached(self: &Arc<Self>, list: Vec<(String, ExitCause)>) {
        for (run_id, cause) in list {
            let hub = self.clone();
            tokio::spawn(async move {
                hub.finish_run(&run_id, exit_with(cause)).await;
            });
        }
    }

    // ----- offers ---------------------------------------------------------------------------

    /// `offer_launch {session_id, launch, generation}` from the Core of this host.
    pub async fn offer(self: &Arc<Self>, conn: u64, params: Value) -> Result<Value, RpcError> {
        // Errors here never repeat what was sent: the launch holds secrets.
        let session_id = params
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|s| valid_session_id(s))
            .ok_or_else(|| bad_params("session_id is required"))?
            .to_owned();
        let generation = params
            .get("generation")
            .and_then(Value::as_u64)
            .ok_or_else(|| bad_params("generation is required"))?;
        let mut launch: Launch = serde_json::from_value(
            params
                .get("launch")
                .cloned()
                .ok_or_else(|| bad_params("launch is required"))?,
        )
        .map_err(|_| bad_params("launch is malformed"))?;
        drop(params);
        if launch.generation != generation {
            return Err(bad_params("generation does not match the launch"));
        }
        if launch.kind != LaunchKind::Local {
            return Err(bad_params("only a local launch can be offered to a host"));
        }
        if launch.run_id.is_empty() || launch.run_id.len() > 256 {
            return Err(bad_params("run_id is required"));
        }
        if launch.argv.is_empty() {
            return Err(bad_params("argv is empty"));
        }
        if !self.is_controller(conn) {
            return Err(rpc_error(error_code::CONFLICT, "not the Core of this host"));
        }
        let hub = self.clone();
        launch = tokio::task::spawn_blocking(move || hub.resolve_program(launch))
            .await
            .map_err(|_| rpc_error(error_code::INTERNAL, "operation failed"))??;

        let token;
        {
            let mut st = self.state.lock().unwrap();
            if st.controller.as_ref().is_none_or(|c| c.conn != conn) {
                return Err(rpc_error(error_code::CONFLICT, "not the Core of this host"));
            }
            let seen = st.generations.get(&session_id).copied();
            match seen {
                Some(last) if generation < last => {
                    return Err(conflict(
                        "a newer launch of this session was already offered",
                    ));
                }
                Some(last) if generation == last => {
                    // The same offer again (its answer may have been lost): nothing changes and
                    // the 30 s are not extended. Any other launch with this generation is refused.
                    let same = st
                        .offers
                        .get(&session_id)
                        .is_some_and(|o| o.launch.run_id == launch.run_id);
                    return if same {
                        Ok(json!({}))
                    } else {
                        Err(conflict("this generation of the session was already used"))
                    };
                }
                _ => {}
            }
            if st.generations.len() >= 4096 {
                let keep: HashSet<String> = st
                    .offers
                    .keys()
                    .chain(st.runs.values().map(|r| &r.session_id))
                    .cloned()
                    .collect();
                st.generations.retain(|k, _| keep.contains(k));
            }
            st.generations.insert(session_id.clone(), generation);
            st.next_token += 1;
            token = st.next_token;
            // A newer offer replaces an unclaimed older one.
            st.offers.insert(
                session_id.clone(),
                Offer {
                    token,
                    launch,
                    claiming: false,
                },
            );
        }
        let hub = self.clone();
        let ttl = self.timings.offer_ttl;
        tokio::spawn(async move {
            tokio::time::sleep(ttl).await;
            let mut st = hub.state.lock().unwrap();
            if st
                .offers
                .get(&session_id)
                .is_some_and(|o| o.token == token && !o.claiming)
            {
                st.offers.remove(&session_id);
            }
        });
        Ok(json!({"expires_in_ms": ttl.as_millis() as u64}))
    }

    /// Agents get the owner's environment on this host, and a program given by name is looked up
    /// in its `PATH`.
    fn resolve_program(&self, mut launch: Launch) -> Result<Launch, RpcError> {
        let name = launch.argv[0].clone();
        let Some(programs) = &self.programs else {
            if name.starts_with('/') {
                return with_helper_program(launch, &name);
            }
            return Err(bad_params("the program must be an absolute path"));
        };
        let program = if name.contains('/') {
            PathBuf::from(&name)
        } else {
            programs.find(&name).ok_or_else(|| {
                conflict(format!(
                    "{name} was not found on this host. Install it, then retry."
                ))
            })?
        };
        if !program.is_absolute() {
            return Err(bad_params("the program must be an absolute path"));
        }
        launch.env = programs.environment_for(&program, launch.env);
        let path = program.to_string_lossy().into_owned();
        launch.argv[0] = path.clone();
        with_helper_program(launch, &path)
    }

    // ----- claim ----------------------------------------------------------------------------

    /// `runs.claim` on `run.sock`.
    pub async fn claim(
        self: &Arc<Self>,
        conn: u64,
        peer: WeakPeer,
        params: Value,
    ) -> Result<Launch, RpcError> {
        let claim: ClaimRun =
            serde_json::from_value(params).map_err(|_| bad_params("bad claim"))?;
        let session_id = claim.session_id;

        // Take the offer for this claimer and tell the old run of the session to stop.
        let (token, waits, detached) = {
            let mut st = self.state.lock().unwrap();
            if st.controller.is_none() {
                return Err(conflict("Core is not connected to this host"));
            }
            if st.runs.values().any(|r| r.conn == Some(conn)) {
                return Err(conflict("this connection already has a run"));
            }
            let offer = st
                .offers
                .get_mut(&session_id)
                .filter(|o| !o.claiming)
                .ok_or_else(|| {
                    conflict(
                        "nothing is offered for this session (never offered, expired or already claimed)",
                    )
                })?;
            offer.claiming = true;
            let token = offer.token;
            let mut waits = Vec::new();
            let mut detached = Vec::new();
            for (id, run) in st
                .runs
                .iter_mut()
                .filter(|(_, r)| r.session_id == session_id)
            {
                if run.stopping.is_none() {
                    run.stopping = Some(ExitCause::Restart);
                }
                match run.peer.as_ref().and_then(WeakPeer::upgrade) {
                    Some(p) => {
                        p.notify(switchyard_proto::method::RUN_STOP, json!({}));
                        let plan = Duration::from_millis(
                            run.stop_plan.term_wait_ms + run.stop_plan.kill_wait_ms,
                        );
                        waits.push((run.ended.subscribe(), plan + self.timings.stop_margin));
                    }
                    None => detached.push(id.clone()),
                }
            }
            (token, waits, detached)
        };
        for run_id in detached {
            self.finish_run(&run_id, exit_with(ExitCause::Restart))
                .await;
        }
        let mut still_ending = false;
        for (mut ended, limit) in waits {
            let done = tokio::time::timeout(limit, async {
                loop {
                    if *ended.borrow() {
                        return;
                    }
                    if ended.changed().await.is_err() {
                        return;
                    }
                }
            })
            .await
            .is_ok();
            still_ending |= !done;
        }
        if still_ending {
            self.release_claim(&session_id, token);
            return Err(conflict(
                "the previous run of this session is still ending; try again",
            ));
        }

        // Register the run while no sweep is looking at sessions.
        let _gate = self.sweep_gate.lock().await;
        if self.something_remains(&session_id).await {
            self.release_claim(&session_id, token);
            return Err(conflict(
                "a process of the agent's earlier run does not end; try again in a few seconds",
            ));
        }
        let mut st = self.state.lock().unwrap();
        if st.controller.is_none() {
            return Err(conflict("Core is not connected to this host"));
        }
        if st.runs.values().any(|r| r.session_id == session_id) {
            // Another run was adopted meanwhile.
            drop(st);
            self.release_claim(&session_id, token);
            return Err(conflict("this session already has a run"));
        }
        let owner = st.owner.clone();
        let Some(offer) = st.offers.remove(&session_id).filter(|o| o.token == token) else {
            return Err(conflict("the offer was withdrawn or replaced; claim again"));
        };
        let launch = offer.launch;
        let (ended, _) = watch::channel(false);
        st.runs.insert(
            launch.run_id.clone(),
            Run {
                session_id,
                generation: launch.generation,
                owner,
                conn: Some(conn),
                peer: Some(peer),
                process: None,
                stop_plan: launch.stop,
                stopping: None,
                ended,
                detached_timer: None,
            },
        );
        Ok(launch)
    }

    /// Whether anything of the session's earlier runs is there, after one more sweep if so. The
    /// caller holds the sweep gate.
    async fn something_remains(&self, session_id: &str) -> bool {
        let live = self.live_sessions(Some(session_id));
        let (sweeper, session) = (self.sweeper.clone(), session_id.to_owned());
        tokio::task::spawn_blocking(move || {
            sweeper.remains(&session) && {
                sweeper.sweep_session(&session, &live);
                sweeper.remains(&session)
            }
        })
        .await
        .unwrap_or(true)
    }

    /// Whether the session has no run and nothing of one is left, waited for up to `limit`.
    pub async fn gone_within(&self, session_id: &str, limit: Duration) -> bool {
        let gone = async {
            loop {
                {
                    let _gate = self.sweep_gate.lock().await;
                    let running = self
                        .state
                        .lock()
                        .unwrap()
                        .runs
                        .values()
                        .any(|r| r.session_id == session_id);
                    // The lock of the state is not held over the sweep.
                    if !running && !self.something_remains(session_id).await {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::time::timeout(limit, gone).await.is_ok()
    }

    fn release_claim(&self, session_id: &str, token: u64) {
        let mut st = self.state.lock().unwrap();
        if let Some(o) = st.offers.get_mut(session_id).filter(|o| o.token == token) {
            o.claiming = false;
        }
    }

    // ----- reports from `yard run --host` ---------------------------------------------------

    pub async fn started(self: &Arc<Self>, conn: u64, params: Value) -> Result<Value, RpcError> {
        let started: RunStarted =
            serde_json::from_value(params).map_err(|_| bad_params("bad report"))?;
        {
            let mut st = self.state.lock().unwrap();
            let run = st
                .runs
                .get_mut(&started.run_id)
                .filter(|r| r.conn == Some(conn))
                .ok_or_else(|| rpc_error(error_code::NOT_FOUND, "unknown run"))?;
            run.process = Some((
                RunProcess {
                    pid: started.pid,
                    pgid: started.pgid,
                },
                started.process_start_time,
            ));
        }
        match self
            .relay(switchyard_proto::method::RUNS_STARTED, json!(started))
            .await
        {
            // Without the link the run goes on; Core is told when the link is back.
            Err(e) if e.code == error_code::INTERNAL => Ok(json!({})),
            other => other,
        }
    }

    pub async fn exited(self: &Arc<Self>, conn: u64, params: Value) -> Result<Value, RpcError> {
        let report: RunExited =
            serde_json::from_value(params).map_err(|_| bad_params("bad report"))?;
        let cause = {
            let st = self.state.lock().unwrap();
            let run = st
                .runs
                .get(&report.run_id)
                .filter(|r| r.conn == Some(conn) && r.session_id == report.session_id)
                .ok_or_else(|| rpc_error(error_code::NOT_FOUND, "unknown run"))?;
            // A run the Runner told to stop ended because of that, whatever it says.
            run.stopping.unwrap_or(report.exit.cause)
        };
        let hub = self.clone();
        let exit = RunExit {
            cause,
            ..report.exit
        };
        let run_id = report.run_id;
        tokio::spawn(async move { hub.finish_run(&run_id, exit).await });
        Ok(json!({}))
    }

    pub async fn adopt(
        self: &Arc<Self>,
        conn: u64,
        peer: WeakPeer,
        params: Value,
    ) -> Result<Value, RpcError> {
        let adopt: AdoptRun =
            serde_json::from_value(params).map_err(|_| bad_params("bad adopt"))?;
        let mut st = loop {
            let (known, asked) = {
                let st = self.state.lock().unwrap();
                let known = Self::adoptable(&st, &adopt, conn)?;
                (known, st.controller.as_ref().map(|c| c.conn))
            };
            let answer = self
                .relay(switchyard_proto::method::RUNS_ADOPT, json!(adopt))
                .await;
            let answered = match answer {
                Ok(_) => true,
                Err(e) if e.code == error_code::INTERNAL => false,
                Err(e) => return Err(e),
            };
            let st = self.state.lock().unwrap();
            Self::adoptable(&st, &adopt, conn)?;
            if !answered {
                match &st.controller {
                    // Core came back meanwhile and has not heard of this run.
                    Some(c) if Some(c.conn) != asked => continue,
                    Some(_) => {}
                    // It is announced when Core is back, and stopped when Core stays away.
                    None if known || st.may_wait_until.is_some_and(|t| Instant::now() < t) => {}
                    None => return Err(conflict("Core is not connected to this host")),
                }
            }
            break st;
        };
        let owner = st.owner.clone();
        let process = Some((
            RunProcess {
                pid: adopt.pid,
                pgid: adopt.pgid,
            },
            adopt.process_start_time,
        ));
        let run = st.runs.entry(adopt.run_id.clone()).or_insert_with(|| Run {
            session_id: adopt.session_id.clone(),
            generation: adopt.generation,
            owner,
            conn: None,
            peer: None,
            process: None,
            stop_plan: StopPlan::default(),
            stopping: None,
            ended: watch::channel(false).0,
            detached_timer: None,
        });
        if let Some(t) = run.detached_timer.take() {
            t.abort();
        }
        run.conn = Some(conn);
        run.peer = Some(peer);
        run.process = process;
        Ok(json!({}))
    }

    /// May `conn` adopt this run? True when the run is known here.
    fn adoptable(st: &State, adopt: &AdoptRun, conn: u64) -> Result<bool, RpcError> {
        if st
            .runs
            .values()
            .any(|r| r.session_id == adopt.session_id && r.conn.is_some() && r.conn != Some(conn))
        {
            return Err(conflict("this session has a run on another connection"));
        }
        match st.runs.get(&adopt.run_id) {
            Some(r) if r.session_id == adopt.session_id && r.generation == adopt.generation => {
                Ok(true)
            }
            Some(_) => Err(conflict("run does not match")),
            None => Ok(false),
        }
    }

    /// Removes the run, ends what it left behind and only then reports it. A claim for the same
    /// session waits for this, so the new CLI never meets the old sweep.
    async fn finish_run(self: &Arc<Self>, run_id: &str, exit: RunExit) {
        let (session_id, owner, ended) = {
            let mut st = self.state.lock().unwrap();
            let Some(run) = st.runs.remove(run_id) else {
                return;
            };
            if let Some(t) = run.detached_timer {
                t.abort();
            }
            (run.session_id, run.owner, run.ended)
        };
        {
            let _gate = self.sweep_gate.lock().await;
            let live = self.live_sessions(Some(&session_id));
            let sweeper = self.sweeper.clone();
            let session = session_id.clone();
            let _ =
                tokio::task::spawn_blocking(move || sweeper.sweep_session(&session, &live)).await;
        }
        let _ = ended.send(true);
        let current_owner = self.state.lock().unwrap().owner.clone();
        if owner == current_owner {
            let params = json!(RunExited {
                session_id,
                run_id: run_id.to_owned(),
                exit,
            });
            self.report(switchyard_proto::method::RUNS_EXITED, params)
                .await;
        }
    }

    /// Sessions whose processes a sweep must leave alone: those with a run, and those with a
    /// launch waiting (its CLI may start any moment). `except_offer` is the session being swept
    /// because its run ended: its own waiting launch must not shield the old run's leftovers.
    fn live_sessions(&self, except_offer: Option<&str>) -> HashSet<String> {
        let st = self.state.lock().unwrap();
        st.runs
            .values()
            .map(|r| r.session_id.clone())
            .chain(
                st.offers
                    .keys()
                    .filter(|k| Some(k.as_str()) != except_offer)
                    .cloned(),
            )
            .collect()
    }

    async fn sweep_all(self: &Arc<Self>) {
        let _gate = self.sweep_gate.lock().await;
        let live = self.live_sessions(None);
        let sweeper = self.sweeper.clone();
        let _ = tokio::task::spawn_blocking(move || sweeper.sweep_all(&live)).await;
    }

    // ----- up the link ----------------------------------------------------------------------

    async fn relay(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let peer = self.controller.lock().unwrap().clone();
        match peer {
            Some(p) if !p.is_closed() => p.call(method, params, RELAY_TIMEOUT).await,
            _ => Err(rpc_error(
                error_code::INTERNAL,
                "Core is unreachable from this host",
            )),
        }
    }

    /// Sends a report now, or keeps it for when the link is back.
    async fn report(&self, method: &'static str, params: Value) {
        if let Err(e) = self.relay(method, params.clone()).await {
            if e.code == error_code::INTERNAL {
                let mut st = self.state.lock().unwrap();
                if st.reports.len() >= MAX_QUEUED_REPORTS {
                    st.reports.pop_front();
                }
                st.reports.push_back((method, params));
            }
        }
    }

    async fn flush_reports(&self) {
        loop {
            let next = self.state.lock().unwrap().reports.pop_front();
            let Some((method, params)) = next else { return };
            if let Err(e) = self.relay(method, params.clone()).await {
                if e.code == error_code::INTERNAL {
                    self.state
                        .lock()
                        .unwrap()
                        .reports
                        .push_front((method, params));
                    return;
                }
                // Core answered and does not want it (it does not know the session): dropped.
            }
        }
    }

    /// After the link came back: tell Core which runs are alive. Core refuses the ones it does
    /// not know, and those are stopped.
    async fn announce_live_runs(self: &Arc<Self>) {
        let runs: Vec<(String, AdoptRun)> = {
            let st = self.state.lock().unwrap();
            st.runs
                .iter()
                .filter(|(_, r)| r.stopping.is_none())
                .filter_map(|(id, r)| {
                    let (p, start) = r.process?;
                    Some((
                        id.clone(),
                        AdoptRun {
                            session_id: r.session_id.clone(),
                            run_id: id.clone(),
                            generation: r.generation,
                            pid: p.pid,
                            pgid: p.pgid,
                            process_start_time: start,
                        },
                    ))
                })
                .collect()
        };
        for (run_id, adopt) in runs {
            match self
                .relay(switchyard_proto::method::RUNS_ADOPT, json!(adopt))
                .await
            {
                Err(e) if e.code != error_code::INTERNAL => {
                    let mut detached = Vec::new();
                    {
                        let mut st = self.state.lock().unwrap();
                        if let Some(run) = st.runs.get_mut(&run_id) {
                            if run.stopping.is_none() {
                                run.stopping = Some(ExitCause::Stopped);
                                match run.peer.as_ref().and_then(WeakPeer::upgrade) {
                                    Some(p) => {
                                        p.notify(switchyard_proto::method::RUN_STOP, json!({}));
                                    }
                                    None => detached.push((run_id.clone(), ExitCause::Stopped)),
                                }
                            }
                        }
                    }
                    self.finish_detached(detached);
                }
                _ => {}
            }
        }
    }

    #[cfg(test)]
    pub fn live_run_count(&self) -> usize {
        self.state.lock().unwrap().runs.len()
    }
}

fn exit_with(cause: ExitCause) -> RunExit {
    RunExit {
        exit_code: None,
        signal: None,
        cause,
        next_message: None,
    }
}

/// Only on Linux, where the environment of any process of ours can be read. It sweeps with a
/// scope, so the only processes it can end are the ones started here.
#[cfg(all(test, target_os = "linux"))]
mod sweep_tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    struct Started(Child);
    impl Drop for Started {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn start(session: &str, socket: Option<&std::path::Path>) -> Started {
        let mut c = Command::new("/bin/sleep");
        c.arg("300")
            .env_remove("SWITCHYARD_SOCKET")
            .env("SWITCHYARD_SESSION_ID", session)
            .stdout(Stdio::null());
        if let Some(socket) = socket {
            c.env("SWITCHYARD_SOCKET", socket);
        }
        Started(c.spawn().unwrap())
    }

    fn gone(p: &mut Started) -> bool {
        for _ in 0..100 {
            if p.0.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn the_runners_own_leftover_ends_and_a_marked_process_of_another_socket_survives() {
        let tmp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        for d in ["runner", "runner-other"] {
            std::fs::create_dir(base.join(d)).unwrap();
        }
        let session = "0a1b2c3d-1111-4222-8333-444455556666";
        let mut ours = start(session, Some(&base.join("runner/agent.sock")));
        let mut other_socket = start(session, Some(&base.join("runner-other/agent.sock")));
        let mut none = start(session, None);
        std::thread::sleep(Duration::from_millis(200));
        let sweeper = MarkerSweeper::new(base.join("runner"));
        assert!(sweeper.sweep_session(session, &HashSet::new()) >= 1);
        assert!(gone(&mut ours));
        assert!(other_socket.0.try_wait().unwrap().is_none());
        assert!(none.0.try_wait().unwrap().is_none());
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use switchyard_proto::{LaunchHelper, HELPER_OPENCODE_SERVER};

    struct NoSweep;
    impl Sweeper for NoSweep {
        fn sweep_session(&self, _: &str, _: &HashSet<String>) -> usize {
            0
        }
        fn sweep_all(&self, _: &HashSet<String>) -> usize {
            0
        }
    }

    fn hub_with_programs_in(dir: &std::path::Path) -> Arc<Hub> {
        let base = format!("{}:/usr/bin:/bin", dir.display());
        let finder = ProgramFinder::new(dir, None, base.into());
        let timings = RunTimings {
            offer_ttl: Duration::from_secs(30),
            link_loss_stop: Duration::from_secs(1),
            stale_controller: Duration::from_secs(1),
            adoption_window: Duration::from_secs(1),
            stop_margin: Duration::from_secs(1),
        };
        Hub::new(
            Controller::default(),
            Arc::new(NoSweep),
            Some(Arc::new(finder)),
            timings,
        )
    }

    fn launch_with(helper: Option<LaunchHelper>) -> Launch {
        Launch {
            run_id: "r1".into(),
            generation: 1,
            kind: LaunchKind::Local,
            argv: vec!["opencode".into(), "run".into()],
            env: BTreeMap::new(),
            cwd: String::new(),
            stop: StopPlan::default(),
            helper,
        }
    }

    fn opencode_helper() -> LaunchHelper {
        LaunchHelper {
            kind: HELPER_OPENCODE_SERVER.into(),
            argv: vec!["opencode".into(), "serve".into(), "--print-logs".into()],
            first_message: Some("hello".into()),
            next_message: Some("continue".into()),
        }
    }

    #[test]
    fn the_helper_starts_the_program_that_was_found() {
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("opencode");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hub = hub_with_programs_in(d.path());

        let got = hub
            .resolve_program(launch_with(Some(opencode_helper())))
            .unwrap();

        let found = program.to_string_lossy().into_owned();
        assert_eq!(got.argv[0], found);
        assert_eq!(got.helper.unwrap().argv[0], found);
    }

    #[test]
    fn a_helper_passes_through_an_offer() {
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("opencode");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hub = hub_with_programs_in(d.path());

        let got = hub
            .resolve_program(launch_with(Some(opencode_helper())))
            .unwrap();

        let helper = got.helper.unwrap();
        assert_eq!(helper.kind, HELPER_OPENCODE_SERVER);
        assert_eq!(helper.argv[1..], ["serve", "--print-logs"]);
        assert_eq!(helper.first_message.as_deref(), Some("hello"));
        assert_eq!(helper.next_message.as_deref(), Some("continue"));
    }
}
