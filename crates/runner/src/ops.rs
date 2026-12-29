//! Workspace operations Core asks a host to perform: git worktrees and scratch folders,
//! small files under `.switchyard/`, rule discovery. The same [`Op`] values run in-process for
//! the local host ([`LocalBackend`]) and travel over the link for remote hosts, where the
//! Runner executes them with [`OpExecutor`].

use crate::handover::{self, Aside, ConversationPage, EngineAsk, HandoverWritten};
use crate::limits::LimitsRead;
use crate::programs::ProgramFinder;
use crate::server::Executor;
use crate::usage::{self, UsageAsk, UsageRead};
use crate::workers::{WorkerCache, WorkersAsk};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::ErrorKind;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use switchyard_proto::{error_code, AgentKind, RpcError, RuleFile, WorkerDetail, Workers};
use switchyard_usage::DayTable;
use switchyard_workspace::branch_facts::BranchFacts;
use switchyard_workspace::copies::{
    folder_size, with_low_disk_priority, CopyAsk, CopyFacts, FolderSize, Removed,
};
use switchyard_workspace::git::Changes;
use switchyard_workspace::git::{self, Git};
use switchyard_workspace::rules;
use switchyard_workspace::running::{Found, StopError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpError(pub String);

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for OpError {}

impl From<switchyard_workspace::WorkspaceError> for OpError {
    fn from(e: switchyard_workspace::WorkspaceError) -> Self {
        OpError(e.to_string())
    }
}
impl From<std::io::Error> for OpError {
    fn from(e: std::io::Error) -> Self {
        OpError(e.to_string())
    }
}
impl From<RpcError> for OpError {
    fn from(e: RpcError) -> Self {
        OpError(e.message)
    }
}

pub type OpResult<T> = Result<T, OpError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffResult {
    pub base: String,
    pub patch: String,
}

/// A profile that a session's AWS configuration gets besides the owner's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwsProfile {
    pub name: String,
    /// Its whole section.
    pub text: String,
}

/// Where a Codex conversation is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexConversation {
    /// In the owner's `CODEX_HOME`.
    Owners,
    /// In the `CODEX_HOME` that an earlier version of Switchyard made for the session.
    OfTheSession(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Home,
    /// Reads the conversations of an agent's engines and writes its history file (`handover.rs`).
    WriteHandover {
        session_id: String,
        folder: String,
        title: String,
        engines: Vec<EngineAsk>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        asides: Vec<Aside>,
        /// The owner's path of OpenCode on this computer; without it, `opencode` of their `PATH`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opencode: Option<String>,
    },
    /// Adds texts to an agent's history file, whole (`handover.rs`).
    KeepAsides {
        session_id: String,
        folder: String,
        asides: Vec<Aside>,
    },
    /// A page of one engine's conversations.
    ConversationPage {
        session_id: String,
        /// The agent's folder, where OpenCode is started.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
        engine: EngineAsk,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<u32>,
        count: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opencode: Option<String>,
    },
    /// Runs `yard connect NAME --check` for that session and answers its exit code.
    ServerCheck {
        session_id: String,
        name: String,
    },
    /// Where `yard` on that host finds Core (the Runner's agent socket for remote hosts).
    AgentSocket,
    /// Absolute path of the `yard` executable on that host.
    YardPath,
    /// The configured base branch, or the default branch of a repository that lacks it.
    BaseOrDefault {
        repo: String,
        configured: String,
    },
    CreateWorktree {
        repo: String,
        root: String,
        branch: String,
        base: String,
    },
    /// Removes a worktree that holds nothing to lose. An operation of its own, so that a
    /// Runner that would not look at ignored files removes nothing.
    RemoveCleanWorktree {
        repo: String,
        path: String,
        /// What else counts as build output in this project.
        #[serde(default)]
        build_names: Vec<String>,
    },
    /// What a copy holds that exists only there; `null` when it is not a copy of Switchyard's.
    CopyFacts {
        ask: CopyAsk,
    },
    /// The worktrees of a repository that stand directly under a root.
    CopiesUnder {
        repo: String,
        root: String,
    },
    CopySize {
        path: String,
        limit_millis: u64,
    },
    /// Looks again and removes the copy, without force.
    RemoveCopy {
        ask: CopyAsk,
    },
    /// Whether the folder is there, once no removal runs: what became of one whose answer
    /// never came.
    CopyThere {
        path: String,
    },
    RestoreCopy {
        ask: CopyAsk,
        branch: Option<String>,
        head: String,
    },
    RemoveWorktree {
        repo: String,
        path: String,
        force: bool,
    },
    /// Deletes a branch that has no commits beyond `base`.
    DeleteBranch {
        repo: String,
        branch: String,
        base: String,
    },
    NextScratchBranch {
        repo: String,
        day: String,
    },
    InitScratch {
        root: String,
        id: String,
    },
    DiscardScratch {
        root: String,
        path: String,
    },
    Graduate {
        scratch_root: String,
        path: String,
        graduate_root: String,
        name: String,
        /// `name` is the folder as the owner typed it, not a title to make one from.
        #[serde(default)]
        exact: bool,
    },
    Diff {
        path: String,
        base: String,
    },
    /// The URL of the repository's `origin`.
    OriginUrl {
        path: String,
    },
    /// `[origin URL, branch]` of the checked out branch once it is on `origin`, else null.
    PushedBranch {
        path: String,
    },
    /// Pushes a branch to `origin` as `git push` does in a terminal there.
    PushBranch {
        path: String,
        branch: String,
    },
    /// See `Git::folder_mark`.
    FolderMark {
        path: String,
    },
    /// See `Git::changed_lines`.
    ChangedLines {
        path: String,
        base: String,
    },
    /// See `Git::changed_between`.
    ChangedBetween {
        path: String,
        from: String,
        to: String,
    },
    /// See `Git::file_patch`.
    FilePatch {
        path: String,
        start: String,
        file: String,
    },
    /// The limits in Codex's logs: see `limits::read`.
    Limits {
        agents: Vec<(String, String)>,
    },
    /// See `limits::log_written`.
    LogWritten {
        agent: AgentKind,
        conversations: Vec<String>,
    },
    /// Where Codex has this conversation; null when it does not.
    FindCodexConversation {
        session_id: String,
        id: String,
    },
    /// Whether the owner's Codex configuration says something about the plan tool.
    CodexNamesPlanTool {
        cwd: String,
        #[serde(default)]
        executable: Option<String>,
        #[serde(default)]
        codex_home: Option<String>,
    },
    /// Writes the owner's AWS configuration and `profiles` after it to `path`. Answers the names
    /// that were left out because the owner has a profile of that name.
    WriteAwsConfig {
        path: String,
        profiles: Vec<AwsProfile>,
    },
    /// Whether `-c developer_instructions=…` reaches this Codex and replaces nothing of the
    /// owner's.
    CodexTakesInstructions {
        cwd: String,
        #[serde(default)]
        executable: Option<String>,
        #[serde(default)]
        codex_home: Option<String>,
    },
    /// Whether an agent started here can use Switchyard's Yumdrake login.
    TakesYumdrake,
    /// Token totals per day of these sessions, from the CLIs' own logs. `days` is the calendar of
    /// Core's computer, `zone` its name in the marks.
    Usage {
        sessions: Vec<UsageAsk>,
        zone: String,
        days: DayTable,
    },
    /// The commits of the folder's `HEAD` that `base` has not.
    CommitsSince {
        repo: String,
        base: String,
    },
    /// The tags of a repository: those that hold `commit`, and which of `names` there are.
    TagsWith {
        repo: String,
        #[serde(default)]
        commit: Option<String>,
        #[serde(default)]
        names: Vec<String>,
    },
    /// The agent's subagents and background commands, from the CLI's logs.
    Workers {
        ask: WorkersAsk,
    },
    /// The task and latest steps of one of them.
    Worker {
        ask: WorkersAsk,
        worker: String,
    },
    /// Removes the private directory of a session that is over.
    ForgetSession {
        session_id: String,
    },
    WriteFile {
        path: String,
        content: String,
        mode: u32,
    },
    ReadFile {
        path: String,
    },
    /// The names in `.switchyard/attachments/` of a folder.
    Attachments {
        folder: String,
    },
    /// Where the branch of a folder stands.
    BranchFacts {
        path: String,
        with_base: bool,
    },
    /// The files git tracks in a folder; `under`: of these folders alone, not of those below.
    TrackedFiles {
        path: String,
        under: Vec<String>,
    },
    /// The owner's button in "Branches".
    Fetch {
        repo: String,
    },
    /// Processes of agents, by their mark or their folder (`running.list`).
    Running {
        /// Session id and its folder.
        folders: Vec<(String, String)>,
    },
    /// The owner's "Stop" on one process.
    StopRunning {
        pid: u32,
        start: u64,
        force: bool,
    },
    /// What an agent gets: questions run in its folder (`ask.rs`).
    Ask {
        ask: Box<crate::ask::Ask>,
    },
    /// One part of a copy there.
    PutAttachment {
        folder: String,
        name: String,
        offset: u64,
        /// Base64.
        data: String,
        last: bool,
    },
    RemoveAttachments {
        folder: String,
        names: Vec<String>,
    },
    IsDir {
        path: String,
    },
    /// One part of an archive that is on Core's computer.
    PutBundlePart {
        folder: String,
        id: String,
        offset: u64,
        /// Base64.
        data: String,
        last: bool,
    },
    /// Starts to unpack an archive of this computer into the folder; without `source`, the one
    /// whose parts were put.
    UnpackBundle {
        folder: String,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        name: String,
    },
    /// How far these unpackings are.
    Bundles {
        folder: String,
        ids: Vec<String>,
    },
    /// The folders of bundles that are there, to make a damaged list anew.
    BundleFolders {
        folder: String,
    },
    /// Cancels the unpacking and removes the bundle.
    RemoveBundle {
        folder: String,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// When a Claude conversation's limit resets, if its last turn was stopped by a limit.
    ClaudeReset {
        conversation: String,
    },
    /// Does Claude have a transcript for this conversation under `~/.claude/projects`?
    HasTranscript {
        id: String,
    },
    /// Removes a file directly inside a `.switchyard` directory; absent is fine.
    RemoveFile {
        path: String,
    },
    Rules {
        agent: AgentKind,
        repo: String,
        cwd: String,
    },
    /// Claude Code and Codex on this host: found, version, logged in (`hosts.check`). A path is
    /// the owner's choice for this host, as `check_program` answered it.
    CheckClis {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        claude: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        codex: Option<String>,
        /// OpenCode, asked only when present (an older Core does not send it): the owner's path,
        /// or "" to look it up. Its answer comes last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opencode: Option<String>,
    },
    /// The full path of a program the owner typed for this host, or why it cannot be used.
    CheckProgram {
        path: String,
    },
    /// Whether the agent's `--help` names `flag`; null when that cannot be told. `executable` is
    /// the owner's choice for this host, else the program is looked up.
    HelpNamesFlag {
        agent: AgentKind,
        executable: Option<String>,
        flag: String,
    },
    // The reader for big logs (`logs.rs`).
    LogOpen {
        id: String,
        path: String,
        /// The generation it begins with; 0 is 1.
        #[serde(default)]
        generation: u64,
    },
    LogStatus {
        id: String,
        filter_id: Option<String>,
    },
    LogLines {
        ask: switchyard_proto::LogsLines,
    },
    LogFilter {
        filter_id: String,
        ask: switchyard_proto::LogsFilter,
    },
    LogAt {
        ask: switchyard_proto::LogsAt,
    },
    /// One part of what is given to an agent on another computer.
    LogPart {
        id: String,
        selection: switchyard_workspace::logread::Selection,
        cursor: Option<switchyard_workspace::logread::Cursor>,
    },
    /// Writes what is given to an agent of this computer among its attachments.
    LogGive {
        id: String,
        selection: switchyard_workspace::logread::Selection,
        folder: String,
        name: String,
    },
    LogClose {
        id: String,
    },
}

impl Op {
    /// Splits into the `runner.exec` shape: the op name and the remaining fields.
    pub fn to_exec(&self) -> (String, Value) {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        let name = value
            .as_object_mut()
            .and_then(|o| o.remove("op"))
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        (name, value)
    }

    pub fn from_exec(op: &str, args: Value) -> Result<Op, OpError> {
        let mut object = match args {
            Value::Object(o) => o,
            Value::Null => Default::default(),
            _ => return Err(OpError("args must be an object".into())),
        };
        object.insert("op".into(), json!(op));
        serde_json::from_value(Value::Object(object))
            .map_err(|e| OpError(format!("bad op {op}: {e}")))
    }
}

/// Runs operations somewhere.
#[async_trait]
pub trait Backend: Send + Sync + 'static {
    async fn run(&self, op: Op) -> OpResult<Value>;
}

/// Sends operations to a remote Runner. Implemented by Core on top of its host links.
#[async_trait]
pub trait OpCaller: Send + Sync + 'static {
    async fn exec(&self, op: &str, args: Value) -> Result<Value, RpcError>;
}

/// A Runner that does not know an operation. Core never makes up for it with what its own
/// computer says.
pub const NEEDS_UPDATE: &str = "the Switchyard Runner on this host is older than this version of \
                                Switchyard and needs an update";

pub struct RemoteBackend(pub Arc<dyn OpCaller>);

#[async_trait]
impl Backend for RemoteBackend {
    async fn run(&self, op: Op) -> OpResult<Value> {
        let (name, args) = op.to_exec();
        self.0.exec(&name, args).await.map_err(|e| {
            if e.message
                .starts_with(&format!("bad op {name}: unknown variant"))
            {
                return OpError(NEEDS_UPDATE.into());
            }
            e.into()
        })
    }
}

/// The private directory of a session under Switchyard's data folder. Ids Core made are plain;
/// anything else is none.
pub fn session_dir(data_dir: &Path, id: &str) -> Option<PathBuf> {
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    plain.then(|| data_dir.join("sessions").join(id))
}

/// Files Core may write or read on a host live in a `.switchyard` directory.
fn checked_state_path(raw: &str) -> OpResult<PathBuf> {
    let path = PathBuf::from(raw);
    let clean = path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::ParentDir));
    let in_state_dir = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == ".switchyard");
    if clean && in_state_dir {
        Ok(path)
    } else {
        Err(OpError(
            "path must be directly inside a .switchyard directory".into(),
        ))
    }
}

/// What `yard` gets to end its check in, once it is asked to.
const CHECK_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether the child ended within `limit`. It is not reaped, so that its number, which is its
/// group's too, stays its own until `wait`.
pub(crate) fn exited_within(
    child: &std::process::Child,
    limit: std::time::Duration,
) -> std::io::Result<bool> {
    let started = std::time::Instant::now();
    loop {
        // SAFETY: all zeroes is a siginfo_t, and `waitid` writes only into it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let failed = unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, flags) } != 0;
        if failed {
            let error = std::io::Error::last_os_error();
            if error.kind() != ErrorKind::Interrupted {
                return Err(error);
            }
        } else if info.si_signo != 0 {
            return Ok(true);
        }
        if started.elapsed() >= limit {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Held while a copy is removed.
static REMOVING: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone)]
pub struct LocalBackend {
    home: PathBuf,
    agent_socket: PathBuf,
    yard: PathBuf,
    check_limit: std::time::Duration,
    opencode_limit: std::time::Duration,
    handover_limit: std::time::Duration,
    programs: Arc<ProgramFinder>,
    data_dir: PathBuf,
    workers: Arc<WorkerCache>,
    logs: Arc<switchyard_workspace::logread::Logs>,
}

impl LocalBackend {
    /// Says the environment of the owner's terminal on this computer.
    pub fn with_programs(mut self, programs: Arc<ProgramFinder>) -> Self {
        self.programs = programs;
        self
    }

    pub fn new(home: PathBuf) -> Self {
        Self {
            programs: Arc::new(ProgramFinder::from_env(&home)),
            data_dir: home.join(".local/share/switchyard"),
            workers: Arc::default(),
            logs: Arc::default(),
            home,
            agent_socket: PathBuf::new(),
            yard: PathBuf::from("yard"),
            check_limit: std::time::Duration::from_secs(52),
            opencode_limit: std::time::Duration::from_secs(20),
            handover_limit: std::time::Duration::from_secs(35),
        }
    }

    pub fn with_agent_socket(mut self, path: PathBuf) -> Self {
        self.agent_socket = path;
        self
    }

    /// Switchyard's own data folder on this computer.
    pub fn with_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.data_dir = data_dir;
        self
    }

    /// Shares what was read of the logs, for a backend that is made anew for every operation.
    pub fn with_workers(mut self, workers: Arc<WorkerCache>) -> Self {
        self.workers = workers;
        self
    }

    /// Shares the logs that are open, as `with_workers` does.
    pub fn with_logs(mut self, logs: Arc<switchyard_workspace::logread::Logs>) -> Self {
        self.logs = logs;
        self
    }

    pub fn with_yard(mut self, path: PathBuf) -> Self {
        self.yard = path;
        self
    }

    /// How long `server_check` waits for `yard`.
    pub fn with_check_limit(mut self, limit: std::time::Duration) -> Self {
        self.check_limit = limit;
        self
    }

    /// How long the reading of an OpenCode conversation gets.
    pub fn with_opencode_limit(mut self, limit: std::time::Duration) -> Self {
        self.opencode_limit = limit;
        self
    }

    /// How long the whole writing of a history file gets: the waiting terminal gives up at 45 s.
    pub fn with_handover_limit(mut self, limit: std::time::Duration) -> Self {
        self.handover_limit = limit;
        self
    }

    fn handover_sources(&self, opencode: Option<String>) -> handover::Sources<'_> {
        handover::Sources {
            home: &self.home,
            data_dir: &self.data_dir,
            yard: &self.yard,
            programs: &self.programs,
            opencode,
            opencode_limit: self.opencode_limit,
            limit: self.handover_limit,
        }
    }

    /// Git with the environment of the owner's terminal.
    fn git(&self) -> Git {
        Git::new(self.programs.environment())
    }

    /// The owner's own AWS configuration; nothing when they have none.
    fn aws_config(&self) -> std::io::Result<String> {
        let file = match self.programs.environment().get("AWS_CONFIG_FILE") {
            Some(file) if !file.is_empty() => match file.strip_prefix("~/") {
                Some(rest) => self.home.join(rest),
                None => PathBuf::from(file),
            },
            _ => self.home.join(".aws/config"),
        };
        match std::fs::read_to_string(file) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
            read => read,
        }
    }

    /// Runs `yard connect NAME --check` as the session's agent would, and answers its exit code.
    /// `yard` reports to Core by itself; what it prints is thrown away.
    fn server_check(&self, session_id: &str, name: &str) -> OpResult<i32> {
        if session_dir(&self.data_dir, session_id).is_none() {
            return Err(OpError("that is not the id of a session".into()));
        }
        if !switchyard_proto::name_ok(name) {
            return Err(OpError("that is not the name of a server".into()));
        }
        // The whole of it, as a launch gets: a login with the owner's own SSH setup needs more
        // than `PATH`.
        let mut command = Command::new(&self.yard);
        command
            .args(["connect", name, "--check"])
            .env_clear()
            .envs(self.programs.environment())
            .env("SWITCHYARD_SOCKET", &self.agent_socket)
            .env("SWITCHYARD_SESSION_ID", session_id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        switchyard_proto::process::close_inherited_fds(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| OpError(format!("cannot start {}: {e}", self.yard.display())))?;
        if exited_within(&child, self.check_limit)? {
            return Ok(child.wait()?.code().unwrap_or(255));
        }
        // Asked first, so that `yard` can pass it on to its `ssh`, which has a group of its own.
        // SAFETY: the group of a child that is not reaped yet.
        unsafe { libc::killpg(child.id() as i32, libc::SIGTERM) };
        exited_within(&child, CHECK_GRACE)?;
        // SAFETY: as above: it is still not reaped.
        unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
        child.wait()?;
        Err(OpError(format!(
            "the check did not end within {} seconds",
            self.check_limit.as_secs()
        )))
    }

    /// Where the conversation is, looked for in the session's old `CODEX_HOME` first. That one had
    /// only the owner's login; the rest of what they have in their own is linked into it as well.
    fn find_codex_conversation(&self, session_id: &str, id: &str) -> Option<CodexConversation> {
        let owners = self.programs.codex_home(&self.home);
        let old = session_dir(&self.data_dir, session_id)?.join(".switchyard");
        if usage::rollouts_of(&old, id).is_empty() {
            let found = !usage::rollouts_of(&owners, id).is_empty();
            return found.then_some(CodexConversation::Owners);
        }
        for entry in std::fs::read_dir(&owners).into_iter().flatten().flatten() {
            let link = old.join(entry.file_name());
            if entry.file_name() == "config.toml" && link.is_file() && !link.is_symlink() {
                let _ = std::fs::rename(&link, old.join("config.toml.before"));
            }
            // What is there already, such as the conversations, stays.
            let _ = std::os::unix::fs::symlink(entry.path(), link);
        }
        Some(CodexConversation::OfTheSession(
            old.to_string_lossy().into_owned(),
        ))
    }

    fn execute(&self, op: Op) -> OpResult<Value> {
        let p = |s: &str| PathBuf::from(s);
        Ok(match op {
            op @ (Op::LogOpen { .. }
            | Op::LogStatus { .. }
            | Op::LogLines { .. }
            | Op::LogFilter { .. }
            | Op::LogAt { .. }
            | Op::LogPart { .. }
            | Op::LogGive { .. }
            | Op::LogClose { .. }) => {
                crate::logs::run(&self.logs, &self.data_dir.join("log-cache"), op)?
            }
            Op::WriteHandover {
                session_id,
                folder,
                title,
                engines,
                asides,
                opencode,
            } => json!(self.handover_sources(opencode).write(
                &self.git(),
                &session_id,
                &folder,
                &title,
                &engines,
                &asides
            )?),
            Op::KeepAsides {
                session_id,
                folder,
                asides,
            } => json!(self.handover_sources(None).keep_asides(
                &self.git(),
                &session_id,
                &folder,
                &asides
            )?),
            Op::ConversationPage {
                session_id,
                folder,
                engine,
                from,
                count,
                opencode,
            } => json!(self.handover_sources(opencode).page(
                &session_id,
                folder.as_deref(),
                &engine,
                from,
                count
            )?),
            Op::ServerCheck { session_id, name } => json!(self.server_check(&session_id, &name)?),
            Op::Home => json!(self.home.to_string_lossy()),
            Op::AgentSocket => json!(self.agent_socket.to_string_lossy()),
            Op::YardPath => json!(self.yard.to_string_lossy()),
            Op::BaseOrDefault { repo, configured } => {
                json!(self.git().base_or_default(&p(&repo), &configured))
            }
            Op::CreateWorktree {
                repo,
                root,
                branch,
                base,
            } => {
                json!(self
                    .git()
                    .create_worktree(&p(&repo), &p(&root), &branch, &base)?
                    .to_string_lossy())
            }
            Op::RemoveCleanWorktree {
                repo,
                path,
                build_names,
            } => {
                self.git()
                    .remove_clean_worktree(&p(&repo), &p(&path), &build_names)?;
                json!({})
            }
            Op::CopyFacts { ask } => json!(self.git().copy_facts(&ask)),
            Op::CopiesUnder { repo, root } => {
                json!(self.git().copies_under(&p(&repo), &p(&root)))
            }
            Op::CopySize { path, limit_millis } => {
                let limit = std::time::Duration::from_millis(limit_millis);
                json!(with_low_disk_priority(|| folder_size(&p(&path), limit)))
            }
            Op::RemoveCopy { ask } => {
                let _one = REMOVING.lock().unwrap_or_else(|e| e.into_inner());
                match self.git().remove_copy(&ask) {
                    Ok(removed) => json!({ "removed": removed }),
                    Err(kept) => json!({ "kept": kept }),
                }
            }
            Op::CopyThere { path } => {
                let _one = REMOVING.lock().unwrap_or_else(|e| e.into_inner());
                match std::fs::symlink_metadata(p(&path)) {
                    Ok(_) => json!(true),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!(false),
                    Err(e) => return Err(OpError(e.to_string())),
                }
            }
            Op::RestoreCopy { ask, branch, head } => {
                let failed = self
                    .git()
                    .restore_copy(&ask, branch.as_deref(), &head)
                    .err();
                json!({ "failed": failed })
            }
            Op::RemoveWorktree { repo, path, force } => {
                self.git().remove_worktree(&p(&repo), &p(&path), force)?;
                json!({})
            }
            Op::DeleteBranch { repo, branch, base } => {
                json!(self
                    .git()
                    .delete_branch_without_commits(&p(&repo), &branch, &base)?)
            }
            Op::NextScratchBranch { repo, day } => {
                let day = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")
                    .map_err(|_| OpError("day must be YYYY-MM-DD".into()))?;
                json!(self.git().next_scratch_branch(&p(&repo), day)?)
            }
            Op::InitScratch { root, id } => {
                json!(self.git().init_scratch(&p(&root), &id)?.to_string_lossy())
            }
            Op::DiscardScratch { root, path } => {
                git::discard_scratch(&p(&root), &p(&path))?;
                json!({})
            }
            Op::Graduate {
                scratch_root,
                path,
                graduate_root,
                name,
                exact,
            } => {
                let folder = if exact { name } else { git::slugify(&name) };
                json!(self
                    .git()
                    .graduate(&p(&scratch_root), &p(&path), &p(&graduate_root), &folder)?
                    .to_string_lossy())
            }
            Op::Diff { path, base } => {
                let d = self.git().diff_vs_base(&p(&path), &base)?;
                json!(DiffResult {
                    base: d.base,
                    patch: d.patch
                })
            }
            Op::OriginUrl { path } => json!(self.git().origin_url(&p(&path))),
            Op::FolderMark { path } => json!(self.git().folder_mark(&p(&path))?),
            Op::ChangedLines { path, base } => {
                json!(self.git().changed_lines(&p(&path), &base)?)
            }
            Op::ChangedBetween { path, from, to } => {
                json!(self.git().changed_between(&p(&path), &from, &to)?)
            }
            Op::FilePatch { path, start, file } => {
                json!(self.git().file_patch(&p(&path), &start, &file)?)
            }
            Op::Limits { agents } => json!(crate::limits::read(
                &self.programs.codex_home(&self.home),
                &agents
            )),
            Op::LogWritten {
                agent,
                conversations,
            } => json!(crate::limits::log_written(
                &self.programs.claude_home(&self.home),
                &self.programs.codex_home(&self.home),
                agent,
                &conversations
            )),
            Op::PushedBranch { path } => {
                let git = self.git();
                let path = p(&path);
                json!(git.origin_url(&path).zip(git.pushed_branch(&path)))
            }
            Op::PushBranch { path, branch } => {
                self.git().push(&p(&path), &branch)?;
                json!({})
            }
            Op::WriteFile {
                path,
                content,
                mode,
            } => {
                write_state_file(&path, &content, mode)?;
                json!({})
            }
            Op::WriteAwsConfig { path, profiles } => {
                let mut text = self.aws_config()?;
                let taken: Vec<String> = text
                    .lines()
                    .filter_map(|line| line.trim().strip_prefix("[profile")?.split_once(']'))
                    .map(|(name, _)| name.trim().trim_matches(['"', '\'']).to_string())
                    .collect();
                let (left_out, added): (Vec<_>, Vec<_>) =
                    profiles.into_iter().partition(|p| taken.contains(&p.name));
                for profile in &added {
                    text.push_str("\n\n");
                    text.push_str(profile.text.trim_end());
                }
                text.push('\n');
                write_state_file(&path, &text, 0o600)?;
                json!(left_out.into_iter().map(|p| p.name).collect::<Vec<_>>())
            }
            Op::ReadFile { path } => {
                let path = checked_state_path(&path)?;
                match std::fs::read(&path) {
                    Ok(bytes) if bytes.len() <= 4 << 20 => json!(String::from_utf8_lossy(&bytes)),
                    Ok(_) => return Err(OpError("file too large".into())),
                    Err(e) if e.kind() == ErrorKind::NotFound => Value::Null,
                    Err(e) => return Err(e.into()),
                }
            }
            Op::FindCodexConversation { session_id, id } => {
                json!(self.find_codex_conversation(&session_id, &id))
            }
            Op::CodexNamesPlanTool {
                cwd,
                codex_home,
                executable,
            } => {
                // An older Codex refuses to start with a setting it does not know: then it is
                // left alone, as when the configuration names the tool.
                let chosen = executable.map(PathBuf::from).filter(|p| p.is_file());
                // `tools.update_plan` is there from 0.152.
                let knows = crate::check::codex_at_least(
                    (0, 152),
                    chosen.as_deref(),
                    &self.programs,
                    &self.home,
                    std::time::Duration::from_secs(3),
                );
                if !knows {
                    return Ok(json!(true));
                }
                let home = codex_home
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.programs.codex_home(&self.home));
                json!(crate::codex_config::names_plan_tool(&home, Path::new(&cwd)))
            }
            Op::CodexTakesInstructions {
                cwd,
                codex_home,
                executable,
            } => {
                let chosen = executable.map(PathBuf::from).filter(|p| p.is_file());
                // Seen to arrive with 0.163.
                let takes = crate::check::codex_at_least(
                    (0, 163),
                    chosen.as_deref(),
                    &self.programs,
                    &self.home,
                    std::time::Duration::from_secs(3),
                );
                let home = codex_home
                    .map(PathBuf::from)
                    .unwrap_or_else(|| self.programs.codex_home(&self.home));
                json!(takes && !crate::codex_config::names_instructions(&home, Path::new(&cwd)))
            }
            Op::TakesYumdrake => json!(self.programs.takes_yumdrake()),
            Op::Usage {
                sessions,
                zone,
                days,
            } => {
                let claude_home = self.programs.claude_home(&self.home);
                let codex_home = self.programs.codex_home(&self.home);
                let read =
                    |ask| usage::read(&claude_home, &codex_home, &self.data_dir, ask, &zone, &days);
                json!(sessions.iter().filter_map(read).collect::<Vec<_>>())
            }
            Op::CommitsSince { repo, base } => {
                json!(self.git().commits_since(Path::new(&repo), &base)?)
            }
            Op::TagsWith {
                repo,
                commit,
                names,
            } => json!(self
                .git()
                .tags_with(Path::new(&repo), commit.as_deref(), &names)?),
            Op::Workers { ask } => json!(self.workers.workers(
                &self.programs.claude_home(&self.home),
                &self.programs.codex_home(&self.home),
                &self.data_dir,
                &ask
            )),
            Op::Worker { ask, worker } => json!(self.workers.detail(
                &self.programs.claude_home(&self.home),
                &self.programs.codex_home(&self.home),
                &self.data_dir,
                &ask,
                &worker
            )),
            Op::ForgetSession { session_id } => {
                self.workers.forget(&session_id);
                let dir = session_dir(&self.data_dir, &session_id)
                    .ok_or_else(|| OpError("that is not the id of a session".into()))?;
                match std::fs::remove_dir_all(dir) {
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                    _ => json!({}),
                }
            }
            Op::ClaudeReset { conversation } => json!(crate::limits::claude_reset(
                &self.programs.claude_home(&self.home),
                &conversation
            )),
            Op::HasTranscript { id } => {
                let projects = self.programs.claude_home(&self.home).join("projects");
                let name = format!("{id}.jsonl");
                let found = id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                    && std::fs::read_dir(projects)
                        .map(|d| d.flatten().any(|e| e.path().join(&name).is_file()))
                        .unwrap_or(false);
                json!(found)
            }
            Op::RemoveFile { path } => {
                let path = checked_state_path(&path)?;
                match std::fs::remove_file(path) {
                    Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                    _ => json!({}),
                }
            }
            Op::IsDir { path } => json!(Path::new(&path).is_dir()),
            Op::Attachments { folder } => json!(crate::attachments::list(&folder)?),
            Op::BranchFacts { path, with_base } => {
                json!(self.git().branch_facts(&p(&path), with_base))
            }
            Op::TrackedFiles { path, under } => {
                json!(self.git().tracked_files(&p(&path), &under))
            }
            Op::Fetch { repo } => match self.git().fetch(&p(&repo)) {
                Ok(()) => Value::Null,
                Err(why) => json!(why),
            },
            Op::Running { folders } => {
                let folders: Vec<_> = folders.into_iter().map(|(s, f)| (s, p(&f))).collect();
                json!(switchyard_workspace::running::running(&folders))
            }
            Op::StopRunning { pid, start, force } => {
                json!(switchyard_workspace::running::stop(pid, start, force).err())
            }
            Op::Ask { ask } => {
                crate::ask::answer(&ask, &self.programs).map_err(|e| OpError(e.to_string()))?
            }
            Op::PutAttachment {
                folder,
                name,
                offset,
                data,
                last,
            } => {
                crate::attachments::put(&folder, &name, offset, &data, last)?;
                json!({})
            }
            Op::RemoveAttachments { folder, names } => {
                crate::attachments::remove(&folder, &names)?;
                json!({})
            }
            op @ (Op::PutBundlePart { .. }
            | Op::UnpackBundle { .. }
            | Op::Bundles { .. }
            | Op::BundleFolders { .. }
            | Op::RemoveBundle { .. }) => crate::bundles::run(op)?,
            Op::Rules { agent, repo, cwd } => {
                json!(rules::discover(agent, &self.home, &p(&repo), &p(&cwd)))
            }
            Op::CheckProgram { path } => json!(crate::programs::check_typed(&path, &self.home)),
            Op::CheckClis {
                claude,
                codex,
                opencode,
            } => {
                let mut agents = vec![
                    (AgentKind::Claude, claude.as_deref().map(Path::new)),
                    (AgentKind::Codex, codex.as_deref().map(Path::new)),
                ];
                if let Some(opencode) = opencode.as_deref() {
                    let chosen = Some(opencode).filter(|p| !p.is_empty()).map(Path::new);
                    agents.push((AgentKind::Opencode, chosen));
                }
                json!(crate::check::check_clis(
                    &agents,
                    &self.programs,
                    std::time::Duration::from_secs(8)
                ))
            }
            Op::HelpNamesFlag {
                agent,
                executable,
                flag,
            } => {
                let chosen = executable.map(PathBuf::from).filter(|p| p.is_file());
                json!(crate::check::help_names_flag(
                    agent,
                    chosen.as_deref(),
                    &self.programs,
                    &self.home,
                    &flag,
                    std::time::Duration::from_secs(3)
                ))
            }
        })
    }
}

fn write_state_file(path: &str, content: &str, mode: u32) -> OpResult<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let path = checked_state_path(path)?;
    let dir = path.parent().ok_or_else(|| OpError("no parent".into()))?;
    std::fs::create_dir_all(dir)?;
    // Write to a temp name and rename so readers never see half a file.
    let tmp = dir.join(format!(".tmp-{}", uuid_like()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    std::io::Write::write_all(&mut file, content.as_bytes())?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

pub(crate) fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}-{}", std::process::id())
}

#[async_trait]
impl Backend for LocalBackend {
    async fn run(&self, op: Op) -> OpResult<Value> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.execute(op))
            .await
            .map_err(|e| OpError(format!("operation panicked: {e}")))?
    }
}

/// The Runner's executor: `runner.exec` ops run on this host's [`LocalBackend`].
pub struct OpExecutor(pub Arc<dyn Backend>);

#[async_trait]
impl Executor for OpExecutor {
    async fn execute(&self, op: &str, args: Value) -> Result<Value, RpcError> {
        let op = Op::from_exec(op, args).map_err(|e| RpcError {
            code: error_code::INVALID_PARAMS,
            message: e.0,
            data: None,
        })?;
        self.0.run(op).await.map_err(|e| RpcError {
            code: error_code::INTERNAL,
            message: e.0,
            data: None,
        })
    }
}

/// Typed convenience over a [`Backend`].
#[derive(Clone)]
pub struct Workspace(pub Arc<dyn Backend>);

impl Workspace {
    /// An operation on a log: what it answers, or why it does not.
    pub async fn log<T: serde::de::DeserializeOwned>(
        &self,
        op: Op,
    ) -> OpResult<Result<T, switchyard_workspace::logread::Refusal>> {
        self.typed(op).await
    }

    pub(crate) async fn typed<T: serde::de::DeserializeOwned>(&self, op: Op) -> OpResult<T> {
        let value = self.0.run(op).await?;
        serde_json::from_value(value).map_err(|e| OpError(format!("unexpected result: {e}")))
    }
    pub async fn server_check(&self, session_id: &str, name: &str) -> OpResult<i32> {
        self.typed(Op::ServerCheck {
            session_id: session_id.into(),
            name: name.into(),
        })
        .await
    }
    pub async fn write_handover(
        &self,
        session_id: &str,
        folder: &str,
        title: &str,
        engines: Vec<EngineAsk>,
        asides: Vec<Aside>,
        opencode: Option<String>,
    ) -> OpResult<HandoverWritten> {
        self.typed(Op::WriteHandover {
            session_id: session_id.into(),
            folder: folder.into(),
            title: title.into(),
            engines,
            asides,
            opencode,
        })
        .await
    }
    pub async fn keep_asides(
        &self,
        session_id: &str,
        folder: &str,
        asides: Vec<Aside>,
    ) -> OpResult<()> {
        self.typed(Op::KeepAsides {
            session_id: session_id.into(),
            folder: folder.into(),
            asides,
        })
        .await
    }
    pub async fn conversation_page(
        &self,
        session_id: &str,
        folder: Option<&str>,
        engine: EngineAsk,
        from: Option<u32>,
        count: u32,
        opencode: Option<String>,
    ) -> OpResult<ConversationPage> {
        self.typed(Op::ConversationPage {
            session_id: session_id.into(),
            folder: folder.map(str::to_string),
            engine,
            from,
            count,
            opencode,
        })
        .await
    }
    pub async fn home(&self) -> OpResult<String> {
        self.typed(Op::Home).await
    }
    pub async fn agent_socket(&self) -> OpResult<String> {
        self.typed(Op::AgentSocket).await
    }
    pub async fn yard_path(&self) -> OpResult<String> {
        self.typed(Op::YardPath).await
    }
    pub async fn base_or_default(&self, repo: &str, configured: &str) -> OpResult<Option<String>> {
        self.typed(Op::BaseOrDefault {
            repo: repo.into(),
            configured: configured.into(),
        })
        .await
    }
    pub async fn create_worktree(
        &self,
        repo: &str,
        root: &str,
        branch: &str,
        base: &str,
    ) -> OpResult<String> {
        self.typed(Op::CreateWorktree {
            repo: repo.into(),
            root: root.into(),
            branch: branch.into(),
            base: base.into(),
        })
        .await
    }
    pub async fn remove_worktree(&self, repo: &str, path: &str, force: bool) -> OpResult<()> {
        if !force {
            return self.remove_clean_worktree(repo, path, Vec::new()).await;
        }
        self.typed::<Value>(Op::RemoveWorktree {
            repo: repo.into(),
            path: path.into(),
            force,
        })
        .await
        .map(|_| ())
    }
    pub async fn remove_clean_worktree(
        &self,
        repo: &str,
        path: &str,
        build_names: Vec<String>,
    ) -> OpResult<()> {
        let (repo, path) = (repo.into(), path.into());
        let op = Op::RemoveCleanWorktree {
            repo,
            path,
            build_names,
        };
        self.typed::<Value>(op).await.map(|_| ())
    }
    pub async fn copy_facts(&self, ask: CopyAsk) -> OpResult<Option<CopyFacts>> {
        self.typed(Op::CopyFacts { ask }).await
    }
    pub async fn copies_under(&self, repo: &str, root: &str) -> OpResult<Vec<String>> {
        let (repo, root) = (repo.into(), root.into());
        self.typed(Op::CopiesUnder { repo, root }).await
    }
    pub async fn copy_size(
        &self,
        path: &str,
        limit: std::time::Duration,
    ) -> OpResult<Option<FolderSize>> {
        let limit_millis = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        let path = path.into();
        self.typed(Op::CopySize { path, limit_millis }).await
    }
    /// What was removed, or why the copy stays.
    pub async fn remove_copy(&self, ask: CopyAsk) -> OpResult<Result<Removed, String>> {
        #[derive(serde::Deserialize)]
        struct Answer {
            removed: Option<Removed>,
            kept: Option<String>,
        }
        let answer: Answer = self.typed(Op::RemoveCopy { ask }).await?;
        Ok(match answer.removed {
            Some(removed) => Ok(removed),
            None => Err(answer.kept.unwrap_or_else(|| "it was not removed".into())),
        })
    }
    pub async fn copy_there(&self, path: &str) -> OpResult<bool> {
        self.typed(Op::CopyThere { path: path.into() }).await
    }
    /// `Err` of the inner result says why it could not be made again.
    pub async fn restore_copy(
        &self,
        ask: CopyAsk,
        branch: Option<String>,
        head: String,
    ) -> OpResult<Result<(), String>> {
        #[derive(serde::Deserialize)]
        struct Answer {
            failed: Option<String>,
        }
        let answer: Answer = self.typed(Op::RestoreCopy { ask, branch, head }).await?;
        Ok(match answer.failed {
            Some(why) => Err(why),
            None => Ok(()),
        })
    }
    pub async fn delete_branch(&self, repo: &str, branch: &str, base: &str) -> OpResult<bool> {
        self.typed(Op::DeleteBranch {
            repo: repo.into(),
            branch: branch.into(),
            base: base.into(),
        })
        .await
    }
    pub async fn next_scratch_branch(&self, repo: &str, day: &str) -> OpResult<String> {
        self.typed(Op::NextScratchBranch {
            repo: repo.into(),
            day: day.into(),
        })
        .await
    }
    pub async fn init_scratch(&self, root: &str, id: &str) -> OpResult<String> {
        self.typed(Op::InitScratch {
            root: root.into(),
            id: id.into(),
        })
        .await
    }
    pub async fn discard_scratch(&self, root: &str, path: &str) -> OpResult<()> {
        self.typed::<Value>(Op::DiscardScratch {
            root: root.into(),
            path: path.into(),
        })
        .await
        .map(|_| ())
    }
    pub async fn graduate(
        &self,
        scratch_root: &str,
        path: &str,
        graduate_root: &str,
        name: &str,
        exact: bool,
    ) -> OpResult<String> {
        self.typed(Op::Graduate {
            scratch_root: scratch_root.into(),
            path: path.into(),
            graduate_root: graduate_root.into(),
            name: name.into(),
            exact,
        })
        .await
    }
    pub async fn origin_url(&self, path: &str) -> OpResult<Option<String>> {
        self.typed(Op::OriginUrl { path: path.into() }).await
    }
    /// None also for a Runner that is too old to look.
    pub async fn folder_mark(&self, path: &str) -> OpResult<Option<String>> {
        match self.typed(Op::FolderMark { path: path.into() }).await {
            Err(e) if e.0 == NEEDS_UPDATE => Ok(None),
            found => found,
        }
    }
    pub async fn changed_lines(&self, path: &str, base: &str) -> OpResult<Option<Changes>> {
        self.typed(Op::ChangedLines {
            path: path.into(),
            base: base.into(),
        })
        .await
    }
    pub async fn changed_between(&self, path: &str, from: &str, to: &str) -> OpResult<Vec<String>> {
        self.typed(Op::ChangedBetween {
            path: path.into(),
            from: from.into(),
            to: to.into(),
        })
        .await
    }
    pub async fn file_patch(
        &self,
        path: &str,
        start: &str,
        file: &str,
    ) -> OpResult<(String, bool)> {
        self.typed(Op::FilePatch {
            path: path.into(),
            start: start.into(),
            file: file.into(),
        })
        .await
    }
    pub async fn limits(&self, agents: Vec<(String, String)>) -> OpResult<LimitsRead> {
        self.typed(Op::Limits { agents }).await
    }
    pub async fn log_written(
        &self,
        agent: AgentKind,
        conversations: Vec<String>,
    ) -> OpResult<Option<DateTime<Utc>>> {
        self.typed(Op::LogWritten {
            agent,
            conversations,
        })
        .await
    }
    /// See `limits::claude_reset`.
    pub async fn claude_reset(&self, conversation: &str) -> OpResult<Option<DateTime<Utc>>> {
        self.typed(Op::ClaudeReset {
            conversation: conversation.into(),
        })
        .await
    }
    pub async fn pushed_branch(&self, path: &str) -> OpResult<Option<(String, String)>> {
        self.typed(Op::PushedBranch { path: path.into() }).await
    }
    pub async fn push_branch(&self, path: &str, branch: &str) -> OpResult<()> {
        let done = self.typed::<Value>(Op::PushBranch {
            path: path.into(),
            branch: branch.into(),
        });
        done.await.map(|_| ())
    }
    /// A Runner too old to say is taken as "yes": the owner's configuration is not overruled.
    pub async fn codex_names_plan_tool(
        &self,
        cwd: &str,
        codex_home: Option<String>,
        executable: Option<String>,
    ) -> bool {
        self.typed(Op::CodexNamesPlanTool {
            executable,
            cwd: cwd.into(),
            codex_home,
        })
        .await
        .unwrap_or(true)
    }
    pub async fn codex_takes_instructions(
        &self,
        cwd: &str,
        codex_home: Option<String>,
        executable: Option<String>,
    ) -> bool {
        self.typed(Op::CodexTakesInstructions {
            executable,
            cwd: cwd.into(),
            codex_home,
        })
        .await
        .unwrap_or(false)
    }
    /// False for a Runner that cannot be asked.
    pub async fn takes_yumdrake(&self) -> bool {
        self.typed(Op::TakesYumdrake).await.unwrap_or(false)
    }
    pub async fn find_codex_conversation(
        &self,
        session_id: &str,
        id: &str,
    ) -> OpResult<Option<CodexConversation>> {
        self.typed(Op::FindCodexConversation {
            session_id: session_id.into(),
            id: id.into(),
        })
        .await
    }
    pub async fn write_aws_config(
        &self,
        path: &str,
        profiles: Vec<AwsProfile>,
    ) -> OpResult<Vec<String>> {
        self.typed(Op::WriteAwsConfig {
            path: path.into(),
            profiles,
        })
        .await
    }
    pub async fn usage(
        &self,
        sessions: Vec<UsageAsk>,
        zone: String,
        days: DayTable,
    ) -> OpResult<Vec<UsageRead>> {
        self.typed(Op::Usage {
            sessions,
            zone,
            days,
        })
        .await
    }
    pub async fn commits_since(&self, path: &str, base: &str) -> OpResult<Option<u32>> {
        let op = Op::CommitsSince {
            repo: path.into(),
            base: base.into(),
        };
        self.typed(op).await
    }
    pub async fn tags_with(
        &self,
        repo: &str,
        commit: Option<String>,
        names: Vec<String>,
    ) -> OpResult<switchyard_proto::TagsFound> {
        let op = Op::TagsWith {
            repo: repo.into(),
            commit,
            names,
        };
        match self.typed(op).await {
            // One that is too old tells of no tag.
            Err(e) if e.0 == NEEDS_UPDATE => Ok(Default::default()),
            found => found,
        }
    }
    /// A Runner that is too old to read them is like logs that are not understood.
    pub async fn workers(&self, ask: WorkersAsk) -> OpResult<Workers> {
        match self.typed(Op::Workers { ask }).await {
            Err(e) if e.0 == NEEDS_UPDATE => Ok(Workers {
                supported: false,
                workers: Vec::new(),
            }),
            found => found,
        }
    }
    pub async fn worker(&self, ask: WorkersAsk, worker: &str) -> OpResult<WorkerDetail> {
        let op = Op::Worker {
            ask,
            worker: worker.into(),
        };
        match self.typed(op).await {
            Err(e) if e.0 == NEEDS_UPDATE => Ok(WorkerDetail::default()),
            found => found,
        }
    }
    /// `None`: not a folder of a git work tree. A Runner too old to look is an error.
    pub async fn branch_facts(&self, path: &str, with_base: bool) -> OpResult<Option<BranchFacts>> {
        self.typed(Op::BranchFacts {
            path: path.into(),
            with_base,
        })
        .await
    }
    /// `None`: a Runner too old to look.
    pub async fn running(&self, folders: Vec<(String, String)>) -> OpResult<Option<Vec<Found>>> {
        match self.typed(Op::Running { folders }).await {
            Err(e) if e.0 == NEEDS_UPDATE => Ok(None),
            found => found.map(Some),
        }
    }
    /// What kept the process from being signalled, if anything.
    pub async fn stop_running(
        &self,
        pid: u32,
        start: u64,
        force: bool,
    ) -> OpResult<Option<StopError>> {
        self.typed(Op::StopRunning { pid, start, force }).await
    }
    /// `None`: not a folder of git, or too many files to list, or a Runner too old to say.
    pub async fn tracked_files(
        &self,
        path: &str,
        under: Vec<String>,
    ) -> OpResult<Option<Vec<String>>> {
        let op = Op::TrackedFiles {
            path: path.into(),
            under,
        };
        match self.typed(op).await {
            Err(e) if e.0 == NEEDS_UPDATE => Ok(None),
            found => found,
        }
    }
    /// What git said when it did not work.
    pub async fn fetch(&self, repo: &str) -> OpResult<Option<String>> {
        self.typed(Op::Fetch { repo: repo.into() }).await
    }
    /// `None`: the Runner there is too old to be asked.
    pub async fn ask(&self, ask: crate::ask::Ask) -> OpResult<Option<Value>> {
        match self.typed(Op::Ask { ask: Box::new(ask) }).await {
            Err(e) if e.0 == NEEDS_UPDATE => Ok(None),
            answered => answered.map(Some),
        }
    }
    pub async fn forget_session(&self, session_id: &str) -> OpResult<()> {
        let done = self.typed::<Value>(Op::ForgetSession {
            session_id: session_id.into(),
        });
        done.await.map(|_| ())
    }
    pub async fn diff(&self, path: &str, base: &str) -> OpResult<DiffResult> {
        self.typed(Op::Diff {
            path: path.into(),
            base: base.into(),
        })
        .await
    }
    pub async fn write_file(&self, path: &str, content: &str, mode: u32) -> OpResult<()> {
        self.typed::<Value>(Op::WriteFile {
            path: path.into(),
            content: content.into(),
            mode,
        })
        .await
        .map(|_| ())
    }
    pub async fn read_file(&self, path: &str) -> OpResult<Option<String>> {
        self.typed(Op::ReadFile { path: path.into() }).await
    }
    pub async fn has_transcript(&self, id: &str) -> OpResult<bool> {
        self.typed(Op::HasTranscript { id: id.into() }).await
    }
    pub async fn remove_file(&self, path: &str) -> OpResult<()> {
        self.typed::<Value>(Op::RemoveFile { path: path.into() })
            .await
            .map(|_| ())
    }
    pub async fn attachments(&self, folder: &str) -> OpResult<Vec<String>> {
        self.typed(Op::Attachments {
            folder: folder.into(),
        })
        .await
    }
    pub async fn put_attachment(
        &self,
        folder: &str,
        name: &str,
        offset: u64,
        data: String,
        last: bool,
    ) -> OpResult<()> {
        self.typed::<Value>(Op::PutAttachment {
            folder: folder.into(),
            name: name.into(),
            offset,
            data,
            last,
        })
        .await
        .map(|_| ())
    }
    pub async fn remove_attachments(&self, folder: &str, names: Vec<String>) -> OpResult<()> {
        self.typed::<Value>(Op::RemoveAttachments {
            folder: folder.into(),
            names,
        })
        .await
        .map(|_| ())
    }
    pub async fn is_dir(&self, path: &str) -> OpResult<bool> {
        self.typed(Op::IsDir { path: path.into() }).await
    }
    /// The owner's choices for Claude Code, Codex and OpenCode, when there are any. An OpenCode
    /// of "" is looked up; `None` does not ask about it.
    pub async fn check_clis(
        &self,
        [claude, codex, opencode]: [Option<String>; 3],
    ) -> OpResult<Vec<switchyard_proto::CliCheck>> {
        self.typed(Op::CheckClis {
            claude,
            codex,
            opencode,
        })
        .await
    }
    /// The inner error is a refusal, in words for the owner.
    pub async fn check_program(&self, path: &str) -> OpResult<Result<String, String>> {
        self.typed(Op::CheckProgram { path: path.into() }).await
    }
    /// `None`: not known (not found, no answer, an older Runner without this op).
    pub async fn help_names_flag(
        &self,
        agent: AgentKind,
        executable: Option<&str>,
        flag: &str,
    ) -> Option<bool> {
        self.typed::<Option<bool>>(Op::HelpNamesFlag {
            agent,
            executable: executable.map(str::to_string),
            flag: flag.into(),
        })
        .await
        .ok()
        .flatten()
    }
    pub async fn rules(&self, agent: AgentKind, repo: &str, cwd: &str) -> OpResult<Vec<RuleFile>> {
        self.typed(Op::Rules {
            agent,
            repo: repo.into(),
            cwd: cwd.into(),
        })
        .await
    }
}

#[cfg(test)]
mod check_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_check_outlasts_a_slow_key_store() {
        // The password helper of `ssh` waits 30 seconds, after up to 10 to connect.
        let backend = LocalBackend::new(PathBuf::from("/nowhere"));
        assert_eq!(backend.check_limit, Duration::from_secs(52));
    }

    fn sh(script: &str) -> std::process::Child {
        Command::new("/bin/sh")
            .args(["-c", script])
            .process_group(0)
            .spawn()
            .unwrap()
    }

    // A group keeps its number only while somebody, a zombie too, holds it: a leader that was
    // reaped could leave the number to another group before the signal is sent.
    #[test]
    fn a_child_that_was_waited_for_is_not_reaped_yet() {
        let mut child = sh("exit 3");
        assert!(exited_within(&child, Duration::from_secs(5)).unwrap());
        // Linux only: macOS answers signal 0 that nothing is there for a group of a zombie alone,
        // though the number is held just the same.
        #[cfg(target_os = "linux")]
        // SAFETY: signal 0 only asks whether the group is there.
        assert_eq!(unsafe { libc::killpg(child.id() as i32, 0) }, 0);
        // Still ours to collect, on both.
        assert_eq!(child.wait().unwrap().code(), Some(3));
    }

    #[test]
    fn a_child_that_still_runs_is_said_to() {
        let mut child = sh("sleep 30");
        assert!(!exited_within(&child, Duration::from_millis(100)).unwrap());
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
