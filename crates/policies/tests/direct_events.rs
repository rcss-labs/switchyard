//! Which hook events the generated settings of a directly run agent register
//! (docs/direct-terminal.md, section 3). A session that is not run directly keeps today's set.

use serde_json::Value;
use std::path::{Path, PathBuf};
use switchyard_policies::*;
use switchyard_proto::model::PolicyProfile;

fn profile() -> PolicyProfile {
    balanced_profile()
}

fn paths(direct: bool) -> SandboxPaths {
    SandboxPaths::new(
        PathBuf::from("/d"),
        PathBuf::from("/d/core.sock"),
        PathBuf::from("/a/agent.sock"),
    )
    .with_platform(SandboxPlatform::Linux)
    .with_direct_state(direct)
}

fn claude(direct: bool) -> Value {
    claude_settings(
        "/usr/local/bin/yard",
        "s1",
        Path::new("/w/ws"),
        &profile(),
        &paths(direct),
        true,
    )["hooks"]
        .clone()
}

fn codex(direct: bool) -> String {
    codex_config(
        "/usr/local/bin/yard",
        "s1",
        Path::new("/w/ws"),
        &profile(),
        Path::new("/home/u"),
        &paths(direct),
    )
    .config_toml
}

#[test]
fn a_direct_claude_registers_every_event_of_the_state_table() {
    let hooks = claude(true);
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse",
        "PermissionRequest",
        "PostToolUse",
        "Stop",
        "Interrupt",
        "SessionEnd",
        "Notification",
        "StopFailure",
        "PostToolUseFailure",
    ] {
        assert!(hooks.get(event).is_some(), "{event} missing: {hooks}");
    }
}

#[test]
fn the_claude_permission_hook_waits_and_the_policy_check_still_fails_closed() {
    let hooks = claude(true);
    let permission = &hooks["PermissionRequest"][0]["hooks"][0];
    assert_eq!(permission["args"][1], "permission");
    assert_eq!(permission["timeout"], 3600);
    // yard gives up 60 s before Claude would, and leaves the dialog to the terminal
    assert!(
        permission["args"].to_string().contains("3540"),
        "{permission}"
    );
    let check = &hooks["PreToolUse"][0]["hooks"][0];
    assert_eq!(check["onFailure"], "block");
    assert_eq!(check["timeout"], 30);
}

#[test]
fn a_claude_that_is_not_run_directly_keeps_today_s_events() {
    let hooks = claude(false);
    let mut names: Vec<_> = hooks.as_object().unwrap().keys().cloned().collect();
    names.sort();
    assert_eq!(
        names,
        [
            "Notification",
            "PostToolUse",
            "PreToolUse",
            "Stop",
            "UserPromptSubmit"
        ]
    );
}

#[test]
fn a_direct_codex_registers_the_state_events_and_its_policy_check_waits() {
    let toml = codex(true);
    for event in [
        "SessionStart",
        "SessionEnd",
        "Interrupt",
        "PermissionRequest",
        "Stop",
        "UserPromptSubmit",
        "PreToolUse",
        "PostToolUse",
    ] {
        assert!(
            toml.contains(&format!("[[hooks.{event}]]")),
            "{event}: {toml}"
        );
    }
    assert!(
        !toml.contains("hooks.Notification"),
        "Codex has no Notification"
    );
    let check = toml
        .lines()
        .find(|l| l.starts_with("command = ") && l.contains("hook check"))
        .unwrap();
    assert!(check.contains("--wait-seconds 3540"), "{check}");
    assert!(toml.contains("timeout = 3600"), "{toml}");
}

/// Codex allows these two no more than 3 s, and shows a warning when a profile asks for more.
#[test]
fn the_hooks_of_an_ending_codex_ask_for_no_more_time_than_codex_allows() {
    let toml = codex(true);
    for (event, limit) in [("SessionEnd", 3), ("Interrupt", 3), ("Stop", 30)] {
        let hook = toml.split(&format!("[[hooks.{event}.hooks]]")).nth(1);
        let timeout = hook.unwrap().lines().find(|l| l.starts_with("timeout"));
        assert_eq!(timeout, Some(&*format!("timeout = {limit}")), "{event}");
    }
}

#[test]
fn a_codex_that_is_not_run_directly_neither_waits_nor_registers_more() {
    let toml = codex(false);
    assert!(!toml.contains("PermissionRequest") && !toml.contains("SessionStart"));
    assert!(!toml.contains("--wait-seconds") && !toml.contains("timeout = 3600"));
}

/// Whoever reaches a Runner's sockets can take an agent's launch, or speak as Core. This computer
/// may be a host of another one, so this holds for local agents too.
#[test]
fn the_runners_sockets_are_hidden_from_both_agents() {
    let paths = paths(true).with_runner_dirs(vec![PathBuf::from("/run/user/1/switchyard-runner")]);
    let settings = claude_settings(
        "/usr/local/bin/yard",
        "s1",
        Path::new("/w/ws"),
        &profile(),
        &paths,
        true,
    );
    let hidden = settings["sandbox"]["filesystem"]["denyRead"].to_string();
    let config = codex_config(
        "/usr/local/bin/yard",
        "s1",
        Path::new("/w/ws"),
        &profile(),
        Path::new("/home/u"),
        &paths,
    )
    .config_toml;
    for socket in ["run.sock", "control.sock"] {
        let socket = format!("/run/user/1/switchyard-runner/{socket}");
        assert!(hidden.contains(&format!("\"{socket}\"")), "{hidden}");
        assert!(
            config.contains(&format!("\"{socket}\" = \"deny\"")),
            "{config}"
        );
    }
}
