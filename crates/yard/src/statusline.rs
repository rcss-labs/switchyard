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
use std::time::{Duration, Instant};
use switchyard_proto::method;

/// The owner's command gets this long.
const OWNERS_LIMIT: Duration = Duration::from_secs(2);
/// And Core this long: the line does not wait for it.
const CORE_LIMIT: Duration = Duration::from_secs(1);
const MAX_LINE: u64 = 64 * 1024;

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
    let found = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(project)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let common = String::from_utf8(found.stdout).ok()?;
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

/// What the owner's command prints, or why it prints nothing.
fn owners_line(command: &str, input: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("/bin/sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("your status line command did not start: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    let input = input.to_vec();
    // A command that reads nothing keeps nobody waiting.
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let stdout = child.stdout.take().expect("piped");
    let (printed, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.take(MAX_LINE).read_to_end(&mut bytes);
        let _ = printed.send(bytes);
    });
    let started = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let left = OWNERS_LIMIT.saturating_sub(started.elapsed());
            let bytes = output.recv_timeout(left).unwrap_or_default();
            return match status.success() {
                true => Ok(bytes),
                false => Err(format!(
                    "your status line command ended with code {}",
                    status.code().unwrap_or(-1)
                )),
            };
        }
        if started.elapsed() > OWNERS_LIMIT {
            // SAFETY: the process group this function made for the child it still holds.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
            return Err("your status line command took longer than 2 seconds".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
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
