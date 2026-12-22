//! Workspace operations Core asks a host to perform: git worktrees and scratch folders,
//! small files under `.switchyard/`, rule discovery. The same [`Op`] values run in-process for
//! the local host ([`LocalBackend`]) and travel over the link for remote hosts, where the
//! Runner executes them with [`OpExecutor`].

use crate::gitrec::{self, GitRecord, GitSession, SessionGit};
use crate::host::{
    self, AgentFolders, CallToClassify, CheckedFolder, ClassifiedCall, FolderToOffer, SandboxFiles,
    SandboxRequest, StoredFolder, UsableFolders,
};
use crate::server::Executor;
use crate::usage::{self, UsageAsk, UsageRead};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use switchyard_policies::SandboxPaths;
use switchyard_proto::{error_code, AgentKind, RpcError, RuleFile};
use switchyard_usage::DayTable;
use switchyard_workspace::{git, rules};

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

/// One Claude settings file as read on a host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SettingsFile {
    pub path: String,
    /// None when the file does not exist.
    pub text: Option<String>,
    /// Why it exists but could not be read.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffResult {
    pub base: String,
    pub patch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Home,
    /// Where `yard` on that host finds Core (the Runner's agent socket for remote hosts).
    AgentSocket,
    /// Opens the agent socket of one session on this host; returns its path.
    OpenAgentSocket {
        session_id: String,
    },
    CloseAgentSocket {
        session_id: String,
    },
    /// Absolute path of the `yard` executable on that host.
    YardPath,
    CreateWorktree {
        repo: String,
        root: String,
        branch: String,
        base: String,
    },
    RemoveWorktree {
        repo: String,
        root: String,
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
    /// Against the repository recorded for the session, when there is one.
    Diff {
        session_id: String,
        path: String,
        base: String,
    },
    /// Pins the git layout and push URL of a new workspace; returns the URL.
    RecordGit {
        session: GitSession,
    },
    /// Pushes the session's branch with this computer's own git access. `url` is the origin Core
    /// wrote down when the session was made: another one than recorded here is refused.
    PushBranch {
        session_id: String,
        url: String,
        branch: String,
    },
    /// What the sandbox may write of the session's repository; makes its layout safe for that.
    SessionGit {
        session: GitSession,
    },
    /// An agent ended: its repository gets its layout back unless others work in it.
    ReleaseGit {
        session: GitSession,
        in_use: Vec<String>,
    },
    /// The same for what a crash or a lost connection left; each with whether an agent may run.
    ReleaseLeftGit {
        sessions: Vec<(GitSession, bool)>,
    },
    /// Does Codex have this conversation in the session's private `CODEX_HOME`?
    HasCodexConversation {
        session_id: String,
        id: String,
    },
    /// Token totals per day of these sessions, from the CLIs' own logs. `days` is the calendar of
    /// Core's computer, `zone` its name in the marks.
    Usage {
        sessions: Vec<UsageAsk>,
        zone: String,
        days: DayTable,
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
    IsDir {
        path: String,
    },
    /// Hooks, MCP servers and LFS use of a repository.
    ProjectScan {
        path: String,
    },
    /// Does Claude have a transcript for this conversation under `~/.claude/projects`?
    HasTranscript {
        id: String,
    },
    /// Removes a file directly inside a `.switchyard` directory; absent is fine.
    RemoveFile {
        path: String,
    },
    /// Symlink `link` (inside a `.switchyard` dir) to an existing absolute `target`; skipped if the target is absent.
    LinkFile {
        target: String,
        link: String,
    },
    Rules {
        agent: AgentKind,
        repo: String,
        cwd: String,
    },
    /// The files of an agent's sandbox, made from the facts of this computer.
    SandboxFiles {
        request: Box<SandboxRequest>,
    },
    /// What a tool call would touch, as this computer's disk shows it.
    ClassifyCall {
        call: Box<CallToClassify>,
    },
    /// Opened folders, looked at again.
    UsableFolders {
        folders: Vec<StoredFolder>,
    },
    /// A folder the owner named, resolved.
    CheckFolder {
        folder: String,
    },
    /// The folder an approval for writing `path` could open.
    FolderToOffer {
        path: String,
    },
    /// Which of these agents work in one of `folders`.
    AgentsIn {
        folders: Vec<String>,
        agents: Vec<AgentFolders>,
    },
    /// Claude Code and Codex on this host: found, version, logged in (`hosts.check`). A path is
    /// the owner's choice for this host, as `check_program` answered it.
    CheckClis {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        claude: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        codex: Option<String>,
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
    /// The owner's Claude settings (`~/.claude/settings.json`, `settings.local.json`) and, when
    /// given, the project's own, to find the folders they open for writing.
    ClaudeSettings {
        project: Option<String>,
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

#[derive(Clone)]
pub struct LocalBackend {
    home: PathBuf,
    agent_socket: PathBuf,
    sockets: Option<Arc<crate::agents::AgentSockets>>,
    yard: PathBuf,
    programs: Option<Arc<crate::programs::ProgramFinder>>,
    facts: SandboxPaths,
}

impl LocalBackend {
    /// Agents get the owner's own `PATH`, and a program given by name is looked up there.
    pub fn with_programs(mut self, programs: Arc<crate::programs::ProgramFinder>) -> Self {
        self.programs = Some(programs);
        self
    }

    pub fn new(home: PathBuf) -> Self {
        Self {
            programs: None,
            facts: host::runner_facts(&home, &home.join(".local/state/switchyard-runner")),
            home,
            agent_socket: PathBuf::new(),
            sockets: None,
            yard: PathBuf::from("yard"),
        }
    }

    pub fn with_agent_socket(mut self, path: PathBuf) -> Self {
        self.agent_socket = path;
        self
    }

    pub fn with_agent_sockets(mut self, sockets: Arc<crate::agents::AgentSockets>) -> Self {
        self.sockets = Some(sockets);
        self
    }

    /// What the sandboxes of this computer's agents are made from: its system, sockets and
    /// Switchyard's own places.
    pub fn with_facts(mut self, facts: SandboxPaths) -> Self {
        self.facts = facts;
        self
    }

    pub fn with_yard(mut self, path: PathBuf) -> Self {
        self.yard = path;
        self
    }

    fn execute(&self, op: Op) -> OpResult<Value> {
        let p = |s: &str| PathBuf::from(s);
        Ok(match op {
            Op::Home => json!(self.home.to_string_lossy()),
            Op::AgentSocket => json!(self.agent_socket.to_string_lossy()),
            Op::OpenAgentSocket { session_id } => {
                let sockets = self
                    .sockets
                    .as_ref()
                    .ok_or_else(|| OpError("per-session sockets are not available".into()))?;
                json!(sockets
                    .open(&session_id)
                    .map_err(|e| OpError(e.to_string()))?
                    .to_string_lossy())
            }
            Op::CloseAgentSocket { session_id } => {
                if let Some(sockets) = &self.sockets {
                    sockets.close(&session_id);
                }
                json!({})
            }
            Op::YardPath => json!(self.yard.to_string_lossy()),
            Op::CreateWorktree {
                repo,
                root,
                branch,
                base,
            } => {
                json!(git::create_worktree(&p(&repo), &p(&root), &branch, &base)?.to_string_lossy())
            }
            Op::RemoveWorktree {
                repo,
                root,
                path,
                force,
            } => {
                git::remove_worktree(&p(&repo), &p(&root), &p(&path), force)?;
                json!({})
            }
            Op::DeleteBranch { repo, branch, base } => {
                json!(git::delete_branch_without_commits(
                    &p(&repo),
                    &branch,
                    &base
                )?)
            }
            Op::NextScratchBranch { repo, day } => {
                let day = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d")
                    .map_err(|_| OpError("day must be YYYY-MM-DD".into()))?;
                json!(git::next_scratch_branch(&p(&repo), day)?)
            }
            Op::InitScratch { root, id } => {
                json!(git::init_scratch(&p(&root), &id)?.to_string_lossy())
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
                let graduate = if exact {
                    git::graduate_as
                } else {
                    git::graduate
                };
                json!(
                    graduate(&p(&scratch_root), &p(&path), &p(&graduate_root), &name)?
                        .to_string_lossy()
                )
            }
            Op::Diff {
                session_id,
                path,
                base,
            } => {
                let d = match GitRecord::load(&self.facts.data_dir, &session_id) {
                    Some(record) => git::diff_checkout_vs_base(&record.checkout, &base)?,
                    None => git::diff_vs_base(&p(&path), &base)?,
                };
                json!(DiffResult {
                    base: d.base,
                    patch: d.patch
                })
            }
            Op::WriteFile {
                path,
                content,
                mode,
            } => {
                use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                let path = checked_state_path(&path)?;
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
                json!({})
            }
            Op::ReadFile { path } => {
                let path = checked_state_path(&path)?;
                match std::fs::read(&path) {
                    Ok(bytes) if bytes.len() <= 4 << 20 => json!(String::from_utf8_lossy(&bytes)),
                    Ok(_) => return Err(OpError("file too large".into())),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
                    Err(e) => return Err(e.into()),
                }
            }
            Op::LinkFile { target, link } => {
                let link = checked_state_path(&link)?;
                let linked = Path::new(&target).is_absolute() && Path::new(&target).is_file();
                if linked {
                    let _ = std::fs::remove_file(&link);
                    std::os::unix::fs::symlink(&target, &link)?;
                }
                json!(linked)
            }
            Op::ProjectScan { path } => json!(switchyard_workspace::project::scan(&p(&path))),
            Op::RecordGit { session } => {
                let record = GitRecord::capture(&self.facts.data_dir, &session);
                json!(record.and_then(|r| r.push_url))
            }
            Op::PushBranch {
                session_id,
                url,
                branch,
            } => {
                let record = GitRecord::load(&self.facts.data_dir, &session_id)
                    .ok_or_else(|| OpError("no git layout was recorded for this session".into()))?;
                let recorded = record.remote().map_err(OpError)?;
                if recorded.as_str() != url {
                    return Err(OpError(
                        "the repository recorded here for this session is another one".into(),
                    ));
                }
                record.checkout.push(&recorded, &branch)?;
                json!({})
            }
            Op::SessionGit { session } => json!(gitrec::session_git(
                &self.facts.data_dir,
                &session,
                self.facts.platform
            )),
            Op::ReleaseGit { session, in_use } => {
                gitrec::release_git(&session, &in_use);
                json!({})
            }
            Op::ReleaseLeftGit { sessions } => {
                let (git, runs): (Vec<GitSession>, Vec<bool>) = sessions.into_iter().unzip();
                gitrec::release_left_git(&self.facts.data_dir, &git, |at| runs[at]);
                json!({})
            }
            Op::HasCodexConversation { session_id, id } => {
                let dir = gitrec::session_dir(&self.facts.data_dir, &session_id);
                json!(dir.is_some_and(|dir| crate::usage::has_conversation(&dir, &id)))
            }
            Op::Usage {
                sessions,
                zone,
                days,
            } => {
                let read = |ask| usage::read(&self.home, &self.facts.data_dir, ask, &zone, &days);
                json!(sessions.iter().filter_map(read).collect::<Vec<_>>())
            }
            Op::ForgetSession { session_id } => {
                let dir = gitrec::session_dir(&self.facts.data_dir, &session_id)
                    .ok_or_else(|| OpError("that is not the id of a session".into()))?;
                match std::fs::remove_dir_all(dir) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => json!({}),
                }
            }
            Op::HasTranscript { id } => {
                let projects = self.home.join(".claude/projects");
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
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => json!({}),
                }
            }
            Op::IsDir { path } => json!(Path::new(&path).is_dir()),
            Op::Rules { agent, repo, cwd } => {
                json!(rules::discover(agent, &self.home, &p(&repo), &p(&cwd)))
            }
            Op::CheckProgram { path } => json!(crate::programs::check_typed(&path, &self.home)),
            Op::CheckClis { claude, codex } => {
                let programs = self.programs.clone().unwrap_or_else(|| {
                    Arc::new(crate::programs::ProgramFinder::from_env(&self.home))
                });
                json!(crate::check::check_clis(
                    [
                        claude.as_deref().map(Path::new),
                        codex.as_deref().map(Path::new)
                    ],
                    &programs,
                    std::time::Duration::from_secs(8)
                ))
            }
            Op::HelpNamesFlag {
                agent,
                executable,
                flag,
            } => {
                let programs = self.programs.clone().unwrap_or_else(|| {
                    Arc::new(crate::programs::ProgramFinder::from_env(&self.home))
                });
                let chosen = executable.map(PathBuf::from).filter(|p| p.is_file());
                json!(crate::check::help_names_flag(
                    agent,
                    chosen.as_deref(),
                    &programs,
                    &self.home,
                    &flag,
                    std::time::Duration::from_secs(3)
                ))
            }
            Op::SandboxFiles { request } => {
                json!(host::sandbox_files(*request, &self.facts, &self.home))
            }
            Op::ClassifyCall { call } => {
                json!(host::classify_call(*call, &self.facts, &self.home))
            }
            Op::UsableFolders { folders } => {
                json!(host::usable_folders(&folders, &self.facts.own_places))
            }
            Op::CheckFolder { folder } => {
                json!(host::check_folder(
                    &folder,
                    &self.facts.own_places,
                    &self.home
                ))
            }
            Op::FolderToOffer { path } => json!(host::folder_to_offer(
                &p(&path),
                &self.facts.own_places,
                &self.home,
                self.programs.clone()
            )),
            Op::AgentsIn { folders, agents } => {
                json!(host::agents_in(&folders, agents, &self.home))
            }
            Op::ClaudeSettings { project } => {
                let mut files = vec![
                    self.home.join(".claude/settings.json"),
                    self.home.join(".claude/settings.local.json"),
                ];
                if let Some(project) = project {
                    files.push(Path::new(&project).join(".claude/settings.json"));
                    files.push(Path::new(&project).join(".claude/settings.local.json"));
                }
                json!(files
                    .into_iter()
                    .map(|path| read_settings_file(&path))
                    .collect::<Vec<_>>())
            }
        })
    }
}

fn uuid_like() -> String {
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
        })?;
        self.0.run(op).await.map_err(|e| RpcError {
            code: error_code::INTERNAL,
            message: e.0,
        })
    }
}

/// Typed convenience over a [`Backend`].
#[derive(Clone)]
pub struct Workspace(pub Arc<dyn Backend>);

impl Workspace {
    async fn typed<T: serde::de::DeserializeOwned>(&self, op: Op) -> OpResult<T> {
        let value = self.0.run(op).await?;
        serde_json::from_value(value).map_err(|e| OpError(format!("unexpected result: {e}")))
    }
    pub async fn home(&self) -> OpResult<String> {
        self.typed(Op::Home).await
    }
    pub async fn agent_socket(&self) -> OpResult<String> {
        self.typed(Op::AgentSocket).await
    }
    /// This session's own agent socket on the host (the Runner's shared one serves no session).
    pub async fn open_agent_socket(&self, session_id: &str) -> OpResult<String> {
        self.typed(Op::OpenAgentSocket {
            session_id: session_id.into(),
        })
        .await
    }
    pub async fn close_agent_socket(&self, session_id: &str) -> OpResult<()> {
        self.typed::<Value>(Op::CloseAgentSocket {
            session_id: session_id.into(),
        })
        .await
        .map(|_| ())
    }
    pub async fn yard_path(&self) -> OpResult<String> {
        self.typed(Op::YardPath).await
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
    pub async fn remove_worktree(
        &self,
        repo: &str,
        root: &str,
        path: &str,
        force: bool,
    ) -> OpResult<()> {
        self.typed::<Value>(Op::RemoveWorktree {
            repo: repo.into(),
            root: root.into(),
            path: path.into(),
            force,
        })
        .await
        .map(|_| ())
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
    pub async fn record_git(&self, session: GitSession) -> OpResult<Option<String>> {
        self.typed(Op::RecordGit { session }).await
    }
    pub async fn push_branch(&self, session_id: &str, url: &str, branch: &str) -> OpResult<()> {
        let done = self.typed::<Value>(Op::PushBranch {
            session_id: session_id.into(),
            url: url.into(),
            branch: branch.into(),
        });
        done.await.map(|_| ())
    }
    pub async fn session_git(&self, session: GitSession) -> OpResult<SessionGit> {
        self.typed(Op::SessionGit { session }).await
    }
    pub async fn release_git(&self, session: GitSession, in_use: Vec<String>) -> OpResult<()> {
        let done = self.typed::<Value>(Op::ReleaseGit { session, in_use });
        done.await.map(|_| ())
    }
    pub async fn release_left_git(&self, sessions: Vec<(GitSession, bool)>) -> OpResult<()> {
        let done = self.typed::<Value>(Op::ReleaseLeftGit { sessions });
        done.await.map(|_| ())
    }
    pub async fn has_codex_conversation(&self, session_id: &str, id: &str) -> OpResult<bool> {
        self.typed(Op::HasCodexConversation {
            session_id: session_id.into(),
            id: id.into(),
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
    pub async fn forget_session(&self, session_id: &str) -> OpResult<()> {
        let done = self.typed::<Value>(Op::ForgetSession {
            session_id: session_id.into(),
        });
        done.await.map(|_| ())
    }
    pub async fn diff(&self, session_id: &str, path: &str, base: &str) -> OpResult<DiffResult> {
        self.typed(Op::Diff {
            session_id: session_id.into(),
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
    pub async fn link_file(&self, target: &str, link: &str) -> OpResult<bool> {
        self.typed(Op::LinkFile {
            target: target.into(),
            link: link.into(),
        })
        .await
    }
    pub async fn project_scan(
        &self,
        path: &str,
    ) -> OpResult<switchyard_workspace::project::ProjectScan> {
        self.typed(Op::ProjectScan { path: path.into() }).await
    }
    pub async fn has_transcript(&self, id: &str) -> OpResult<bool> {
        self.typed(Op::HasTranscript { id: id.into() }).await
    }
    pub async fn remove_file(&self, path: &str) -> OpResult<()> {
        self.typed::<Value>(Op::RemoveFile { path: path.into() })
            .await
            .map(|_| ())
    }
    pub async fn is_dir(&self, path: &str) -> OpResult<bool> {
        self.typed(Op::IsDir { path: path.into() }).await
    }
    /// The owner's choices for Claude Code and Codex, when there are any.
    pub async fn check_clis(
        &self,
        [claude, codex]: [Option<String>; 2],
    ) -> OpResult<Vec<switchyard_proto::CliCheck>> {
        self.typed(Op::CheckClis { claude, codex }).await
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
    pub async fn sandbox_files(&self, request: SandboxRequest) -> OpResult<SandboxFiles> {
        self.typed(Op::SandboxFiles {
            request: Box::new(request),
        })
        .await
    }
    pub async fn classify_call(&self, call: CallToClassify) -> OpResult<ClassifiedCall> {
        self.typed(Op::ClassifyCall {
            call: Box::new(call.without_contents()),
        })
        .await
    }
    pub async fn usable_folders(&self, folders: Vec<StoredFolder>) -> OpResult<UsableFolders> {
        self.typed(Op::UsableFolders { folders }).await
    }
    /// The inner error is a refusal, in words for the owner.
    pub async fn check_folder(&self, folder: &str) -> OpResult<Result<CheckedFolder, String>> {
        self.typed(Op::CheckFolder {
            folder: folder.into(),
        })
        .await
    }
    pub async fn folder_to_offer(&self, path: &Path) -> OpResult<Option<FolderToOffer>> {
        self.typed(Op::FolderToOffer {
            path: path.to_string_lossy().into_owned(),
        })
        .await
    }
    pub async fn agents_in(
        &self,
        folders: Vec<String>,
        agents: Vec<AgentFolders>,
    ) -> OpResult<Vec<String>> {
        self.typed(Op::AgentsIn { folders, agents }).await
    }
    pub async fn claude_settings(&self, project: Option<&str>) -> OpResult<Vec<SettingsFile>> {
        self.typed(Op::ClaudeSettings {
            project: project.map(String::from),
        })
        .await
    }
}

/// Reads one settings file for the extra-folder scan: absent is fine, a symlink or anything
/// unreadable is reported (it is never followed, since it could point anywhere).
fn read_settings_file(path: &Path) -> SettingsFile {
    let shown = path.to_string_lossy().into_owned();
    let outcome = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
            Err("not a regular file".to_string())
        }
        Ok(meta) if meta.len() > 1 << 20 => Err("larger than 1 MiB".to_string()),
        Ok(_) => match std::fs::read(path) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "not UTF-8".to_string()),
            Err(e) => Err(e.to_string()),
        },
    };
    match outcome {
        Ok(text) => SettingsFile {
            path: shown,
            text,
            error: None,
        },
        Err(error) => SettingsFile {
            path: shown,
            text: None,
            error: Some(error),
        },
    }
}
