//! Generated per-session configuration for Claude Code and Codex, and the hook
//! output each CLI expects.
//!
//! Formats checked against Claude Code 2.1.353 and Codex CLI 0.163.0 documentation and binaries:
//! - Claude: `hooks.<Event>[].{matcher, hooks[]}`; a hook that crashes or times out lets the
//!   call proceed unless it sets `"onFailure": "block"` (2.1.295+); exec form is `command` + `args`.
//!   `matcher: "*"` matches every tool including `mcp__server__tool`.
//! - Codex: hooks come from `[[hooks.PreToolUse]]` in config; only `deny` is supported from a
//!   PreToolUse hook (`ask` marks the hook as failed and the call continues); non-managed hooks
//!   need trust (`--dangerously-bypass-hook-trust` for automation); there is no fail-closed setting.

use std::path::{Path, PathBuf};

use crate::gitplaces::GitPlaces;
use crate::paths::{mountable_places, Access};
use serde_json::{json, Value};
use switchyard_proto::model::{AgentKind, Capability, PolicyProfile, RuleMode};

use switchyard_proto::rpc::HookVerdict;

/// What a hook process should print and exit with.
#[derive(Debug, Clone, PartialEq)]
pub struct HookOutput {
    /// JSON for stdout; `Value::Null` means print nothing.
    pub stdout: Value,
    pub exit_code: i32,
}

/// Longer than `yard hook check`'s own 5 s deadline, short enough to notice a hang.
const PRE_TOOL_TIMEOUT_SECONDS: u64 = 30;

/// The most that Codex gives its `SessionEnd` and `Interrupt` hooks; it warns about more.
const CODEX_END_HOOK_TIMEOUT_SECONDS: u64 = 3;

/// How long a hook that waits for the owner may run (a directly run agent: the held Claude
/// `PermissionRequest` hook and the held Codex `PreToolUse` check).
const HELD_HOOK_TIMEOUT_SECONDS: u64 = 3600;
/// `yard` answers this long before the CLI would cut the hook off: a Codex hook that is cut off
/// lets the call go on, so the hook must always get to say "deny" (or, for Claude, nothing) itself.
const HELD_HOOK_WAIT_SECONDS: u64 = 3540;

/// Paths under the home directory an agent must never read (design 9, credentials on disk).
pub(crate) const HOME_SECRET_PATHS: &[(&str, bool)] = &[
    (".aws", false),
    (".ssh", false),
    (".gnupg", false),
    (".kube", false),
    (".azure", false),
    (".docker", false),
    (".password-store", false),
    (".config/op", false),
    (".config/gh", false),
    (".config/gcloud", false),
    (".config/Switchyard", false),
    (".local/share/switchyard", false),
    (".local/share/keyrings", false),
    ("Library/Keychains", false),
    ("Library/Application Support/Switchyard", false),
    (".netrc", true),
    (".git-credentials", true),
    (".npmrc", true),
    (".pypirc", true),
    (".codex/auth.json", true),
    (".claude/.credentials.json", true),
    (".claude.json", true),
];

/// Which sandbox implementation the agent's host uses; decides how Unix sockets are allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxPlatform {
    /// Seatbelt: a per-path Unix socket allowlist works.
    MacOs,
    /// bubblewrap plus a seccomp filter: the filter blocks `socket(AF_UNIX)` outright, so
    /// sockets are all-or-nothing and the sensitive ones are hidden with `denyRead`.
    Linux,
}

impl SandboxPlatform {
    pub fn host() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// Where Switchyard's own sockets and data live on the host that runs the agent, plus the
/// repository layout the sandbox must allow.
#[derive(Debug, Clone, PartialEq)]
pub struct SandboxPaths {
    /// Core's data directory (database, requests, private session files).
    pub data_dir: PathBuf,
    /// Core's main JSON-RPC socket: full control, never reachable from the agent.
    pub main_socket: PathBuf,
    /// This session's restricted agent socket (credentials and hook methods only).
    pub agent_socket: PathBuf,
    /// What a sandboxed command may write of the workspace's repository, and what stays read-only
    /// (`git_places`).
    pub git_places: GitPlaces,
    pub platform: SandboxPlatform,
    /// The user's real `$XDG_RUNTIME_DIR` (Linux): holds the session D-Bus socket, the keyring
    /// and gpg-agent sockets. Taken from the environment of the process that builds the config.
    pub runtime_dir: Option<PathBuf>,
    /// `$SSH_AUTH_SOCK`: the ssh-agent's socket.
    pub ssh_auth_sock: Option<PathBuf>,
    /// Directories that hold tmux server sockets (`$TMUX_TMPDIR/tmux-UID`, `/tmp/tmux-UID`, ...).
    pub tmux_dirs: Vec<PathBuf>,
    /// Extra directories the owner's own Claude settings make working directories in every
    /// session. Core reads them from `~/.claude/settings.json` and `~/.claude/settings.local.json`
    /// (`permissions.additionalDirectories`), and from `<workspace>/.claude/settings*.json` when
    /// trusting nothing else; `permissions.allow` entries of the form `Edit(<dir>/**)` and
    /// `sandbox.filesystem.allowWrite` entries are the same kind of grant. Session writes there
    /// are denied; reads stay possible.
    pub extra_dirs: Vec<PathBuf>,
    /// Real locations behind links inside `~/.claude` and `~/.codex` (see
    /// `protected_link_targets`). The lexical `~/.claude` and `~/.codex` are denied by name, but
    /// a sandbox sees the real path, so the targets of owner-made links are denied too.
    pub protected_links: Vec<PathBuf>,
    /// Where a Runner on the agent's computer keeps its sockets. Whoever reaches them can take
    /// another agent's launch, with its secrets.
    pub runner_dirs: Vec<PathBuf>,
    /// Folders the owner opened for this session: nothing in them is held back, except in the
    /// session's own workspace and in `own_places`. Not `extra_dirs`: those are folders to protect.
    pub opened_folders: Vec<OpenedFolder>,
    /// Switchyard's own data and sockets ([`crate::is_own_place`]), closed also in an opened folder
    /// that holds them.
    pub own_places: Vec<PathBuf>,
    /// What `~` means in the lists.
    pub home: Option<PathBuf>,
}

/// How a protected place lies to the folders the owner opened. The session's own workspace keeps
/// its protection, so its places count as `None`.
enum Overlap {
    None,
    InOpened,
    /// Its real path.
    HoldsOpened(PathBuf),
}

/// A folder the owner opened for one session: writable with everything in it.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenedFolder {
    pub path: PathBuf,
    /// What the folder needs of a repository that lies outside it (a linked worktree's or a
    /// submodule's).
    pub outside_git: Vec<PathBuf>,
}

impl OpenedFolder {
    /// `recorded` is [`crate::outside_git_record`] as it was when the folder was opened. When the
    /// folder's `.git` leads elsewhere now, nothing outside the folder is opened. Runs no git.
    pub fn new(path: PathBuf, recorded: &str) -> Self {
        let outside_git = crate::gitplaces::outside_places(&path, recorded);
        Self { path, outside_git }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Where a Runner on this computer would keep its sockets (it may be a host of another one).
pub fn runner_dirs() -> Vec<PathBuf> {
    [
        env_path("SWITCHYARD_RUNNER_DIR"),
        env_path("XDG_RUNTIME_DIR").map(|d| d.join("switchyard-runner")),
        env_path("HOME").map(|d| d.join(".local/state/switchyard-runner")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl SandboxPaths {
    fn overlap(&self, workspace: &Path, entry: &str) -> Overlap {
        let path = match (entry.strip_prefix("~/"), &self.home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(entry),
        };
        let real = crate::paths::on_disk(&path);
        let of_workspace = !workspace.as_os_str().is_empty()
            && (path.starts_with(workspace) || real.starts_with(crate::paths::on_disk(workspace)));
        let mut opened = self.opened_folders.iter().map(|f| &f.path);
        if of_workspace {
            Overlap::None
        } else if opened
            .clone()
            .any(|f| path.starts_with(f) || real.starts_with(f))
        {
            Overlap::InOpened
        } else if opened.any(|f| f.starts_with(&real)) {
            Overlap::HoldsOpened(real)
        } else {
            Overlap::None
        }
    }

    /// A protected place as it still has to be listed: when it holds an opened folder, its other
    /// entries take its place.
    fn still_closed(&self, workspace: &Path, entry: &str) -> Vec<String> {
        match self.overlap(workspace, entry) {
            Overlap::None => vec![entry.to_string()],
            Overlap::InOpened => Vec::new(),
            Overlap::HoldsOpened(real) => std::fs::read_dir(real)
                .into_iter()
                .flatten()
                .flatten()
                .flat_map(|e| self.still_closed(workspace, &text(&e.path())))
                .collect(),
        }
    }

    /// Switchyard's own places that a folder the owner opened holds, by their configured and their
    /// real path.
    fn own_in_opened(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = Vec::new();
        for place in &self.own_places {
            let spelled = [place.clone(), crate::paths::on_disk(place)];
            let held = |p: &PathBuf| self.opened_folders.iter().any(|f| p.starts_with(&f.path));
            if spelled.iter().any(held) {
                found.extend(spelled);
            }
        }
        let mut seen = std::collections::HashSet::new();
        found.retain(|p| seen.insert(p.clone()));
        found
    }

    /// The folders between an opened folder and one of Switchyard's own places in it.
    fn parents_of_own_in_opened(&self) -> Vec<PathBuf> {
        let mut parents: Vec<PathBuf> = Vec::new();
        for own in self.own_in_opened() {
            for parent in own.ancestors().skip(1) {
                let below = |f: &OpenedFolder| parent.starts_with(&f.path) && parent != f.path;
                // one that is made later must have its entry already
                let folder = std::fs::symlink_metadata(parent).map_or(true, |m| m.is_dir());
                if folder
                    && self.opened_folders.iter().any(below)
                    && !crate::folders::is_own_place(parent, &self.own_places)
                    && !parents.iter().any(|p| p == parent)
                {
                    parents.push(parent.to_path_buf());
                }
            }
        }
        parents
    }

    /// The folder that holds the sockets of all agents, when it has to be hidden: macOS allows a
    /// command only the socket that is named, Linux every socket it can see. `None` when the
    /// folder is not one for sockets alone.
    fn folder_of_agent_sockets(&self, workspace: &Path) -> Option<&Path> {
        let folder = self.agent_socket.parent()?;
        let holds_more = |place: &Path| !place.as_os_str().is_empty() && place.starts_with(folder);
        (self.platform == SandboxPlatform::Linux
            && folder.parent().is_some()
            && !holds_more(workspace)
            && !holds_more(&self.data_dir)
            && !self.home.as_deref().is_some_and(holds_more))
        .then_some(folder)
    }

    pub fn new(data_dir: PathBuf, main_socket: PathBuf, agent_socket: PathBuf) -> Self {
        let mut tmux_dirs: Vec<PathBuf> = Vec::new();
        if let Some(uid) = current_uid() {
            let dir = format!("tmux-{uid}");
            tmux_dirs.push(Path::new("/tmp").join(&dir));
            tmux_dirs.push(Path::new("/private/tmp").join(&dir));
            if let Some(base) = env_path("TMUX_TMPDIR") {
                tmux_dirs.push(base.join(&dir));
            }
        }
        // `$TMUX` is "socket,pid,session": the socket of the server the agent runs inside
        if let Some(tmux) = std::env::var_os("TMUX") {
            if let Some(socket) = tmux
                .to_string_lossy()
                .split(',')
                .next()
                .filter(|s| !s.is_empty())
            {
                tmux_dirs.push(PathBuf::from(socket));
            }
        }
        Self {
            data_dir,
            main_socket,
            agent_socket,
            git_places: GitPlaces::default(),
            platform: SandboxPlatform::host(),
            runtime_dir: env_path("XDG_RUNTIME_DIR"),
            ssh_auth_sock: env_path("SSH_AUTH_SOCK"),
            tmux_dirs,
            extra_dirs: Vec::new(),
            protected_links: Vec::new(),
            runner_dirs: runner_dirs(),
            opened_folders: Vec::new(),
            own_places: Vec::new(),
            home: crate::paths::home_dir(),
        }
    }
    pub fn with_runner_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.runner_dirs = dirs;
        self
    }
    pub fn with_opened_folders(mut self, folders: Vec<OpenedFolder>) -> Self {
        self.opened_folders = folders;
        self
    }
    pub fn with_own_places(mut self, places: Vec<PathBuf>) -> Self {
        self.own_places = places;
        self
    }
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }
    pub fn with_runtime_dir(mut self, dir: PathBuf) -> Self {
        self.runtime_dir = Some(dir);
        self
    }
    pub fn with_ssh_auth_sock(mut self, socket: PathBuf) -> Self {
        self.ssh_auth_sock = Some(socket);
        self
    }
    pub fn with_extra_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.extra_dirs = dirs;
        self
    }
    pub fn with_protected_links(mut self, links: Vec<PathBuf>) -> Self {
        self.protected_links = links;
        self
    }
    pub fn with_tmux_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.tmux_dirs = dirs;
        self
    }
    pub fn with_git_places(mut self, places: GitPlaces) -> Self {
        self.git_places = places;
        self
    }
    pub fn with_platform(mut self, platform: SandboxPlatform) -> Self {
        self.platform = platform;
        self
    }
}

/// The shared `.git` directory of the repository that contains `workspace` (the main
/// repository's for a linked worktree). `None` outside a repository or without git.
pub fn git_common_dir(workspace: &Path) -> Option<PathBuf> {
    crate::gitfiles::common_dir(workspace)
}

/// The owner of the home directory is the user running Core.
fn current_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    let home = std::env::var_os("HOME")?;
    std::fs::metadata(home).ok().map(|m| m.uid())
}

/// Programs that hand out stored secrets without asking: the macOS keychain CLI (it talks to a
/// system service, so hiding the keychain files does not stop it), the clipboard, password
/// managers, and the Linux keyring and wallet clients.
fn secret_tools(platform: SandboxPlatform) -> Vec<String> {
    let (dirs, names): (&[&str], &[&str]) = match platform {
        SandboxPlatform::MacOs => (
            &["/usr/bin", "/bin", "/usr/local/bin", "/opt/homebrew/bin"],
            &[
                "security",
                "pbpaste",
                "op",
                "aws-vault",
                "pass",
                "gopass",
                "bw",
            ],
        ),
        SandboxPlatform::Linux => (
            &["/usr/bin", "/bin", "/usr/local/bin"],
            &[
                "secret-tool",
                "kwallet-query",
                "kwalletcli",
                "pass",
                "gopass",
                "op",
                "aws-vault",
                "bw",
                "xclip",
                "xsel",
                "wl-paste",
            ],
        ),
    };
    let mut out: Vec<String> = Vec::new();
    for dir in dirs {
        for name in names {
            let path = Path::new(dir).join(name);
            out.push(text(&path));
            // the real file behind a symlink (/bin -> /usr/bin, Homebrew's Cellar)
            if let Ok(real) = std::fs::canonicalize(&path) {
                let real = text(&real);
                if !out.contains(&real) {
                    out.push(real);
                }
            }
        }
    }
    out
}

/// Sockets and directories that give a script control of the user's session: the session bus
/// (keyring, KWallet), gpg-agent and ssh-agent, tmux servers.
fn session_secrets(paths: &SandboxPaths) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if paths.platform == SandboxPlatform::Linux {
        let mut runtime_dirs: Vec<String> = vec!["/run/user/*".to_string()];
        if let Some(real) = &paths.runtime_dir {
            runtime_dirs.insert(0, text(real));
        }
        for dir in runtime_dirs {
            for name in [
                "bus",
                "keyring",
                "gnupg",
                "gcr",
                "ssh-agent.socket",
                "openssh_agent",
                "podman",
            ] {
                out.push(format!("{dir}/{name}"));
            }
        }
        out.push("/run/dbus/system_bus_socket".into());
    }
    if let Some(sock) = &paths.ssh_auth_sock {
        out.push(text(sock));
    }
    for dir in &paths.runner_dirs {
        // `agent.sock` answers for every session of the host.
        for name in ["run.sock", "control.sock", "agent.sock"] {
            let socket = dir.join(name);
            if socket != paths.agent_socket {
                out.push(text(&socket));
            }
        }
    }
    // the owner's tmux server would let a script answer its own approval prompt
    for dir in &paths.tmux_dirs {
        out.push(text(dir));
    }
    out.push("/tmp/tmux-*".into());
    out.push("/private/tmp/tmux-*".into());
    dedupe(out)
}

/// Keeps the first of each repeated entry (TOML keys must be unique).
fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .filter(|i| seen.insert(i.clone()))
        .collect()
}

/// Unix sockets that hand out control of the host; hidden from sandboxed commands.
const CONTAINER_SOCKETS: &[&str] = &[
    "/var/run/docker.sock",
    "/run/docker.sock",
    "~/.docker/run/docker.sock",
    "/run/podman/podman.sock",
    "~/.colima/default/docker.sock",
    "~/.rd/docker.sock",
];

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The `sandbox` block of Claude Code's settings. Claude Code's own docs describe every key;
/// paths use the sandbox conventions (`~/` for home, absolute for everything else).
fn claude_sandbox(workspace: &Path, profile: &PolicyProfile, paths: &SandboxPaths) -> Value {
    // a place that holds an opened folder stays hidden, and the folder is shown again
    let mut allow_read = vec![text(&paths.agent_socket)];
    let mut deny_read: Vec<String> = Vec::new();
    let mut hide = |entry: String| match paths.overlap(workspace, &entry) {
        Overlap::None => deny_read.push(entry),
        Overlap::InOpened => {}
        Overlap::HoldsOpened(real) => {
            deny_read.push(entry);
            let shown = paths.opened_folders.iter().map(|f| &f.path);
            allow_read.extend(shown.filter(|f| f.starts_with(&real)).map(|f| text(f)));
        }
    };
    for (place, _) in HOME_SECRET_PATHS {
        hide(format!("~/{place}"));
    }
    if paths.platform == SandboxPlatform::MacOs {
        hide("/Library/Keychains".into());
    }
    deny_read.push(text(&paths.data_dir));
    deny_read.push(text(&paths.main_socket));
    deny_read.extend(paths.folder_of_agent_sockets(workspace).map(text));
    deny_read.extend(CONTAINER_SOCKETS.iter().map(|s| s.to_string()));
    deny_read.extend(secret_tools(paths.platform));
    deny_read.extend(session_secrets(paths));
    if !workspace.as_os_str().is_empty() {
        for env_file in [".env", ".env.local", ".env.production", ".env.development"] {
            deny_read.push(text(&workspace.join(env_file)));
        }
    }
    let mut deny_write: Vec<String> = Vec::new();
    let mut allow_write: Vec<String> = Vec::new();
    if !workspace.as_os_str().is_empty() {
        for guarded in [".claude", ".codex", ".switchyard"] {
            deny_write.push(text(&workspace.join(guarded)));
        }
    }
    for dir in protected_extra_dirs(workspace, profile, paths) {
        deny_write.push(text(&dir));
    }
    deny_write.push("~/.claude".into());
    deny_write.push("~/.codex".into());
    // links the owner made inside them: the sandbox sees the real path, not `~/.claude`
    for real in link_targets_to_deny(workspace, paths) {
        let real = text(&real);
        if !deny_write.contains(&real) {
            deny_write.push(real);
        }
    }
    deny_write.extend(paths.git_places.read_only.iter().map(|p| text(p)));
    allow_write.extend(paths.git_places.writable.iter().map(|p| text(p)));

    let mut deny_write: Vec<String> = deny_write
        .iter()
        .flat_map(|entry| paths.still_closed(workspace, entry))
        .collect();
    for folder in &paths.opened_folders {
        allow_write.push(text(&folder.path));
        allow_write.extend(folder.outside_git.iter().map(|p| text(p)));
    }
    deny_write.extend(paths.own_in_opened().iter().map(|p| text(p)));
    let allow_read = dedupe(allow_read);
    let deny_read = dedupe(deny_read);
    let allow_write = dedupe(allow_write);
    let deny_write = dedupe(deny_write);

    let mut network = json!({ "allowedDomains": network_domains(profile) });
    match paths.platform {
        SandboxPlatform::MacOs => {
            network["allowUnixSockets"] = json!([text(&paths.agent_socket)]);
        }
        SandboxPlatform::Linux => {
            network["allowAllUnixSockets"] = json!(true);
        }
    }
    network["allowLocalBinding"] = json!(false);
    if paths.platform == SandboxPlatform::MacOs {
        network["allowAllUnixSockets"] = json!(false);
    }
    // Unknown hosts are refused outright (official docs: `strictAllowlist` refuses a host before
    // the permission mode sees it). Otherwise Claude shows its own non-modal "Allow <host> in the
    // sandbox?" box whose answer bypasses Switchyard's record, and it also appears for hosts a
    // script contacts. Approving a host in Switchyard opens it through a restart instead.
    network["strictAllowlist"] = json!(true);

    let mut sandbox = json!({
        "enabled": true,
        "failIfUnavailable": true,
        // the PreToolUse hook decides; the sandbox only bounds what an allowed command can do
        "allowUnsandboxedCommands": false,
        "autoAllowBashIfSandboxed": false,
        "enableWeakerNestedSandbox": false,
        // never exclude a command that can run arbitrary code (gh, terraform, git, docker, ...)
        "excludedCommands": [],
        "filesystem": {
            "denyRead": deny_read,
            // the session socket inside the hidden data directory, and opened folders
            "allowRead": allow_read,
            "allowWrite": allow_write,
            "denyWrite": deny_write,
        },
        "network": network,
    });
    if paths.platform == SandboxPlatform::MacOs {
        // Go programs (gh, terraform) verify TLS through macOS's trustd; without this they fail.
        sandbox["enableWeakerNetworkIsolation"] = json!(true);
    }
    sandbox
}

fn hook_entry(yard: &str, session: &str, verb: &str, fail_closed: bool) -> Value {
    let mut hook = json!({
        "type": "command",
        "command": yard,
        "args": ["hook", verb, "--agent", "claude", "--session", session],
        "timeout": PRE_TOOL_TIMEOUT_SECONDS,
    });
    if fail_closed {
        hook["onFailure"] = json!("block");
        hook["statusMessage"] = json!("Checking Switchyard policy");
    }
    hook
}

/// The `PermissionRequest` hook: it waits for the owner's answer in the app. It is not fail
/// closed (Claude shows its own dialog when it says nothing), and `yard` itself denies when Core
/// is gone.
fn permission_hook_entry(yard: &str, session: &str) -> Value {
    json!({
        "type": "command",
        "command": yard,
        "args": ["hook", "permission", "--agent", "claude", "--session", session,
                 "--wait-seconds", HELD_HOOK_WAIT_SECONDS.to_string()],
        "timeout": HELD_HOOK_TIMEOUT_SECONDS,
    })
}

/// Real targets of the owner's links in `~/.claude` and `~/.codex`, except one that holds the
/// workspace (denying it would deny the workspace).
fn link_targets_to_deny(workspace: &Path, paths: &SandboxPaths) -> Vec<PathBuf> {
    paths
        .protected_links
        .iter()
        .filter(|link| !workspace.starts_with(link))
        .cloned()
        .collect()
}

/// The owner's extra directories that a session must not write to: all of them unless the
/// profile lets sessions write outside the workspace, and never one that holds the workspace.
fn protected_extra_dirs(
    workspace: &Path,
    profile: &PolicyProfile,
    paths: &SandboxPaths,
) -> Vec<PathBuf> {
    if crate::profile::rule_for(profile, Capability::FilesOutsideWorkspace).mode == RuleMode::Allow
    {
        return Vec::new();
    }
    paths
        .extra_dirs
        .iter()
        .filter(|dir| !workspace.starts_with(dir))
        .cloned()
        .collect()
}

/// Hosts a sandboxed script may reach: the profile's allowlist, plus AWS only when `aws_regions`
/// is filled (Core fills it at launch with the profile's own regions and the region of each AWS
/// binding it uses; a git or keychain binding opens nothing). STS and IAM and
/// `*.<region>.amazonaws.com` per region, never `*.amazonaws.com`, which includes every S3 bucket,
/// API Gateway endpoint and EC2 host of every account.
fn network_domains(profile: &PolicyProfile) -> Vec<String> {
    let mut domains = profile.network_allowlist.clone();
    // Only AWS bindings open AWS, and Core tells that by putting their regions here.
    if !profile.aws_regions.is_empty() || !profile.prod_aws_profiles.is_empty() {
        domains.push("sts.amazonaws.com".into());
        domains.push("iam.amazonaws.com".into());
        for region in &profile.aws_regions {
            domains.push(format!("*.{region}.amazonaws.com"));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    domains.retain(|d| seen.insert(d.clone()));
    domains
}

/// Whether the repository's own Claude Code configuration is loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectConfig {
    /// Load user, project and local settings (project CLAUDE.md and skills included). A
    /// repository's own hooks then run too, outside the sandbox: that is the price of keeping
    /// CLAUDE.md and skills, because Claude Code has one `project` source for all of them.
    #[default]
    Keep,
    /// Load only user settings and the generated file: no project hooks, but also no project
    /// CLAUDE.md, rules or skills.
    Isolate,
}

#[derive(Debug, Clone, Default)]
pub struct ClaudeLaunchOptions {
    /// An MCP config file the owner approved (for example the Switchyard-managed servers). Every
    /// other configured MCP server is ignored.
    pub mcp_config: Option<PathBuf>,
    pub project: ProjectConfig,
}

/// Command-line arguments that go with [`claude_settings`]. They matter as much as the file:
/// `--permission-mode` beats the owner's `defaultMode`, `--strict-mcp-config` stops project and
/// user MCP servers from loading.
pub fn claude_launch_args(options: &ClaudeLaunchOptions) -> Vec<String> {
    let mut args: Vec<String> = ["--permission-mode", "default", "--strict-mcp-config"]
        .map(String::from)
        .to_vec();
    if let Some(config) = &options.mcp_config {
        args.push("--mcp-config".into());
        args.push(config.to_string_lossy().into_owned());
    }
    if options.project == ProjectConfig::Isolate {
        args.extend(["--setting-sources", "user"].map(String::from));
    }
    args
}

/// Settings for `claude --settings <file>` (or `.claude/settings.local.json`) of one session.
///
/// `PreToolUse` covers every tool, MCP tools included, and fails closed. It pre-approves nothing:
/// the hook's own `allow` is the only approval. Credential paths and the guardrail files are
/// also denied as permission rules, which Claude Code evaluates whatever the hook returns.
pub fn claude_settings(
    yard_path: &str,
    session_id: &str,
    workspace_root: &Path,
    profile: &PolicyProfile,
    paths: &SandboxPaths,
    sandbox: bool,
) -> Value {
    let event =
        json!([{ "matcher": "*", "hooks": [hook_entry(yard_path, session_id, "event", false)] }]);
    // Checked live with Claude Code 2.1.353: these patterns ignore letter case.
    let mut deny: Vec<String> = Vec::new();
    // a deny rule has no exceptions: one that touches an opened folder is left to the hook
    let open = |entry: &str| !matches!(paths.overlap(workspace_root, entry), Overlap::None);
    for (path, is_file) in HOME_SECRET_PATHS {
        if open(&format!("~/{path}")) {
            continue;
        }
        deny.push(if *is_file {
            format!("Read(~/{path})")
        } else {
            format!("Read(~/{path}/**)")
        });
    }
    deny.extend(
        [
            "**/.env",
            "**/.env.local",
            "**/.env.production",
            "**/.env.development",
        ]
        .map(|pattern| format!("Read({pattern})")),
    );
    for guarded in [
        ".claude/settings*.json",
        ".claude/hooks/**",
        "**/.claude/skills/**",
        "**/.claude/agents/**",
        "**/.claude/commands/**",
        ".codex/**",
        ".switchyard/**",
    ] {
        deny.push(format!("Edit({guarded})"));
    }
    for tool in ["~/.claude", "~/.codex"] {
        if !open(tool) {
            deny.push(format!("Edit({tool}/**)"));
        }
    }
    let extra_dirs = protected_extra_dirs(workspace_root, profile, paths);
    for dir in extra_dirs.iter().filter(|dir| !open(&text(dir))) {
        // permission rules spell an absolute path with a leading `//`
        deny.push(format!("Edit(/{}/**)", dir.to_string_lossy()));
    }
    for own in paths.own_in_opened() {
        deny.push(format!("Edit(/{}/**)", own.to_string_lossy()));
        deny.push(format!("Edit(/{})", own.to_string_lossy()));
    }
    for hidden in [&paths.data_dir, &paths.main_socket] {
        // permission rules spell an absolute path with a leading `//`
        deny.push(format!("Read(/{}/**)", hidden.to_string_lossy()));
        deny.push(format!("Read(/{})", hidden.to_string_lossy()));
    }
    let mut settings = json!({
        // a suggested next message would sit in the input box like typed text
        "promptSuggestionEnabled": false,
        "hooks": {
            "PreToolUse": [{ "matcher": "*", "hooks": [hook_entry(yard_path, session_id, "check", true)] }],
            "PostToolUse": event,
            "UserPromptSubmit": [{ "hooks": [hook_entry(yard_path, session_id, "event", false)] }],
            "Stop": [{ "hooks": [hook_entry(yard_path, session_id, "event", false)] }],
            "Notification": [{ "hooks": [hook_entry(yard_path, session_id, "event", false)] }],
        },
        "permissions": {
            // the owner may use auto or bypass mode every day; a session must not inherit it,
            // or the guardrail's own `ask` would be answered by a classifier or skipped
            "defaultMode": "default",
            "disableBypassPermissionsMode": "disable",
            "disableAutoMode": "disable",
            "deny": deny,
        },
        "disableAutoMode": "disable",
        // a repository's `.mcp.json` servers are not trusted just because it asks
        "enableAllProjectMcpServers": false,
        // Pins. `--settings` outranks a repository's settings for single values, so a value
        // set here cannot be flipped from `.claude/settings.json`. Live: a repository's
        // `disableAllHooks: true` switched our PreToolUse hook off until this was pinned.
        "disableAllHooks": false,
        // each of these runs a command from any settings file, outside the sandbox
        "statusLine": { "type": "command", "command": "true" },
        "fileSuggestion": { "type": "command", "command": "true" },
        "subagentStatusLine": { "type": "command", "command": "true" },
        "otelHeadersHelper": "true",
        // a skill's inline !`command` ran as the skill loaded, without a PreToolUse call (live)
        "disableSkillShellExecution": true,
        "defaultShell": "bash",
    });
    // That lock has no exception for one folder that lets all of it be written: listed as a working
    // directory, its `.claude` and `.mcp.json` stay closed to the shell and its settings files to
    // every tool (seen with 2.1.355). So a session with an opened folder goes without it: outside,
    // the file tools meet the PreToolUse hook alone, which fails closed. Claude still asks before it
    // writes what it calls protected (`.git`, `.vscode`, ...), whatever that hook says; Core answers
    // the PermissionRequest hook at once for the opened folders.
    if paths.opened_folders.is_empty() {
        settings["permissions"]["blockWritesOutsideWorkingDirectories"] = json!(true);
    }
    if sandbox {
        settings["sandbox"] = claude_sandbox(workspace_root, profile, paths);
    }
    let report = |matcher: bool| {
        let mut entry = json!({ "hooks": [hook_entry(yard_path, session_id, "event", false)] });
        if matcher {
            entry["matcher"] = json!("*");
        }
        json!([entry])
    };
    let hooks = settings["hooks"]
        .as_object_mut()
        .expect("hooks is an object");
    for name in ["SessionStart", "SessionEnd", "Interrupt", "StopFailure"] {
        hooks.insert(name.to_string(), report(false));
    }
    hooks.insert("PostToolUseFailure".to_string(), report(true));
    hooks.insert(
        "PermissionRequest".to_string(),
        json!([{ "matcher": "*", "hooks": [permission_hook_entry(yard_path, session_id)] }]),
    );
    settings
}

/// How to start `codex` for one session.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CodexLaunch {
    /// Extra argv for `codex` (profile, working root, hook trust, features).
    pub args: Vec<String>,
    /// Contents of `<CODEX_HOME>/<profile_name>.config.toml`, which `-p <profile_name>` layers on top.
    pub config_toml: String,
    pub profile_name: String,
}

fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// Codex has no fail-closed hook setting, so the sandbox does not rely on the hook:
/// a permission profile extending `:workspace` (writes only in the working root), reads of
/// credential locations denied, approvals on request, and no `danger-full-access`.
pub fn codex_config(
    yard_path: &str,
    session_id: &str,
    workspace_root: &Path,
    profile: &PolicyProfile,
    home: &Path,
    paths: &SandboxPaths,
) -> CodexLaunch {
    codex_config_mode(
        yard_path,
        session_id,
        workspace_root,
        profile,
        home,
        paths,
        false,
    )
}

/// The profile of a session whose plan is not approved yet: it extends Codex's built-in
/// `:read-only`, so nothing in the workspace or the repository's git data can be written until
/// Core writes the normal profile and restarts Codex with its conversation.
pub fn codex_config_read_only(
    yard_path: &str,
    session_id: &str,
    workspace_root: &Path,
    profile: &PolicyProfile,
    home: &Path,
    paths: &SandboxPaths,
) -> CodexLaunch {
    codex_config_mode(
        yard_path,
        session_id,
        workspace_root,
        profile,
        home,
        paths,
        true,
    )
}

fn codex_config_mode(
    yard_path: &str,
    session_id: &str,
    workspace_root: &Path,
    profile: &PolicyProfile,
    home: &Path,
    paths: &SandboxPaths,
    read_only: bool,
) -> CodexLaunch {
    let profile_name = format!("switchyard-{}", session_id);
    let command = |verb: &str| {
        format!(
            "{} hook {} --agent codex --session {}",
            shell_quote(yard_path),
            verb,
            shell_quote(session_id)
        )
    };
    let mut toml = String::new();
    toml.push_str("# Generated by Switchyard. Do not edit.\n");
    toml.push_str("approval_policy = \"on-request\"\n");
    toml.push_str("default_permissions = \"switchyard\"\n\n");
    if paths.platform == SandboxPlatform::Linux {
        // Codex reads its snapshot of the login shell before each command, from its private home in
        // Switchyard's data, which the sandbox closes. bash goes on without it, but `sh` (dash) ends
        // there: exit code 2 and no output (seen with 0.163.0).
        toml.push_str("[features]\nshell_snapshot = false\n\n");
    }
    toml.push_str(&format!(
        "[permissions.switchyard]\nextends = \"{}\"\n\n",
        if read_only {
            ":read-only"
        } else {
            ":workspace"
        }
    ));
    toml.push_str("[permissions.switchyard.filesystem]\n");
    // until the plan is approved no folder is open
    let closed_paths = SandboxPaths {
        opened_folders: Vec::new(),
        ..paths.clone()
    };
    let paths = if read_only { &closed_paths } else { paths };
    let still_closed = |place: &Path| paths.still_closed(workspace_root, &text(place));
    let mut places: Vec<(PathBuf, Access)> = Vec::new();
    for (p, _) in HOME_SECRET_PATHS {
        for entry in still_closed(&home.join(p)) {
            places.push((entry.into(), Access::Deny));
        }
    }
    // Core's data and sockets, and the sockets that give control of the host
    for hidden in [&paths.data_dir, &paths.main_socket] {
        places.push((hidden.clone(), Access::Deny));
    }
    for socket in CONTAINER_SOCKETS {
        let abs = match socket.strip_prefix("~/") {
            Some(rest) => text(&home.join(rest)),
            None => socket.to_string(),
        };
        places.push((abs.into(), Access::Deny));
    }
    for hidden in dedupe(secret_tools(paths.platform)) {
        places.push((hidden.into(), Access::Deny));
    }
    // Codex's table takes literal paths: the wildcard forms are only for Claude's sandbox
    for hidden in session_secrets(paths)
        .into_iter()
        .filter(|p| !p.contains('*'))
    {
        places.push((hidden.into(), Access::Deny));
    }
    if paths.platform == SandboxPlatform::MacOs {
        for entry in still_closed(Path::new("/Library/Keychains")) {
            places.push((entry.into(), Access::Deny));
        }
    }
    // This session's own socket is deliberately not an entry here: it is a file, and on Linux
    // Codex treats every `write` entry as a folder root, looks for `<socket>/.aws` in it and
    // stops with ENOTDIR before any agent starts. Connecting needs only the entry of
    // `network.unix_sockets` below (checked with the real sandbox of both systems).
    // a worktree commits into the main repository: what a commit needs is writable; hooks,
    // configuration and the files that say where the repository is are read-only
    let git_writable = paths.git_places.writable.iter().map(|p| (p, !read_only));
    // Codex keeps `.git` read-only by itself. On Linux it mounts something in the place of every
    // entry, which it cannot do for an absent one in a read-only directory: no command would start.
    let mountable = |place: &Path| {
        paths.platform == SandboxPlatform::MacOs
            || std::fs::symlink_metadata(place).is_ok()
            || !place.components().any(|c| c.as_os_str() == ".git")
            || place.file_name().is_some_and(|name| name == ".git")
            || paths
                .git_places
                .writable
                .iter()
                .any(|w| place.starts_with(w))
    };
    let git_read_only = paths
        .git_places
        .read_only
        .iter()
        .filter(|place| mountable(place))
        .filter(|place| matches!(paths.overlap(workspace_root, &text(place)), Overlap::None))
        .map(|p| (p, false));
    for (place, write) in git_writable.chain(git_read_only) {
        let access = if write { Access::Write } else { Access::Read };
        places.push((place.clone(), access));
    }
    // links the owner made inside ~/.claude and ~/.codex: Codex sees the real path
    for real in link_targets_to_deny(workspace_root, paths) {
        for entry in still_closed(&real) {
            places.push((entry.into(), Access::Read));
        }
    }
    // Folders the owner opened. Written before the sub-table below.
    for folder in &paths.opened_folders {
        push_codex_folder(&mut places, &folder.path);
        for place in &folder.outside_git {
            places.push((place.clone(), Access::Write));
        }
    }
    // On Linux a closed place does not keep what holds it from being renamed, and the next command
    // would find it under a name the sandbox does not know. What is listed itself is a mount of its
    // own, which cannot be renamed; everything in it stays as open as before.
    for parent in paths.parents_of_own_in_opened() {
        push_codex_folder(&mut places, &parent);
    }
    for own in paths.own_in_opened() {
        places.push((own, Access::Deny));
    }
    if paths.platform == SandboxPlatform::Linux {
        places = mountable_places(places, crate::paths::resolve);
    }
    for (place, access) in &places {
        push_filesystem_entry(&mut toml, place, access);
    }
    if paths.platform == SandboxPlatform::Linux {
        toml = without_unmountable_denies(&toml, paths);
    }
    toml.push_str("\n[permissions.switchyard.filesystem.\":workspace_roots\"]\n");
    for pattern in [
        "**/.env",
        "**/.env.local",
        "**/.env.production",
        "**/.codex/**",
        "**/.claude/settings*.json",
        "**/.switchyard/**",
    ] {
        toml.push_str(&format!("{} = \"deny\"\n", toml_string(pattern)));
    }
    toml.push_str("\n[permissions.switchyard.network]\nenabled = true\nmode = \"full\"\ndangerously_allow_all_unix_sockets = false\n\n");
    // no Unix socket is reachable except this session's own
    toml.push_str("[permissions.switchyard.network.unix_sockets]\n");
    toml.push_str(&format!(
        "{} = \"allow\"\n",
        toml_string(&text(&paths.agent_socket))
    ));
    toml.push_str("\n[permissions.switchyard.network.domains]\n");
    for d in network_domains(profile) {
        toml.push_str(&format!("{} = \"allow\"\n", toml_string(&d)));
    }
    let events: [(&str, &str, Option<&str>); 8] = [
        ("PreToolUse", "check", Some(".*")),
        ("PostToolUse", "event", Some(".*")),
        ("UserPromptSubmit", "event", None),
        ("Stop", "event", None),
        ("SessionStart", "event", None),
        ("SessionEnd", "event", None),
        ("Interrupt", "event", None),
        ("PermissionRequest", "permission", Some(".*")),
    ];
    for (event, verb, matcher) in events {
        // Codex waits for the owner inside its policy check and its permission hook
        let held = verb == "check" || verb == "permission";
        toml.push_str(&format!("\n[[hooks.{event}]]\n"));
        if let Some(m) = matcher {
            toml.push_str(&format!("matcher = {}\n", toml_string(m)));
        }
        toml.push_str(&format!("\n[[hooks.{event}.hooks]]\ntype = \"command\"\n"));
        let mut line = command(verb);
        let timeout = if held {
            line.push_str(&format!(" --wait-seconds {HELD_HOOK_WAIT_SECONDS}"));
            HELD_HOOK_TIMEOUT_SECONDS
        } else if matches!(event, "SessionEnd" | "Interrupt") {
            CODEX_END_HOOK_TIMEOUT_SECONDS
        } else {
            PRE_TOOL_TIMEOUT_SECONDS
        };
        toml.push_str(&format!(
            "command = {}\ntimeout = {timeout}\n",
            toml_string(&line)
        ));
        if event == "PreToolUse" {
            toml.push_str("statusMessage = \"Checking Switchyard policy\"\n");
        }
    }
    // Codex asks "Trust this folder?" on every start and resume and saves the answer in this very
    // file, which is rewritten at each launch. Core only calls this for a folder the owner chose
    // (and, for a repository with project config, accepted), so the entry is written here. The
    // path is spelled as Core knows it and as the system resolves it (Codex records the latter).
    let mut trusted = vec![workspace_root.to_path_buf()];
    if let Ok(real) = std::fs::canonicalize(workspace_root) {
        if real != workspace_root {
            trusted.push(real);
        }
    }
    for folder in trusted {
        toml.push_str(&format!(
            "\n[projects.{}]\ntrust_level = \"trusted\"\n",
            toml_string(&text(&folder))
        ));
    }
    // The launcher sets the working directory; Codex refuses a second `-C`.
    let args = vec![
        "-p".to_string(),
        profile_name.clone(),
        "--enable".to_string(),
        "network_proxy".to_string(),
        "--dangerously-bypass-hook-trust".to_string(),
    ];
    CodexLaunch {
        args,
        config_toml: toml,
        profile_name,
    }
}

/// Leaves out each `deny` that adds nothing and that Codex's Linux sandbox stumbles over (seen with
/// 0.163.0):
/// - one whose nearest listed parent is a `deny` as well. It cannot be mounted in the closed folder,
///   and no command would start.
/// - an absent place in an opened folder. A file is put where it would begin, so nobody can make that
///   folder, and two commands at a time stop each other. Switchyard's own places keep theirs.
fn without_unmountable_denies(toml: &str, paths: &SandboxPaths) -> String {
    let entry = |line: &str| {
        let (key, access) = line.rsplit_once(" = ")?;
        let path: String = serde_json::from_str(key).ok()?;
        path.starts_with('/')
            .then(|| (PathBuf::from(path), access == "\"deny\""))
    };
    let listed: std::collections::HashMap<PathBuf, bool> = toml.lines().filter_map(entry).collect();
    let nested = |path: &Path| {
        let mut above = path.ancestors().skip(1);
        let parent = above.find_map(|p| listed.get(p).map(|deny| (p, *deny)));
        // a link in the closed folder may lead out of it, to a place the parent does not cover
        let covered = |p| crate::paths::on_disk(path).starts_with(crate::paths::on_disk(p));
        parent.is_some_and(|(p, deny)| deny && covered(p))
    };
    let absent_in_opened = |path: &Path| {
        std::fs::symlink_metadata(path).is_err()
            && paths
                .opened_folders
                .iter()
                .any(|f| path.starts_with(&f.path))
            && !crate::folders::is_own_place(path, &paths.own_places)
            && !path.starts_with(&paths.data_dir)
            && path != paths.main_socket
    };
    let kept = toml.lines().filter(|line| {
        !entry(line).is_some_and(|(path, deny)| deny && (nested(&path) || absent_in_opened(&path)))
    });
    kept.map(|line| format!("{line}\n")).collect()
}

/// A folder that Codex may write with everything in it.
fn push_codex_folder(places: &mut Vec<(PathBuf, Access)>, folder: &Path) {
    places.push((folder.to_path_buf(), Access::Write));
    // Codex keeps these read-only in every writable folder unless they are named themselves (seen
    // with 0.163.0). Not through a link: that would open the place it leads to.
    for name in [".git", ".codex", ".agents"] {
        let place = folder.join(name);
        if !std::fs::symlink_metadata(&place).is_ok_and(|m| m.is_symlink()) {
            places.push((place, Access::Write));
        }
    }
}

/// One `"path" = "access"` line of the Codex profile. The first entry for a path stands: TOML
/// keys must be unique.
fn push_filesystem_entry(toml: &mut String, path: &Path, access: &Access) {
    let access = match access {
        Access::Deny => "deny",
        Access::Read => "read",
        Access::Write => "write",
    };
    let key = format!("{} = ", toml_string(&text(path)));
    if !toml.contains(&format!("\n{key}")) {
        toml.push_str(&format!("{key}\"{access}\"\n"));
    }
}

fn decision(decision: &str, reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    })
}

/// Claude Code supports all three outcomes. `ask` shows the CLI's own prompt.
pub fn claude_hook_output(verdict: &HookVerdict) -> HookOutput {
    let word = match verdict.mode {
        RuleMode::Allow => "allow",
        RuleMode::Ask => "ask",
        RuleMode::Block => "deny",
    };
    HookOutput {
        stdout: decision(word, &verdict.reason),
        exit_code: 0,
    }
}

/// Codex PreToolUse hooks can only deny. An `ask` verdict becomes a deny that tells the agent
/// to wait for the approval; Core grants it and the agent's retry then passes.
pub fn codex_hook_output(verdict: &HookVerdict) -> HookOutput {
    match verdict.mode {
        RuleMode::Allow => HookOutput { stdout: Value::Null, exit_code: 0 },
        RuleMode::Ask => HookOutput {
            stdout: decision(
                "deny",
                &format!("Needs approval in Switchyard ({}). Wait for the approval, then retry the same call.", verdict.reason),
            ),
            exit_code: 0,
        },
        RuleMode::Block => HookOutput { stdout: decision("deny", &verdict.reason), exit_code: 0 },
    }
}

/// Core could not be reached or answered in time: never fail open.
pub fn claude_unavailable_output(why: &str) -> HookOutput {
    HookOutput {
        stdout: decision(
            "deny",
            &format!("Switchyard policy check unavailable: {why}"),
        ),
        exit_code: 0,
    }
}

pub fn codex_unavailable_output(why: &str) -> HookOutput {
    HookOutput {
        stdout: decision(
            "deny",
            &format!("Switchyard policy check unavailable: {why}"),
        ),
        exit_code: 0,
    }
}

/// What the sandbox for this agent on this platform does not cover. Core and the apps show it
/// when a session starts, so the owner knows what only the hook (and the owner) stand behind.
pub fn known_gaps(agent: AgentKind, platform: SandboxPlatform) -> Vec<String> {
    let mut gaps: Vec<String> = Vec::new();
    match (agent, platform) {
        (_, SandboxPlatform::MacOs) => {
            gaps.push(
                "Your login keychain is hidden from scripts. A keychain file kept outside the usual \
                 Library/Keychains folders is not."
                    .into(),
            );
        }
        (AgentKind::Claude, SandboxPlatform::Linux) => {
            gaps.push(
                "Hiding secrets and connections on Linux has been tested only in a container, not on \
                 a real desktop. A keyring in an unusual location is not hidden."
                    .into(),
            );
        }
        (AgentKind::Codex, SandboxPlatform::Linux) => {
            gaps.push(
                "Hiding secrets and connections from Codex has not been tested on Linux.".into(),
            );
        }
    }
    gaps.push(
        "Hooks, connected services (MCP) and the agent's own file tools run outside the \
         sandbox. Only Switchyard's policy checks cover them."
            .into(),
    );
    if agent == AgentKind::Claude {
        gaps.push(
            "A project's own Claude settings are combined with Switchyard's. Switchyard locks the \
             single on/off values, but a project can still add its own hooks, always-allowed \
             commands, network hosts, readable folders, programs that skip the sandbox, plugins and \
             environment variables. Shell commands written inside skills do not run during a \
             Switchyard session, your own skills included, because they run without any check."
                .into(),
        );
    }
    gaps
}

/// Claude settings keys a repository's own settings can still add to or change, because they
/// are lists or objects (merged across files) or are not read from `--settings`. Not pinned.
pub const UNPINNABLE_CLAUDE_KEYS: &[&str] = &[
    "hooks",
    "permissions.allow",
    "permissions.additionalDirectories",
    "sandbox.excludedCommands",
    "sandbox.network.allowedDomains",
    "sandbox.network.allowUnixSockets",
    "sandbox.filesystem.allowRead",
    "sandbox.filesystem.allowWrite",
    "enabledMcpjsonServers",
    "enabledPlugins",
    "extraKnownMarketplaces",
    "env",
    // run a command, but pinning them to a no-op would break the owner's login
    "apiKeyHelper",
    "awsAuthRefresh",
    "awsCredentialExport",
    "gcpAuthRefresh",
    // start the session as a named subagent with its own prompt and tools
    "agent",
    "sandbox.ignoreViolations",
    "sandbox.network.httpProxyPort",
    "sandbox.network.socksProxyPort",
    "worktree.symlinkDirectories",
    // read only from user or managed settings, so `--settings` may not be able to set it
    "sandbox.network.strictAllowlist",
];
