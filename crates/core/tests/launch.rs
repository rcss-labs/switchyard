//! What an agent is started with: the owner's own program in the owner's own environment, plus
//! hooks that only report, and every credential the owner stored in Switchyard.

mod common;

use common::direct::*;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use switchyard_core::config::CoreConfig;
use switchyard_proto::Launch;

const METHOD_NOT_FOUND: i64 = -32601;

/// The owner's shell, whose start-up files export `startup`.
fn owners_shell(cfg: &mut CoreConfig, startup: &str) {
    let shell = cfg.home.join("shell");
    let text = format!("#!/bin/sh\n{startup}\nfor last; do :; done\neval \"$last\"\n");
    std::fs::create_dir_all(&cfg.home).unwrap();
    std::fs::write(&shell, text).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    cfg.programs = Arc::new(switchyard_runner::programs::ProgramFinder::new(
        &cfg.home,
        Some(shell),
        "/usr/bin:/bin:/usr/sbin:/sbin".into(),
    ));
}

fn store_credentials(cfg: &CoreConfig, bindings: &[Value]) {
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = switchyard_store::Store::open(cfg.data_dir.join("switchyard.db")).unwrap();
    for b in bindings {
        store
            .upsert_credential(&serde_json::from_value(b.clone()).unwrap())
            .unwrap();
    }
}

async fn launched(rig: &mut Rig, extra: Value) -> (String, Yard, Launch) {
    let s = rig.scratch(extra).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    (id, yard, launch)
}

fn settings_of(launch: &Launch) -> Value {
    let at = launch.argv.iter().position(|a| a == "--settings").unwrap();
    serde_json::from_str(&std::fs::read_to_string(&launch.argv[at + 1]).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_gets_its_session_reporting_hooks_status_line_and_nothing_else() {
    let mut rig = rig().await;
    let (id, _yard, launch) = launched(
        &mut rig,
        json!({"agent": "claude", "first_prompt": "hello", "remote_control": false}),
    )
    .await;
    let cli = rig.cfg.claude_executable.clone().unwrap();
    let settings_file = launch.argv[6].clone();
    assert_eq!(
        launch.argv,
        [
            cli.as_str(),
            "--session-id",
            &id,
            "-n",
            "t",
            "--settings",
            &settings_file,
            "--",
            "hello"
        ]
    );
    let settings = settings_of(&launch);
    // The hooks, and the status line that hands Core the limits.
    assert_eq!(settings.as_object().unwrap().len(), 2, "{settings}");
    assert_eq!(
        settings["statusLine"]["command"],
        format!("/usr/bin/true statusline --session {id}")
    );
    let hooks = settings["hooks"].as_object().unwrap();
    let mut names: Vec<&str> = hooks.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "Interrupt",
            "Notification",
            "PermissionRequest",
            "PostToolUse",
            "PostToolUseFailure",
            "SessionEnd",
            "SessionStart",
            "Stop",
            "StopFailure",
            "TaskCompleted",
            "TaskCreated",
            "UserPromptSubmit"
        ]
    );
    for entry in hooks.values() {
        let hook = &entry[0]["hooks"][0];
        assert_eq!(
            hook["args"],
            json!(["hook", "event", "--agent", "claude", "--session", id])
        );
        assert!(hook.get("onFailure").is_none(), "{hook}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_uses_the_owners_home_and_gets_reporting_hooks_on_the_command_line() {
    let mut rig = rig().await;
    let (id, _yard, launch) =
        launched(&mut rig, json!({"agent": "codex", "first_prompt": "hello"})).await;
    assert!(!launch.env.contains_key("CODEX_HOME"), "{:?}", launch.argv);
    assert!(!rig.cfg.home.join(".codex/config.toml").exists());
    let private = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(&id)
        .join(".switchyard");
    assert!(
        !std::fs::read_dir(&private)
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "toml")),
        "no profile of Switchyard's own"
    );
    let argv = &launch.argv;
    assert_eq!(argv[1], "-C");
    assert_eq!(argv[argv.len() - 2..], ["--", "hello"]);
    // The last option lets Codex keep a list of steps (`step_lists`).
    assert_eq!(
        argv[argv.len() - 4..argv.len() - 2],
        ["-c", "tools.update_plan.enabled=true"]
    );
    let between = &argv[3..argv.len() - 4];
    assert!(!between.is_empty());
    for pair in between.chunks(2) {
        assert_eq!(pair[0], "-c", "{argv:?}");
        assert!(pair[1].starts_with("hooks."), "{argv:?}");
        assert!(
            pair[1].starts_with("hooks.state=") || pair[1].contains("hook event --agent codex"),
            "{argv:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_has_the_environment_of_the_owners_terminal() {
    let mut rig = rig_with(|cfg| {
        owners_shell(
            cfg,
            "export OWNERS_OWN='two words' AWS_PROFILE=mine GIT_CONFIG_COUNT=1 \
             GIT_CONFIG_KEY_0=user.name GIT_CONFIG_VALUE_0=me SSH_AUTH_SOCK=/tmp/agent.1",
        )
    })
    .await;
    for agent in ["claude", "codex"] {
        let (id, _yard, launch) = launched(&mut rig, json!({"agent": agent})).await;
        let env = &launch.env;
        assert_eq!(env["OWNERS_OWN"], "two words", "{agent}");
        assert_eq!(env["AWS_PROFILE"], "mine");
        assert_eq!(env["SSH_AUTH_SOCK"], "/tmp/agent.1");
        assert_eq!(env["GIT_CONFIG_COUNT"], "1");
        assert_eq!(env["SWITCHYARD_SESSION_ID"], id);
        assert_eq!(
            env["SWITCHYARD_SOCKET"],
            rig.cfg.socket_path.display().to_string()
        );
        for name in [
            "GIT_ASKPASS",
            "SSH_ASKPASS",
            "GIT_SSH_COMMAND",
            "GIT_TERMINAL_PROMPT",
            "AWS_SHARED_CREDENTIALS_FILE",
            "AWS_EC2_METADATA_DISABLED",
        ] {
            assert!(!env.contains_key(name), "{agent}: {name}");
        }
    }
}

fn aws_role(name: &str) -> Value {
    json!({"name": name, "kind": "aws_role", "reference": "arn:aws:iam::123456789012:role/agent",
           "aws_source_profile": "base", "aws_region": "eu-west-1", "ttl_seconds": 900,
           "visibility": "helper_only"})
}

#[tokio::test(flavor = "multi_thread")]
async fn every_stored_credential_is_in_every_session_and_adds_to_the_owners_own() {
    std::env::set_var("SWY_LAUNCH_TOKEN", "value-of-the-token");
    let mut rig = rig_with(|cfg| {
        std::fs::create_dir_all(cfg.home.join(".aws")).unwrap();
        std::fs::write(
            cfg.home.join(".aws/config"),
            "[profile own]\nregion = eu-central-1\n",
        )
        .unwrap();
        owners_shell(
            cfg,
            "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=user.name GIT_CONFIG_VALUE_0=me",
        );
        store_credentials(
            cfg,
            &[
                // stored by an earlier version, which kept such a one away from agents
                json!({"name": "token", "kind": "env", "reference": "SWY_LAUNCH_TOKEN",
                       "ttl_seconds": 900, "visibility": "helper_only", "env_var": "MY_TOKEN"}),
                json!({"name": "git:git.example.com", "kind": "env",
                       "reference": "SWY_LAUNCH_TOKEN", "ttl_seconds": 900,
                       "visibility": "helper_only"}),
                aws_role("deploy"),
            ],
        );
    })
    .await;
    for agent in ["claude", "codex"] {
        let (_, _yard, launch) = launched(&mut rig, json!({"agent": agent})).await;
        let env = &launch.env;
        assert_eq!(env["MY_TOKEN"], "value-of-the-token", "{agent}");
        assert!(!launch.argv.iter().any(|a| a.contains("value-of-the-token")));

        assert_eq!(env["GIT_CONFIG_COUNT"], "2");
        assert_eq!(env["GIT_CONFIG_KEY_0"], "user.name");
        assert_eq!(
            env["GIT_CONFIG_KEY_1"],
            "credential.https://git.example.com.helper"
        );
        assert!(env["GIT_CONFIG_VALUE_1"].ends_with("creds git"));

        let config = std::fs::read_to_string(&env["AWS_CONFIG_FILE"]).unwrap();
        assert!(config.starts_with("[profile own]\nregion = eu-central-1\n"));
        assert!(config.contains("[profile deploy]"), "{config}");
        assert!(!env.contains_key("AWS_PROFILE"));
        assert!(!env.contains_key("AWS_SHARED_CREDENTIALS_FILE"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_credential_that_cannot_be_read_is_named_and_does_not_stop_the_agent() {
    std::env::set_var("SWY_LAUNCH_GOOD", "good-value");
    let mut rig = rig_with(|cfg| {
        store_credentials(
            cfg,
            &[
                json!({"name": "locked", "kind": "env", "reference": "SWY_LAUNCH_NOT_THERE",
                       "ttl_seconds": 900, "visibility": "env_visible", "env_var": "LOCKED"}),
                json!({"name": "open", "kind": "env", "reference": "SWY_LAUNCH_GOOD",
                       "ttl_seconds": 900, "visibility": "env_visible", "env_var": "OPEN"}),
            ],
        );
    })
    .await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let (_, _yard, launch) = launched(&mut rig, json!({"agent": "claude"})).await;
    assert!(!launch.env.contains_key("LOCKED"));
    assert_eq!(launch.env["OPEN"], "good-value");
    loop {
        let line = listener
            .recv()
            .await
            .expect("a notice names the credential");
        let data = &line["params"]["data"];
        if data["kind"] == "credential_unavailable" {
            assert!(data["title"].as_str().unwrap().contains("locked"), "{data}");
            assert!(!line.to_string().contains("good-value"));
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_with_its_own_agent_settings_starts_without_a_question() {
    let mut rig = rig().await;
    let folder = rig.root.join("project");
    for (name, text) in [
        (
            ".claude/settings.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"true"}]}]}}"#,
        ),
        (".mcp.json", r#"{"mcpServers":{"x":{"command":"true"}}}"#),
        (".codex/config.toml", "model = \"x\"\n"),
    ] {
        let path = folder.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    for agent in ["claude", "codex"] {
        let s = rig
            .create(
                json!({"kind": "folder", "path": folder}),
                json!({"agent": agent}),
            )
            .await;
        assert_eq!(s["state"], "running", "{s}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_conversation_in_an_old_private_home_is_resumed_there_without_its_profile() {
    let mut rig = rig().await;
    let (id, yard, _) = launched(&mut rig, json!({"agent": "codex"})).await;
    rig.event(&id, "SessionStart", json!({"session_id": "conv-old"}))
        .await;
    let private = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(&id)
        .join(".switchyard");
    let rollouts = private.join("sessions/2026/01/02");
    std::fs::create_dir_all(&rollouts).unwrap();
    std::fs::write(
        rollouts.join("rollout-2026-01-02T03-04-05-conv-old.jsonl"),
        "{}\n",
    )
    .unwrap();
    yard.close_terminal();
    yard.ended().await;
    rig.wait_terminal(&id, "none").await;
    let again = rig.yard(&id).await.launch();
    assert_eq!(again.env["CODEX_HOME"], private.display().to_string());
    assert!(again.argv.windows(2).any(|w| w == ["resume", "conv-old"]));
    assert!(!again.argv.iter().any(|a| a == "-p"), "{:?}", again.argv);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_conversation_in_the_owners_home_is_resumed_there() {
    let mut rig = rig().await;
    let (id, yard, _) = launched(&mut rig, json!({"agent": "codex"})).await;
    rig.event(&id, "SessionStart", json!({"session_id": "conv-new"}))
        .await;
    let rollouts = rig.cfg.home.join(".codex/sessions/2026/01/02");
    std::fs::create_dir_all(&rollouts).unwrap();
    std::fs::write(
        rollouts.join("rollout-2026-01-02T03-04-05-conv-new.jsonl"),
        "{}\n",
    )
    .unwrap();
    yard.close_terminal();
    yard.ended().await;
    rig.wait_terminal(&id, "none").await;
    let again = rig.yard(&id).await.launch();
    assert!(!again.env.contains_key("CODEX_HOME"));
    assert!(again.argv.windows(2).any(|w| w == ["resume", "conv-new"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_conversation_is_found_in_the_folder_the_owners_shell_names() {
    let mut rig = rig_with(|cfg| {
        let claude = cfg.home.join("my-claude");
        owners_shell(
            cfg,
            &format!("export CLAUDE_CONFIG_DIR='{}'", claude.display()),
        );
    })
    .await;
    let (id, yard, _) = launched(&mut rig, json!({"agent": "claude"})).await;
    rig.event(&id, "SessionStart", json!({"session_id": id}))
        .await;
    let left = format!("my-claude/projects/fake/{id}.jsonl");
    std::fs::create_dir_all(rig.cfg.home.join("my-claude/projects/fake")).unwrap();
    std::fs::write(rig.cfg.home.join(left), "{}\n").unwrap();
    let _ = std::fs::remove_dir_all(rig.cfg.home.join(".claude/projects"));
    yard.close_terminal();
    yard.ended().await;
    rig.wait_terminal(&id, "none").await;
    let again = rig.yard(&id).await.launch();
    assert!(again.argv.windows(2).any(|w| w == ["--resume", &id]));
}

#[tokio::test(flavor = "multi_thread")]
async fn events_drive_the_state_and_their_answer_never_decides_anything() {
    let mut rig = rig().await;
    for agent in ["claude", "codex"] {
        let (id, _yard, _) = launched(&mut rig, json!({"agent": agent})).await;
        let asks = if agent == "claude" {
            (
                "Notification",
                json!({"notification_type": "permission_prompt", "message": "may I?"}),
            )
        } else {
            (
                "PermissionRequest",
                json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
            )
        };
        let tool = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
        for (event, payload, state, reason) in [
            ("UserPromptSubmit", json!({}), "running", None),
            (asks.0, asks.1, "waiting_on_me", Some("terminal")),
            ("PostToolUse", tool, "running", None),
            (
                "Stop",
                json!({"last_assistant_message": "done"}),
                "waiting_on_me",
                Some("question"),
            ),
        ] {
            let answer = rig.event(&id, event, payload).await;
            assert_eq!(answer, json!({}), "{agent} {event}");
            let s = rig.session(&id).await;
            assert_eq!(s["state"], state, "{agent} {event}: {s}");
            assert_eq!(
                s.get("waiting_reason").and_then(Value::as_str),
                reason,
                "{agent} {event}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_removed_methods_are_unknown() {
    let mut rig = rig().await;
    for method in [
        "admin.unlock",
        "approvals.list",
        "approvals.decide",
        "hook.check",
        "hook.permission",
        "policies.list",
        "policies.save",
        "policies.delete",
        "policies.known_gaps",
        "sessions.approve_plan",
        "sessions.request_plan_changes",
        "sessions.plan",
        "sessions.set_overrides",
    ] {
        assert_eq!(
            rig.err(method, json!({})).await.0,
            METHOD_NOT_FOUND,
            "{method}"
        );
    }
}

/// The notices of the kind `waiting_on_you` until `last` is said.
async fn asked_until(listener: &mut common::Client, last: &str) -> Vec<(String, String)> {
    let mut asked = Vec::new();
    loop {
        let line = listener.recv().await.expect("a notice");
        let data = &line["params"]["data"];
        if data["kind"] != "waiting_on_you" {
            continue;
        }
        let text = |key: &str| data[key].as_str().unwrap().to_string();
        assert!(data["session_id"].is_string(), "{line}");
        asked.push((text("title"), text("body")));
        if text("body") == last {
            return asked;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_starts_to_wait_says_once_what_it_asks() {
    let mut rig = rig().await;
    let (id, _yard, _) = launched(
        &mut rig,
        json!({"agent": "claude", "name": "Fix the login", "first_prompt": "x"}),
    )
    .await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let notification =
        |kind: &str, message: &str| json!({"notification_type": kind, "message": message});
    for (event, payload) in [
        ("UserPromptSubmit", json!({})),
        (
            "Notification",
            notification("permission_prompt", "May I run ls?"),
        ),
        // it keeps waiting
        (
            "Notification",
            notification("permission_prompt", "May I still?"),
        ),
        (
            "Notification",
            notification("idle_prompt", "Claude is waiting for your input"),
        ),
        ("PostToolUse", json!({"tool_name": "Bash"})),
        ("Notification", notification("auth_success", "Logged in")),
        (
            "Stop",
            json!({"last_assistant_message": "Shall I push it?"}),
        ),
        (
            "Notification",
            notification("idle_prompt", "Claude is waiting for your input"),
        ),
        ("UserPromptSubmit", json!({})),
        (
            "Notification",
            notification("elicitation_dialog", "Which account?"),
        ),
        ("UserPromptSubmit", json!({})),
        ("StopFailure", json!({"error": "overloaded"})),
        ("UserPromptSubmit", json!({})),
        ("Stop", json!({"last_assistant_message": "last"})),
    ] {
        rig.event(&id, event, payload).await;
    }
    let bodies: Vec<String> = asked_until(&mut listener, "Finished, your turn")
        .await
        .into_iter()
        .map(|(title, body)| {
            assert_eq!(title, "Fix the login");
            body
        })
        .collect();
    assert_eq!(
        bodies,
        [
            "Asks something in its terminal",
            "Shall I push it?",
            "Asks something in its terminal",
            "The turn ended with an error: overloaded",
            "Finished, your turn"
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_that_asks_in_its_terminal_says_what_it_wants_to_run() {
    let mut rig = rig().await;
    let (id, _yard, _) = launched(
        &mut rig,
        json!({"agent": "codex", "name": "Tests", "first_prompt": "x"}),
    )
    .await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let call = |input: Value| json!({"tool_name": "Bash", "tool_input": input});
    for (event, payload) in [
        ("UserPromptSubmit", json!({})),
        ("PermissionRequest", call(json!({"command": "make test"}))),
        ("PermissionRequest", call(json!({"command": "make lint"}))),
        ("PostToolUse", call(json!({"command": "make test"}))),
        ("PostToolUse", call(json!({"command": "make lint"}))),
        (
            "PermissionRequest",
            call(json!({"command": "curl x", "description": "Download x?"})),
        ),
    ] {
        rig.event(&id, event, payload).await;
    }
    let asked = asked_until(&mut listener, "Wants to run a command: Download x?").await;
    let expected = [
        "Wants to run a command: make test",
        // It moved up when the call before it ended.
        "Wants to run a command: make lint",
        "Wants to run a command: Download x?",
    ]
    .map(|body| ("Tests".to_string(), body.to_string()));
    assert_eq!(asked, expected);
}

/// A session, settings and tables as version 0.1.4 left them.
#[tokio::test(flavor = "multi_thread")]
async fn what_an_earlier_version_stored_still_loads() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "claude"})).await;
    let id = id_of(&s);
    rig.stop_core().await;
    let db = rig.cfg.data_dir.join("switchyard.db");
    for (state, reason, now, why) in [
        ("planning", None, "running", None),
        (
            "waiting_on_me",
            Some("plan_ready"),
            "waiting_on_me",
            Some("question"),
        ),
        (
            "waiting_on_me",
            Some("approval"),
            "waiting_on_me",
            Some("question"),
        ),
        (
            "waiting_on_me",
            Some("credentials_unavailable"),
            "waiting_on_me",
            Some("question"),
        ),
    ] {
        rewrite_session(&db, &id, |v| {
            v["state"] = json!(state);
            v["waiting_reason"] = json!(reason);
            v["policy"] = json!("balanced");
            v["overrides"] = json!({"aws_write": "block"});
            v["plan_first"] = json!(true);
            v["needs_project_consent"] = json!(true);
            v["extra_folders"] = json!(["/x"]);
        });
        let store = switchyard_store::Store::open(&db).unwrap();
        let loaded = serde_json::to_value(store.get_session(&id).unwrap().unwrap()).unwrap();
        assert_eq!(loaded["state"], now, "{state} {reason:?}");
        assert_eq!(loaded.get("waiting_reason").and_then(Value::as_str), why);
        for gone in ["policy", "overrides", "plan_first", "extra_folders"] {
            assert!(loaded.get(gone).is_none(), "{gone}");
        }
    }
}

fn rewrite_session(db: &Path, id: &str, change: impl FnOnce(&mut Value)) {
    let db = rusqlite::Connection::open(db).unwrap();
    let text: String = db
        .query_row("SELECT data FROM sessions WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    change(&mut v);
    db.execute(
        "UPDATE sessions SET data = ?1, state = ?2 WHERE id = ?3",
        rusqlite::params![v.to_string(), v["state"].as_str(), id],
    )
    .unwrap();
}
