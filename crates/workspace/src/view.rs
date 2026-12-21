//! A private, Core-owned view of a repository for running git safely.
//!
//! Anything in a repository directory can be rewritten by the agent at any
//! moment: `config`, `config.worktree`, `info/attributes`, hooks, `.gitattributes`,
//! the `.git` pointer. Verifying it before running git is a race. So Core's git
//! never loads it. A [`View`] is a throwaway git directory that Core creates in
//! its own 0700 temp directory and that contains only:
//!
//! - `HEAD`, resolved by us from the files (see [`crate::refs`]);
//! - `config`, built by us from a few inert values (`core.filemode`,
//!   `core.ignorecase`, `core.autocrlf`, `extensions.objectformat`, ...) that we
//!   parse out of a private *copy* of the live file with `git config --file`
//!   (a pure parse: no includes are followed, nothing runs);
//! - a copy of the index (and split-index files), so refreshing never touches the
//!   real one;
//! - copies of `info/exclude` and `shallow`.
//!
//! git is pointed at the real object store with `GIT_OBJECT_DIRECTORY` and at the
//! real work tree with `GIT_WORK_TREE`. `.gitattributes` may still name a filter
//! or diff driver, but nothing defines one, so nothing runs. Global and system
//! config are disabled for local operations (the user's `filter.lfs.*` would
//! otherwise run `git-lfs`). Hooks do not exist in the view and `core.hooksPath`
//! is overridden anyway.
//! Partial-clone settings are not carried over, so git never fetches lazily.
//! `objects/info/alternates` *is* honoured, on purpose: `clone --shared` and
//! `--reference` repositories cannot be read without it, and an alternate is a
//! source of objects only (nothing in it can run). The agent can already read any
//! file it can name, so a hostile alternate exposes nothing it could not read.
//!
//! The only agent-controlled inputs left are data: object files, the index, the
//! work tree contents, exclude patterns.

use crate::safegit::{base_command, Checkout};
use crate::safeio::Dir;
use crate::{refs, Result, WorkspaceError};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;

pub const DEFAULT_MAX_OUTPUT: usize = 16 * 1024 * 1024;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_SMALL_FILE: u64 = 1024 * 1024;
const MAX_INDEX_FILE: u64 = 1024 * 1024 * 1024;

#[derive(Debug)]
pub struct Out {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Output hit the size cap or the command hit the time limit and was killed.
    pub truncated: bool,
    /// The command was killed at the time limit: its result is unknown.
    pub timed_out: bool,
    /// Standard output hit the size cap: it is incomplete but non-empty.
    pub over_cap: bool,
}

impl Out {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim_end().to_string()
    }
}

fn read_capped(mut reader: impl Read, max: usize, over: Arc<AtomicBool>) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() + n > max {
                    buf.extend_from_slice(&chunk[..max - buf.len()]);
                    over.store(true, Ordering::Relaxed);
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
        }
    }
    buf
}

/// Runs a command with capped output and a time limit; kills it past either.
pub fn run_bounded(mut cmd: Command, max_output: usize, timeout: Duration) -> Result<Out> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let over = Arc::new(AtomicBool::new(false));
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let out_thread = {
        let over = over.clone();
        std::thread::spawn(move || read_capped(stdout, max_output, over))
    };
    let err_thread = {
        let over = Arc::new(AtomicBool::new(false));
        std::thread::spawn(move || read_capped(stderr, 64 * 1024, over))
    };
    let start = Instant::now();
    let mut killed = false;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if over.load(Ordering::Relaxed) || start.elapsed() > timeout {
            killed = true;
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    let over_cap = over.load(Ordering::Relaxed);
    Ok(Out {
        code: status.code().unwrap_or(-1),
        timed_out: killed && !over_cap,
        over_cap,
        truncated: killed || over_cap,
        stdout,
        stderr,
    })
}

/// Runs git in a neutral directory with no repository: for `check-ref-format`,
/// config parsing and reading the owner's global settings.
fn neutral(network: bool, dir: &Path) -> Command {
    let mut cmd = base_command(network);
    cmd.current_dir(dir).env("GIT_CEILING_DIRECTORIES", "/");
    cmd
}

fn scratch_dir() -> Result<TempDir> {
    Ok(tempfile::Builder::new()
        .prefix("switchyard-view-")
        .tempdir()?)
}

/// Pure parse of a config file copy: `key -> value` in file order.
pub fn snapshot_config(file: &Path) -> Result<Vec<(String, String)>> {
    let dir = scratch_dir()?;
    let copy = dir.path().join("config");
    if !copy_small(file, &copy)? {
        return Ok(Vec::new());
    }
    let mut cmd = base_command(false);
    cmd.current_dir(dir.path())
        .args(["config", "--file"])
        .arg(&copy)
        .args(["--list", "-z"]);
    let out = run_bounded(cmd, 4 * 1024 * 1024, Duration::from_secs(20))?;
    if out.code != 0 {
        return Err(WorkspaceError::Command {
            program: "git config".into(),
            message: "unparseable repository config".into(),
        });
    }
    Ok(out
        .stdout
        .split(|b| *b == 0)
        .filter(|e| !e.is_empty())
        .map(|entry| {
            let text = String::from_utf8_lossy(entry);
            match text.split_once('\n') {
                Some((k, v)) => (k.to_string(), v.to_string()),
                None => (text.to_string(), String::new()),
            }
        })
        .collect())
}

/// Copies a small regular file out of an agent-writable directory through a
/// no-follow directory handle (see `safeio`). `Ok(false)` if it is absent.
fn copy_small(from: &Path, to: &Path) -> Result<bool> {
    copy_capped(from, to, MAX_SMALL_FILE)
}

fn copy_capped(from: &Path, to: &Path, max: u64) -> Result<bool> {
    let parent = from
        .parent()
        .ok_or_else(|| WorkspaceError::Refused(from.to_path_buf(), "no parent directory".into()))?;
    let name = from
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| WorkspaceError::Refused(from.to_path_buf(), "unusable name".into()))?;
    match Dir::open(parent) {
        Ok(dir) => dir.copy_to(name, to, max),
        // A missing parent directory (for instance no `info/`) means no file.
        Err(WorkspaceError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

const INERT_CORE_KEYS: &[&str] = &[
    "filemode",
    "ignorecase",
    "autocrlf",
    "eol",
    "safecrlf",
    "symlinks",
    "precomposeunicode",
    "trustctime",
    "checkstat",
    "protecthfs",
    "protectntfs",
    "longpaths",
];

fn inert_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 16
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn private_config(live_config: &Path) -> Result<String> {
    let mut core: Vec<(String, String)> = Vec::new();
    let mut object_format: Option<String> = None;
    for (key, value) in snapshot_config(live_config).unwrap_or_default() {
        if !inert_value(&value) {
            continue;
        }
        if let Some(var) = key.strip_prefix("core.") {
            if INERT_CORE_KEYS.contains(&var) {
                core.retain(|(k, _)| k != var);
                core.push((var.to_string(), value));
            }
        } else if key == "extensions.objectformat" && (value == "sha1" || value == "sha256") {
            object_format = Some(value);
        }
    }
    let version = if object_format.as_deref() == Some("sha256") {
        1
    } else {
        0
    };
    let mut text = format!("[core]\n\trepositoryformatversion = {version}\n\tbare = false\n");
    for (k, v) in core {
        text.push_str(&format!("\t{k} = {v}\n"));
    }
    if version == 1 {
        text.push_str("[extensions]\n\tobjectformat = sha256\n");
    }
    Ok(text)
}

/// Owner's `core.excludesFile` from their own global config (a pure parse).
fn owner_excludes_file(dir: &Path) -> Option<PathBuf> {
    let mut cmd = neutral(true, dir);
    cmd.args(["config", "--global", "--get", "core.excludesfile"]);
    let out = run_bounded(cmd, 4096, Duration::from_secs(10)).ok()?;
    if out.code != 0 {
        return None;
    }
    let value = out.text();
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let path = crate::expand_tilde(&value, &home);
    path.is_file().then_some(path)
}

/// The owner's git identity, for commits Core creates.
pub fn owner_identity() -> (String, String) {
    let dir = match scratch_dir() {
        Ok(d) => d,
        Err(_) => return ("Switchyard".into(), "switchyard@localhost".into()),
    };
    let read = |key: &str, fallback: &str| {
        let mut cmd = neutral(true, dir.path());
        cmd.args(["config", "--global", "--get", key]);
        match run_bounded(cmd, 4096, Duration::from_secs(10)) {
            Ok(o) if o.code == 0 && !o.text().is_empty() => o.text(),
            _ => fallback.to_string(),
        }
    };
    (
        read("user.name", "Switchyard"),
        read("user.email", "switchyard@localhost"),
    )
}

pub struct View {
    dir: TempDir,
    git_dir: PathBuf,
    index: PathBuf,
    objects: PathBuf,
    work_tree: Option<PathBuf>,
    network: bool,
    excludes_file: Option<PathBuf>,
}

impl View {
    /// View of an existing checkout: its HEAD, index, excludes and work tree.
    /// `network` additionally loads the owner's own global and system config
    /// (credential helpers, ssh settings) and passes the ssh agent.
    pub fn for_checkout(checkout: &Checkout, network: bool) -> Result<Self> {
        checkout.verify()?;
        let head = refs::head_commit(&checkout.git_dir, &checkout.common_dir)?;
        let head_spec = match (&head, refs::read_head(&checkout.git_dir)?) {
            (Some(sha), _) => Some(sha.clone()),
            _ => None,
        };
        let view = Self::build(
            &checkout.common_dir,
            Some(&checkout.path),
            head_spec.as_deref(),
            network,
        )?;
        reject_special_attribute_files(&checkout.path)?;
        for entry in fs::read_dir(&checkout.git_dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name == "index" || name.starts_with("sharedindex.") {
                let target = view.git_dir.join(&name);
                copy_capped(&checkout.git_dir.join(&name), &target, MAX_INDEX_FILE)?;
            }
        }
        Ok(view)
    }

    /// View with an empty index, for populating a brand-new work tree at `head`.
    pub fn for_new_tree(common_dir: &Path, work_tree: &Path, head: &str) -> Result<Self> {
        Self::build(common_dir, Some(work_tree), Some(head), false)
    }

    /// View with no work tree, for pushing.
    pub fn for_repo(common_dir: &Path, head: Option<&str>, network: bool) -> Result<Self> {
        Self::build(common_dir, None, head, network)
    }

    fn build(
        common_dir: &Path,
        work_tree: Option<&Path>,
        head: Option<&str>,
        network: bool,
    ) -> Result<Self> {
        let dir = scratch_dir()?;
        let git_dir = dir.path().join("git");
        fs::create_dir(&git_dir)?;
        fs::create_dir(git_dir.join("info"))?;
        fs::create_dir(git_dir.join("refs"))?;
        fs::create_dir(git_dir.join("objects"))?;
        fs::write(
            git_dir.join("HEAD"),
            match head {
                Some(sha) => format!("{sha}\n"),
                None => "ref: refs/heads/main\n".to_string(),
            },
        )?;
        fs::write(
            git_dir.join("config"),
            private_config(&common_dir.join("config"))?,
        )?;
        copy_small(
            &common_dir.join("info/exclude"),
            &git_dir.join("info/exclude"),
        )?;
        copy_small(&common_dir.join("shallow"), &git_dir.join("shallow"))?;
        let objects = fs::canonicalize(common_dir.join("objects"))?;
        let excludes_file = owner_excludes_file(dir.path());
        Ok(Self {
            index: git_dir.join("index"),
            git_dir,
            objects,
            work_tree: work_tree.map(Path::to_path_buf),
            network,
            excludes_file,
            dir,
        })
    }

    pub fn command(&self) -> Command {
        let mut cmd = base_command(self.network);
        cmd.env("GIT_DIR", &self.git_dir)
            .env("GIT_OBJECT_DIRECTORY", &self.objects)
            .env("GIT_INDEX_FILE", &self.index)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_CEILING_DIRECTORIES", "/")
            .env_remove("GIT_COMMON_DIR");
        cmd.args([
            "-c",
            "diff.ignoreSubmodules=all",
            "-c",
            "status.submoduleSummary=false",
        ]);
        if let Some(file) = &self.excludes_file {
            cmd.arg("-c")
                .arg(format!("core.excludesFile={}", file.display()));
        }
        match &self.work_tree {
            Some(tree) => {
                cmd.env("GIT_WORK_TREE", tree).current_dir(tree);
            }
            None => {
                cmd.current_dir(self.dir.path());
            }
        }
        cmd
    }

    /// Runs git; a timeout, a size-cap hit or a non-zero exit (other than
    /// `ok_codes`) is an error, so no caller can mistake "unknown" for an answer.
    pub fn output(&self, args: &[&str], ok_codes: &[i32]) -> Result<Out> {
        self.output_with(args, ok_codes, DEFAULT_MAX_OUTPUT, DEFAULT_TIMEOUT, false)
    }

    /// Like [`View::output`] with limits. With `allow_over_cap`, hitting the
    /// output cap is not an error (the caller must handle the incomplete output);
    /// a timeout is always an error.
    pub fn output_with(
        &self,
        args: &[&str],
        ok_codes: &[i32],
        max_output: usize,
        timeout: Duration,
        allow_over_cap: bool,
    ) -> Result<Out> {
        let mut cmd = self.command();
        cmd.args(args);
        let out = run_bounded(cmd, max_output, timeout)?;
        let program = format!("git {}", args.first().copied().unwrap_or(""));
        if out.timed_out {
            return Err(WorkspaceError::Command {
                program,
                message: format!("timed out after {timeout:?}; result unknown"),
            });
        }
        if out.over_cap && !allow_over_cap {
            return Err(WorkspaceError::Command {
                program,
                message: format!("output exceeded {max_output} bytes"),
            });
        }
        if out.code == 0 || ok_codes.contains(&out.code) || (out.over_cap && allow_over_cap) {
            Ok(out)
        } else {
            Err(WorkspaceError::Command {
                program,
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
            })
        }
    }

    pub fn run(&self, args: &[&str]) -> Result<String> {
        Ok(self.output(args, &[])?.text())
    }

    /// Replaces `destination` with this view's index (atomic rename), so work done
    /// in the view (add, read-tree) is visible to the real repository.
    pub fn install_index(&self, destination: &Path) -> Result<()> {
        let name = destination
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| WorkspaceError::Refused(destination.to_path_buf(), "bad name".into()))?;
        let parent = destination.parent().ok_or_else(|| {
            WorkspaceError::Refused(destination.to_path_buf(), "no parent".into())
        })?;
        let bytes = fs::read(&self.index)?;
        Dir::open(parent)?.atomic_write(name, &bytes)
    }
}

/// `.gitignore` and `.gitattributes` files are read by git from the work tree; a
/// FIFO or device there would make git block. Detect that up front (quickly)
/// rather than waiting for the time limit. Symlinks are fine (git ignores them).
fn reject_special_attribute_files(work_tree: &Path) -> Result<()> {
    let mut stack = vec![work_tree.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > 500_000 {
                return Ok(());
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            if kind.is_dir() {
                if name != ".git" {
                    stack.push(entry.path());
                }
            } else if (name == ".gitignore" || name == ".gitattributes")
                && !kind.is_file()
                && !kind.is_symlink()
            {
                return Err(WorkspaceError::Refused(
                    entry.path(),
                    "special file named like a git ignore or attributes file".into(),
                ));
            }
        }
    }
    Ok(())
}
