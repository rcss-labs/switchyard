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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{kinds, AgentKind, CliCheck};

const MAX_OUTPUT: usize = 64 * 1024;
/// For reading the rest of the output once the program has ended.
const AFTER_EXIT: Duration = Duration::from_millis(500);

pub(crate) struct Finished {
    pub(crate) status: std::process::ExitStatus,
    pub(crate) stdout: String,
}

/// Runs a program with a time limit; the process is killed when it is exceeded.
pub(crate) fn run_limited(
    program: &Path,
    args: &[&str],
    path_var: &str,
    limit: Duration,
) -> Option<Finished> {
    run_limited_in(program, args, &[("PATH", path_var)], limit)
}

fn run_limited_in(
    program: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    limit: Duration,
) -> Option<Finished> {
    let mut child = Command::new(program)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let output = Arc::new(Mutex::new(Vec::new()));
    let (done, all_read) = std::sync::mpsc::channel::<()>();
    let read = output.clone();
    std::thread::spawn(move || {
        let mut part = [0; 8192];
        while let Ok(n @ 1..) = out.read(&mut part) {
            let mut read = read.lock().unwrap();
            let room = MAX_OUTPUT - read.len();
            read.extend_from_slice(&part[..n.min(room)]);
            if n >= room {
                break;
            }
        }
        drop(done);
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
    // What it printed is in the pipe by now. The pipe itself stays open for as long as something
    // it left in the background holds it, and that is not waited for.
    let _ = all_read.recv_timeout(AFTER_EXIT);
    let stdout = String::from_utf8_lossy(&output.lock().unwrap()).into_owned();
    Some(Finished { status, stdout })
}

/// The first word that starts with a digit: `2.1.355 (Claude Code)` and `codex-cli 0.163.0`.
fn version_in(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
}

/// Whether this Codex is of version `wanted` or newer. One whose version cannot be told counts
/// as older.
pub(crate) fn codex_at_least(
    wanted: (u32, u32),
    chosen: Option<&Path>,
    programs: &ProgramFinder,
    home: &Path,
    limit: Duration,
) -> bool {
    let Some(path) = chosen
        .map(Path::to_path_buf)
        .or_else(|| programs.find(kinds::of(AgentKind::Codex).program))
    else {
        return false;
    };
    let path_var = programs.path_for(&path);
    let home = home.to_string_lossy();
    let env = [("PATH", path_var.as_str()), ("HOME", &home)];
    run_limited_in(&path, &["--version"], &env, limit)
        .filter(|f| f.status.success())
        .and_then(|f| version_in(&f.stdout))
        .is_some_and(|version| {
            let mut parts = version.split(['.', '-']).map(|p| p.parse::<u32>().ok());
            matches!((parts.next(), parts.next()),
                     (Some(Some(major)), Some(Some(minor))) if (major, minor) >= wanted)
        })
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
    let name = kinds::of(agent).program;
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
            providers: None,
            too_old: None,
        };
    };
    if matches!(agent, AgentKind::Opencode) {
        return crate::check_opencode::check(&path, programs, limit);
    }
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
        // Its logins are not asked about yet.
        AgentKind::Opencode => None,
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
        providers: None,
        too_old: None,
    }
}

/// Whether `<agent> --help` names `flag`: `None` when that cannot be told (not found, no answer
/// within `limit`, no help text), so a caller never takes a guess for a fact. `home` is the HOME
/// the CLI sees; it only prints its help.
pub fn help_names_flag(
    agent: AgentKind,
    chosen: Option<&Path>,
    programs: &ProgramFinder,
    home: &Path,
    flag: &str,
    limit: Duration,
) -> Option<bool> {
    let name = kinds::of(agent).program;
    let path = chosen
        .map(Path::to_path_buf)
        .or_else(|| programs.find(name))?;
    let path_var = programs.path_for(&path);
    let home = home.to_string_lossy();
    let help = run_limited_in(
        &path,
        &["--help"],
        &[("PATH", &path_var), ("HOME", &home)],
        limit,
    )
    .filter(|f| f.status.success() && !f.stdout.trim().is_empty())?;
    Some(help.stdout.split_whitespace().any(|w| {
        w.trim_end_matches(',') == flag
            || w.strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('=') || rest.starts_with('['))
    }))
}

/// One check per kind given, in the order given; each with the program the owner chose for it.
pub fn check_clis(
    agents: &[(AgentKind, Option<&Path>)],
    programs: &ProgramFinder,
    limit: Duration,
) -> Vec<CliCheck> {
    agents
        .iter()
        .map(|&(agent, chosen)| check_cli(agent, chosen, programs, limit))
        .collect()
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

    const BOTH: [(AgentKind, Option<&Path>); 2] =
        [(AgentKind::Claude, None), (AgentKind::Codex, None)];

    fn finder(dir: &Path) -> ProgramFinder {
        ProgramFinder::new(dir, None, format!("{}:/usr/bin:/bin", dir.display()).into())
    }

    #[test]
    fn a_program_that_leaves_something_running_is_not_waited_for() {
        let d = tempfile::tempdir().unwrap();
        let claude = d.path().join("claude");
        let script = "#!/bin/sh\n(sleep 20 &)\necho '  --remote-control [name]'\n";
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();
        let out = run_limited(&claude, &[], "/usr/bin:/bin", Duration::from_secs(10)).unwrap();
        assert!(out.stdout.contains("--remote-control"), "{}", out.stdout);
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn help_names_a_flag_only_when_it_is_really_listed_and_never_guesses() {
        let d = tempfile::tempdir().unwrap();
        let ask = |script: &str| {
            tool(d.path(), "claude", script);
            help_names_flag(
                AgentKind::Claude,
                None,
                &finder(d.path()),
                d.path(),
                "--remote-control",
                Duration::from_millis(500),
            )
        };
        assert_eq!(
            ask(r#"echo "  --remote-control [name]  Start""#),
            Some(true)
        );
        // A flag with a longer name is another flag.
        assert_eq!(
            ask(r#"echo "  --remote-control-session-name-prefix <prefix>""#),
            Some(false)
        );
        assert_eq!(ask("echo '  --model <m>'"), Some(false));
        // No help text, a failure, or no answer in time: not known.
        assert_eq!(ask("true"), None);
        assert_eq!(ask("echo '--remote-control'; exit 2"), None);
        assert_eq!(ask("sleep 5"), None);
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
        let out = check_clis(&BOTH, &finder(d.path()), Duration::from_secs(5));
        assert_eq!(out[0].agent, AgentKind::Claude);
        assert_eq!(out[0].version.as_deref(), Some("2.1.355"));
        assert_eq!(out[0].logged_in, Some(true));
        assert_eq!(out[1].agent, AgentKind::Codex);
        assert_eq!(out[1].version.as_deref(), Some("0.163.0"));
        assert_eq!(out[1].logged_in, Some(true));
        assert!(out.iter().all(|c| c.found && c.problem.is_none()));
    }

    #[test]
    fn the_check_goes_through_the_kinds_it_is_given() {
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
        let only_codex = check_clis(
            &[(AgentKind::Codex, None)],
            &finder(d.path()),
            Duration::from_secs(5),
        );
        assert_eq!(only_codex.len(), 1);
        assert_eq!(only_codex[0].agent, AgentKind::Codex);
        assert_eq!(only_codex[0].version.as_deref(), Some("0.163.0"));

        let reversed = check_clis(
            &[(AgentKind::Codex, None), (AgentKind::Claude, None)],
            &finder(d.path()),
            Duration::from_secs(5),
        );
        let order: Vec<AgentKind> = reversed.iter().map(|c| c.agent).collect();
        assert_eq!(order, [AgentKind::Codex, AgentKind::Claude]);
    }

    #[test]
    fn a_missing_cli_is_reported_with_a_plain_problem() {
        let d = tempfile::tempdir().unwrap();
        tool(d.path(), "claude", r#"echo "2.0.0 (Claude Code)""#);
        let out = check_clis(&BOTH, &finder(d.path()), Duration::from_secs(5));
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
        let out = check_clis(&BOTH, &finder(d.path()), Duration::from_secs(5));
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
        let out = check_clis(&BOTH, &finder(d.path()), Duration::from_secs(5));
        assert_eq!(out[1].logged_in, Some(false));
        assert!(out[1].problem.as_deref().unwrap().contains("not logged in"));
    }

    #[test]
    fn a_cli_that_hangs_is_cut_off() {
        let d = tempfile::tempdir().unwrap();
        tool(d.path(), "claude", "sleep 30");
        let started = Instant::now();
        let out = check_clis(&BOTH, &finder(d.path()), Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(out[0].found && out[0].version.is_none());
        assert!(out[0].problem.is_some());
    }
}
