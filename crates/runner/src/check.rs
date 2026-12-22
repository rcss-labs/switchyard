//! `hosts.check`: for each agent CLI on this host, is it there, which version, is it logged in.
//!
//! Core asks through the op `check_clis` and adds the link state. Nothing here reads the CLIs'
//! credential files: the CLI itself is asked. Claude: `claude auth status` prints JSON with
//! `loggedIn`. Codex: `codex login status` exits 0 when logged in; its output is not documented,
//! so any other result leaves `logged_in` unknown instead of guessing "no".

use crate::programs::ProgramFinder;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use switchyard_proto::{AgentKind, CliCheck};

const MAX_OUTPUT: u64 = 64 * 1024;

struct Finished {
    status: std::process::ExitStatus,
    stdout: String,
}

/// Runs a program with a time limit; the process is killed when it is exceeded.
fn run_limited(program: &Path, args: &[&str], path_var: &str, limit: Duration) -> Option<Finished> {
    let mut child = Command::new(program)
        .args(args)
        .env("PATH", path_var)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = (&mut out).take(MAX_OUTPUT).read_to_string(&mut buf);
        buf
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    Some(Finished {
        status,
        stdout: reader.join().unwrap_or_default(),
    })
}

/// The first word that starts with a digit: `2.1.355 (Claude Code)` and `codex-cli 0.163.0`.
fn version_in(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
}

fn claude_logged_in(output: &str) -> Option<bool> {
    serde_json::from_str::<serde_json::Value>(output.trim())
        .ok()?
        .get("loggedIn")?
        .as_bool()
}

/// `chosen` is the program the owner set for this agent; without one it is looked up by name.
pub fn check_cli(
    agent: AgentKind,
    chosen: Option<&Path>,
    programs: &ProgramFinder,
    limit: Duration,
) -> CliCheck {
    let name = match agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
    };
    let Some(path) = chosen
        .map(Path::to_path_buf)
        .or_else(|| programs.find(name))
    else {
        return CliCheck {
            agent,
            found: false,
            path: None,
            version: None,
            logged_in: None,
            problem: Some(format!(
                "{name} was not found on this host. Install it, then retry."
            )),
        };
    };
    let path_var = programs.path_for(&path);
    let version = run_limited(&path, &["--version"], &path_var, limit)
        .filter(|f| f.status.success())
        .and_then(|f| version_in(&f.stdout));
    let login = match agent {
        AgentKind::Claude => run_limited(&path, &["auth", "status", "--json"], &path_var, limit)
            .and_then(|f| claude_logged_in(&f.stdout)),
        AgentKind::Codex => {
            run_limited(&path, &["login", "status"], &path_var, limit).and_then(|f| {
                match f.status.code() {
                    Some(0) => Some(true),
                    Some(1) => Some(false),
                    _ => None,
                }
            })
        }
    };
    let problem = match (version.is_some(), login) {
        (false, _) => Some(format!("{name} did not answer --version.")),
        (true, Some(false)) => Some(format!("{name} is not logged in on this host.")),
        _ => None,
    };
    CliCheck {
        agent,
        found: true,
        path: Some(path.to_string_lossy().into_owned()),
        version,
        logged_in: login,
        problem,
    }
}

/// Claude Code, then Codex.
pub fn check_clis(programs: &ProgramFinder, limit: Duration) -> Vec<CliCheck> {
    vec![
        check_cli(AgentKind::Claude, None, programs, limit),
        check_cli(AgentKind::Codex, None, programs, limit),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tool(dir: &Path, name: &str, script: &str) {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn finder(dir: &Path) -> ProgramFinder {
        ProgramFinder::new(dir, None, format!("{}:/usr/bin:/bin", dir.display()).into())
    }

    #[test]
    fn reports_found_version_and_login_for_both_clis() {
        let d = tempfile::tempdir().unwrap();
        tool(
            d.path(),
            "claude",
            r#"case "$1" in --version) echo "2.1.355 (Claude Code)";; auth) echo '{"loggedIn": true}';; esac"#,
        );
        tool(
            d.path(),
            "codex",
            r#"case "$1" in --version) echo "codex-cli 0.163.0";; login) echo "Logged in using ChatGPT"; exit 0;; esac"#,
        );
        let out = check_clis(&finder(d.path()), Duration::from_secs(5));
        assert_eq!(out[0].agent, AgentKind::Claude);
        assert_eq!(out[0].version.as_deref(), Some("2.1.355"));
        assert_eq!(out[0].logged_in, Some(true));
        assert_eq!(out[1].agent, AgentKind::Codex);
        assert_eq!(out[1].version.as_deref(), Some("0.163.0"));
        assert_eq!(out[1].logged_in, Some(true));
        assert!(out.iter().all(|c| c.found && c.problem.is_none()));
    }

    #[test]
    fn a_missing_cli_is_reported_with_a_plain_problem() {
        let d = tempfile::tempdir().unwrap();
        tool(d.path(), "claude", r#"echo "2.0.0 (Claude Code)""#);
        let out = check_clis(&finder(d.path()), Duration::from_secs(5));
        assert!(!out[1].found);
        assert!(out[1].problem.as_deref().unwrap().contains("codex"));
        assert_eq!(out[1].logged_in, None);
    }

    #[test]
    fn a_logged_out_cli_is_told_from_one_that_cannot_say() {
        let d = tempfile::tempdir().unwrap();
        tool(
            d.path(),
            "claude",
            r#"case "$1" in --version) echo "2.1.355 (Claude Code)";; auth) echo '{"loggedIn": false}'; exit 1;; esac"#,
        );
        tool(
            d.path(),
            "codex",
            r#"case "$1" in --version) echo "codex-cli 0.163.0";; login) echo "something else"; exit 3;; esac"#,
        );
        let out = check_clis(&finder(d.path()), Duration::from_secs(5));
        assert_eq!(out[0].logged_in, Some(false));
        assert!(out[0].problem.as_deref().unwrap().contains("not logged in"));
        assert_eq!(out[1].logged_in, None, "not guessed as 'no'");
        assert!(out[1].problem.is_none());

        // logged out, Codex ends with 1 and says so on stderr
        tool(
            d.path(),
            "codex",
            r#"case "$1" in --version) echo "codex-cli 0.163.0";; login) echo "Not logged in" >&2; exit 1;; esac"#,
        );
        let out = check_clis(&finder(d.path()), Duration::from_secs(5));
        assert_eq!(out[1].logged_in, Some(false));
        assert!(out[1].problem.as_deref().unwrap().contains("not logged in"));
    }

    #[test]
    fn a_cli_that_hangs_is_cut_off() {
        let d = tempfile::tempdir().unwrap();
        tool(d.path(), "claude", "sleep 30");
        let started = Instant::now();
        let out = check_clis(&finder(d.path()), Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(out[0].found && out[0].version.is_none());
        assert!(out[0].problem.is_some());
    }
}
