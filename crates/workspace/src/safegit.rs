//! Pinned checkouts and hardened git commands.
//!
//! Core runs git inside directories an agent controls, with the owner's
//! credentials. Anything in a repository that git loads (config, attributes,
//! hooks, `.git` pointers) can make git execute a program, and the agent can
//! rewrite all of it at any moment, so checking before running is a race.
//!
//! **Core's own operations therefore never load that configuration.** They run in
//! a private view ([`crate::view`]) with Core-owned config, and refs and worktree
//! administration are handled by [`crate::refs`] and `git.rs`. What this module
//! provides for that:
//!
//! - [`Checkout`]: work tree, git dir and common dir pinned (with the git dir's
//!   inode) at creation and re-verified before use. Data-only inputs (objects,
//!   index, refs) are read from these pinned paths.
//! - [`RemoteUrl`] and [`Checkout::push`]: push to a URL recorded at creation,
//!   from the private view, by explicit SHA.
//! - [`base_command`]: `git` with an allowlisted environment, command-line
//!   overrides for hooks, fsmonitor, attributes, gc, gpg and ext/fd transports, and
//!   no global or system config (local operations).
//! - [`Git`] (`Checkout::git()`): the *live* handle, for callers that must run
//!   an arbitrary git command in the real repository. Because that loads agent-
//!   writable config, it refuses repositories whose config has keys outside an
//!   allowlist of inert settings (so arbitrary filter, diff, merge and credential
//!   drivers, includes, aliases and URL rewrites are refused). That check is a race
//!   against an agent rewriting config between check and exec: use it only when
//!   no agent is running, and prefer the private-view operations in `git.rs`.

use crate::{Result, WorkspaceError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BASE_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "TMPDIR",
    "XDG_CONFIG_HOME",
];

fn refused(path: &Path, reason: impl Into<String>) -> WorkspaceError {
    WorkspaceError::Refused(path.to_path_buf(), reason.into())
}

// ---------------------------------------------------------------- file identity

/// True when both paths resolve to the same file or directory (device + inode).
/// Unlike comparing path strings this is correct on case-insensitive filesystems
/// (APFS) and through symlinks.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// `commondir` of a main checkout, naming its own git directory. With the slash: git takes a dot
/// alone too, but libgit2 does not.
const OWN_COMMONDIR: &[u8] = b"./\n";

/// True when some proper ancestor of `path` is `root` (by identity).
pub fn is_strictly_inside(root: &Path, path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .any(|ancestor| same_file(ancestor, root))
}

// ---------------------------------------------------------------- checkout

/// A git checkout whose layout was verified and pinned when it was created.
/// Serialisable so Core can store it with the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkout {
    /// Canonical work tree.
    pub path: PathBuf,
    /// Canonical git directory (`<common>/worktrees/<name>` for linked worktrees).
    pub git_dir: PathBuf,
    /// Canonical common git directory (equal to `git_dir` for a main checkout).
    pub common_dir: PathBuf,
    /// Device and inode of `git_dir` when it was pinned, so a different directory
    /// moved to the same path is noticed.
    #[serde(default)]
    pub git_dir_id: Option<(u64, u64)>,
}

fn file_id(path: &Path) -> Option<(u64, u64)> {
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

fn read_line(file: &Path) -> Result<String> {
    crate::safeio::read_first_line(file)
}

fn resolve_against(base_dir: &Path, value: &str) -> PathBuf {
    let p = Path::new(value);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_dir())
        .unwrap_or(false)
}

fn is_real_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

impl Checkout {
    /// A main checkout or scratch repository: `<path>/.git` must be a real
    /// directory (not a symlink, not a `gitdir:` file).
    pub fn open_main(path: &Path) -> Result<Self> {
        let work = fs::canonicalize(path)?;
        let dot_git = work.join(".git");
        if !is_real_dir(&dot_git) {
            return Err(refused(&dot_git, "not a real .git directory"));
        }
        let git_dir = fs::canonicalize(&dot_git)?;
        Ok(Self {
            path: work,
            common_dir: git_dir.clone(),
            git_dir_id: file_id(&git_dir),
            git_dir,
        })
    }

    /// A linked worktree of the main checkout `repo`. The worktree's git directory
    /// must live under `repo`'s `.git/worktrees`, point back at this directory, and
    /// (when given) equal `recorded_git_dir`.
    pub fn open_worktree(
        repo: &Path,
        path: &Path,
        recorded_git_dir: Option<&Path>,
    ) -> Result<Self> {
        let main = Self::open_main(repo)?;
        let work = fs::canonicalize(path)?;
        let git_dir = Self::pointer_target(&work)?;
        let checkout = Self {
            path: work,
            git_dir_id: file_id(&git_dir),
            git_dir,
            common_dir: main.common_dir,
        };
        if let Some(recorded) = recorded_git_dir {
            if !same_file(&checkout.git_dir, recorded) {
                return Err(refused(
                    &checkout.git_dir,
                    "git directory differs from the recorded one",
                ));
            }
        }
        checkout.verify()?;
        Ok(checkout)
    }

    /// Opens whatever is at `path` without an anchoring repository: a main
    /// checkout, or a linked worktree whose pointers are mutually consistent.
    /// Weaker than [`Checkout::open_worktree`] (it cannot tell the real repository
    /// from a fabricated, self-consistent one), so prefer storing a `Checkout`.
    pub fn open_standalone(path: &Path) -> Result<Self> {
        let work = fs::canonicalize(path)?;
        let dot_git = work.join(".git");
        if is_real_dir(&dot_git) {
            return Self::open_main(&work);
        }
        let git_dir = Self::pointer_target(&work)?;
        let common = resolve_against(&git_dir, &read_line(&git_dir.join("commondir"))?);
        let checkout = Self {
            path: work,
            git_dir_id: file_id(&git_dir),
            git_dir,
            common_dir: fs::canonicalize(common)?,
        };
        checkout.verify()?;
        Ok(checkout)
    }

    fn pointer_target(work: &Path) -> Result<PathBuf> {
        let dot_git = work.join(".git");
        if !is_real_file(&dot_git) {
            return Err(refused(&dot_git, "not a worktree .git file"));
        }
        let line = read_line(&dot_git)?;
        let target = line
            .strip_prefix("gitdir:")
            .ok_or_else(|| refused(&dot_git, "malformed .git file"))?
            .trim();
        Ok(fs::canonicalize(resolve_against(work, target))?)
    }

    /// Puts the files in place that say where git reads its settings, before an agent starts.
    ///
    /// With `hold` (Linux: its sandboxes can only protect a file that exists, and a mask in the
    /// place of an absent one stops git) a main checkout gets a `commondir` that names the
    /// checkout's own git directory, which changes nothing for git, and a `worktrees` directory;
    /// a repository that uses `extensions.worktreeConfig` gets an empty `config.worktree`.
    /// A `commondir` that leads elsewhere is replaced in Switchyard's `own` repositories and is an
    /// error in the owner's. Call only when no agent runs in the checkout.
    pub fn settle_pointers(&self, hold: bool, own: bool) -> Result<()> {
        self.verify()?;
        let dir = crate::safeio::Dir::open(&self.git_dir)?;
        if self.git_dir == self.common_dir {
            let file = self.git_dir.join("commondir");
            if fs::symlink_metadata(&file).is_ok() && !self.commondir_is_harmless() {
                if !own {
                    return Err(refused(&file, "leads to another repository"));
                }
                if is_real_dir(&file) {
                    fs::remove_dir_all(&file)?;
                } else {
                    fs::remove_file(&file)?;
                }
            }
            if hold {
                if fs::symlink_metadata(&file).is_err() {
                    dir.write_new("commondir", OWN_COMMONDIR)?;
                }
                dir.sub_or_create("worktrees")?;
            }
        }
        if hold && fs::symlink_metadata(self.git_dir.join("config.worktree")).is_err() {
            let config = crate::view::snapshot_config(&self.common_dir.join("config"))?;
            let used = config.iter().any(|(key, value)| {
                key.eq_ignore_ascii_case("extensions.worktreeconfig")
                    && !matches!(
                        value.to_ascii_lowercase().as_str(),
                        "false" | "no" | "off" | "0"
                    )
            });
            if used {
                dir.write_new("config.worktree", b"")?;
            }
        }
        Ok(())
    }

    /// A main checkout's `commondir` is a plain file that names its own git directory.
    pub fn commondir_is_harmless(&self) -> bool {
        let file = self.git_dir.join("commondir");
        is_real_file(&file)
            && read_line(&file)
                .is_ok_and(|line| same_file(&resolve_against(&self.git_dir, &line), &self.git_dir))
    }

    /// Takes away the `commondir` that [`Checkout::settle_pointers`] made, and no other.
    pub fn release_pointers(&self) -> Result<()> {
        let file = self.git_dir.join("commondir");
        if self.git_dir == self.common_dir
            && is_real_file(&file)
            && fs::read(&file)? == OWN_COMMONDIR
        {
            fs::remove_file(&file)?;
        }
        Ok(())
    }

    /// Re-checks that the pinned layout is still intact.
    pub fn verify(&self) -> Result<()> {
        let dot_git = self.path.join(".git");
        if let Some(id) = self.git_dir_id {
            if file_id(&self.git_dir) != Some(id) {
                return Err(refused(&self.git_dir, "git directory was replaced"));
            }
        }
        if self.git_dir == self.common_dir {
            if !is_real_dir(&dot_git) || !same_file(&dot_git, &self.git_dir) {
                return Err(refused(
                    &dot_git,
                    ".git no longer matches the recorded git directory",
                ));
            }
            return Ok(());
        }
        let pointed = Self::pointer_target(&self.path)?;
        if !same_file(&pointed, &self.git_dir) {
            return Err(refused(
                &dot_git,
                ".git file points somewhere else than recorded",
            ));
        }
        let commondir =
            resolve_against(&self.git_dir, &read_line(&self.git_dir.join("commondir"))?);
        if !same_file(&commondir, &self.common_dir) {
            return Err(refused(
                &self.git_dir,
                "commondir points somewhere else than recorded",
            ));
        }
        let back = resolve_against(&self.git_dir, &read_line(&self.git_dir.join("gitdir"))?);
        if !same_file(&back, &dot_git) {
            return Err(refused(
                &self.git_dir,
                "gitdir does not point back at this worktree",
            ));
        }
        let worktrees = self.common_dir.join("worktrees");
        if !is_real_dir(&worktrees)
            || !self
                .git_dir
                .parent()
                .is_some_and(|p| same_file(p, &worktrees))
        {
            return Err(refused(
                &self.git_dir,
                "not under the common directory's worktrees",
            ));
        }
        Ok(())
    }

    /// A verified, config-checked handle for local operations (no network).
    pub fn git(&self) -> Result<Git> {
        Git::prepare(self, false)
    }

    /// Same checks, for operations that talk to a remote with the owner's
    /// credentials (system and global git config apply; ssh agent is passed).
    pub fn network_git(&self) -> Result<Git> {
        Git::prepare(self, true)
    }
}

// ---------------------------------------------------------------- hardened git

#[derive(Debug, Clone)]
pub struct Git {
    checkout: Checkout,
    network: bool,
}

/// Overrides applied to every invocation. Command-line config beats file config.
const OVERRIDES: &[&str] = &[
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "core.attributesFile=/dev/null",
    "core.pager=cat",
    "core.editor=true",
    "core.askPass=",
    "gc.auto=0",
    "gc.autoDetach=false",
    "maintenance.auto=false",
    "receive.autogc=false",
    "commit.gpgsign=false",
    "tag.gpgsign=false",
    "protocol.ext.allow=never",
    "protocol.fd.allow=never",
    "diff.external=",
    "submodule.recurse=false",
    "fetch.recurseSubmodules=false",
];

impl Git {
    fn prepare(checkout: &Checkout, network: bool) -> Result<Self> {
        checkout.verify()?;
        let git = Self {
            checkout: checkout.clone(),
            network,
        };
        git.check_config()?;
        Ok(git)
    }

    /// Without the config allowlist check; tests use it to prove the command-line
    /// overrides hold on their own.
    #[cfg(test)]
    pub(crate) fn unchecked(checkout: &Checkout, network: bool) -> Self {
        Self {
            checkout: checkout.clone(),
            network,
        }
    }

    pub fn checkout(&self) -> &Checkout {
        &self.checkout
    }

    /// A hardened `git` command rooted in the pinned checkout. Callers add the
    /// subcommand and its arguments.
    pub fn command(&self) -> Command {
        let mut cmd = base_command(self.network);
        cmd.env("GIT_DIR", &self.checkout.git_dir)
            .env("GIT_COMMON_DIR", &self.checkout.common_dir)
            .env("GIT_WORK_TREE", &self.checkout.path)
            .current_dir(&self.checkout.path);
        cmd
    }
}

/// `git` with the clean environment and command-line overrides but no repository
/// pinned. Used where no repository exists yet (`git init`).
pub(crate) fn base_command(network: bool) -> Command {
    let mut cmd = Command::new("git");
    {
        cmd.env_clear();
        for key in BASE_ENV {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        if network {
            if let Some(sock) = std::env::var_os("SSH_AUTH_SOCK") {
                cmd.env("SSH_AUTH_SOCK", sock);
            }
            cmd.env("GIT_ALLOW_PROTOCOL", "https:ssh");
        } else {
            cmd.env("GIT_CONFIG_NOSYSTEM", "1");
            cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
            cmd.env("GIT_ALLOW_PROTOCOL", "");
        }
        cmd.env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .stdin(Stdio::null());
        switchyard_proto::process::close_inherited_fds(&mut cmd);
        cmd.arg("--no-pager");
        for item in OVERRIDES {
            cmd.arg("-c").arg(item);
        }
    }
    cmd
}

impl Git {
    /// Runs git; exit codes in `ok_codes` count as success besides 0.
    pub fn output(&self, args: &[&str], ok_codes: &[i32]) -> Result<Output> {
        let out = self.command().args(args).output()?;
        let code = out.status.code().unwrap_or(-1);
        if code == 0 || ok_codes.contains(&code) {
            Ok(out)
        } else {
            Err(WorkspaceError::Command {
                program: format!("git {}", args.first().copied().unwrap_or("")),
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            })
        }
    }

    /// Runs git and returns trimmed stdout.
    pub fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.output(args, &[])?;
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    }

    fn check_config(&self) -> Result<()> {
        let out = self.output(
            &["config", "--list", "--show-origin", "--show-scope", "-z"],
            &[],
        )?;
        let mut fields = out.stdout.split(|b| *b == 0);
        let mut bad: Vec<String> = Vec::new();
        while let (Some(scope), Some(origin), Some(entry)) =
            (fields.next(), fields.next(), fields.next())
        {
            let scope = String::from_utf8_lossy(scope);
            let origin = String::from_utf8_lossy(origin);
            let entry = String::from_utf8_lossy(entry);
            if !self.is_repository_controlled(&scope, &origin) {
                continue;
            }
            let (key, value) = entry.split_once('\n').unwrap_or((&entry, ""));
            if !is_inert(key, value) {
                bad.push(key.to_string());
            }
        }
        if bad.is_empty() {
            Ok(())
        } else {
            bad.sort();
            bad.dedup();
            Err(WorkspaceError::UnsafeRepository {
                path: self.checkout.path.clone(),
                keys: bad,
            })
        }
    }

    /// Entries an agent could have written. System and global config are the
    /// owner's; command-line entries are ours.
    fn is_repository_controlled(&self, scope: &str, origin: &str) -> bool {
        match scope {
            "local" | "worktree" => true,
            "system" | "global" | "command" => false,
            // Unknown scope (e.g. Apple's bundled system config): trust it only
            // when the file is outside every directory of this repository.
            _ => {
                let file = Path::new(origin.strip_prefix("file:").unwrap_or(origin));
                [
                    &self.checkout.path,
                    &self.checkout.git_dir,
                    &self.checkout.common_dir,
                ]
                .iter()
                .any(|root| file.starts_with(root))
            }
        }
    }
}

/// Keys that are inert in repository config (cannot make git run a program, read
/// other files, redirect URLs or leak credentials). `key` is git's own rendering:
/// lowercase section and variable, subsection case preserved.
fn is_inert(key: &str, value: &str) -> bool {
    let (section, rest) = match key.split_once('.') {
        Some(parts) => parts,
        None => return false,
    };
    let (subsection, variable) = match rest.rsplit_once('.') {
        Some((sub, var)) => (Some(sub), var),
        None => (None, rest),
    };
    match (section, subsection) {
        ("core", None) => matches!(
            variable,
            "repositoryformatversion"
                | "filemode"
                | "bare"
                | "logallrefupdates"
                | "ignorecase"
                | "precomposeunicode"
                | "symlinks"
                | "autocrlf"
                | "eol"
                | "safecrlf"
                | "sparsecheckout"
                | "sparsecheckoutcone"
                | "longpaths"
                | "hidedotfiles"
                | "protecthfs"
                | "protectntfs"
                | "trustctime"
                | "checkstat"
                | "untrackedcache"
                | "commitgraph"
                | "preloadindex"
        ),
        ("extensions", None) => {
            matches!(variable, "worktreeconfig" | "objectformat" | "refstorage")
        }
        ("user", None) => matches!(variable, "name" | "email"),
        ("push", None) => matches!(variable, "default" | "autosetupremote" | "followtags"),
        ("pull", None) => matches!(variable, "rebase" | "ff"),
        ("fetch", None) => variable == "prune",
        ("commit", None) => variable == "gpgsign",
        ("init", None) => variable == "defaultbranch",
        ("merge", None) => matches!(variable, "ff" | "conflictstyle" | "renames"),
        ("rebase", None) => matches!(variable, "autostash" | "autosquash" | "updaterefs"),
        ("rerere", None) => variable == "enabled",
        ("color", None) => variable == "ui",
        ("diff", None) => matches!(
            variable,
            "renames" | "algorithm" | "colormoved" | "mnemonicprefix" | "context"
        ),
        ("branch", Some(_)) => true,
        ("remote", Some(_)) => matches!(variable, "url" | "pushurl" | "fetch" | "push" | "tagopt"),
        ("submodule", Some(_)) => matches!(variable, "url" | "active" | "branch"),
        ("lfs", None) => matches!(variable, "repositoryformatversion" | "url" | "locksverify"),
        ("lfs", Some(_)) => variable == "access",
        // The standard git-lfs filter, by exact value only.
        ("filter", Some("lfs")) => match variable {
            "clean" => value == "git-lfs clean -- %f",
            "smudge" => value == "git-lfs smudge -- %f",
            "process" => value == "git-lfs filter-process",
            "required" => value == "true",
            _ => false,
        },
        _ => false,
    }
}

// ---------------------------------------------------------------- push

/// A remote URL that is safe to hand to `git push`: `https://`, `ssh://` or
/// scp-style `user@host:path`. Anything else (`ext::`, `fd::`, `file:`, local
/// paths, leading `-`, whitespace or control characters) is rejected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteUrl(String);

impl RemoteUrl {
    pub fn parse(url: &str) -> Result<Self> {
        let bad = |reason: &str| WorkspaceError::Invalid {
            what: "remote url",
            reason: reason.to_string(),
        };
        if url.is_empty() || url.starts_with('-') {
            return Err(bad("empty or starts with '-'"));
        }
        if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(bad("contains whitespace or control characters"));
        }
        let lower = url.to_ascii_lowercase();
        // The user and host must not look like options (`-oProxyCommand=...`).
        let authority_ok = |authority: &str| {
            let (user, host) = match authority.rsplit_once('@') {
                Some((user, host)) => (Some(user), host),
                None => (None, authority),
            };
            let host = host.split(':').next().unwrap_or("");
            !host.is_empty()
                && !host.starts_with('-')
                && user.is_none_or(|u| !u.starts_with('-') && !u.is_empty())
        };
        if let Some(rest) = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("ssh://"))
        {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            return if authority_ok(authority) {
                Ok(Self(url.to_string()))
            } else {
                Err(bad("missing host, or user/host starts with '-'"))
            };
        }
        if lower.contains("::") || lower.contains("://") {
            return Err(bad("unsupported transport"));
        }
        // scp-like: [user@]host:path with the colon before any slash.
        if let Some((authority, path)) = url.split_once(':') {
            if !authority.contains('/') && !path.is_empty() && authority_ok(authority) {
                return Ok(Self(url.to_string()));
            }
        }
        Err(bad("not an https, ssh or scp-style URL"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Tests push to a local bare repository, which `parse` rightly rejects.
    #[cfg(test)]
    pub(crate) fn unchecked_for_test(url: &str) -> Self {
        Self(url.to_string())
    }
}

impl Checkout {
    /// Reads `remote.<name>.url` for recording when the session is created. The
    /// config file is parsed from a private copy (nothing is loaded or run).
    /// Rejected unless it is a [`RemoteUrl`]. Never call this later to decide where
    /// to push: the agent can edit the config; use the recorded value.
    pub fn read_remote_url(&self, name: &str) -> Result<RemoteUrl> {
        if name.is_empty()
            || name.starts_with('-')
            || name.contains(|c: char| c.is_whitespace() || c == '.')
        {
            return Err(WorkspaceError::Invalid {
                what: "remote name",
                reason: name.to_string(),
            });
        }
        self.verify()?;
        let wanted = format!("remote.{name}.url");
        let value = crate::view::snapshot_config(&self.common_dir.join("config"))?
            .into_iter()
            .rev()
            .find(|(k, _)| *k == wanted)
            .map(|(_, v)| v)
            .ok_or_else(|| WorkspaceError::Invalid {
                what: "remote name",
                reason: format!("{name} has no url"),
            })?;
        RemoteUrl::parse(&value)
    }

    /// Pushes `branch` to the recorded `url` as the same branch name, fast-forward
    /// only. It reads the branch's SHA from the ref files and pushes
    /// `<sha>:refs/heads/<branch>` from a private view: the repository's config
    /// (remotes, `pushurl`, `url.*.insteadOf`, credential helpers, ssh command)
    /// and hooks (so no git-lfs pre-push upload) are never loaded. Only the
    /// owner's own system and global git config applies, for credentials.
    pub fn push(&self, url: &RemoteUrl, branch: &str) -> Result<String> {
        self.push_with_protocols(url, branch, "https:ssh")
    }

    pub(crate) fn push_with_protocols(
        &self,
        url: &RemoteUrl,
        branch: &str,
        protocols: &str,
    ) -> Result<String> {
        if branch.is_empty() || branch.starts_with('-') || branch.contains(':') {
            return Err(WorkspaceError::Invalid {
                what: "branch",
                reason: "empty, starts with '-' or contains ':'".into(),
            });
        }
        self.verify()?;
        let ref_name = format!("refs/heads/{branch}");
        let sha = crate::refs::resolve(&self.common_dir, &ref_name)?.ok_or_else(|| {
            WorkspaceError::Invalid {
                what: "branch",
                reason: format!("{branch} has no commits"),
            }
        })?;
        let view = crate::view::View::for_repo(&self.common_dir, Some(&sha), true)?;
        let refspec = format!("{sha}:{ref_name}");
        let mut cmd = view.command();
        cmd.env("GIT_ALLOW_PROTOCOL", protocols);
        cmd.args([
            "push",
            "--no-verify",
            "--no-recurse-submodules",
            "--porcelain",
            "--",
            url.as_str(),
            &refspec,
        ]);
        let out = crate::view::run_bounded(cmd, 1024 * 1024, std::time::Duration::from_secs(600))?;
        if out.code == 0 && !out.truncated {
            Ok(out.text())
        } else {
            Err(WorkspaceError::Command {
                program: "git push".into(),
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            })
        }
    }
}
