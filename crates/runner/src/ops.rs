//! Workspace operations Core asks a host to perform: git worktrees and scratch folders, tmux,
//! small files under `.switchyard/`, rule discovery. The same [`Op`] values run in-process for
//! the local host ([`LocalBackend`]) and travel over the link for remote hosts, where the
//! Runner executes them with [`OpExecutor`].

use crate::server::Executor;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use switchyard_proto::{error_code, AgentKind, ApprovalDecision, RpcError, RuleFile};
use switchyard_workspace::state::{
    detect_trust_prompt, plan_answer, AnswerPlan, TrustPrompt, TrustYes,
};
use switchyard_workspace::tmux::{Key, NewSession, Tmux};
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TmuxNew {
    pub name: String,
    pub cwd: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub argv: Vec<String>,
}

/// One Claude settings file as read on a host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SettingsFile {
    pub path: String,
    /// None when the file does not exist.
    pub text: Option<String>,
    /// Why it exists but could not be read.
    pub error: Option<String>,
}

/// The agent's input box: idle with nothing typed, and whatever the owner typed and did not send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxState {
    pub idle: bool,
    /// Working, or a hook is running: nothing may restart it.
    pub busy: bool,
    pub typed: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneInfo {
    pub dead: bool,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Answered {
    Sent { label: String },
    NoPrompt,
    DetailMismatch,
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
    },
    Diff {
        path: String,
        base: String,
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
    /// `remote.origin.url` of a checkout, read without running git (the config is parsed from a
    /// private copy); `null` when there is none.
    OriginUrl {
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
    /// Claude Code and Codex on this host: found, version, logged in (`hosts.check`).
    CheckClis,
    TmuxNew(TmuxNew),
    TmuxKill {
        name: String,
    },
    TmuxExists {
        name: String,
    },
    TmuxList,
    TmuxCapture {
        name: String,
        history: u32,
    },
    /// Is the agent idle at an empty input box, and what is typed there unsent?
    TmuxBox {
        name: String,
    },
    /// The owner's Claude settings (`~/.claude/settings.json`, `settings.local.json`) and, when
    /// given, the project's own, to find the folders they open for writing.
    ClaudeSettings {
        project: Option<String>,
    },
    TmuxStatus {
        name: String,
    },
    TmuxSendText {
        name: String,
        text: String,
    },
    TmuxSendKey {
        name: String,
        key: String,
    },
    TmuxAnswer {
        name: String,
        decision: ApprovalDecision,
        detail: Option<String>,
    },
    /// Answers Claude's trust dialog with "Yes", but only when the screen shows exactly that
    /// dialog naming exactly `path`. Returns whether a key was sent.
    TmuxTrustFolder {
        name: String,
        path: String,
    },
    /// Like `TmuxAnswer` but sends nothing: `Sent` means the answer would be sent.
    TmuxCheckPrompt {
        name: String,
        decision: ApprovalDecision,
        detail: Option<String>,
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

pub struct RemoteBackend(pub Arc<dyn OpCaller>);

#[async_trait]
impl Backend for RemoteBackend {
    async fn run(&self, op: Op) -> OpResult<Value> {
        let (name, args) = op.to_exec();
        Ok(self.0.exec(&name, args).await?)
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
    tmux: Tmux,
    home: PathBuf,
    agent_socket: PathBuf,
    sockets: Option<Arc<crate::agents::AgentSockets>>,
    yard: PathBuf,
    programs: Option<Arc<crate::programs::ProgramFinder>>,
}

impl LocalBackend {
    /// Selects "Yes" in the trust dialog. "No, exit" is preselected, so Enter is sent only once
    /// the screen shows the cursor on "Yes" for the same folder.
    fn choose_trust(&self, name: &str, prompt: &TrustPrompt) -> OpResult<bool> {
        let arrow = match &prompt.yes {
            TrustYes::Key(digit) => {
                self.tmux.send_text(name, digit)?;
                return Ok(true);
            }
            TrustYes::Selected => {
                self.tmux.send_key(name, Key::Enter)?;
                return Ok(true);
            }
            TrustYes::Above => Key::Up,
            TrustYes::Below => Key::Down,
        };
        self.tmux.send_key(name, arrow)?;
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let now = detect_trust_prompt(&self.tmux.capture_pane(name, 0)?);
            if now.is_some_and(|p| p.path == prompt.path && p.yes == TrustYes::Selected) {
                self.tmux.send_key(name, Key::Enter)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Agents get the owner's own `PATH`, and a program given by name is looked up there.
    pub fn with_programs(mut self, programs: Arc<crate::programs::ProgramFinder>) -> Self {
        self.programs = Some(programs);
        self
    }

    /// The tmux server may have been started by an older Core with another `PATH`, so every agent
    /// is given its own.
    fn resolve_program(&self, new: &mut NewSession) -> OpResult<()> {
        let (Some(programs), Some(name)) = (&self.programs, new.argv.first().cloned()) else {
            return Ok(());
        };
        let program = if name.contains('/') {
            PathBuf::from(&name)
        } else {
            programs.find(&name).ok_or_else(|| {
                OpError(format!(
                    "{name} was not found. Install it, then retry. For this computer you can also set its path in Settings."
                ))
            })?
        };
        new.env
            .entry("PATH".into())
            .or_insert_with(|| programs.path_for(&program));
        new.argv[0] = program.to_string_lossy().into_owned();
        Ok(())
    }

    pub fn new(tmux: Tmux, home: PathBuf) -> Self {
        Self {
            programs: None,
            tmux,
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
            } => json!(
                git::graduate(&p(&scratch_root), &p(&path), &p(&graduate_root), &name)?
                    .to_string_lossy()
            ),
            Op::Diff { path, base } => {
                let d = git::diff_vs_base(&p(&path), &base)?;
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
            Op::OriginUrl { path } => {
                use switchyard_workspace::safegit::Checkout;
                let path = p(&path);
                let checkout = Checkout::open_main(&path)
                    .or_else(|_| Checkout::open_standalone(&path))
                    .ok();
                json!(checkout
                    .and_then(|c| c.read_remote_url("origin").ok())
                    .map(|u| u.as_str().to_string()))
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
            Op::CheckClis => {
                let programs = self.programs.clone().unwrap_or_else(|| {
                    Arc::new(crate::programs::ProgramFinder::from_env(&self.home))
                });
                json!(crate::check::check_clis(
                    &programs,
                    std::time::Duration::from_secs(8)
                ))
            }
            Op::TmuxNew(spec) => {
                let mut new = NewSession::new(spec.name, spec.cwd, spec.argv);
                new.env = spec.env;
                self.resolve_program(&mut new)?;
                self.tmux.new_session(&new)?;
                json!({})
            }
            Op::TmuxKill { name } => {
                self.tmux.kill(&name)?;
                json!({})
            }
            Op::TmuxExists { name } => json!(self.tmux.exists(&name)?),
            Op::TmuxList => json!(self.tmux.list_sessions()?),
            Op::TmuxCapture { name, history } => json!(self.tmux.capture_pane(&name, history)?),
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
            Op::TmuxBox { name } => {
                let styled = self.tmux.capture_pane_styled(&name)?;
                json!(BoxState {
                    idle: switchyard_workspace::state::agent_idle_at_empty_box(&styled),
                    busy: switchyard_workspace::state::agent_busy(&styled),
                    typed: switchyard_workspace::state::input_box_text(&styled),
                })
            }
            Op::TmuxStatus { name } => {
                if !self.tmux.exists(&name)? {
                    Value::Null
                } else {
                    let s = self.tmux.pane_status(&name)?;
                    json!(PaneInfo {
                        dead: s.dead,
                        exit_code: s.exit_code
                    })
                }
            }
            Op::TmuxSendText { name, text } => {
                self.tmux.send_text(&name, &text)?;
                json!({})
            }
            Op::TmuxSendKey { name, key } => {
                let key = match key.as_str() {
                    "enter" => Key::Enter,
                    "escape" => Key::Escape,
                    "ctrl_c" => Key::CtrlC,
                    "tab" => Key::Tab,
                    "up" => Key::Up,
                    "down" => Key::Down,
                    other => return Err(OpError(format!("unknown key {other}"))),
                };
                self.tmux.send_key(&name, key)?;
                json!({})
            }
            Op::TmuxCheckPrompt {
                name,
                decision,
                detail,
            } => {
                let screen = self.tmux.capture_pane(&name, 0)?;
                json!(match plan_answer(&screen, decision, detail.as_deref()) {
                    AnswerPlan::Send { label, .. } => Answered::Sent { label },
                    AnswerPlan::NoPrompt => Answered::NoPrompt,
                    AnswerPlan::DetailMismatch => Answered::DetailMismatch,
                })
            }
            Op::TmuxTrustFolder { name, path } => {
                let screen = self.tmux.capture_pane(&name, 0)?;
                let sent = match detect_trust_prompt(&screen) {
                    Some(prompt) => {
                        let wanted = std::path::Path::new(&path);
                        let shown = std::path::Path::new(&prompt.path);
                        let same = shown == wanted
                            || match (std::fs::canonicalize(shown), std::fs::canonicalize(wanted)) {
                                (Ok(a), Ok(b)) => a == b,
                                _ => false,
                            };
                        same && self.choose_trust(&name, &prompt)?
                    }
                    None => false,
                };
                json!(sent)
            }
            Op::TmuxAnswer {
                name,
                decision,
                detail,
            } => {
                let screen = self.tmux.capture_pane(&name, 0)?;
                let out = match plan_answer(&screen, decision, detail.as_deref()) {
                    AnswerPlan::Send { key, label } => {
                        self.tmux.send_text(&name, &key)?;
                        Answered::Sent { label }
                    }
                    AnswerPlan::NoPrompt => Answered::NoPrompt,
                    AnswerPlan::DetailMismatch => Answered::DetailMismatch,
                };
                json!(out)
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
    ) -> OpResult<String> {
        self.typed(Op::Graduate {
            scratch_root: scratch_root.into(),
            path: path.into(),
            graduate_root: graduate_root.into(),
            name: name.into(),
        })
        .await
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
    pub async fn origin_url(&self, path: &str) -> OpResult<Option<String>> {
        self.typed(Op::OriginUrl { path: path.into() }).await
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
    pub async fn check_clis(&self) -> OpResult<Vec<switchyard_proto::CliCheck>> {
        self.typed(Op::CheckClis).await
    }
    pub async fn rules(&self, agent: AgentKind, repo: &str, cwd: &str) -> OpResult<Vec<RuleFile>> {
        self.typed(Op::Rules {
            agent,
            repo: repo.into(),
            cwd: cwd.into(),
        })
        .await
    }
    pub async fn tmux_new(&self, spec: TmuxNew) -> OpResult<()> {
        self.typed::<Value>(Op::TmuxNew(spec)).await.map(|_| ())
    }
    pub async fn tmux_kill(&self, name: &str) -> OpResult<()> {
        self.typed::<Value>(Op::TmuxKill { name: name.into() })
            .await
            .map(|_| ())
    }
    pub async fn tmux_exists(&self, name: &str) -> OpResult<bool> {
        self.typed(Op::TmuxExists { name: name.into() }).await
    }
    pub async fn tmux_list(&self) -> OpResult<Vec<String>> {
        self.typed(Op::TmuxList).await
    }
    pub async fn tmux_capture(&self, name: &str, history: u32) -> OpResult<String> {
        self.typed(Op::TmuxCapture {
            name: name.into(),
            history,
        })
        .await
    }
    pub async fn claude_settings(&self, project: Option<&str>) -> OpResult<Vec<SettingsFile>> {
        self.typed(Op::ClaudeSettings {
            project: project.map(String::from),
        })
        .await
    }
    pub async fn tmux_box(&self, name: &str) -> OpResult<BoxState> {
        self.typed(Op::TmuxBox { name: name.into() }).await
    }
    pub async fn tmux_status(&self, name: &str) -> OpResult<Option<PaneInfo>> {
        self.typed(Op::TmuxStatus { name: name.into() }).await
    }
    pub async fn tmux_send_text(&self, name: &str, text: &str) -> OpResult<()> {
        self.typed::<Value>(Op::TmuxSendText {
            name: name.into(),
            text: text.into(),
        })
        .await
        .map(|_| ())
    }
    pub async fn tmux_send_key(&self, name: &str, key: &str) -> OpResult<()> {
        self.typed::<Value>(Op::TmuxSendKey {
            name: name.into(),
            key: key.into(),
        })
        .await
        .map(|_| ())
    }
    pub async fn tmux_trust_folder(&self, name: &str, path: &str) -> OpResult<bool> {
        self.typed(Op::TmuxTrustFolder {
            name: name.into(),
            path: path.into(),
        })
        .await
    }
    pub async fn tmux_check_prompt(
        &self,
        name: &str,
        decision: ApprovalDecision,
        detail: Option<&str>,
    ) -> OpResult<Answered> {
        self.typed(Op::TmuxCheckPrompt {
            name: name.into(),
            decision,
            detail: detail.map(str::to_string),
        })
        .await
    }
    pub async fn tmux_answer(
        &self,
        name: &str,
        decision: ApprovalDecision,
        detail: Option<&str>,
    ) -> OpResult<Answered> {
        self.typed(Op::TmuxAnswer {
            name: name.into(),
            decision,
            detail: detail.map(str::to_string),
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
