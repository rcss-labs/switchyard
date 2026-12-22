//! Runs: the CLI processes of agents that are started in a terminal by `yard run`
//! (docs/direct-terminal.md, docs/api.md "Direct terminal").
//!
//! Core never starts an agent itself. It *offers* a launch, built only from what it stored; a
//! `yard run` *claims* it, once, and from then on that connection is the run's connection. What
//! has to survive a Core restart (which run holds a session, whether a turn is open, a prompt
//! that has not reached the CLI yet) is kept in one small file per session, without the
//! environment of the launch.

use super::procs::{self, ProcId};
use super::sessions::{LaunchOptions, ResumeFailure};
use super::*;
use crate::dispatch::Conn;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use switchyard_proto::{
    method, AdoptRun, ApprovalDecision, ClaimRun, ExitCause, Interruption, InterruptionCause,
    Launch, LaunchKind, NoticeKind, RegisterTerminal, RunExit, RunExited, RunStarted, StopAll,
    StopAllResult, StopPlan, StopReason, TerminalStatus, WaitingReason, LOCAL_HOST,
};
use switchyard_runner::caller::{speaks_for, RunProcesses};

/// How long Core waits for a run to end after asking `yard run` to stop it. Its own sequence
/// takes at most 8 s.
const STOP_LIMIT: Duration = Duration::from_secs(10);
/// A CLI that ends this soon after a resume could not be resumed.
const QUICK_EXIT: Duration = Duration::from_secs(10);
/// How long a launch is kept for the terminal it was made for (a restart, a take-over).
const RESERVED_FOR: Duration = Duration::from_secs(10);
/// A client that was asked to open a terminal and did not is passed over after this.
const CLAIM_WAIT: Duration = Duration::from_secs(15);
/// Agents that come back start two at a time; one counts as started after this at the latest.
const STARTS_AT_ONCE: usize = 2;
const START_SLOT: Duration = Duration::from_secs(10);
/// An agent nobody used for this long comes back only when the owner starts it: a terminal claims
/// it, or `sessions.continue`. That it is on screen is not enough.
const ASLEEP_AFTER_DAYS: i64 = 3;
/// Between two tries to bring back an agent that could not be brought back yet.
const TRY_AGAIN: Duration = Duration::from_secs(5);
/// While `yard run` and its CLI both live, a lost connection is waited for this long.
const LOST_BUT_ALIVE: Duration = Duration::from_secs(60);
/// How often the loop looks when nothing changes (only to notice that time has passed).
const TICK: Duration = Duration::from_secs(1);

/// Why Core stops a run. It decides what is recorded when the run reports its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopCause {
    /// The session is over (finish, discard) or its folder moves: nothing is recorded.
    Ended,
    /// Another terminal takes the run over.
    TakeOver,
    /// `runs.stop_all`.
    All(StopReason),
}

/// What Core knows about a session's CLI process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunLiveness {
    /// Nothing runs and nothing is offered.
    None,
    /// A launch waits for a terminal to claim it.
    Offered,
    /// Claimed, but the CLI's process has not been reported yet.
    Starting,
    /// The CLI runs since `since`; `heard` once any hook of this run has called.
    Live { since: Instant, heard: bool },
    /// The connection to its `yard run` is gone; it may still be adopted.
    Lost,
}

/// What a new launch is built with.
struct Offer {
    launch: Launch,
    options: LaunchOptions,
    made: Instant,
    /// The terminal this launch is for, before anyone else may have it.
    reserved: Option<Reservation>,
    /// The client that was last asked to open a terminal.
    announced: Option<(u64, Instant)>,
}

#[derive(Clone, Copy)]
struct Reservation {
    conn: u64,
    until: Instant,
    /// What `Session.terminal` says meanwhile: the terminal is there, only its CLI changes.
    terminal: TerminalStatus,
}

struct Run {
    record: RunRecord,
    /// `None` while its `yard run` has no connection to Core.
    conn: Option<Conn>,
    lost: Option<Instant>,
    claimed: Instant,
    started: Option<Instant>,
    heard: bool,
    /// Core told it to restart; the next launch is offered.
    restarting: bool,
    stop: Option<StopCause>,
    /// Its left-behind CLI is being ended.
    ending: bool,
}

/// The part of a run that a restarted Core needs to know it again.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RunRecord {
    run_id: String,
    generation: u64,
    #[serde(default)]
    client_id: Option<String>,
    /// Claimed by a registered client's terminal.
    hosted: bool,
    /// The CLI (for a remote host: the local ssh).
    process: Option<ProcId>,
    /// Core saw for itself that the process runs below the `yard run` that reported it. Only
    /// then may Core end it.
    #[serde(default)]
    proven: bool,
    yard: Option<ProcId>,
    /// The launch resumed a conversation.
    resumed: bool,
}

/// One file per session, `<data>/runs/<session>.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Record {
    /// The data folder this was written in. A copy of it says nothing about who the processes
    /// belong to: the Core of the original may be running them.
    #[serde(default)]
    folder: String,
    generation: u64,
    #[serde(default)]
    run: Option<RunRecord>,
    /// The last turn event was not the end of a turn.
    #[serde(default)]
    turn_open: Option<bool>,
    /// The next message of a resumed conversation, until the agent has taken it.
    #[serde(default)]
    prompt: Option<String>,
}

#[derive(Default)]
struct Slot {
    generation: u64,
    offer: Option<Offer>,
    run: Option<Run>,
    /// Runs that are over, newest last: a late report about them changes nothing.
    ended: Vec<String>,
    turn_open: Option<bool>,
    prompt: Option<String>,
    /// The connection the next offer is made for.
    claimer: Option<Reservation>,
    /// `yard run` waits in its terminal for a lost host: no other terminal is wanted.
    waiting_conn: Option<u64>,
    /// Held while the session's leftovers are ended, so that no new CLI starts among them.
    sweeping: Arc<tokio::sync::Mutex<()>>,
    /// The client whose terminal was closed under the agent; it is not asked to open it again.
    closed_by: Option<u64>,
    next_try: Option<Instant>,
    /// Its agent may still run in the terminal an earlier version gave it: it is started again
    /// only when the owner says so.
    held: Option<String>,
}

impl Slot {
    fn record(&self) -> Record {
        Record {
            folder: String::new(),
            generation: self.generation,
            run: self.run.as_ref().map(|r| r.record.clone()),
            turn_open: self.turn_open,
            prompt: self.prompt.clone(),
        }
    }

    fn terminal(&self) -> TerminalStatus {
        if let Some(run) = &self.run {
            return if run.record.hosted {
                TerminalStatus::Live
            } else {
                TerminalStatus::Elsewhere
            };
        }
        match &self.offer {
            Some(offer) => match offer.reserved {
                Some(r) if r.until > Instant::now() => r.terminal,
                _ => TerminalStatus::Wanted,
            },
            None => TerminalStatus::None,
        }
    }
}

struct Client {
    conn: Conn,
    client_id: String,
    on_screen: Option<String>,
    /// It is quitting, or waits for an update: it gets no more terminals to open until it
    /// registers again, or until the update did not happen.
    quitting: Option<StopReason>,
}

#[derive(Default)]
struct Inner {
    slots: HashMap<String, Slot>,
    clients: Vec<Client>,
    /// An update is being installed: no agent starts until it failed or Core was replaced.
    updating: bool,
}

impl Inner {
    fn slot(&mut self, id: &str) -> &mut Slot {
        self.slots.entry(id.to_string()).or_default()
    }

    fn usable(&self, c: &Client, id: &str) -> bool {
        c.quitting.is_none()
            && !c.conn.is_gone()
            && self.slots.get(id).and_then(|s| s.closed_by) != Some(c.conn.id)
    }
}

pub(crate) struct RunTable {
    inner: Mutex<Inner>,
    /// Counts changes, for whoever waits for one.
    changed: watch::Sender<u64>,
}

impl RunTable {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            changed: watch::channel(0).0,
        }
    }

    fn kick(&self) {
        self.changed.send_modify(|n| *n += 1);
    }
}

/// Did a turn begin (or go on), or end? `None` for events that say nothing about it.
fn turn_after(event: &str) -> Option<bool> {
    match event {
        "UserPromptSubmit" | "PreToolUse" | "PostToolUse" | "PostToolUseFailure"
        | "PermissionRequest" => Some(true),
        "Stop" | "Interrupt" | "StopFailure" => Some(false),
        _ => None,
    }
}

pub(super) fn is_live(state: SessionState) -> bool {
    matches!(
        state,
        SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
    )
}

/// The environment every agent starts with, whatever Core's own holds: no `AWS_*`, no personal
/// tokens, nothing of a parent agent. `yard run` adds the terminal's variables.
fn base_env(home: &std::path::Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = [
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMPDIR",
        "XDG_RUNTIME_DIR",
    ]
    .iter()
    .filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?)))
    .collect();
    env.insert("HOME".into(), home.to_string_lossy().into_owned());
    env
}

impl Engine {
    fn runs(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.runs.inner.lock().unwrap()
    }

    pub(crate) fn run_liveness(&self, id: &str) -> RunLiveness {
        let inner = self.runs();
        let Some(slot) = inner.slots.get(id) else {
            return RunLiveness::None;
        };
        match (&slot.run, &slot.offer) {
            (Some(run), _) if run.conn.is_none() => RunLiveness::Lost,
            (Some(run), _) => match run.started {
                Some(since) => RunLiveness::Live {
                    since,
                    heard: run.heard,
                },
                None => RunLiveness::Starting,
            },
            (None, Some(_)) => RunLiveness::Offered,
            (None, None) => RunLiveness::None,
        }
    }

    /// The CLI of every local run, for the machine screen.
    pub(crate) fn live_local_runs(&self) -> Vec<(String, u32)> {
        let found: Vec<(String, u32)> = self
            .runs()
            .slots
            .iter()
            .filter_map(|(id, s)| Some((id.clone(), s.run.as_ref()?.record.process?.pid)))
            .collect();
        found
            .into_iter()
            .filter(|(id, _)| self.session(id).is_ok_and(|s| s.host == LOCAL_HOST))
            .collect()
    }

    /// Counts the launches that were built for this session.
    pub(crate) fn launch_number(&self, id: &str) -> u64 {
        self.runs().slots.get(id).map_or(0, |s| s.generation)
    }

    /// Has the running CLI been told to stop for the next launch, which waits already?
    pub(crate) fn run_is_restarting(&self, id: &str) -> bool {
        let inner = self.runs();
        let run = inner.slots.get(id).and_then(|s| s.run.as_ref());
        run.is_some_and(|r| r.restarting)
    }

    /// Is the agent between two turns? Unknown counts as no.
    pub(crate) fn turn_is_over(&self, id: &str) -> bool {
        self.runs().slots.get(id).and_then(|s| s.turn_open) == Some(false)
    }

    /// May the owner be looking at (or typing into) this agent's terminal? A terminal that is not
    /// a client's cannot be asked, so it counts.
    pub(crate) fn may_be_on_screen(&self, id: &str) -> bool {
        let inner = self.runs();
        let elsewhere = inner
            .slots
            .get(id)
            .and_then(|s| s.run.as_ref())
            .is_some_and(|r| !r.record.hosted);
        elsewhere
            || inner
                .clients
                .iter()
                .any(|c| c.on_screen.as_deref() == Some(id))
    }

    /// Every hook call of an agent goes through here (`hook.check` as `PreToolUse`): it is how
    /// Core knows whether a turn was cut off when the run ends.
    pub(crate) fn note_hook_event(&self, id: &str, event: &str) {
        let mut save = None;
        {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            if let Some(run) = &mut slot.run {
                // What a CLI reports while it is being stopped says nothing about its work.
                if run.stop.is_some() || run.restarting {
                    return;
                }
                run.heard = true;
            }
            if let Some(open) = turn_after(event) {
                if slot.turn_open != Some(open) || slot.prompt.is_some() {
                    slot.turn_open = Some(open);
                    slot.prompt = None;
                    save = Some(slot.record());
                }
            }
        }
        if let Some(record) = save {
            self.save_record(id, &record);
        }
        self.runs.kick();
    }

    // ---- the file that survives a restart ----

    fn record_path(&self, id: &str) -> PathBuf {
        let name: String = id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        self.cfg.data_dir.join("runs").join(format!("{name}.json"))
    }

    fn save_record(&self, id: &str, record: &Record) {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let path = self.record_path(id);
        let record = Record {
            folder: self.data_folder(),
            ..record.clone()
        };
        let write = || -> std::io::Result<()> {
            let dir = path.parent().expect("inside the data directory");
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            let tmp = dir.join(format!(".{}", uuid::Uuid::new_v4()));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            file.write_all(&serde_json::to_vec(&record)?)?;
            std::fs::rename(&tmp, &path)
        };
        if let Err(e) = write() {
            tracing::warn!(session = id, "the state of the run was not saved: {e}");
        }
    }

    fn load_record(&self, id: &str) -> Option<Record> {
        let mut record: Record =
            serde_json::from_slice(&std::fs::read(self.record_path(id)).ok()?).ok()?;
        if record.folder != self.data_folder() {
            // The agent can be continued as any other, but nothing of its run is ended here.
            if let Some(run) = &mut record.run {
                (run.process, run.yard, run.proven) = (None, None, false);
            }
        }
        Some(record)
    }

    fn data_folder(&self) -> String {
        let real = crate::paths::real(&self.cfg.data_dir);
        real.to_string_lossy().into_owned()
    }

    /// May a process of the agent still run (or be adopted)? Also asked for a session that was
    /// over before this Core started: its process may have outlived the Core that knew it. `None`: it was never run directly. What cannot be
    /// read counts as a run.
    pub(crate) fn run_may_remain(&self, id: &str) -> Option<bool> {
        if let Some(slot) = self.runs().slots.get(id) {
            return Some(slot.run.is_some());
        }
        let bytes = match std::fs::read(self.record_path(id)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => return Some(true),
        };
        let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
            return Some(true);
        };
        // Before its process is reported, only the terminal that claimed it is known.
        Some(
            record
                .run
                .is_some_and(|run| match run.process.or(run.yard) {
                    Some(known) => known.alive(),
                    None => true,
                }),
        )
    }

    /// Saves the slot and makes `Session.terminal` say what it says.
    fn slot_changed(&self, id: &str) {
        let (record, terminal) = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            (slot.record(), slot.terminal())
        };
        self.save_record(id, &record);
        self.show_terminal(id, terminal);
        self.runs.kick();
    }

    fn show_terminal(&self, id: &str, terminal: TerminalStatus) {
        let _ = self.update_session(id, |s| {
            let changed = s.terminal != terminal;
            s.terminal = terminal;
            changed
        });
    }

    // ---- offering ----

    /// The last step of `launch_agent`: the launch is offered to whoever
    /// hosts the session's terminal.
    pub(crate) async fn offer_launch(
        &self,
        session: &Session,
        built: switchyard_workspace::launch::Launch,
        options: &LaunchOptions,
    ) -> Result<(), String> {
        let switchyard_workspace::launch::Launch {
            mut argv,
            env: own,
            cwd,
        } = built;
        let mut env = own;
        if session.host == LOCAL_HOST {
            if !cwd.is_dir() {
                return Err(format!("{} is not an existing directory", cwd.display()));
            }
            let name = argv.first().cloned().unwrap_or_default();
            let programs = self.cfg.programs.clone();
            // The owner's shell may have to be asked where the program is.
            let (program, path) = tokio::task::spawn_blocking(move || {
                let program = if name.contains('/') {
                    if !std::path::Path::new(&name).is_file() {
                        return Err(format!(
                            "{name} does not exist. Correct its path, then retry."
                        ));
                    }
                    PathBuf::from(&name)
                } else {
                    programs.find(&name).ok_or_else(|| {
                        format!(
                            "{name} was not found. Install it, then retry. For this computer you \
                             can also set its path in Settings."
                        )
                    })?
                };
                let path = programs.path_for(&program);
                Ok::<_, String>((program, path))
            })
            .await
            .map_err(|e| e.to_string())??;
            argv[0] = program.to_string_lossy().into_owned();
            env.entry("PATH".into()).or_insert(path);
            for (k, v) in base_env(&self.cfg.home) {
                env.entry(k).or_insert(v);
            }
        } else {
            // The Runner adds PATH and finds the program.
            let home = self
                .workspace(&session.host)
                .map_err(|e| e.message)?
                .home()
                .await
                .map_err(|e| e.0)?;
            env.entry("HOME".into()).or_insert(home);
        }
        let restart = {
            let mut inner = self.runs();
            let slot = inner.slot(&session.id);
            slot.generation += 1;
            let reserved = match &slot.run {
                Some(run) => run.conn.as_ref().map(|c| (c.id, slot.terminal())),
                None => slot
                    .claimer
                    .filter(|c| c.until > Instant::now())
                    .map(|c| (c.conn, c.terminal)),
            }
            .map(|(conn, terminal)| Reservation {
                conn,
                until: Instant::now() + RESERVED_FOR,
                terminal,
            });
            slot.offer = Some(Offer {
                launch: Launch {
                    run_id: uuid::Uuid::new_v4().to_string(),
                    generation: slot.generation,
                    kind: LaunchKind::Local,
                    argv,
                    env,
                    cwd: cwd.to_string_lossy().into_owned(),
                    stop: StopPlan::default(),
                },
                options: options.clone(),
                made: Instant::now(),
                reserved,
                announced: None,
            });
            slot.next_try = None;
            // Only the message for a resumed conversation can get lost: the first prompt of a new
            // one is in the stored request.
            slot.prompt = options
                .resume
                .is_some()
                .then(|| options.first_prompt.clone())
                .flatten();
            slot.run.as_mut().and_then(|run| {
                run.restarting = true;
                Some((run.conn.clone()?, run.record.generation))
            })
        };
        self.slot_changed(&session.id);
        if let Some((conn, generation)) = restart {
            // If it cannot be told, its connection is ending, and the offer goes to another. The
            // run may end by itself meanwhile: the next one must not take this for its own.
            conn.notify(method::RUN_RESTART, json!({"generation": generation}));
        }
        Ok(())
    }

    /// A prompt that was offered to the session's conversation and never reached it.
    pub(crate) fn undelivered_prompt(&self, id: &str) -> Option<String> {
        self.runs().slots.get(id).and_then(|s| s.prompt.clone())
    }

    // ---- who is calling ----

    /// Is `pid` an agent, or was it started by one? A process that cannot be looked up counts.
    pub(crate) fn peer_is_agent(&self, pid: u32) -> bool {
        let Some(chain) = procs::ancestry(pid) else {
            return true;
        };
        let runs: Vec<(Option<ProcId>, Option<ProcId>)> = self
            .runs()
            .slots
            .values()
            .filter_map(|s| s.run.as_ref())
            .map(|r| (r.record.process, r.record.yard))
            .collect();
        let is_there = |p: Option<ProcId>, chain: &[u32]| {
            p.is_some_and(|p| chain.contains(&p.pid) && p.alive())
        };
        runs.iter().any(|(cli, yard)| {
            // `yard run` itself may call; everything it started may not, also before it has said
            // which process its CLI is (and on Linux whatever the CLI orphaned).
            is_there(*cli, &chain) || is_there(*yard, &chain[1..])
        }) || chain
            .iter()
            // A process the agent detached from itself still has the agent's environment. The
            // agent of another Core of this user is one too.
            .any(|p| procs::environment_value(*p, "SWITCHYARD_SESSION_ID").is_some())
    }

    /// Does `pid` belong to the agent of `session`? See [`speaks_for`].
    pub(crate) fn peer_speaks_for(&self, pid: u32, session: &str) -> bool {
        let Some(chain) = procs::ancestry(pid) else {
            return false;
        };
        let known: Vec<(String, [Option<ProcId>; 2])> = self
            .runs()
            .slots
            .iter()
            .filter_map(|(id, s)| Some((id, s.run.as_ref()?)))
            .map(|(id, r)| (id.clone(), [r.record.process, r.record.yard]))
            .collect();
        let runs: Vec<RunProcesses> = known
            .into_iter()
            .map(|(session, of)| RunProcesses {
                session,
                pids: of
                    .into_iter()
                    .flatten()
                    .filter(|p| chain.contains(&p.pid) && p.alive())
                    .map(|p| p.pid)
                    .collect(),
            })
            .collect();
        speaks_for(session, &chain, &runs, |pid| {
            procs::environment_value(pid, "SWITCHYARD_SESSION_ID")
        })
    }

    // ---- the methods ----

    pub(crate) async fn runs_call(&self, conn: &Conn, call: Call) -> ApiResult {
        match call {
            Call::RunsClaim(p) => self.runs_claim(conn, p).await,
            Call::RunsStarted(p) => self.runs_started(Some(conn), p, None).await,
            Call::RunsExited(p) => self.runs_exited(p),
            Call::RunsAdopt(p) => self.runs_adopt(conn, p),
            Call::RunsStopAll(p) => self.runs_stop_all(conn, p).await,
            Call::TerminalsRegister(p) => self.terminals_register(conn, p),
            other => Err(rpc(
                error_code::METHOD_NOT_FOUND,
                format!("unknown method {}", other.method()),
            )),
        }
    }

    /// The error of a claim that finds nothing to start.
    fn nothing_offered(&self, s: &Session) -> Option<RpcError> {
        Some(conflict(match s.state {
            SessionState::Preparing => {
                "nothing to start yet: the agent is still being prepared".to_string()
            }
            SessionState::Done | SessionState::Review => {
                "nothing to start: the agent is finished".to_string()
            }
            SessionState::Failed if s.needs_project_consent => format!(
                "nothing to start: the repository's own settings need your consent first. {}",
                s.failure_reason.as_deref().unwrap_or_default()
            ),
            SessionState::Failed => format!(
                "nothing to start: the agent failed ({}). Retry it first",
                s.failure_reason.as_deref().unwrap_or("no reason recorded")
            ),
            _ => {
                let held = self.runs().slots.get(&s.id).and_then(|s| s.held.clone())?;
                format!("nothing to start yet: {held}")
            }
        }))
    }

    /// An earlier version ran this session's agent in tmux on another computer, whose Runner has
    /// tried to end it. What came of that is known once it is connected; until then nothing starts.
    fn settle_old_agent_of_host(&self, session: &Session) -> Result<(), RpcError> {
        if session.tmux_target.is_empty() || session.host == LOCAL_HOST {
            return Ok(());
        }
        if let Some(refusal) = self.nothing_offered(session) {
            return Err(refusal);
        }
        let known = self.links().and_then(|l| l.old_agents(&session.host));
        match known {
            None => Err(conflict(format!("{} is not connected", session.host))),
            Some(Some(why)) => {
                self.withdraw(&session.id);
                self.hold(session, &why);
                Err(self
                    .nothing_offered(session)
                    .unwrap_or_else(|| conflict(why)))
            }
            Some(None) => {
                self.update_session(&session.id, |s| {
                    s.tmux_target.clear();
                    true
                })?;
                Ok(())
            }
        }
    }

    async fn runs_claim(&self, conn: &Conn, p: ClaimRun) -> ApiResult {
        let id = p.session_id.clone();
        self.session(&id)?;
        let result = self.claim(conn, p).await;
        if result.is_err() {
            let mut inner = self.runs();
            let slot = inner.slot(&id);
            slot.claimer = slot.claimer.filter(|c| c.conn != conn.id);
            drop(inner);
            self.runs.kick();
        }
        result
    }

    async fn claim(&self, conn: &Conn, p: ClaimRun) -> ApiResult {
        if self.runs().updating {
            return Err(conflict(
                "Switchyard is being updated; its agents come back afterwards",
            ));
        }
        enum Next {
            Take(Box<Launch>),
            StopFirst,
            Build(Option<LaunchOptions>),
        }
        let id = p.session_id.as_str();
        // Each round removes one obstacle: a run that holds the session, then a missing offer.
        for _ in 0..4 {
            let session = self.session(id)?;
            self.settle_old_agent_of_host(&session)?;
            let yard = conn.peer_pid.and_then(ProcId::of);
            let next = {
                let mut inner = self.runs();
                let hosted = p
                    .client_id
                    .as_ref()
                    .is_some_and(|c| inner.clients.iter().any(|x| &x.client_id == c));
                let slot = inner.slot(id);
                let mine = |c: &Option<Conn>| c.as_ref().is_some_and(|c| c.id == conn.id);
                if let Some(run) = &slot.run {
                    let restarts_here = run.restarting && mine(&run.conn) && slot.offer.is_some();
                    if restarts_here {
                        // Its report about the old CLI is still on the way.
                        let old = slot.run.take().expect("just seen");
                        slot.ended.push(old.record.run_id);
                    } else if !p.take_over {
                        return Err(conflict(match (&run.conn, run.record.hosted) {
                            (None, _) => {
                                "the agent's terminal has lost contact with Switchyard; try \
                                 again in a few seconds"
                            }
                            (_, true) => "the agent is running in a Switchyard window",
                            (_, false) => "the agent is running in another terminal",
                        }));
                    }
                }
                let kept_for_another = slot
                    .offer
                    .as_ref()
                    .and_then(|o| o.reserved)
                    .is_some_and(|r| r.conn != conn.id && r.until > Instant::now());
                if slot.run.is_none() && kept_for_another && !p.take_over {
                    return Err(conflict("the agent is restarting in its own terminal"));
                }
                // Until it has the launch, nobody else is asked to open a terminal.
                slot.claimer = Some(Reservation {
                    conn: conn.id,
                    until: Instant::now() + Duration::from_secs(120),
                    terminal: if hosted {
                        TerminalStatus::Live
                    } else {
                        TerminalStatus::Elsewhere
                    },
                });
                if slot.run.is_some() {
                    Next::StopFirst
                } else {
                    match &slot.offer {
                        Some(o) if o.made.elapsed() > self.cfg.offer_fresh => {
                            Next::Build(Some(o.options.clone()))
                        }
                        Some(_) => {
                            let offer = slot.offer.take().expect("just seen");
                            slot.claimer = None;
                            slot.waiting_conn = None;
                            slot.closed_by = None;
                            // With nothing to say to it, a resumed agent waits.
                            slot.turn_open = offer
                                .options
                                .resume
                                .is_some()
                                .then_some(offer.options.first_prompt.is_some());
                            // A new one with nothing to do waits as well.
                            if offer.options.first_prompt.is_none() {
                                slot.turn_open = Some(false);
                            }
                            let gone = conn.is_gone();
                            slot.run = Some(Run {
                                record: RunRecord {
                                    run_id: offer.launch.run_id.clone(),
                                    generation: offer.launch.generation,
                                    client_id: p.client_id.clone(),
                                    hosted,
                                    process: None,
                                    proven: false,
                                    yard,
                                    resumed: offer.options.resume.is_some(),
                                },
                                conn: (!gone).then(|| conn.clone()),
                                lost: gone.then(Instant::now),
                                claimed: Instant::now(),
                                started: None,
                                heard: false,
                                restarting: false,
                                stop: None,
                                ending: false,
                            });
                            Next::Take(Box::new(offer.launch))
                        }
                        None => Next::Build(None),
                    }
                }
            };
            match next {
                Next::Take(launch) => {
                    self.slot_changed(id);
                    return self.hand_over(&session, *launch).await;
                }
                Next::StopFirst => self.stop_run(id, StopCause::TakeOver).await?,
                Next::Build(options) => self.build_for_claim(id, options).await?,
            }
        }
        Err(conflict("the agent is busy; try again in a moment"))
    }

    /// Builds the launch a claim asks for when none waits (an agent that sleeps, one that was
    /// stopped to be taken over), or one that has waited too long to be trusted.
    async fn build_for_claim(
        &self,
        id: &str,
        stale: Option<LaunchOptions>,
    ) -> Result<(), RpcError> {
        let _busy = self.wait_until_free(id).await?;
        let session = self.session(id)?;
        if let Some(refusal) = self.nothing_offered(&session) {
            self.withdraw(id);
            return Err(refusal);
        }
        if !self.host_connected(&session.host) {
            return Err(conflict(format!("{} is not connected", session.host)));
        }
        if stale.is_none() && self.runs().slot(id).offer.is_some() {
            return Ok(()); // made while we waited
        }
        let result = match stale {
            // Not resumed: an agent that has not started yet, with its first prompt.
            Some(options) if options.resume.is_none() => {
                self.launch_again(&session, &options).await
            }
            _ => self.resume_session(id, false).await,
        };
        result.map_err(|e| {
            let reason = e.reason().to_string();
            if matches!(e, ResumeFailure::Fail(_)) {
                self.withdraw(id);
                self.fail_session(id, &reason);
            }
            conflict(reason)
        })
    }

    /// Takes a waiting launch back.
    fn withdraw(&self, id: &str) {
        let had = self.runs().slot(id).offer.take().is_some();
        if had {
            self.slot_changed(id);
        }
    }

    /// The last step of a claim. For a remote session the launch goes to the host's Runner, and
    /// the caller gets the ssh command that reaches it.
    async fn hand_over(&self, session: &Session, launch: Launch) -> ApiResult {
        let reached = async {
            if session.host == LOCAL_HOST {
                // Before the CLI starts, not after: what an earlier run left behind has the same
                // mark.
                let run_id = Some(launch.run_id.as_str());
                if !self.sweep_leftovers(&session.id, run_id).await {
                    return Err(conflict(
                        "a process of the agent's earlier run does not end; it is tried again in \
                         a few seconds",
                    ));
                }
                return Ok(launch);
            }
            let links = self
                .links()
                .ok_or_else(|| internal("remote hosts are not available"))?;
            let target = links
                .hosts()
                .into_iter()
                .find(|h| h.name == session.host)
                .map(|h| h.ssh_target)
                .ok_or_else(|| not_found("host"))?;
            let (run_id, generation) = (launch.run_id.clone(), launch.generation);
            links
                .call(
                    &session.host,
                    "offer_launch",
                    json!({"session_id": session.id, "generation": generation, "launch": launch}),
                    Duration::from_secs(30),
                )
                .await
                .map_err(|e| {
                    conflict(format!(
                        "{} did not take the launch: {}",
                        session.host, e.message
                    ))
                })?;
            Ok(Launch {
                run_id,
                generation,
                kind: LaunchKind::Ssh,
                argv: self.ssh_argv(&target, &session.id),
                env: BTreeMap::new(),
                cwd: String::new(),
                stop: StopPlan::default(),
            })
        }
        .await;
        match reached {
            Ok(launch) => to_value(&launch),
            Err(e) => {
                // Nothing started: the session waits as before, and its next message is kept.
                let mut inner = self.runs();
                let slot = inner.slot(&session.id);
                if let Some(run) = slot.run.take() {
                    slot.ended.push(run.record.run_id);
                }
                slot.next_try = Some(Instant::now() + TRY_AGAIN);
                drop(inner);
                self.slot_changed(&session.id);
                Err(e)
            }
        }
    }

    /// Neither a secret nor a launch is in here: the host's side fetches it from its Runner.
    fn ssh_argv(&self, target: &str, session_id: &str) -> Vec<String> {
        let mut argv = vec![
            self.cfg.ssh_binary.to_string_lossy().into_owned(),
            "-tt".to_string(),
        ];
        for option in [
            "BatchMode=yes",
            "StrictHostKeyChecking=yes",
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
            "ClearAllForwardings=yes",
            "ForwardAgent=no",
            "ForwardX11=no",
            "ControlPath=none",
        ] {
            argv.extend(["-o".to_string(), option.to_string()]);
        }
        argv.extend(
            ["--", target, ".local/bin/yard", "run", "--host", session_id].map(String::from),
        );
        argv
    }

    /// `from_host` is the host whose Runner relayed the report. Its pids mean nothing here.
    pub(crate) async fn runs_started(
        &self,
        conn: Option<&Conn>,
        p: RunStarted,
        from_host: Option<&str>,
    ) -> ApiResult {
        let unknown = || not_found("run");
        let id = {
            let inner = self.runs();
            let found = inner.slots.iter().find(|(_, s)| {
                s.run.as_ref().is_some_and(|r| r.record.run_id == p.run_id)
                    || s.ended.contains(&p.run_id)
            });
            let (id, slot) = found.ok_or_else(unknown)?;
            if slot.ended.contains(&p.run_id) {
                return Err(conflict(
                    "this run is over; another one has taken its place",
                ));
            }
            id.clone()
        };
        if let Some(host) = from_host {
            if self.session(&id)?.host != host {
                return Err(unknown());
            }
        }
        let process = ProcId {
            pid: p.pid,
            start: p.process_start_time,
        };
        // Only what is seen to be the caller's own child may later be signalled.
        let proven = conn.and_then(|c| c.peer_pid).is_some_and(|yard| {
            process.alive() && procs::ancestry(p.pid).is_some_and(|c| c[1..].contains(&yard))
        });
        {
            let mut inner = self.runs();
            let Some(run) = inner.slot(&id).run.as_mut() else {
                return Err(conflict("this run is over"));
            };
            run.started.get_or_insert_with(Instant::now);
            if from_host.is_none() {
                run.record.process = Some(process);
                run.record.proven = proven;
            }
        }
        self.slot_changed(&id);
        self.note_run_started(&id);
        let _ = self.update_session(&id, |s| s.interruption.take().is_some());
        empty()
    }

    pub(crate) fn runs_exited(&self, p: RunExited) -> ApiResult {
        self.session(&p.session_id)?;
        let run = {
            let mut inner = self.runs();
            let slot = inner.slot(&p.session_id);
            match &slot.run {
                Some(r) if r.record.run_id == p.run_id => slot.run.take(),
                // Another run has taken its place: this one's end changes nothing.
                Some(_) => return empty(),
                None if slot.ended.contains(&p.run_id) => return empty(),
                // Core restarted and forgot it. The caller says how it ended.
                None => None,
            }
        };
        self.run_over(&p.session_id, &p.run_id, run, p.exit);
        empty()
    }

    /// The CLI of a run is gone. `run` was taken out of its slot by the caller.
    fn run_over(&self, id: &str, run_id: &str, run: Option<Run>, exit: RunExit) {
        let offered = {
            let mut inner = self.runs();
            let closed_by = match (&run, exit.cause) {
                (Some(r), ExitCause::TerminalClosed) if r.stop.is_none() => r
                    .record
                    .client_id
                    .as_ref()
                    .and_then(|c| inner.clients.iter().find(|x| &x.client_id == c))
                    .map(|c| c.conn.id),
                _ => None,
            };
            let slot = inner.slot(id);
            slot.ended.push(run_id.to_string());
            if slot.ended.len() > 16 {
                slot.ended.remove(0);
            }
            slot.closed_by = closed_by;
            slot.waiting_conn = match (&run, exit.cause) {
                (Some(r), ExitCause::Connection) => r.conn.as_ref().map(|c| c.id),
                _ => None,
            };
            // The terminal has some seconds to claim the launch it was restarted for.
            if let Some(r) = slot.offer.as_mut().and_then(|o| o.reserved.as_mut()) {
                r.until = Instant::now() + RESERVED_FOR;
            }
            slot.offer.is_some()
        };
        let stop = run.as_ref().and_then(|r| r.stop);
        let quick = run.as_ref().is_some_and(|r| {
            r.record.resumed && r.started.unwrap_or(r.claimed).elapsed() < QUICK_EXIT
        });
        let heard = run.as_ref().is_some_and(|r| r.heard);
        match (stop, exit.cause) {
            // Asked for by Core, or the next launch already waits with what the owner said.
            (Some(StopCause::Ended), _) => {}
            _ if offered => {}
            (Some(StopCause::TakeOver), _) => {
                self.interrupted(id, InterruptionCause::TerminalClosed)
            }
            (Some(StopCause::All(StopReason::AppQuit)), _) => {
                self.interrupted(id, InterruptionCause::AppQuit)
            }
            (Some(StopCause::All(StopReason::Update)), _) => {
                self.interrupted(id, InterruptionCause::Update)
            }
            (None, ExitCause::TerminalClosed) => {
                self.interrupted(id, InterruptionCause::TerminalClosed)
            }
            (None, ExitCause::Connection) => self.interrupted(id, InterruptionCause::Connection),
            (None, ExitCause::Stopped | ExitCause::Restart) => {
                self.interrupted(id, InterruptionCause::Unknown)
            }
            (None, ExitCause::Exited) => self.cli_exited(id, &exit, quick, heard),
        }
        self.slot_changed(id);
        // `stop_run` waits for the sweep itself; a waiting launch is swept for when it is claimed.
        if !offered {
            // Whoever waited for an answer is gone.
            self.resolve_pending(id, ApprovalDecision::Deny);
            self.forget_asked(id);
        }
        if !offered && stop != Some(StopCause::Ended) {
            let (engine, id) = (self.arc(), id.to_string());
            tokio::spawn(async move { engine.sweep_leftovers(&id, None).await });
        }
    }

    /// Ends what the session's earlier runs left behind on this computer (a host's Runner does it
    /// there). `claimed` is the run whose CLI has not been started yet; without it nothing may be
    /// running or waiting to be adopted. False when something did not end.
    async fn sweep_leftovers(&self, id: &str, claimed: Option<&str>) -> bool {
        if self.session(id).is_ok_and(|s| s.host != LOCAL_HOST) {
            return true;
        }
        let sweeping = self.runs().slot(id).sweeping.clone();
        let _alone = sweeping.lock().await;
        {
            let inner = self.runs();
            let run = inner.slots.get(id).and_then(|s| s.run.as_ref());
            let safe = match (run, claimed) {
                (None, None) => true,
                (Some(run), Some(run_id)) => run.record.run_id == run_id && run.started.is_none(),
                _ => false,
            };
            if !safe {
                return true;
            }
        }
        let session = id.to_string();
        // Its own socket too: another Core of this user may know the same session.
        let socket = self.agent_socket_path(id);
        let sweep = self.cfg.sweep;
        let Ok(ended) = tokio::task::spawn_blocking(move || sweep(&session, &socket)).await else {
            return false;
        };
        let mut all_gone = true;
        for left in ended.into_iter().flatten() {
            tracing::info!(session = id, pid = left.pid, outcome = ?left.outcome,
                "ended a process the agent left behind");
            all_gone &= left.outcome != switchyard_proto::sweep::Outcome::Survived;
        }
        all_gone
    }

    /// The CLI ended by itself.
    fn cli_exited(&self, id: &str, exit: &RunExit, quick: bool, heard: bool) {
        if !self.session(id).is_ok_and(|s| is_live(s.state)) {
            return;
        }
        let how = match (exit.exit_code, exit.signal) {
            (Some(code), _) => format!("exited with code {code}"),
            (None, Some(signal)) => format!("was killed by signal {signal}"),
            (None, None) => "ended without an exit status".to_string(),
        };
        if quick && !(exit.exit_code == Some(0) && heard) {
            self.fail_session(
                id,
                &format!(
                    "the agent's conversation could not be resumed: it {how} right after it was \
                     started again. Retry, or retry with start_over to run the original prompt \
                     again in a fresh agent"
                ),
            );
        } else if exit.exit_code == Some(0) {
            self.finish_quietly(id);
        } else {
            self.fail_session(id, &format!("the agent {how}"));
        }
    }

    /// Was the agent in the middle of something? `turn` is what its hooks said last.
    fn is_working(session: &Session, turn: Option<bool>) -> bool {
        turn.unwrap_or_else(|| {
            // No event is known: the stored state follows the events.
            session.agent_started
                && match session.state {
                    SessionState::WaitingOnMe => {
                        session.waiting_reason == Some(WaitingReason::Approval)
                    }
                    _ => true,
                }
        })
    }

    /// The run ended although the agent was not finished.
    fn interrupted(&self, id: &str, cause: InterruptionCause) {
        let Ok(session) = self.session(id) else {
            return;
        };
        if !is_live(session.state) {
            return;
        }
        let was_working = {
            let turn = self.runs().slots.get(id).and_then(|s| s.turn_open);
            Self::is_working(&session, turn)
        };
        // Its prompts went with it.
        self.resolve_pending(id, ApprovalDecision::Deny);
        let gated = self.plan_gated(&session);
        let _ = self.update_session(id, |s| {
            s.interruption = Some(Interruption {
                cause,
                was_working,
                at: self.now(),
            });
            let has_plan = s.waiting_reason == Some(WaitingReason::PlanReady);
            if was_working && !has_plan && is_live(s.state) {
                // The gate is partly known from the state that changes here.
                s.plan_first |= gated;
                s.state = SessionState::WaitingOnMe;
                s.waiting_reason = Some(WaitingReason::Interrupted);
            }
            true
        });
    }

    fn runs_adopt(&self, conn: &Conn, p: AdoptRun) -> ApiResult {
        self.session(&p.session_id)?;
        let process = ProcId {
            pid: p.pid,
            start: p.process_start_time,
        };
        let proven = process.alive()
            && conn
                .peer_pid
                .is_some_and(|yard| procs::ancestry(p.pid).is_some_and(|c| c[1..].contains(&yard)));
        let (stop, restart, lost) = {
            let mut inner = self.runs();
            let slot = inner.slot(&p.session_id);
            // The Core before this one had offered a newer launch, which went with it.
            let newer = slot.offer.is_none() && slot.generation > p.generation;
            let lost = newer.then(|| slot.prompt.clone());
            let run = slot
                .run
                .as_mut()
                .filter(|r| r.record.run_id == p.run_id && r.record.generation == p.generation)
                .ok_or_else(|| conflict("Core does not know this run"))?;
            if run.ending {
                return Err(conflict("this run is being ended"));
            }
            if !process.alive() {
                return Err(conflict("the agent's process is gone"));
            }
            if run.record.process.is_some_and(|known| {
                known.pid != process.pid || known.start.abs_diff(process.start) >= 2_000_000
            }) {
                return Err(conflict("this is not the process the run was started with"));
            }
            run.record.process = Some(process);
            run.record.proven = proven;
            run.record.yard = conn.peer_pid.and_then(ProcId::of);
            run.started.get_or_insert_with(Instant::now);
            let gone = conn.is_gone();
            run.conn = (!gone).then(|| conn.clone());
            run.lost = gone.then(Instant::now);
            (run.stop.is_some(), run.restarting, lost)
        };
        self.slot_changed(&p.session_id);
        // It is not starting: its silence is not a dialog before the first hook.
        self.note_has_spoken(&p.session_id);
        tracing::info!(session = %p.session_id, "a running agent was adopted");
        // What it could not be told while it was away.
        if stop {
            conn.notify(method::RUN_STOP, json!({}));
        } else if restart {
            conn.notify(method::RUN_RESTART, json!({"generation": p.generation}));
        } else {
            let (engine, id) = (self.arc(), p.session_id);
            tokio::spawn(async move { engine.finish_restart(&id, lost).await });
        }
        empty()
    }

    /// Core stopped between a decision and the restart that carries it out: an opened folder is
    /// not in the running agent's sandbox, or the launch was built (`lost`, with its message) and
    /// never started. Done now that the agent is known again.
    async fn finish_restart(&self, id: &str, lost: Option<Option<String>>) {
        let Ok(session) = self.session(id) else {
            return;
        };
        let usable = self.usable_folders(&session).await.folders;
        let lacks_folder = usable.iter().any(|f| {
            let known = &session.folders_in_agent;
            lost.is_some() || !known.contains(&f.to_string_lossy().into_owned())
        });
        let prompt = match lost.flatten() {
            Some(prompt) => prompt,
            None if lacks_folder => format!(
                "A folder that was opened for this session is now open for writing. {}",
                super::approvals::RETRY
            ),
            None => return,
        };
        self.restart_run(id, Some(prompt)).await;
    }

    /// A Runner says that a CLI still runs on its host (its link or it was gone). Yes only for
    /// the very run Core has for that session, which the dispatcher found on that host; whatever
    /// else is refused, the Runner stops. The run stays with the `yard run` of this side: what
    /// the host says about processes means nothing here.
    pub(crate) fn runs_adopt_on_host(&self, p: AdoptRun) -> ApiResult {
        let known = self.runs().slots.get(&p.session_id).is_some_and(|slot| {
            slot.run.as_ref().is_some_and(|r| {
                r.record.run_id == p.run_id
                    && r.record.generation == p.generation
                    && !r.ending
                    && r.stop.is_none()
            })
        });
        match known {
            true => empty(),
            false => Err(conflict("Core does not know this run")),
        }
    }

    fn terminals_register(&self, conn: &Conn, p: RegisterTerminal) -> ApiResult {
        let now_hosted: Vec<String> = {
            let mut inner = self.runs();
            inner
                .clients
                .retain(|c| c.conn.id != conn.id && c.client_id != p.client_id);
            if let Some(slot) = p.on_screen.as_ref().and_then(|id| inner.slots.get_mut(id)) {
                // The owner opened it (again): that is a wish to have it running.
                slot.closed_by = None;
                slot.next_try = None;
            }
            if !conn.is_gone() {
                inner.clients.push(Client {
                    conn: conn.clone(),
                    client_id: p.client_id.clone(),
                    on_screen: p.on_screen,
                    quitting: None,
                });
            }
            inner
                .slots
                .iter_mut()
                .filter_map(|(id, s)| {
                    let run = s.run.as_mut()?;
                    let changed = !run.record.hosted
                        && run.record.client_id.as_deref() == Some(p.client_id.as_str());
                    run.record.hosted |= changed;
                    changed.then(|| id.clone())
                })
                .collect()
        };
        for id in now_hosted {
            self.slot_changed(&id);
        }
        self.runs.kick();
        empty()
    }

    async fn runs_stop_all(&self, conn: &Conn, p: StopAll) -> ApiResult {
        {
            let mut inner = self.runs();
            // The client that quits must not be given its agents back at once.
            for c in &mut inner.clients {
                if p.reason == StopReason::Update
                    || c.conn.id == conn.id
                    || (c.conn.peer_pid.is_some() && c.conn.peer_pid == conn.peer_pid)
                {
                    c.quitting = Some(p.reason);
                }
            }
        }
        to_value(&self.stop_all_runs(p.reason).await)
    }

    async fn stop_all_runs(&self, reason: StopReason) -> StopAllResult {
        let ids: Vec<String> = self
            .runs()
            .slots
            .iter()
            .filter(|(_, s)| s.run.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut stopping = tokio::task::JoinSet::new();
        for id in ids {
            let engine = self.arc();
            stopping.spawn(async move { engine.stop_run(&id, StopCause::All(reason)).await });
        }
        let mut result = StopAllResult {
            stopped: 0,
            remaining: 0,
        };
        while let Some(one) = stopping.join_next().await {
            match one {
                Ok(Ok(())) => result.stopped += 1,
                _ => result.remaining += 1,
            }
        }
        result
    }

    /// Why an update cannot be installed now without stopping agents.
    pub(crate) fn update_would_stop(&self) -> Option<String> {
        let live: Vec<(String, Option<bool>)> = self
            .runs()
            .slots
            .iter()
            .filter(|(_, s)| s.run.is_some())
            .map(|(id, s)| (id.clone(), s.turn_open))
            .collect();
        if live.is_empty() {
            return None;
        }
        let mut working: Vec<String> = live
            .iter()
            .filter_map(|(id, turn)| {
                let session = self.session(id).ok()?;
                Self::is_working(&session, *turn).then_some(session.name)
            })
            .collect();
        working.sort();
        Some(if working.is_empty() {
            format!(
                "the update stops {} open agent(s), none of which is working; confirm it first",
                live.len()
            )
        } else {
            format!(
                "the update stops agents that are working: {}; confirm it first",
                working.join(", ")
            )
        })
    }

    /// The last step before the installer runs: no agent starts any more, and the running ones
    /// are stopped if the owner agreed to it. After an error everything is as before.
    pub(crate) async fn stop_for_update(&self, stop_agents: bool) -> Result<(), String> {
        {
            // Agents may have started during the download.
            let refusal = (!stop_agents).then(|| self.update_would_stop()).flatten();
            let mut inner = self.runs();
            let running = inner.slots.values().any(|s| s.run.is_some());
            if running && !stop_agents {
                return Err(format!(
                    "The update was not installed: {}.",
                    refusal.as_deref().unwrap_or("an agent was just started")
                ));
            }
            inner.updating = true;
        }
        let result = self.stop_all_runs(StopReason::Update).await;
        if result.remaining > 0 {
            self.update_did_not_happen();
            return Err(format!(
                "The update was not installed: {} agent(s) could not be stopped. Try again.",
                result.remaining
            ));
        }
        Ok(())
    }

    /// This Core goes on: its agents are offered again.
    pub(crate) fn update_did_not_happen(&self) {
        {
            let mut inner = self.runs();
            inner.updating = false;
            for c in &mut inner.clients {
                c.quitting = c.quitting.filter(|r| *r != StopReason::Update);
            }
        }
        self.runs.kick();
    }

    /// `sessions.continue`.
    pub(crate) async fn sessions_continue(&self, id: &str) -> ApiResult {
        let session = self.session(id)?;
        if session.state != SessionState::WaitingOnMe
            || session.waiting_reason != Some(WaitingReason::Interrupted)
        {
            return Err(conflict("the agent was not interrupted"));
        }
        // The owner was told what may still run, and wants it all the same.
        let held = self.runs().slot(id).held.take();
        if held.is_some() {
            let _ = self.update_session(id, |s| {
                s.tmux_target.clear();
                s.failure_reason = None;
                true
            });
        }
        if !self
            .restart_run(
                id,
                Some(
                    "You were interrupted. Check what is already done, then continue.".to_string(),
                ),
            )
            .await
        {
            let why = self.session(id).ok().and_then(|s| s.failure_reason);
            return Err(conflict(why.unwrap_or_else(|| {
                "the agent could not be started again; it is still interrupted".into()
            })));
        }
        let active = self.active_state(&self.session(id)?);
        to_value(&self.update_session(id, |s| {
            if s.waiting_reason != Some(WaitingReason::Interrupted) {
                return false;
            }
            s.state = active;
            s.waiting_reason = None;
            true
        })?)
    }

    // ---- what the rest of the engine asks for ----

    /// Restarts the CLI with its conversation, in the same terminal when one is live, and `prompt`
    /// as its next message. The launch is built and stored before the running CLI is told to
    /// stop. False when it could not be built (the owner has then been told why); a running agent
    /// is left alone in that case.
    pub(crate) async fn restart_run(&self, id: &str, prompt: Option<String>) -> bool {
        let Ok(_busy) = self.wait_until_free(id).await else {
            return false;
        };
        // The owner wants it to go on, so its terminal may be opened again.
        self.runs().slot(id).closed_by = None;
        let Ok(session) = self.session(id) else {
            return false;
        };
        // Whatever the restart is for, it is the moment to close hosts that were open for one
        // call; the ones an approval just opened stay.
        self.keeping_once.lock().unwrap().insert(id.to_string());
        self.close_spent_hosts_now(&session).await;
        let outcome = self.resume_with(id, false, prompt).await;
        self.keeping_once.lock().unwrap().remove(id);
        let Err(e) = outcome else {
            return true;
        };
        let running = self.runs().slot(id).run.is_some();
        if matches!(e, ResumeFailure::Fail(_)) && !running {
            self.fail_session(id, e.reason());
        } else {
            self.notice(
                NoticeKind::AgentFailed,
                &session,
                "could not restart the agent",
                e.reason(),
            );
        }
        false
    }

    /// Stops the session's CLI, withdraws a waiting launch (except for `runs.stop_all`), and
    /// returns when the process is gone.
    pub(crate) async fn stop_run(&self, id: &str, cause: StopCause) -> Result<(), RpcError> {
        let mut changes = self.runs.changed.subscribe();
        let target = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            if !matches!(cause, StopCause::All(_)) {
                slot.offer = None;
            }
            if cause == StopCause::Ended {
                slot.prompt = None;
            }
            slot.run.as_mut().map(|run| {
                run.stop = Some(cause);
                (run.record.run_id.clone(), run.conn.clone())
            })
        };
        let Some((run_id, conn)) = target else {
            self.slot_changed(id);
            if cause == StopCause::Ended {
                self.sweep_leftovers(id, None).await;
            }
            return Ok(());
        };
        match conn {
            Some(conn) => {
                conn.notify(method::RUN_STOP, json!({}));
            }
            // Nobody is there to stop it properly.
            None => self.end_left_behind(id, &run_id),
        }
        let gone = async {
            loop {
                {
                    let inner = self.runs();
                    let run = inner.slots.get(id).and_then(|s| s.run.as_ref());
                    if run.is_none_or(|r| r.record.run_id != run_id) {
                        return;
                    }
                }
                if changes.changed().await.is_err() {
                    return;
                }
            }
        };
        if tokio::time::timeout(STOP_LIMIT, gone).await.is_err() {
            // What the stop was for does not happen, so the agent goes on: how it ends later is
            // judged by that end. Only a stop of everything (quit, update) still counts then.
            let mut inner = self.runs();
            if let Some(run) = inner.slot(id).run.as_mut() {
                if run.record.run_id == run_id && run.stop == Some(cause) {
                    run.stop = run.stop.filter(|c| matches!(c, StopCause::All(_)));
                }
            }
            return Err(conflict(
                "the agent is still running; try again in a moment",
            ));
        }
        if cause == StopCause::Ended {
            self.sweep_leftovers(id, None).await;
        }
        Ok(())
    }

    /// The `yard run` of this run is gone. Ends its CLI if it is still there and provably the
    /// session's, then records the run as over.
    fn end_left_behind(&self, id: &str, run_id: &str) {
        let process = {
            let mut inner = self.runs();
            let Some(run) = inner
                .slot(id)
                .run
                .as_mut()
                .filter(|r| r.record.run_id == run_id && !r.ending)
            else {
                return;
            };
            run.ending = true;
            run.record.process.filter(|_| run.record.proven)
        };
        let (engine, id, run_id) = (self.arc(), id.to_string(), run_id.to_string());
        tokio::spawn(async move {
            if let Some(process) = process {
                if !process.end(Duration::from_secs(5)).await {
                    tracing::warn!(session = %id, "a left-behind agent process did not end");
                }
            }
            let run = {
                let mut inner = engine.runs();
                let slot = inner.slot(&id);
                match &slot.run {
                    Some(r) if r.record.run_id == run_id => slot.run.take(),
                    _ => return,
                }
            };
            let exit = RunExit {
                exit_code: None,
                signal: None,
                cause: ExitCause::Stopped,
            };
            engine.run_over(&id, &run_id, run, exit);
        });
    }

    /// The end of a connection on Core's own socket.
    pub(crate) fn connection_ended(&self, conn: &Conn, core_is_stopping: bool) {
        let mut freed = Vec::new();
        {
            let mut inner = self.runs();
            inner.clients.retain(|c| c.conn.id != conn.id);
            for (id, slot) in &mut inner.slots {
                if let Some(run) = &mut slot.run {
                    if run.conn.as_ref().is_some_and(|c| c.id == conn.id) {
                        run.conn = None;
                        // When Core itself stops, the next Core decides.
                        run.lost = (!core_is_stopping).then(Instant::now);
                    }
                }
                if let Some(offer) = &mut slot.offer {
                    if offer.reserved.is_some_and(|r| r.conn == conn.id) {
                        freed.push(id.clone());
                    }
                    offer.reserved = offer.reserved.filter(|r| r.conn != conn.id);
                    offer.announced = offer.announced.filter(|(c, _)| *c != conn.id);
                }
                slot.claimer = slot.claimer.filter(|r| r.conn != conn.id);
                slot.waiting_conn = slot.waiting_conn.filter(|c| *c != conn.id);
                slot.closed_by = slot.closed_by.filter(|c| *c != conn.id);
            }
        }
        if !core_is_stopping {
            for id in freed {
                self.slot_changed(&id);
            }
        }
        self.runs.kick();
    }

    /// The session is over for good.
    pub(crate) fn forget_run(&self, id: &str) {
        self.runs().slots.remove(id);
        let _ = std::fs::remove_file(self.record_path(id));
    }

    // ---- after a Core start ----

    /// Reads the stored run of a session into its slot. Every session is loaded this way before
    /// any of them is picked up (`recover_run`): while an agent socket stands open, a process of
    /// a run Core has not read yet would be known by nothing but the mark in its environment.
    pub(crate) fn load_run(&self, session: &Session) {
        let id = session.id.as_str();
        let record = self.load_record(id).unwrap_or_default();
        let mut inner = self.runs();
        let slot = inner.slot(id);
        slot.generation = record.generation;
        slot.turn_open = record.turn_open;
        slot.prompt = record.prompt;
        slot.run = record.run.map(|record| Run {
            conn: None,
            lost: Some(Instant::now()),
            claimed: Instant::now(),
            started: None,
            // It is not known to be new, so nothing is concluded from its silence.
            heard: true,
            restarting: false,
            stop: None,
            ending: false,
            record,
        });
    }

    /// Picks a session up after Core started (its run was read by `load_run`): a run it had may
    /// be adopted for a while; without one the agent was cut off.
    pub(crate) fn recover_run(&self, session: &Session) {
        let id = session.id.as_str();
        // An earlier version ran it in tmux, and it was ended before this (`end_old_tmux`).
        let from_tmux = !session.tmux_target.is_empty();
        let had_run = self.runs().slots.get(id).is_some_and(|s| s.run.is_some());
        if had_run {
            // The agent goes on using its socket while its run is adopted.
            if session.host == LOCAL_HOST {
                if let Err(e) = self.open_agent_socket(id) {
                    tracing::warn!(session = id, "agent socket not recreated: {e}");
                }
            }
            return;
        }
        if session.terminal != TerminalStatus::None && session.terminal != TerminalStatus::Wanted {
            self.interrupted(id, InterruptionCause::Unknown);
        } else if from_tmux {
            self.interrupted(id, InterruptionCause::Update);
            match self.old_agent_remains(session) {
                Some(why) => self.hold(session, &why),
                None => {
                    let _ = self.update_session(id, |s| {
                        if s.host == LOCAL_HOST {
                            s.tmux_target.clear();
                        } // else its Runner has to say so first (`settle_old_agent_of_host`)
                        s.failure_reason = None; // of an earlier start
                        true
                    });
                }
            }
        }
        self.slot_changed(id);
        // No run waits to be adopted, so whatever carries the session's mark is a leftover.
        let (engine, id) = (self.arc(), id.to_string());
        tokio::spawn(async move { engine.sweep_leftovers(&id, None).await });
    }

    /// Two agents in one conversation would spoil it, so nothing starts by itself.
    fn hold(&self, session: &Session, why: &str) {
        let why = format!(
            "The agent may still run in the terminal that the earlier version of Switchyard gave \
             it ({why}). End it there, then press Continue."
        );
        self.runs().slot(&session.id).held = Some(why.clone());
        // The gate is partly known from the state that changes here.
        let gated = self.plan_gated(session);
        let _ = self.update_session(&session.id, |s| {
            s.plan_first |= gated;
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(WaitingReason::Interrupted);
            s.failure_reason = Some(why.clone());
            true
        });
        self.notice(
            NoticeKind::AgentFailed,
            session,
            "the agent was not continued",
            &why,
        );
    }

    // ---- the loop ----

    /// Runs whose `yard run` did not come back.
    fn settle_lost_runs(&self) {
        let lost: Vec<(String, RunRecord, Duration)> = self
            .runs()
            .slots
            .iter()
            .filter_map(|(id, s)| {
                let run = s.run.as_ref().filter(|r| !r.ending)?;
                let since = run.lost?.elapsed();
                (since >= self.cfg.adopt_window).then(|| (id.clone(), run.record.clone(), since))
            })
            .collect();
        for (id, run, since) in lost {
            let there = |p: Option<ProcId>| p.is_some_and(|p| p.alive());
            // Both are there and will find each other again; the agent's work is not thrown away
            // because a computer is slow.
            if there(run.process) && there(run.yard) && since < LOST_BUT_ALIVE {
                continue;
            }
            self.end_left_behind(&id, &run.run_id);
        }
    }

    /// Asks clients to open terminals for launches that wait for one, and brings back agents
    /// that have no run: the one on screen first, then those that were working, then the most
    /// recently used, two at a time.
    async fn start_waiting_agents(&self) {
        let waits = {
            let inner = self.runs();
            inner.clients.is_empty() || inner.updating
        };
        if waits {
            return;
        }
        self.announce_offers();
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        let now = self.now();
        let busy = self.resuming.lock().unwrap().clone();
        let (mut waiting, free) = {
            let inner = self.runs();
            let starting = inner
                .slots
                .values()
                .filter(|s| match (&s.run, &s.offer) {
                    (Some(r), _) => {
                        r.record.resumed && !r.heard && r.claimed.elapsed() < START_SLOT
                    }
                    (None, Some(o)) => o.options.resume.is_some() && o.made.elapsed() < START_SLOT,
                    _ => false,
                })
                .count();
            let waiting: Vec<(bool, bool, DateTime<Utc>, Session)> = sessions
                .into_iter()
                .filter(|s| is_live(s.state) && !busy.contains(&s.id))
                .filter_map(|s| {
                    let hosts: Vec<&Client> = inner
                        .clients
                        .iter()
                        .filter(|c| inner.usable(c, &s.id))
                        .collect();
                    if hosts.is_empty() {
                        return None;
                    }
                    if let Some(slot) = inner.slots.get(&s.id) {
                        let idle = slot.run.is_none()
                            && slot.offer.is_none()
                            && slot.claimer.is_none_or(|c| c.until < Instant::now())
                            && slot.waiting_conn.is_none()
                            && slot.held.is_none()
                            && slot.next_try.is_none_or(|t| t < Instant::now());
                        if !idle {
                            return None;
                        }
                    }
                    let on_screen = hosts
                        .iter()
                        .any(|c| c.on_screen.as_deref() == Some(s.id.as_str()));
                    let used = s.last_event_at.unwrap_or(s.created_at).max(s.created_at);
                    let asleep = now - used > chrono::Duration::days(ASLEEP_AFTER_DAYS);
                    let was_working = s.interruption.as_ref().is_some_and(|i| i.was_working);
                    (!asleep).then_some((on_screen, was_working, used, s))
                })
                .collect();
            (waiting, STARTS_AT_ONCE.saturating_sub(starting))
        };
        waiting.retain(|(.., s)| self.host_connected(&s.host));
        waiting.sort_by_key(|(on_screen, was_working, used, _)| {
            std::cmp::Reverse((*on_screen, *was_working, *used))
        });
        for (.., s) in waiting.into_iter().take(free) {
            self.runs().slot(&s.id).next_try = Some(Instant::now() + TRY_AGAIN);
            self.resume_or_fail(&s.id).await;
        }
        self.announce_offers();
    }

    fn announce_offers(&self) {
        let mut inner = self.runs();
        // In the order they were made: the agent on screen first.
        let mut waiting: Vec<(Instant, String)> = inner
            .slots
            .iter()
            .filter(|(_, s)| {
                s.run.is_none()
                    && s.offer.as_ref().is_some_and(|o| {
                        o.reserved.is_none_or(|r| r.until < Instant::now())
                            && o.announced.is_none_or(|(_, at)| at.elapsed() > CLAIM_WAIT)
                    })
            })
            .filter_map(|(id, s)| Some((s.offer.as_ref()?.made, id.clone())))
            .collect();
        waiting.sort();
        for (_, id) in waiting {
            let before = inner.slots[&id]
                .offer
                .as_ref()
                .and_then(|o| o.announced)
                .map(|(c, _)| c);
            let mut clients: Vec<(bool, bool, u64)> = inner
                .clients
                .iter()
                .filter(|c| inner.usable(c, &id))
                .map(|c| {
                    let on_screen = c.on_screen.as_deref() == Some(id.as_str());
                    (before == Some(c.conn.id), !on_screen, c.conn.id)
                })
                .collect();
            // Not the one that did not answer, if there is another; then where it is on screen.
            clients.sort_unstable();
            let event = Event::TerminalWanted {
                session_id: id.clone(),
            };
            let asked = clients
                .into_iter()
                .find(|(.., conn)| self.bus.publish_to(*conn, &event));
            let expired = asked.is_none()
                && inner.slots[&id]
                    .offer
                    .as_ref()
                    .is_some_and(|o| o.reserved.is_some());
            if let Some(offer) = inner.slot(&id).offer.as_mut() {
                offer.reserved = None;
                if let Some((.., conn)) = asked {
                    offer.announced = Some((conn, Instant::now()));
                }
            }
            if asked.is_some() || expired {
                drop(inner);
                self.show_terminal(&id, TerminalStatus::Wanted);
                inner = self.runs();
            }
        }
    }
}

pub(super) async fn runs_loop(engine: Arc<Engine>) {
    let mut changes = engine.runs.changed.subscribe();
    loop {
        engine.settle_lost_runs();
        engine.start_waiting_agents().await;
        let _ = tokio::time::timeout(TICK, changes.changed()).await;
        // Several changes at once are looked at once.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
