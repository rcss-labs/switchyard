//! `yard statusline`: Claude Code's status line in Switchyard's agents. It tells Core the limits
//! of the plan that are in the input, then runs the owner's own status line command with the same
//! input and prints what that prints: the owner sees the same line as in any terminal. It never
//! fails and never says anything of its own.

use crate::{client, hook, paths};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use switchyard_proto::method;

/// The owner's command gets this long.
const OWNERS_LIMIT: Duration = Duration::from_secs(2);
/// And Core this long: Claude Code shows the line when this program ends. The request is sent
/// before the wait, so a busy Core still gets it.
const CORE_LIMIT: Duration = Duration::from_millis(200);
/// Once the command ended, this long without a byte is the end of what it prints: something it
/// left in the background may hold the pipe.
const QUIET: Duration = Duration::from_millis(100);
const MAX_LINE: u64 = 64 * 1024;
/// For the one question to git.
const GIT_LIMIT: Duration = Duration::from_secs(1);

/// Where the owner's settings are.
pub struct Places {
    /// The folder the agent was started in.
    pub project: PathBuf,
    /// Claude Code's own folder (`CLAUDE_CONFIG_DIR` or `~/.claude`).
    pub config: Option<PathBuf>,
}

fn settings(file: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// The main checkout of a worktree, whose local settings Claude Code reads too.
fn main_checkout(project: &Path) -> Option<PathBuf> {
    // In a worktree `.git` is a file.
    if !project.join(".git").is_file() {
        return None;
    }
    let mut git = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // The status line is drawn over and over: a git that hangs is not waited for. What it
    // prints is one line, so it ends without being read.
    let started = Instant::now();
    while git.try_wait().ok()?.is_none() {
        if started.elapsed() > GIT_LIMIT {
            let _ = git.kill();
            let _ = git.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let common = String::from_utf8(git.wait_with_output().ok()?.stdout).ok()?;
    Path::new(common.trim_end()).parent().map(Path::to_path_buf)
}

/// The owner's settings files, the one that counts most first.
fn files(places: &Places) -> Vec<PathBuf> {
    let project = places.project.join(".claude");
    let mut files = vec![project.join("settings.local.json")];
    if let Some(main) = main_checkout(&places.project) {
        files.push(main.join(".claude/settings.local.json"));
    }
    files.push(project.join("settings.json"));
    files.extend(places.config.iter().map(|c| c.join("settings.json")));
    files
}

/// The command of the owner's status line, and whether Claude Code goes on by itself when a
/// limit resets.
pub fn owners_settings(places: &Places) -> (Option<String>, bool) {
    let all: Vec<Value> = files(places).iter().filter_map(|f| settings(f)).collect();
    let line = all.iter().find_map(|s| s.get("statusLine"));
    let command = line
        .filter(|l| l["type"] == "command")
        .and_then(|l| l["command"].as_str())
        // Never this one again.
        .filter(|c| !c.trim().is_empty() && !c.contains(" statusline --session "))
        .map(str::to_string);
    let auto = all
        .iter()
        .find_map(|s| s["autoContinueAtUsageLimit"].as_bool());
    (command, auto.unwrap_or(true))
}

/// The process group of the owner's command while it is waited for.
static OWNERS_GROUP: AtomicI32 = AtomicI32::new(0);

fn end_owners_command() {
    let group = OWNERS_GROUP.load(Ordering::SeqCst);
    if group > 0 {
        // SAFETY: the process group that was made for the owner's command.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
}

extern "C" fn cancelled(signal: libc::c_int) {
    end_owners_command();
    // SAFETY: ends the process at once; allowed in a signal handler.
    unsafe { libc::_exit(128 + signal) }
}

/// Claude Code ends a status line that is out of date; the owner's command goes with it.
fn end_the_command_when_cancelled() {
    // SAFETY: a zeroed sigaction with a handler that calls only what a handler may.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = cancelled as *const () as usize;
        libc::sigemptyset(&mut act.sa_mask);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaction(signal, &act, std::ptr::null_mut());
        }
    }
}

/// What arrived by the time the pipe ends, falls quiet or `until` is reached.
fn collect(output: &Receiver<Vec<u8>>, mut bytes: Vec<u8>, until: Instant) -> Vec<u8> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match output.recv_timeout(left.min(QUIET)) {
            Ok(more) => bytes.extend(more),
            Err(_) => return bytes,
        }
    }
}

/// What the owner's command prints, or why it prints nothing.
fn owners_line(command: &str, input: &[u8]) -> Result<Vec<u8>, String> {
    end_the_command_when_cancelled();
    let mut child = Command::new("/bin/sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("your status line command did not start: {e}"))?;
    OWNERS_GROUP.store(child.id() as i32, Ordering::SeqCst);
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_vec();
    // A command that reads nothing keeps nobody waiting.
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let stdout = child.stdout.take().expect("piped");
    let (printed, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stdout = stdout.take(MAX_LINE);
        let mut part = [0; 4096];
        while let Ok(n @ 1..) = stdout.read(&mut part) {
            if printed.send(part[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    let started = Instant::now();
    let mut bytes = Vec::new();
    let done = loop {
        // Taken while it runs, so that the pipe never fills.
        bytes.extend(output.try_iter().flatten());
        if let Ok(Some(status)) = child.try_wait() {
            break match status.success() {
                true => Ok(collect(&output, bytes, started + OWNERS_LIMIT)),
                false => Err(format!(
                    "your status line command ended with code {}",
                    status.code().unwrap_or(-1)
                )),
            };
        }
        if started.elapsed() > OWNERS_LIMIT {
            end_owners_command();
            let _ = child.wait();
            break Err("your status line command took longer than 2 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    OWNERS_GROUP.store(0, Ordering::SeqCst);
    done
}

/// `input` is what Claude Code gave; `config` is its own folder.
pub fn run(
    socket: Option<&Path>,
    session: Option<String>,
    input: &[u8],
    config: Option<PathBuf>,
    out: &mut dyn Write,
) {
    let said: Value = serde_json::from_slice(input).unwrap_or(Value::Null);
    let project = said["workspace"]["project_dir"]
        .as_str()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let (command, auto_continue) = owners_settings(&Places { project, config });
    let line = command.map(|c| owners_line(&c, input));
    let problem = match &line {
        Some(Err(why)) => Some(why.clone()),
        _ => None,
    };
    if let Some(Ok(bytes)) = line {
        let _ = out.write_all(&bytes);
        let _ = out.flush();
    }
    if let (Some(socket), Some(session_id)) = (socket, paths::session_id(session)) {
        let params = json!({"session_id": session_id, "rate_limits": said["rate_limits"],
            "auto_continue": auto_continue, "problem": problem});
        let _ = client::call(
            socket,
            method::HOOK_STATUS_LINE,
            params,
            CORE_LIMIT,
            1 << 20,
        );
    }
}

pub fn read_input() -> Vec<u8> {
    hook::read_stdin_capped(std::io::stdin()).unwrap_or_default()
}
