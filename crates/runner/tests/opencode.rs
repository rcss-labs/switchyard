//! OpenCode on a host: the check, and what Core asks of a host's Runner.

use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::{AgentKind, CliCheck};
use switchyard_runner::check::check_clis;
use switchyard_runner::ops::{LocalBackend, OpExecutor};
use switchyard_runner::programs::ProgramFinder;
use switchyard_runner::server::Executor;

const ANSWER: &str = r#"[{"id":"anthropic","name":"Anthropic","connections":[{"type":"credential","id":"cred_x","label":"trial","method":"key","key":"sk-SECRET-VALUE"}]}]"#;

/// A stand-in `opencode`: its version, and the list of logins when asked with `--standalone`.
fn opencode(dir: &Path, version_line: &str, login_list: &str) {
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in --version) echo \"{version_line}\";; auth) case \"$*\" in *--standalone*) echo '{login_list}';; *) echo '[]';; esac;; esac\n"
    );
    let path = dir.join("opencode");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn finder(dir: &Path) -> ProgramFinder {
    ProgramFinder::new(dir, None, format!("{}:/usr/bin:/bin", dir.display()).into())
}

fn check_opencode(dir: &Path) -> CliCheck {
    check_clis(
        &[(AgentKind::Opencode, None)],
        &finder(dir),
        Duration::from_secs(5),
    )
    .remove(0)
}

#[test]
fn version_two_is_fine_and_one_is_too_old() {
    let two = tempfile::tempdir().unwrap();
    opencode(two.path(), "opencode v2.6.7", "[]");
    let out = check_opencode(two.path());
    assert!(out.found);
    assert_eq!(out.version.as_deref(), Some("2.6.7"));
    assert_eq!(out.too_old, None);
    assert_eq!(out.problem, None);

    let one = tempfile::tempdir().unwrap();
    opencode(one.path(), "opencode v1.4.0", "[]");
    let out = check_opencode(one.path());
    assert_eq!(out.too_old, Some(true));
    assert_eq!(
        out.problem.as_deref(),
        Some("This is OpenCode 1. Switchyard needs OpenCode 2.")
    );
}

#[test]
fn a_newer_major_is_said() {
    let d = tempfile::tempdir().unwrap();
    opencode(d.path(), "opencode v3.0.1", "[]");
    let out = check_opencode(d.path());
    assert!(out.found);
    assert_ne!(out.too_old, Some(true));
    assert_eq!(
        out.problem.as_deref(),
        Some("Tried with OpenCode 2. This is 3; some of its state may be missing.")
    );
}

#[test]
fn providers_are_names_only() {
    let d = tempfile::tempdir().unwrap();
    opencode(d.path(), "opencode v2.6.7", ANSWER);
    let out = check_opencode(d.path());
    assert_eq!(out.providers, Some(vec!["anthropic".to_string()]));
    assert_eq!(out.problem, None);
    let shown = serde_json::to_string(&out).unwrap();
    assert!(!shown.contains("sk-SECRET-VALUE"), "{shown}");
    assert!(!shown.contains("cred_x"), "{shown}");
    assert!(!shown.contains("trial"), "{shown}");
}

#[test]
fn no_provider_is_not_a_failure() {
    let d = tempfile::tempdir().unwrap();
    opencode(d.path(), "opencode v2.6.7", "[]");
    let out = check_opencode(d.path());
    assert_eq!(out.providers, Some(vec![]));
    assert_eq!(out.problem, None);
    assert!(out.found);
}

#[test]
fn a_missing_program_says_install_it() {
    let d = tempfile::tempdir().unwrap();
    let only_here = ProgramFinder::new(d.path(), None, d.path().into());
    let out = check_clis(
        &[(AgentKind::Opencode, None)],
        &only_here,
        Duration::from_secs(5),
    )
    .remove(0);
    assert!(!out.found);
    assert_eq!(
        out.problem.as_deref(),
        Some("opencode was not found on this host. Install it, then retry.")
    );
}

fn fixture() -> (tempfile::TempDir, OpExecutor) {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(LocalBackend::new(dir.path().join("home")));
    (dir, OpExecutor(backend))
}

async fn answer(executor: &OpExecutor, args: Value) -> Vec<CliCheck> {
    let value = executor.execute("check_clis", args).await.unwrap();
    serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn a_check_from_an_older_core_answers_two() {
    let (_dir, executor) = fixture();
    let clis = answer(&executor, json!({})).await;
    let agents: Vec<AgentKind> = clis.iter().map(|c| c.agent).collect();
    assert_eq!(agents, [AgentKind::Claude, AgentKind::Codex]);
}

#[tokio::test]
async fn opencode_is_answered_when_core_asks_for_it() {
    let (dir, executor) = fixture();
    let program = dir.path().join("opencode");
    opencode(dir.path(), "opencode v2.6.7", ANSWER);
    let clis = answer(&executor, json!({"opencode": program.to_string_lossy()})).await;
    let last = clis.last().expect("three answers");
    assert_eq!(last.agent, AgentKind::Opencode);
    assert_eq!(last.version.as_deref(), Some("2.6.7"));
    assert_eq!(last.providers, Some(vec!["anthropic".to_string()]));
}
