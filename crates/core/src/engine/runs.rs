//! Runs: the CLI processes of agents that are started in a terminal by `yard run`
//! (docs/direct-terminal.md, docs/api.md "Direct terminal").
//!
//! Core never starts an agent itself. It *offers* a launch, built only from what it stored; a
//! `yard run` *claims* it, once, and from then on that connection is the run's connection. What
//! has to survive a Core restart (which run holds a session, whether a turn is open, a prompt
//! that has not reached the CLI yet) is kept in one small file per session, without the
//! environment of the launch.

use super::handover::{relocated, with_sentence, Remark};
use super::procs::{self, ProcId};
use super::sessions::{LaunchOptions, ResumeFailure};
use super::wind_down::Waiting;
use super::*;
use crate::dispatch::Conn;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use switchyard_proto::{
    method, AdoptRun, AgentKind, ClaimRun, ExitCause, Interruption, InterruptionCause, Launch,
    LaunchHelper, LaunchKind, MessageFate, NoticeKind, RegisterTerminal, RunExit, RunExited,
    RunStarted, StopAll, StopAllResult, StopPlan, StopReason, TerminalStatus, WaitingReason,
    LOCAL_HOST,
};

/// How long the terminal of a switch is kept for its next launch before its claim has come.
const KEPT_FOR_SWITCH: Duration = Duration::from_secs(60);
/// A claim waits this long for a switch to offer its launch; `yard run` gives up after 45 s.
const SWITCH_WAIT: Duration = Duration::from_secs(40);
/// How long Core waits for a run to end after asking `yard run` to stop it. Its own sequence
/// takes at most 8 s.
const STOP_LIMIT: Duration = Duration::from_secs(10);
/// A CLI that ends this soon after a resume could not be resumed.
const QUICK_EXIT: Duration = Duration::from_secs(10);
/// How long a launch is kept for the terminal it was made for (a restart, a take-over).
const RESERVED_FOR: Duration = Duration::from_secs(10);
/// A client that was asked to open a terminal and did not is passed over after this.
const CLAIM_WAIT: Duration = Duration::from_secs(15);
/// On a host two report a run's end: the Runner there, which knows what became of the message,
/// and the `yard run` here when its ssh ends. The first is waited for this long.
const HOSTS_WORD: Duration = Duration::from_secs(3);
/// In a switch that word says whether the CLI is gone, so it is waited for longer; still less than
/// the 10 s `yard run` gives its call.
const HOSTS_WORD_IN_A_SWITCH: Duration = Duration::from_secs(8);
/// `data.reason` of the error of `stop_for_switch` when the host has not said that its CLI is gone.
pub(super) const STOP_NOT_CONFIRMED: &str = "stop_not_confirmed";
/// What `sessions.continue` says to the agent.
pub(super) const CONTINUE_PROMPT: &str =
    "You were interrupted. Check what is already done, then continue.";
const MAY_NOT_HAVE_ARRIVED: &str = "Your last message may not have reached the agent. Look at the \
                                    conversation before you send it again.";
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
/// Counts changes to what an agent is started with that a newer Switchyard cannot serve any more.
/// Hooks of version 0 ask `yard` for a decision, and its refusal to answer would stop every call.
const RUN_VERSION: u32 = 1;
/// How often the loop looks when nothing changes (only to notice that time has passed).
const TICK: Duration = Duration::from_secs(1);

/// Why Core stops a run. It decides what is recorded when the run reports its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopCause {
    /// The session is over (finish, discard) or its folder moves: nothing is recorded.
    Ended,
    /// Another terminal takes the run over.
    TakeOver,
    /// The engine is switched: the terminal stays for the next launch, nothing is recorded.
    Switch,
    /// `runs.stop_all`.
    All(StopReason),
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

/// Set by `stop_for_switch`, gone with the next run.
#[derive(Clone, Copy)]
struct Switch {
    /// The terminal that was told to wait. No launch is ever built for its claim.
    conn: Option<u64>,
    /// Agents were stopped meanwhile: that terminal gets nothing.
    cancelled: bool,
}

struct Run {
    record: RunRecord,
    /// `None` while its `yard run` has no connection to Core.
    conn: Option<Conn>,
    lost: Option<Instant>,
    claimed: Instant,
    started: Option<Instant>,
    heard: bool,
    /// An event named this run, so its hooks always do.
    names_itself: bool,
    /// Core told it to restart; the next launch is offered.
    restarting: bool,
    stop: Option<StopCause>,
    /// Its left-behind CLI is being ended.
    ending: bool,
}

/// The part of a run that a restarted Core needs to know it again.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RunRecord {
    /// [`RUN_VERSION`] of the Core that built the launch.
    #[serde(default)]
    version: u32,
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
    /// The launch carried `helper.next_message`, and no turn has been heard since.
    #[serde(default)]
    message: bool,
    /// That message is [`CONTINUE_PROMPT`]: the owner never wrote it, so nothing is said of it.
    #[serde(default)]
    own_words: bool,
}

/// What of a switch of the engine outlives a run. No `Debug`: it holds the owner's words.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Carried {
    /// A text that goes with the instructions of every launch of its engine.
    #[serde(default)]
    pub note: Option<Note>,
    /// Words that came while the handover was still waiting: they follow it.
    #[serde(default)]
    pub own: Option<String>,
    #[serde(default)]
    pub remarks: Vec<Remark>,
    /// The remark of a switch that asks about gaps.
    #[serde(default)]
    pub asked: Option<String>,
    /// Gaps the owner went on with: they are not asked about again.
    #[serde(default)]
    pub accepted: Vec<String>,
    /// What a switch keeps until the record names the new engine.
    #[serde(default)]
    pub pending: Option<Pending>,
    /// A switch that waits for the end of a turn.
    #[serde(default)]
    pub waiting: Option<Waiting>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Note {
    pub agent: AgentKind,
    pub text: String,
    /// The engine has had a turn since.
    pub heard: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Pending {
    pub agent: AgentKind,
    pub text: String,
    /// It goes with the instructions, with no first message.
    pub quiet: bool,
    pub remarks: Vec<Remark>,
    pub accepted: Vec<String>,
}

impl std::fmt::Debug for Carried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Carried")
    }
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
    /// When the agent last took a message.
    #[serde(default)]
    submitted_at: Option<DateTime<Utc>>,
    /// The warning that the agent cannot be seen stays until `yard run` sees it again.
    #[serde(default)]
    until_seeing: bool,
    /// The next message of a resumed conversation, until the agent has taken it.
    #[serde(default)]
    prompt: Option<String>,
    /// The engine that message is for: a switch keeps it before the record changes. `None`: the
    /// working one.
    #[serde(default)]
    prompt_for: Option<AgentKind>,
    /// What the switches of engines left for later ones.
    #[serde(default)]
    carried: Carried,
    /// Nothing starts it again until the owner acts.
    #[serde(default)]
    left_stopped: bool,
    /// Its CLI ended well and the log is still to be read for a limit.
    #[serde(default)]
    unread_exit: bool,
}

#[derive(Default)]
struct Slot {
    generation: u64,
    offer: Option<Offer>,
    run: Option<Run>,
    /// Runs that are over, newest last: a late report about them changes nothing.
    ended: Vec<String>,
    turn_open: Option<bool>,
    submitted_at: Option<DateTime<Utc>>,
    until_seeing: bool,
    prompt: Option<String>,
    prompt_for: Option<AgentKind>,
    carried: Carried,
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
    left_stopped: bool,
    unread_exit: bool,
    switch: Option<Switch>,
    /// Counts the switches begun, so that a claim sees one that began while it waited.
    switches: u64,
    /// A run on a host that was stopped to switch, until the host's Runner reports its end.
    unconfirmed: Option<String>,
}

impl Slot {
    /// Words that followed a handover are the owner's words from then on.
    fn keep_own_words(&mut self) {
        if let Some(text) = self.carried.own.take() {
            self.carried.remarks.push(Remark {
                at: chrono::Utc::now(),
                text,
                undelivered: false,
            });
        }
    }

    /// The message of the last launch is not to be given again, nor said to be in doubt.
    fn forget_message(&mut self) -> bool {
        let of_run = self
            .run
            .as_mut()
            .is_some_and(|r| std::mem::take(&mut r.record.message));
        self.keep_own_words();
        self.prompt_for = None;
        self.prompt.take().is_some() || of_run
    }

    fn record(&self) -> Record {
        Record {
            folder: String::new(),
            generation: self.generation,
            run: self.run.as_ref().map(|r| r.record.clone()),
            turn_open: self.turn_open,
            submitted_at: self.submitted_at,
            until_seeing: self.until_seeing,
            prompt: self.prompt.clone(),
            prompt_for: self.prompt_for,
            carried: self.carried.clone(),
            left_stopped: self.left_stopped,
            unread_exit: self.unread_exit,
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
        if let Some(claimer) = self.claimer.filter(|c| c.until > Instant::now()) {
            return claimer.terminal;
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
        "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest" => {
            Some(true)
        }
        "Stop" | "Interrupt" | "StopFailure" => Some(false),
        _ => None,
    }
}

/// Where an unsent text could be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PromptLine {
    /// An app has the terminal and can be asked.
    App,
    /// No app's terminal: the owner's own, or no run at all.
    NoApps,
    /// It cannot be known now.
    Unknown,
}

pub(super) fn is_live(state: SessionState) -> bool {
    matches!(state, SessionState::Running | SessionState::WaitingOnMe)
}

impl Engine {
    fn runs(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.runs.inner.lock().unwrap()
    }

    /// The `yard run` of every live run, by session id, with its pid.
    pub(super) fn run_yards(&self) -> Vec<(String, u32)> {
        let yards: Vec<(String, ProcId)> = self
            .runs()
            .slots
            .iter()
            .filter_map(|(id, s)| Some((id.clone(), s.run.as_ref()?.record.yard?)))
            .collect();
        yards
            .into_iter()
            .filter(|(_, yard)| yard.alive())
            .map(|(id, yard)| (id, yard.pid))
            .collect()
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

    /// The blind warning of the session stays until its run sees again, not until any event.
    pub(super) fn set_until_seeing(&self, id: &str, on: bool) {
        let record = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            if slot.until_seeing == on {
                return;
            }
            slot.until_seeing = on;
            slot.record()
        };
        self.save_record(id, &record);
    }

    pub(super) fn is_until_seeing(&self, id: &str) -> bool {
        self.runs().slots.get(id).is_some_and(|s| s.until_seeing)
    }

    /// Is the agent between two turns? Unknown counts as no.
    pub(crate) fn turn_is_over(&self, id: &str) -> bool {
        self.runs().slots.get(id).and_then(|s| s.turn_open) == Some(false)
    }

    /// Every hook call of an agent goes through here: it is how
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
                let note = slot.carried.note.as_ref();
                let unheard = note.is_some_and(|note| !note.heard);
                if slot.turn_open != Some(open) || slot.prompt.is_some() || unheard {
                    slot.turn_open = Some(open);
                    slot.forget_message();
                    if let Some(note) = &mut slot.carried.note {
                        note.heard = true;
                    }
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

    /// Whether a hook event of this session belongs to a run that is over: then it changes
    /// nothing. Once the session has engines, one that names no run is late when the live run is
    /// known to name itself: a `yard run` from before 0.1.33 never does.
    pub(crate) fn is_late_event(&self, session: &Session, run_id: Option<&str>) -> bool {
        let mut inner = self.runs();
        let Some(slot) = inner.slots.get_mut(&session.id) else {
            return false;
        };
        match (run_id, &mut slot.run) {
            (Some(run_id), Some(run)) => {
                let its_own = run.record.run_id == run_id;
                run.names_itself |= its_own;
                !its_own
            }
            (Some(run_id), None) => slot.ended.iter().any(|ended| ended == run_id),
            (None, Some(run)) => run.names_itself && !session.engines.is_empty(),
            (None, None) => false,
        }
    }

    /// When the CLI that runs for this session now was started.
    pub(crate) fn run_started(&self, id: &str) -> Option<DateTime<Utc>> {
        let inner = self.runs.inner.lock().unwrap();
        let process = inner.slots.get(id)?.run.as_ref()?.record.process?;
        DateTime::from_timestamp_micros(i64::try_from(process.start).ok()?)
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

    /// Is there an app open that would give a new agent its terminal?
    pub(super) fn an_app_can_host(&self) -> bool {
        let inner = self.runs();
        let open = |c: &Client| c.quitting.is_none() && !c.conn.is_gone();
        !inner.updating && inner.clients.iter().any(open)
    }

    // ---- offering ----

    /// The last step of `launch_agent`: the launch is offered to whoever
    /// hosts the session's terminal.
    pub(crate) async fn offer_launch(
        &self,
        session: &Session,
        built: switchyard_workspace::launch::Launch,
        mut helper: Option<LaunchHelper>,
        options: &LaunchOptions,
    ) -> Result<(), String> {
        let switchyard_workspace::launch::Launch {
            mut argv,
            env: own,
            cwd,
        } = built;
        let mut env = own.clone();
        let added = own.clone();
        if session.host == LOCAL_HOST {
            if !cwd.is_dir() {
                return Err(format!("{} is not an existing directory", cwd.display()));
            }
            let name = argv.first().cloned().unwrap_or_default();
            let programs = self.cfg.programs.clone();
            // The owner's shell may have to be asked where the program is.
            let (program, whole) = tokio::task::spawn_blocking(move || {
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
                let env = programs.environment_for(&program, own);
                Ok::<_, String>((program, env))
            })
            .await
            .map_err(|e| e.to_string())??;
            argv[0] = program.to_string_lossy().into_owned();
            env = whole;
        } // else the Runner there adds the owner's environment and finds the program
          // The server is the same program as the screen.
        if let (Some(helper), Some(program)) = (&mut helper, argv.first()) {
            if let Some(own) = helper.argv.first_mut() {
                own.clone_from(program);
            }
        }
        // Named before the launch is offered, so that the hooks of this run say which run they
        // are from.
        let run_id = uuid::Uuid::new_v4().to_string();
        env.insert(
            switchyard_proto::rpc::RUN_ID_VARIABLE.to_string(),
            run_id.clone(),
        );
        let whole = (session.host == LOCAL_HOST).then(|| env.clone());
        self.agent_envs.started(&session.id, added, whole);
        self.account_at_start(&session.id);
        let replaced;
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
                    run_id,
                    generation: slot.generation,
                    kind: LaunchKind::Local,
                    argv,
                    env,
                    cwd: cwd.to_string_lossy().into_owned(),
                    stop: StopPlan::default(),
                    helper,
                },
                options: options.clone(),
                made: Instant::now(),
                reserved,
                announced: None,
            });
            slot.next_try = None;
            // Every launch that gets here was asked for.
            slot.left_stopped = false;
            slot.unread_exit = false;
            // What waited after it did not arrive, and another message takes its place. (That
            // of a run that is still there is judged when the run ends.)
            // A waiting handover goes out, maybe with words after it: it stays kept as it is.
            let handed_on = slot.prompt_for == Some(session.agent)
                && slot.prompt.as_deref().is_some_and(|kept| {
                    let first = options.first_prompt.as_deref();
                    first.is_some_and(|first| first.starts_with(kept))
                });
            replaced = !handed_on
                && session.agent == AgentKind::Opencode
                && slot.run.is_none()
                && slot.prompt.as_deref().is_some_and(|kept| {
                    kept != CONTINUE_PROMPT && options.first_prompt.as_deref() != Some(kept)
                });
            if !handed_on {
                // Only the message for a resumed conversation can get lost: the first prompt of a
                // new one is in the stored request. Those of graduating (`keep_prompt`) and of a
                // switch are in neither.
                let before = slot.prompt.clone();
                slot.prompt = match options.resume {
                    Some(_) => options.first_prompt.clone(),
                    None => slot
                        .prompt
                        .take()
                        .filter(|kept| options.first_prompt.as_ref() == Some(kept)),
                };
                if slot.prompt != before {
                    slot.prompt_for = None;
                }
            }
            slot.run.as_mut().and_then(|run| {
                run.restarting = true;
                Some((run.conn.clone()?, run.record.generation))
            })
        };
        self.slot_changed(&session.id);
        // Any launch ends a switch that only waits for the owner.
        self.drop_waiting_switch(&session.id);
        if replaced {
            self.say_message_in_doubt(&session.id);
        }
        if let Some((conn, generation)) = restart {
            // If it cannot be told, its connection is ending, and the offer goes to another. The
            // run may end by itself meanwhile: the next one must not take this for its own.
            conn.notify(method::RUN_RESTART, json!({"generation": generation}));
        }
        Ok(())
    }

    /// A message for a conversation that does not exist yet and is in no stored request: the
    /// next start finds it here, also after a restart of Core.
    pub(crate) fn keep_prompt(&self, id: &str, prompt: &str) {
        self.keep_message(id, None, prompt);
    }

    /// The first message of an engine that takes over, kept from before the record names it.
    pub(super) fn keep_prompt_for(&self, id: &str, agent: AgentKind, text: &str) {
        self.keep_message(id, Some(agent), text);
    }

    fn keep_message(&self, id: &str, agent: Option<AgentKind>, text: &str) {
        self.change_record(id, |slot| {
            // Words that waited behind the handover of this engine wait behind the new one.
            if agent.is_none() || slot.prompt_for != agent {
                slot.keep_own_words();
            }
            slot.prompt = Some(text.to_string());
            slot.prompt_for = agent;
        });
    }

    fn change_record<T>(&self, id: &str, change: impl FnOnce(&mut Slot) -> T) -> T {
        let (result, record) = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            (change(slot), slot.record())
        };
        self.save_record(id, &record);
        result
    }

    /// A restart of Core must not forget it: without it no app can say whether its prompt line
    /// is empty.
    pub(super) fn keep_submitted(&self, id: &str, at: DateTime<Utc>) {
        if self.kept_submitted(id) == Some(at) {
            return;
        }
        self.change_record(id, |slot| slot.submitted_at = Some(at));
    }

    pub(super) fn kept_submitted(&self, id: &str) -> Option<DateTime<Utc>> {
        self.runs().slots.get(id).and_then(|s| s.submitted_at)
    }

    pub(super) fn keep_waiting(&self, id: &str, waiting: Option<Waiting>) {
        if waiting.is_none() && self.carried(id).waiting.is_none() {
            return;
        }
        self.change_record(id, |slot| slot.carried.waiting = waiting);
    }

    /// Changes the switch that waits, when one does.
    pub(super) fn change_waiting(&self, id: &str, change: impl FnOnce(&mut Waiting)) {
        if self.carried(id).waiting.is_none() {
            return;
        }
        self.change_record(id, |slot| {
            if let Some(waiting) = &mut slot.carried.waiting {
                change(waiting);
            }
        });
    }

    pub(super) fn carried(&self, id: &str) -> Carried {
        let inner = self.runs();
        inner
            .slots
            .get(id)
            .map(|slot| slot.carried.clone())
            .unwrap_or_default()
    }

    /// Words for an engine whose handover still waits: kept to follow it. Gives all that are kept.
    pub(super) fn join_own_words(&self, id: &str, words: Option<String>) -> Option<String> {
        let Some(words) = words else {
            return self.carried(id).own;
        };
        self.change_record(id, |slot| {
            let own = &mut slot.carried.own;
            match own {
                Some(there) if *there == words => {}
                Some(there) => *there = format!("{there}\n\n{words}"),
                None => *own = Some(words),
            }
            own.clone()
        })
    }

    pub(super) fn forget_asked_remark(&self, id: &str) {
        self.switches.asked.lock().unwrap().remove(id);
        if self.carried(id).asked.is_some() {
            self.change_record(id, |slot| slot.carried.asked = None);
        }
    }

    pub(super) fn keep_asked_remark(&self, id: &str, remark: Option<String>) {
        if remark.is_some() {
            self.change_record(id, |slot| slot.carried.asked = remark);
        }
    }

    /// The folder of the agent moved: what waits for its engine names the history where it is
    /// now, and a waiting handover says that the folder moved.
    pub(super) fn move_kept_texts(&self, id: &str, folder: &str, sentence: &str) {
        self.change_record(id, |slot| {
            if let (Some(_), Some(text)) = (slot.prompt_for, &mut slot.prompt) {
                *text = with_sentence(&relocated(text, id, folder), sentence);
            }
            if let Some(note) = &mut slot.carried.note {
                note.text = relocated(&note.text, id, folder);
            }
        });
    }

    /// Whether anything was ever stored about runs of this session.
    pub(super) fn has_run_record(&self, id: &str) -> bool {
        self.record_path(id).exists()
    }

    /// Kept for a switch, beside what the engine before still waits for.
    pub(super) fn keep_pending(&self, id: &str, pending: Pending) {
        self.change_record(id, |slot| slot.carried.pending = Some(pending));
    }

    /// The record of the session changed: what was pending is what is kept now.
    pub(super) fn take_up_pending(&self, id: &str, agent: AgentKind) {
        self.change_record(id, |slot| {
            let Some(pending) = slot.carried.pending.take_if(|p| p.agent == agent) else {
                slot.carried.pending = None;
                return;
            };
            slot.forget_message();
            // The turns of the engine before say nothing of this one's.
            slot.turn_open = None;
            slot.carried.remarks = pending.remarks;
            slot.carried.accepted = pending.accepted;
            slot.carried.asked = None;
            slot.carried.note = None;
            if pending.quiet {
                slot.carried.note = Some(Note {
                    agent,
                    text: pending.text,
                    heard: false,
                });
            } else {
                slot.prompt = Some(pending.text);
                slot.prompt_for = Some(agent);
            }
        });
    }

    /// The session is over, but may be taken up again: what a switch left stays.
    pub(crate) fn close_run(&self, id: &str) {
        let slot = self.runs().slots.remove(id);
        let _ = std::fs::remove_file(self.record_path(id));
        let Some(slot) = slot else {
            return;
        };
        if slot.prompt_for.is_none() && slot.carried == Carried::default() {
            return;
        }
        self.change_record(id, |new| {
            new.generation = slot.generation;
            new.prompt = slot.prompt.filter(|_| slot.prompt_for.is_some());
            new.prompt_for = slot.prompt_for;
            new.carried = slot.carried;
        });
    }

    /// The message of the last launch is not to be given again.
    pub(crate) fn forget_prompt(&self, id: &str) {
        let record = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            slot.forget_message().then(|| slot.record())
        };
        if let Some(record) = record {
            self.save_record(id, &record);
        }
    }

    /// What is kept for the session's engine: the text, and whether it is of a switch.
    fn kept_message(&self, id: &str) -> Option<(String, bool)> {
        let agent = self.session(id).ok()?.agent;
        let inner = self.runs();
        let slot = inner.slots.get(id)?;
        let text = slot.prompt.clone()?;
        let mine = slot.prompt_for.is_none_or(|of| of == agent);
        mine.then(|| (text, slot.prompt_for.is_some()))
    }

    /// A prompt that was offered to the session's conversation and never reached it.
    pub(crate) fn undelivered_prompt(&self, id: &str) -> Option<String> {
        self.kept_message(id).map(|(text, _)| text)
    }

    /// The first message of the handover that the session's engine has not had yet.
    pub(super) fn kept_handover(&self, id: &str) -> Option<String> {
        let (text, switched) = self.kept_message(id)?;
        switched.then_some(text)
    }

    pub(super) fn kept_note(&self, id: &str) -> Option<Note> {
        let agent = self.session(id).ok()?.agent;
        self.carried(id).note.filter(|note| note.agent == agent)
    }

    // ---- the methods ----

    pub(crate) async fn runs_call(&self, conn: &Conn, call: Call) -> ApiResult {
        match call {
            Call::RunsClaim(p) => self.runs_claim(conn, p).await,
            Call::RunsStarted(p) => self.runs_started(Some(conn), p, None).await,
            Call::RunsExited(p) => {
                self.wait_for_the_hosts_word(&p).await;
                self.runs_exited(p)
            }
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
            SessionState::Failed => format!(
                "nothing to start: the agent failed ({}). Retry it first",
                s.failure_reason.as_deref().unwrap_or("no reason recorded")
            ),
            _ => {
                let inner = self.runs();
                let slot = inner.slots.get(&s.id)?;
                if slot.left_stopped || slot.unread_exit {
                    "nothing to start yet: the agent was left stopped".to_string()
                } else {
                    format!("nothing to start yet: {}", slot.held.as_ref()?)
                }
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
        self.not_of_another_run(&id)?;
        let result = self.claim(conn, p).await;
        if result.is_err() {
            let terminal = {
                let mut inner = self.runs();
                let slot = inner.slot(&id);
                slot.claimer = slot.claimer.filter(|c| c.conn != conn.id);
                // Its claim is answered: nothing waits there any more.
                if let Some(switch) = &mut slot.switch {
                    switch.conn = switch.conn.filter(|c| *c != conn.id);
                }
                slot.terminal()
            };
            self.show_terminal(&id, terminal);
            self.runs.kick();
        }
        result
    }

    /// A claim that meets a switch of the engine gets the launch the switch offers, or nothing:
    /// building one here could start the engine that was just stopped.
    async fn wait_for_the_switch(
        &self,
        conn: &Conn,
        id: &str,
        switches: u64,
    ) -> Result<(), RpcError> {
        let held = self.resuming.lock().unwrap().contains(id);
        {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            let told = slot.switch.is_some_and(|s| s.conn == Some(conn.id));
            if !(told || slot.switches != switches || held && slot.switch.is_some()) {
                return Ok(());
            }
        }
        let free = tokio::time::timeout(SWITCH_WAIT, self.wait_until_free(id)).await;
        if !matches!(free, Ok(Ok(_))) {
            return Err(conflict(
                "the agent's engine is still being switched; try again in a moment",
            ));
        }
        let mut inner = self.runs();
        let slot = inner.slot(id);
        let cancelled = slot
            .switch
            .is_some_and(|s| s.cancelled && s.conn == Some(conn.id));
        if conn.is_gone() || cancelled || (slot.run.is_none() && slot.offer.is_none()) {
            return Err(conflict(
                "nothing to start: the agent was stopped to switch its engine",
            ));
        }
        Ok(())
    }

    async fn claim(&self, conn: &Conn, p: ClaimRun) -> ApiResult {
        enum Next {
            Take(Box<Launch>),
            StopFirst,
            Build(Option<LaunchOptions>),
        }
        let id = p.session_id.as_str();
        let switches = self.runs().slot(id).switches;
        // Each round removes one obstacle: a run that holds the session, then a missing offer.
        for _ in 0..4 {
            self.wait_for_the_switch(conn, id, switches).await?;
            if self.runs().updating {
                return Err(conflict(
                    "Switchyard is being updated; its agents come back afterwards",
                ));
            }
            let session = self.session(id)?;
            self.settle_old_agent_of_host(&session)?;
            let yard = conn.peer_pid.and_then(ProcId::of);
            // A run that makes way without a word of its end may have had a message.
            let mut unheard = false;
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
                        unheard = old.record.message && !old.record.own_words;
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
                            slot.switch = None;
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
                                    version: RUN_VERSION,
                                    run_id: offer.launch.run_id.clone(),
                                    generation: offer.launch.generation,
                                    client_id: p.client_id.clone(),
                                    hosted,
                                    process: None,
                                    proven: false,
                                    yard,
                                    resumed: offer.options.resume.is_some(),
                                    message: offer
                                        .launch
                                        .helper
                                        .as_ref()
                                        .is_some_and(|h| h.next_message.is_some()),
                                    own_words: offer.options.first_prompt.as_deref()
                                        == Some(CONTINUE_PROMPT),
                                },
                                conn: (!gone).then(|| conn.clone()),
                                lost: gone.then(Instant::now),
                                claimed: Instant::now(),
                                started: None,
                                heard: false,
                                names_itself: false,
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
            if unheard {
                self.say_message_in_doubt(id);
            }
            match next {
                Next::Take(launch) => {
                    self.slot_changed(id);
                    return self.hand_over(&session, *launch).await;
                }
                Next::StopFirst => self.stop_run(id, StopCause::TakeOver).await?,
                Next::Build(options) => self.build_for_claim(id, options, switches).await?,
            }
        }
        Err(conflict("the agent is busy; try again in a moment"))
    }

    /// Builds the launch a claim asks for when none waits (an agent that sleeps, one that was
    /// stopped to be taken over), or one that has waited too long.
    async fn build_for_claim(
        &self,
        id: &str,
        stale: Option<LaunchOptions>,
        switches: u64,
    ) -> Result<(), RpcError> {
        let _busy = self.wait_until_free(id).await?;
        // A switch ran while we waited: what it offers is what there is (`wait_for_the_switch`).
        if self.runs().slot(id).switches != switches {
            return Ok(());
        }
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
        // Unpacking takes longer than a claim may: it goes on by itself.
        if stale.is_none() && self.unpacks_on_retry(&session, false) {
            self.retry_in_background(id, false)?;
            return Err(conflict(
                "the agent is getting its log bundle; it starts when that is done",
            ));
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
            // The Runner may have been replaced since the launch was built, and one that does
            // not know the helper would drop it.
            if launch.helper.is_some() && !self.runner_starts_opencode(&session.host) {
                return Err(conflict(super::opencode::UPDATE_FOR_OPENCODE));
            }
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
                helper: None,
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
            } else {
                // A CLI that starts there means that the Runner has ended the ones before.
                inner.slot(&id).unconfirmed = None;
            }
        }
        // What the run before this one asked or could not see is over before anybody hears that
        // this one runs.
        self.forget_blind(&id);
        self.note_run_started(&id);
        self.slot_changed(&id);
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
        self.end_questions(id);
        self.forget_blind(id);
        // Finish, Stop, Quit and an engine that ends by itself all end a switch that waits.
        if run.as_ref().and_then(|r| r.stop) != Some(StopCause::Switch) {
            self.drop_finishing(id);
        }
        let mut in_doubt = false;
        // A switch that this Core knows nothing of.
        let forgotten = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            let unknown = slot.switch.is_none();
            slot.left_stopped
                && run.as_ref().is_none_or(|r| match r.stop {
                    None => true,
                    Some(StopCause::TakeOver | StopCause::All(_)) => unknown,
                    Some(StopCause::Ended | StopCause::Switch) => false,
                })
        };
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
                (Some(r), ExitCause::Connection) if r.stop != Some(StopCause::Switch) => {
                    r.conn.as_ref().map(|c| c.id)
                }
                _ => None,
            };
            // The terminal has some seconds to claim the launch it was restarted for.
            if let Some(r) = slot.offer.as_mut().and_then(|o| o.reserved.as_mut()) {
                r.until = Instant::now() + RESERVED_FOR;
            }
            let offered = slot.offer.is_some();
            // What is kept is a newer launch's, also when that launch is gone again.
            let newer = offered
                || run
                    .as_ref()
                    .is_some_and(|r| slot.generation > r.record.generation);
            // A message of a run that is stopped to switch is kept as it is.
            let message = run.as_ref().is_some_and(|r| {
                r.record.message && !matches!(r.stop, Some(StopCause::Ended | StopCause::Switch))
            });
            // Sent twice or lost are both worse than asked about: only a message that is known
            // not to have arrived is kept. After a newer launch, what is kept is that one's.
            if message {
                match exit.next_message {
                    Some(MessageFate::Taken) => {}
                    Some(MessageFate::NotSent) if !newer => {}
                    // A handover stays kept, and goes again: nothing is in doubt.
                    _ if slot.prompt_for.is_some() => {}
                    _ => in_doubt = run.as_ref().is_some_and(|r| !r.record.own_words),
                }
                let kept =
                    slot.prompt_for.is_some() && exit.next_message != Some(MessageFate::Taken);
                if !newer && !kept && exit.next_message != Some(MessageFate::NotSent) {
                    slot.forget_message();
                }
            }
            offered
        };
        if in_doubt {
            self.say_message_in_doubt(id);
        }
        let stop = run.as_ref().and_then(|r| r.stop);
        let quick = run.as_ref().is_some_and(|r| {
            r.record.resumed && r.started.unwrap_or(r.claimed).elapsed() < QUICK_EXIT
        });
        let heard = run.as_ref().is_some_and(|r| r.heard);
        match (stop, exit.cause) {
            // Asked for by Core, or the next launch already waits with what the owner said.
            (Some(StopCause::Ended | StopCause::Switch), _) => {}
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
        if forgotten {
            self.show_left_stopped(id);
        }
        self.slot_changed(id);
        // `stop_run` waits for the sweep itself; a waiting launch is swept for when it is claimed.
        if !offered && !matches!(stop, Some(StopCause::Ended | StopCause::Switch)) {
            let (engine, id) = (self.arc(), id.to_string());
            tokio::spawn(async move { engine.sweep_leftovers(&id, None).await });
        }
    }

    pub(super) fn say_message_in_doubt(&self, id: &str) {
        let Ok(session) = self.session(id) else {
            return;
        };
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::WaitingOnYou,
            title: session.name,
            body: MAY_NOT_HAVE_ARRIVED.into(),
            session_id: Some(session.id),
            connector: None,
            question_id: None,
        });
    }

    /// Holds the report of this side's `yard run` about a run on a host, so that the Runner's
    /// word counts: on the message, and in a switch on whether the CLI there is gone.
    async fn wait_for_the_hosts_word(&self, p: &RunExited) {
        if p.exit.next_message.is_some()
            || !self
                .session(&p.session_id)
                .is_ok_and(|s| s.host != LOCAL_HOST)
        {
            return;
        }
        let mut changes = self.runs.changed.subscribe();
        let asked = tokio::time::Instant::now();
        loop {
            // Looked at each time: a switch may begin while the report is held.
            let limit = {
                let inner = self.runs();
                let run = inner
                    .slots
                    .get(&p.session_id)
                    .and_then(|s| s.run.as_ref())
                    .filter(|r| r.record.run_id == p.run_id);
                match run {
                    Some(r) if r.stop == Some(StopCause::Switch) => HOSTS_WORD_IN_A_SWITCH,
                    Some(r) if r.record.message => HOSTS_WORD,
                    _ => return,
                }
            };
            let changed = tokio::time::timeout_at(asked + limit, changes.changed()).await;
            if !matches!(changed, Ok(Ok(()))) {
                return;
            }
        }
    }

    /// The host's Runner reports the end of a run.
    pub(crate) fn note_hosts_word(&self, p: &RunExited) {
        let mut inner = self.runs();
        let slot = inner.slot(&p.session_id);
        if slot.unconfirmed.as_ref() == Some(&p.run_id) {
            slot.unconfirmed = None;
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
        // Its socket too: another Core of this user may know the same session.
        let socket = self.cfg.socket_path.clone();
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
            self.cli_left(id);
        } else {
            self.fail_session(id, &format!("the agent {how}"));
        }
    }

    /// The CLI ended well: the agent is finished, unless a limit is why it left.
    fn cli_left(&self, id: &str) {
        let Ok(session) = self.session(id) else {
            return;
        };
        if self.limits.is_stopped(id) {
            // Starting it again would only meet the limit again.
            self.leave_stopped(id, true);
            self.show_left_stopped(id);
        } else if session.agent == AgentKind::Codex {
            // Nothing starts it again while its log is read.
            self.change_record(id, |slot| slot.unread_exit = true);
            self.look_at_codex_exit(session);
        } else {
            self.finish_quietly(id);
        }
    }

    fn look_at_codex_exit(&self, session: Session) {
        let engine = self.arc();
        let mut stopping = self.stop.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = engine.codex_left(&session) => {}
                _ = stopping.wait_for(|stopped| *stopped) => {}
            }
        });
    }

    async fn codex_left(&self, session: &Session) {
        let id = session.id.as_str();
        self.read_codex_log_of(session).await;
        // A switch or a finish begun meanwhile goes first.
        let Ok(_busy) = self.wait_until_free(id).await else {
            return;
        };
        let still_live = self
            .session(id)
            .is_ok_and(|s| is_live(s.state) && s.switching.is_none());
        // A launch that was asked for meanwhile is what counts.
        if !still_live || !self.runs().slot(id).unread_exit {
            return;
        }
        if self.limits.is_stopped(id) {
            self.leave_stopped(id, true);
            self.show_left_stopped(id);
        } else {
            self.finish_quietly(id);
        }
        self.change_record(id, |slot| slot.unread_exit = false);
    }

    /// Was the agent in the middle of something? `turn` is what its hooks said last.
    fn is_working(session: &Session, turn: Option<bool>) -> bool {
        turn.unwrap_or_else(|| {
            // No event is known: the stored state follows the events.
            session.agent_started && session.state != SessionState::WaitingOnMe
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
        // A run that Core lost with no word of its end comes here only.
        self.forget_blind(id);
        let was_working = {
            let turn = self.runs().slots.get(id).and_then(|s| s.turn_open);
            Self::is_working(&session, turn)
        };
        let _ = self.update_session(id, |s| {
            s.interruption = Some(Interruption {
                cause,
                was_working,
                at: self.now(),
            });
            if was_working && is_live(s.state) {
                s.state = SessionState::WaitingOnMe;
                s.waiting_reason = Some(WaitingReason::Interrupted);
            }
            true
        });
    }

    fn runs_adopt(&self, conn: &Conn, p: AdoptRun) -> ApiResult {
        self.not_of_another_run(&p.session_id)?;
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
            let lost = newer.then(|| slot.prompt.clone()).flatten();
            let run = slot
                .run
                .as_mut()
                .filter(|r| r.record.run_id == p.run_id && r.record.generation == p.generation)
                .ok_or_else(|| conflict("Core does not know this run"))?;
            if run.ending {
                return Err(conflict("this run is being ended"));
            }
            if run.record.version != RUN_VERSION {
                // `yard run` ends it, and it comes back with its conversation.
                run.stop = Some(StopCause::All(StopReason::Update));
                return Err(conflict(
                    "an earlier version of Switchyard started this agent; it is started again",
                ));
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
            let stop = run.stop.is_some_and(|c| c != StopCause::Switch);
            let restart = run.restarting;
            let hosted = run.record.hosted;
            match run.stop {
                // The CLI runs and nothing stops it: a switch before this Core did not happen.
                None => slot.left_stopped = false,
                // The terminal of a switch may be back on a new connection.
                Some(StopCause::Switch) => {
                    if let Some(switch) = &mut slot.switch {
                        switch.conn = Some(conn.id);
                    }
                    slot.claimer = Some(Reservation {
                        conn: conn.id,
                        until: Instant::now() + KEPT_FOR_SWITCH,
                        terminal: if hosted {
                            TerminalStatus::Live
                        } else {
                            TerminalStatus::Elsewhere
                        },
                    });
                }
                Some(_) => {}
            }
            (stop, restart, lost)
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
            tokio::spawn(async move {
                // Core stopped between building a launch and its start: the message in it goes on.
                if let Some(prompt) = lost {
                    engine.restart_run(&id, Some(prompt)).await;
                }
            });
        }
        empty()
    }

    /// A Runner says that a CLI still runs on its host (its link or it was gone). Yes only for
    /// the very run Core has for that session, which the dispatcher found on that host; whatever
    /// else is refused, the Runner stops. The run stays with the `yard run` of this side: what
    /// the host says about processes means nothing here.
    pub(crate) fn runs_adopt_on_host(&self, p: AdoptRun) -> ApiResult {
        let mut inner = self.runs();
        let run = inner.slots.get_mut(&p.session_id).and_then(|slot| {
            slot.run.as_mut().filter(|r| {
                r.record.run_id == p.run_id
                    && r.record.generation == p.generation
                    && !r.ending
                    && r.stop.is_none()
            })
        });
        let known = run.is_some_and(|run| {
            let current = run.record.version == RUN_VERSION;
            if !current {
                run.stop = Some(StopCause::All(StopReason::Update));
            }
            current
        });
        match known {
            true => empty(),
            false => Err(conflict("Core does not know this run")),
        }
    }

    /// Whose prompt line the agent's run has.
    pub(super) fn prompt_line(&self, id: &str) -> PromptLine {
        if self.terminal_of(id).is_some() {
            return PromptLine::App;
        }
        let inner = self.runs();
        match inner.slots.get(id).and_then(|s| s.run.as_ref()) {
            None => PromptLine::NoApps,
            Some(run) if run.conn.is_some() && run.record.client_id.is_none() => PromptLine::NoApps,
            // An app's that is not connected, or a run that is not adopted yet.
            Some(_) => PromptLine::Unknown,
        }
    }

    /// The app whose terminal hosts the agent's run: its connection and its id.
    pub(super) fn terminal_of(&self, id: &str) -> Option<(u64, String)> {
        let inner = self.runs();
        let client_id = inner
            .slots
            .get(id)?
            .run
            .as_ref()?
            .record
            .client_id
            .as_ref()?;
        let client = inner.clients.iter().find(|c| &c.client_id == client_id)?;
        Some((client.conn.id, client_id.clone()))
    }

    /// Whether this process is a registered client: an app.
    pub(super) fn is_an_app(&self, pid: u32) -> bool {
        self.runs()
            .clients
            .iter()
            .any(|c| c.conn.peer_pid == Some(pid))
    }

    fn terminals_register(&self, conn: &Conn, p: RegisterTerminal) -> ApiResult {
        // An app registers again when its screen changes: it is told once.
        let new = !self.runs().clients.iter().any(|c| c.conn.id == conn.id);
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
        if new {
            self.tell_teach_counts(conn.id);
        }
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
        let waiting: Vec<String> = {
            let mut inner = self.runs();
            inner
                .slots
                .iter_mut()
                .filter_map(|(id, slot)| {
                    let switch = slot.switch.as_mut()?;
                    switch.cancelled = true;
                    let told = switch.conn;
                    slot.claimer = slot.claimer.filter(|c| Some(c.conn) != told);
                    Some(id.clone())
                })
                .collect()
        };
        for id in waiting {
            self.slot_changed(&id);
        }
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
        // A switch of the engine that holds this refuses at once: Continue would undo what it
        // decides. Whatever else holds it is waited for.
        let switches = self.runs().slot(id).switches;
        let _busy = match self.mark_busy(id) {
            Ok(busy) => busy,
            Err(refusal) if self.runs().slot(id).switch.is_some() => return Err(refusal),
            Err(_) => self.wait_until_free(id).await?,
        };
        if self.runs().slot(id).switches != switches {
            return Err(conflict("the session is busy; try again in a moment"));
        }
        let session = self.session(id)?;
        if session.state != SessionState::WaitingOnMe
            || session.waiting_reason != Some(WaitingReason::Interrupted)
        {
            return Err(conflict("the agent was not interrupted"));
        }
        self.leave_stopped(id, false);
        // The owner was told what may still run, and wants it all the same.
        let held = self.runs().slot(id).held.take();
        if held.is_some() {
            let _ = self.update_session(id, |s| {
                s.tmux_target.clear();
                s.failure_reason = None;
                true
            });
        }
        // Such a message may already be going out with a start of its own: a second start would
        // send it twice.
        if session.agent == AgentKind::Opencode && self.message_on_its_way(id) {
            self.wanted_again(id);
            self.runs.kick();
            return self.no_longer_interrupted(id, false);
        }
        // A message still kept for OpenCode is one that did not arrive: it is what goes on.
        let kept = (session.agent == AgentKind::Opencode)
            .then(|| self.undelivered_prompt(id))
            .flatten();
        let prompt = kept.unwrap_or_else(|| CONTINUE_PROMPT.to_string());
        // With a note that was not heard yet, Continue sends nothing.
        let silent =
            self.kept_note(id).is_some_and(|note| !note.heard) && self.kept_handover(id).is_none();
        if !self.restart_held(id, Some(prompt)).await {
            let why = self.session(id).ok().and_then(|s| s.failure_reason);
            return Err(conflict(why.unwrap_or_else(|| {
                "the agent could not be started again; it is still interrupted".into()
            })));
        }
        self.no_longer_interrupted(id, silent)
    }

    /// A run that has not been heard yet, or a launch that waits, carries a message.
    fn message_on_its_way(&self, id: &str) -> bool {
        self.runs().slots.get(id).is_some_and(|slot| {
            let offered = slot.offer.as_ref().and_then(|o| o.launch.helper.as_ref());
            slot.run.as_ref().is_some_and(|r| r.record.message)
                || offered.is_some_and(|h| h.next_message.is_some())
        })
    }

    fn no_longer_interrupted(&self, id: &str, silent: bool) -> ApiResult {
        to_value(&self.update_session(id, |s| {
            if s.waiting_reason != Some(WaitingReason::Interrupted) {
                return false;
            }
            if silent {
                s.waiting_reason = Some(WaitingReason::Question);
            } else {
                s.state = SessionState::Running;
                s.waiting_reason = None;
            }
            true
        })?)
    }

    // ---- what the rest of the engine asks for ----

    /// The owner wants it to go on, so its terminal may be opened again.
    pub(super) fn wanted_again(&self, id: &str) {
        self.runs().slot(id).closed_by = None;
    }

    /// Restarts the CLI with its conversation, in the same terminal when one is live, and `prompt`
    /// as its next message. The launch is built and stored before the running CLI is told to
    /// stop. False when it could not be built (the owner has then been told why); a running agent
    /// is left alone in that case.
    pub(crate) async fn restart_run(&self, id: &str, prompt: Option<String>) -> bool {
        let Ok(_busy) = self.wait_until_free(id).await else {
            return false;
        };
        self.restart_held(id, prompt).await
    }

    /// `restart_run` for a caller that holds the session.
    async fn restart_held(&self, id: &str, prompt: Option<String>) -> bool {
        // The owner wants it to go on, so its terminal may be opened again.
        self.runs().slot(id).closed_by = None;
        let Ok(session) = self.session(id) else {
            return false;
        };
        let outcome = self.resume_with(id, false, prompt).await;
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

    /// Tells the live run to stop and to wait in its terminal for the next launch, and returns
    /// when the CLI is gone. A waiting launch is taken back. The agent is left stopped from here
    /// until a launch is offered, so that nothing else starts it, also after a restart of Core.
    /// The caller holds `mark_busy` from before this until it has offered the next launch, or has
    /// given up.
    ///
    /// The error with [`STOP_NOT_CONFIRMED`] means that the CLI of a remote agent may still run.
    pub(super) async fn stop_for_switch(&self, id: &str) -> Result<(), RpcError> {
        let remote = self.session(id)?.host != LOCAL_HOST;
        let changes = self.runs.changed.subscribe();
        let (was_left_stopped, target) = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            let was_left_stopped = std::mem::replace(&mut slot.left_stopped, true);
            let terminal = slot.terminal();
            // Without a run: the terminal that is about to claim the launch that is taken back.
            let about_to_claim = slot
                .offer
                .take()
                .and_then(|o| o.reserved)
                .filter(|r| r.until > Instant::now() && slot.run.is_none());
            slot.switches += 1;
            let mut switch = Switch {
                conn: about_to_claim.map(|r| r.conn),
                cancelled: false,
            };
            let mut kept = about_to_claim.map(|r| (r.conn, r.terminal));
            let target = slot.run.as_mut().map(|run| {
                // A quit that is under way goes on as it is.
                switch.cancelled = matches!(run.stop, Some(StopCause::All(_)));
                switch.conn = run.conn.as_ref().map(|c| c.id);
                run.restarting = true;
                if !switch.cancelled {
                    run.stop = Some(StopCause::Switch);
                    kept = switch.conn.map(|conn| (conn, terminal));
                }
                (
                    run.record.run_id.clone(),
                    run.record.generation,
                    run.conn.clone().filter(|_| !switch.cancelled),
                    switch.cancelled,
                )
            });
            if let Some((conn, terminal)) = kept {
                slot.claimer = Some(Reservation {
                    conn,
                    until: Instant::now() + KEPT_FOR_SWITCH,
                    terminal,
                });
            }
            slot.switch = Some(switch);
            if remote {
                if let Some((run_id, ..)) = &target {
                    slot.unconfirmed = Some(run_id.clone());
                }
            }
            (was_left_stopped, target)
        };
        self.slot_changed(id);
        let Some((run_id, generation, conn, quitting)) = target else {
            // Also a second try after an error: nothing is known to be better than before.
            return self.check_stopped(id).await;
        };
        let mut limit = STOP_LIMIT;
        if remote {
            limit += HOSTS_WORD_IN_A_SWITCH;
        }
        match conn {
            Some(conn) => {
                conn.notify(method::RUN_RESTART, json!({"generation": generation}));
            }
            None if quitting => {}
            None => {
                // On a host only its Runner knows when the CLI is gone.
                let word = HOSTS_WORD_IN_A_SWITCH;
                let gone = remote && self.run_is_gone(id, &run_id, changes.clone(), word).await;
                // Its `yard run` may be back meanwhile; it was then told to restart.
                let adopted = remote
                    && self
                        .runs()
                        .slots
                        .get(id)
                        .and_then(|s| s.run.as_ref())
                        .is_some_and(|r| r.conn.is_some());
                if !gone && !adopted {
                    self.end_left_behind(id, &run_id);
                }
            }
        }
        if !self.run_is_gone(id, &run_id, changes, limit).await {
            // The switch does not happen. A `yard run` that was only slow still obeys the restart
            // later, and the agent is then started again as after any restart.
            {
                let mut inner = self.runs();
                let slot = inner.slot(id);
                slot.left_stopped = was_left_stopped;
                slot.switch = None;
                slot.claimer = None;
                if let Some(run) = slot.run.as_mut() {
                    if run.record.run_id == run_id && run.stop == Some(StopCause::Switch) {
                        run.stop = None;
                        run.restarting = false;
                    }
                }
            }
            self.slot_changed(id);
            return Err(conflict(
                "the agent is still running; try again in a moment",
            ));
        }
        self.check_stopped(id).await
    }

    /// What has to be so, besides the run being gone, for a stop to switch to have worked.
    async fn check_stopped(&self, id: &str) -> Result<(), RpcError> {
        if self.runs().slot(id).unconfirmed.is_some() {
            let mut error = conflict("the host has not confirmed that the agent stopped");
            error.data = Some(json!({"reason": STOP_NOT_CONFIRMED}));
            return Err(error);
        }
        if !self.sweep_leftovers(id, None).await {
            return Err(conflict(
                "a process of the agent does not end; try again in a moment",
            ));
        }
        Ok(())
    }

    /// While set, nothing brings the agent back and no terminal gets a launch built for it.
    pub(super) fn leave_stopped(&self, id: &str, on: bool) {
        let record = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            if slot.left_stopped == on {
                return;
            }
            slot.left_stopped = on;
            slot.record()
        };
        self.save_record(id, &record);
        self.runs.kick();
    }

    /// False when the run is still there after `limit`.
    async fn run_is_gone(
        &self,
        id: &str,
        run_id: &str,
        mut changes: watch::Receiver<u64>,
        limit: Duration,
    ) -> bool {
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
        tokio::time::timeout(limit, gone).await.is_ok()
    }

    /// Stops the session's CLI, withdraws a waiting launch (except for `runs.stop_all`), and
    /// returns when the process is gone.
    pub(crate) async fn stop_run(&self, id: &str, cause: StopCause) -> Result<(), RpcError> {
        let changes = self.runs.changed.subscribe();
        let target = {
            let mut inner = self.runs();
            let slot = inner.slot(id);
            if !matches!(cause, StopCause::All(_)) {
                slot.offer = None;
            }
            // A handover waits for the agent to be taken up again.
            if cause == StopCause::Ended && slot.prompt_for.is_none() {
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
        if !self.run_is_gone(id, &run_id, changes, STOP_LIMIT).await {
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
                next_message: None,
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
                if slot.claimer.is_some_and(|r| r.conn == conn.id) {
                    slot.claimer = None;
                    freed.push(id.clone());
                }
                if let Some(switch) = &mut slot.switch {
                    switch.conn = switch.conn.filter(|c| *c != conn.id);
                }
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
    /// any of them is picked up (`recover_run`).
    pub(crate) fn load_run(&self, session: &Session) {
        let id = session.id.as_str();
        let record = match self.load_record(id) {
            Some(record) => record,
            // Unreadable: without a slot, `run_may_remain` says that the agent may still run.
            None if !is_live(session.state) && self.record_path(id).exists() => return,
            None => Record::default(),
        };
        let mut inner = self.runs();
        let slot = inner.slot(id);
        slot.generation = record.generation;
        slot.turn_open = record.turn_open;
        slot.submitted_at = record.submitted_at;
        slot.until_seeing = record.until_seeing;
        slot.prompt = record.prompt;
        slot.prompt_for = record.prompt_for;
        slot.carried = record.carried;
        slot.left_stopped = record.left_stopped;
        slot.unread_exit = record.unread_exit;
        slot.run = record.run.map(|record| Run {
            conn: None,
            lost: Some(Instant::now()),
            claimed: Instant::now(),
            started: None,
            // It is not known to be new, so nothing is concluded from its silence.
            heard: true,
            names_itself: false,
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
        if self.runs().slot(id).left_stopped {
            self.show_left_stopped(id);
        }
        self.slot_changed(id);
        // Core was stopped before it had looked. After the save above, which would else write
        // over what comes of this.
        let slot = self
            .runs()
            .slots
            .get(id)
            .map(|s| (s.unread_exit, s.left_stopped));
        if slot == Some((true, false)) && is_live(session.state) {
            self.look_at_codex_exit(session.clone());
        }
        // No run waits to be adopted, so whatever carries the session's mark is a leftover.
        let (engine, id) = (self.arc(), id.to_string());
        tokio::spawn(async move { engine.sweep_leftovers(&id, None).await });
    }

    /// An agent that stays stopped, also one that was idle, offers Continue.
    fn show_left_stopped(&self, id: &str) {
        if !self.session(id).is_ok_and(|s| is_live(s.state)) {
            return;
        }
        let at = self.now();
        let _ = self.update_session(id, |s| {
            s.interruption.get_or_insert(Interruption {
                cause: InterruptionCause::Unknown,
                was_working: false,
                at,
            });
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(WaitingReason::Interrupted);
            true
        });
    }

    /// May the loop still bring the agent back? What it listed may be out of date.
    pub(super) fn may_be_brought_back(&self, id: &str) -> bool {
        self.runs().slots.get(id).is_none_or(|slot| {
            slot.run.is_none()
                && slot.offer.is_none()
                && slot.held.is_none()
                && !slot.left_stopped
                && !slot.unread_exit
        })
    }

    /// Two agents in one conversation would spoil it, so nothing starts by itself.
    fn hold(&self, session: &Session, why: &str) {
        let why = format!(
            "The agent may still run in the terminal that the earlier version of Switchyard gave \
             it ({why}). End it there, then press Continue."
        );
        self.runs().slot(&session.id).held = Some(why.clone());
        let _ = self.update_session_asking(&session.id, Some(why.clone()), |s| {
            s.state = SessionState::WaitingOnMe;
            s.waiting_reason = Some(WaitingReason::Interrupted);
            s.failure_reason = Some(why.clone());
            true
        });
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
                            && !slot.left_stopped
                            && !slot.unread_exit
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

/// A switch of the engine as tests need it: the session is held from before the stop until after
/// the new launch is offered.
#[doc(hidden)]
pub struct SwitchForTest<'a> {
    engine: &'a Engine,
    id: String,
    _busy: super::sessions::Busy<'a>,
}

impl Engine {
    #[doc(hidden)]
    pub fn switch_for_test(&self, id: &str) -> Result<SwitchForTest<'_>, RpcError> {
        Ok(SwitchForTest {
            engine: self,
            id: id.to_string(),
            _busy: self.mark_busy(id)?,
        })
    }
}

impl SwitchForTest<'_> {
    pub async fn stop(&self) -> Result<(), RpcError> {
        self.engine.stop_for_switch(&self.id).await
    }

    pub async fn offer(&self) {
        self.engine
            .resume_session(&self.id, false)
            .await
            .expect("a launch");
    }

    pub fn leave_stopped(&self) {
        self.engine.leave_stopped(&self.id, true);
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
