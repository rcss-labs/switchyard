//! How far each agent is (docs/api.md, "Progress"): from its own hook events.

mod common;
use common::direct::*;
use common::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

async fn tool(rig: &mut Rig, id: &str, name: &str, input: Value, response: Value) {
    rig.event(
        id,
        "PostToolUse",
        json!({"tool_name": name, "tool_input": input, "tool_response": response}),
    )
    .await;
}

async fn create_step(rig: &mut Rig, id: &str, task: &str, subject: &str) {
    tool(
        rig,
        id,
        "TaskCreate",
        json!({"subject": subject, "description": "d", "activeForm": format!("Doing {subject}")}),
        json!({"task": {"id": task, "subject": subject}}),
    )
    .await;
}

async fn update_step(rig: &mut Rig, id: &str, task: &str, status: &str) {
    tool(
        rig,
        id,
        "TaskUpdate",
        json!({"taskId": task, "status": status}),
        json!({"success": true, "taskId": task}),
    )
    .await;
}

async fn progress(rig: &mut Rig, id: &str) -> Value {
    rig.session(id).await["progress"].clone()
}

async fn steps(rig: &mut Rig, id: &str) -> Vec<(String, String)> {
    let all = rig.ok("sessions.progress", json!({"id": id})).await;
    all["lists"][0]["steps"]
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .map(|s| {
                    (
                        s["text"].as_str().unwrap().to_string(),
                        s["state"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

async fn agent(rig: &mut Rig, extra: Value) -> String {
    id_of(&rig.scratch(extra).await)
}

#[tokio::test]
async fn a_task_list_is_counted_from_hook_events() {
    let mut rig = rig().await;
    let ping = rig.ok("system.ping", Value::Null).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("progress")));
    let id = agent(&mut rig, json!({})).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    create_step(&mut rig, &id, "1", "read").await;
    create_step(&mut rig, &id, "2", "write").await;
    create_step(&mut rig, &id, "3", "test").await;
    update_step(&mut rig, &id, "1", "completed").await;
    update_step(&mut rig, &id, "2", "in_progress").await;

    let p = progress(&mut rig, &id).await;
    assert_eq!(
        (&p["done"], &p["total"], &p["has_list"]),
        (&json!(1), &json!(3), &json!(true)),
        "{p}"
    );
    assert_eq!(p["current"], "Doing write");
    assert!(p["working_since"].is_string(), "{p}");

    // A deleted step is left out.
    update_step(&mut rig, &id, "3", "deleted").await;
    assert_eq!(
        steps(&mut rig, &id).await,
        [
            ("read".to_string(), "done".to_string()),
            ("write".to_string(), "in_progress".to_string())
        ]
    );
    // A subagent's list stands for itself and is not counted.
    rig.event(
        &id,
        "PostToolUse",
        json!({"tool_name": "TodoWrite", "agent_id": "a1", "agent_type": "Explore",
            "tool_input": {"todos": [{"content": "search", "status": "pending",
                "activeForm": "Searching"}]}}),
    )
    .await;
    let all = rig.ok("sessions.progress", json!({"id": id})).await;
    assert_eq!(all["lists"][0]["worker"], "main");
    assert_eq!(all["lists"][1]["worker"], "a1");
    assert_eq!(all["lists"][1]["role"], "Explore");
    assert_eq!(progress(&mut rig, &id).await["total"], 2);

    // The turn is over: the list stays, the clock stops.
    rig.event(&id, "Stop", json!({})).await;
    let p = progress(&mut rig, &id).await;
    assert_eq!(p["total"], 2);
    assert!(p.get("working_since").is_none(), "{p}");
}

#[tokio::test]
async fn a_long_list_is_cut_but_counted_whole() {
    let mut rig = rig().await;
    let id = agent(&mut rig, json!({})).await;
    let todos: Vec<Value> = (0..300)
        .map(|i| {
            json!({"content": format!("{i} {}", "x".repeat(400)),
                "status": if i < 250 { "completed" } else if i == 250 { "in_progress" } else { "pending" },
                "activeForm": "now\nthis <b>one</b>"})
        })
        .collect();
    tool(
        &mut rig,
        &id,
        "TodoWrite",
        json!({"todos": todos}),
        json!({}),
    )
    .await;
    let p = progress(&mut rig, &id).await;
    assert_eq!((&p["done"], &p["total"]), (&json!(250), &json!(300)));
    assert_eq!(p["current"], "now this <b>one</b>", "one line, as typed");
    let sent = steps(&mut rig, &id).await;
    assert_eq!(sent.len(), 100);
    assert_eq!(sent[0].0.chars().count(), 200);
}

#[tokio::test]
async fn an_update_before_its_create_is_not_counted() {
    let mut rig = rig().await;
    let id = agent(&mut rig, json!({})).await;
    update_step(&mut rig, &id, "7", "in_progress").await;
    let p = progress(&mut rig, &id).await;
    assert_eq!(
        (&p["total"], &p["has_list"]),
        (&json!(0), &json!(false)),
        "{p}"
    );
    assert!(steps(&mut rig, &id).await.is_empty());
    // Its text comes later: it keeps the state it was given.
    rig.event(
        &id,
        "TaskCreated",
        json!({"task_id": "7", "task_subject": "late"}),
    )
    .await;
    assert_eq!(
        steps(&mut rig, &id).await,
        [("late".to_string(), "in_progress".to_string())]
    );
    rig.event(
        &id,
        "TaskCompleted",
        json!({"task_id": "7", "task_subject": "late"}),
    )
    .await;
    assert_eq!(progress(&mut rig, &id).await["done"], 1);
}

#[tokio::test]
async fn a_list_that_no_longer_fits_is_dropped_with_the_next_new_step() {
    let mut rig = rig().await;
    let id = agent(&mut rig, json!({})).await;
    create_step(&mut rig, &id, "1", "old").await;
    create_step(&mut rig, &id, "2", "older").await;
    // A compaction and a resume keep the list.
    for source in ["compact", "resume"] {
        rig.event(&id, "SessionStart", json!({"source": source}))
            .await;
        create_step(
            &mut rig,
            &id,
            if source == "compact" { "3" } else { "4" },
            source,
        )
        .await;
    }
    assert_eq!(progress(&mut rig, &id).await["total"], 4);
    // Nothing is dropped before a new step is made.
    rig.event(&id, "SessionStart", json!({"source": "clear"}))
        .await;
    assert_eq!(progress(&mut rig, &id).await["total"], 4);
    create_step(&mut rig, &id, "5", "new").await;
    assert_eq!(
        steps(&mut rig, &id).await,
        [("new".to_string(), "pending".to_string())]
    );
    // A new list counts its ids from 1 again.
    create_step(&mut rig, &id, "5", "again").await;
    assert_eq!(
        steps(&mut rig, &id).await,
        [("again".to_string(), "pending".to_string())]
    );
    // A payload that is not understood changes nothing.
    tool(&mut rig, &id, "TodoWrite", json!({"todos": "?"}), json!({})).await;
    assert_eq!(progress(&mut rig, &id).await["total"], 1);
}

#[tokio::test]
async fn a_list_survives_a_restart_of_core() {
    let mut rig = rig().await;
    let id = agent(&mut rig, json!({})).await;
    create_step(&mut rig, &id, "1", "read").await;
    update_step(&mut rig, &id, "1", "completed").await;
    let file = rig.cfg.data_dir.join("sessions").join(&id);
    until("the list is kept", || file.join("progress.json").is_file()).await;

    rig.stop_core().await;
    rig.start_core().await;
    let p = progress(&mut rig, &id).await;
    assert_eq!((&p["done"], &p["total"]), (&json!(1), &json!(1)), "{p}");

    // The list goes with the session.
    rig.ok("sessions.discard", json!({"id": id})).await;
    rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert!(!file.exists());
}

#[tokio::test]
async fn an_agent_without_a_list_shows_its_last_action() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({})).await;
    let id = id_of(&s);
    let folder = s["path"].as_str().unwrap().to_string();
    let p = progress(&mut rig, &id).await;
    assert!(p.is_null(), "nothing is known yet: {p}");
    for (name, input, shown) in [
        (
            "Bash",
            json!({"command": "cargo test upload\n# second line"}),
            "Runs: cargo test upload",
        ),
        (
            "Edit",
            json!({"file_path": format!("{folder}/src/client.rs")}),
            "Edits src/client.rs",
        ),
        (
            "Read",
            json!({"file_path": "/etc/hosts"}),
            "Reads /etc/hosts",
        ),
        ("Task", json!({"prompt": "look"}), "Waits for a subagent"),
        (
            "apply_patch",
            json!({"command": "*** Begin Patch\n*** Add File: a.txt\n+x\n*** End Patch"}),
            "Edits a.txt",
        ),
        ("mcp__x__y", json!({}), "Uses mcp__x__y"),
    ] {
        tool(&mut rig, &id, name, input, json!({})).await;
        let p = progress(&mut rig, &id).await;
        assert_eq!(p["activity"], shown, "{p}");
        assert_eq!(
            (&p["has_list"], &p["total"]),
            (&json!(false), &json!(0)),
            "{p}"
        );
        assert!(p["activity_at"].is_string(), "{p}");
    }
    let long = "y".repeat(500);
    tool(&mut rig, &id, "Bash", json!({"command": long}), json!({})).await;
    let p = progress(&mut rig, &id).await;
    assert_eq!(p["activity"].as_str().unwrap().chars().count(), 200);
}

#[tokio::test]
async fn codex_reports_its_plan() {
    let mut rig = rig().await;
    let id = agent(&mut rig, json!({"agent": "codex"})).await;
    tool(
        &mut rig,
        &id,
        "update_plan",
        json!({"plan": [{"step": "one", "status": "completed"},
            {"step": "two", "status": "in_progress"}]}),
        json!("Plan updated"),
    )
    .await;
    let p = progress(&mut rig, &id).await;
    assert_eq!(
        (&p["done"], &p["total"], &p["current"]),
        (&json!(1), &json!(2), &json!("two")),
        "{p}"
    );
}

const VARIABLE: &str = "CLAUDE_CODE_ENABLE_TODO_TOOLS";
const PLAN: &str = "tools.update_plan.enabled=true";

async fn launched(rig: &mut Rig, extra: Value) -> switchyard_proto::Launch {
    let id = agent(rig, extra).await;
    let yard = rig.yard(&id).await;
    let launch = yard.launch();
    rig.ok("sessions.discard", json!({"id": id})).await;
    launch
}

async fn set_step_lists(rig: &mut Rig, on: bool) {
    let mut settings = rig.ok("settings.get", Value::Null).await;
    settings["step_lists"] = json!(on);
    rig.ok("settings.save", json!({"settings": settings})).await;
}

/// Every file below `dir`.
fn files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => files(&e.path()),
            _ => vec![e.path()],
        })
        .collect()
}

#[tokio::test]
async fn the_setting_adds_the_option_and_writes_nothing_into_the_tools_homes() {
    let mut rig = rig().await;
    // On at first.
    let claude = launched(&mut rig, json!({})).await;
    assert_eq!(claude.env.get(VARIABLE).map(String::as_str), Some("1"));
    let codex = launched(&mut rig, json!({"agent": "codex"})).await;
    assert!(
        codex.argv.windows(2).any(|w| w == ["-c", PLAN]),
        "{:?}",
        codex.argv
    );
    let written = files(&rig.cfg.home.join(".claude"))
        .into_iter()
        .chain(files(&rig.cfg.home.join(".codex")))
        // The conversations the fake programs leave behind.
        .filter(|p| p.extension().is_none_or(|e| e != "jsonl"))
        .collect::<Vec<_>>();
    assert_eq!(written, Vec::<std::path::PathBuf>::new());

    set_step_lists(&mut rig, false).await;
    let claude = launched(&mut rig, json!({})).await;
    assert!(
        !claude.env.contains_key(VARIABLE),
        "{:?}",
        claude.env.keys()
    );
    let codex = launched(&mut rig, json!({"agent": "codex"})).await;
    assert!(!codex.argv.iter().any(|a| a == PLAN), "{:?}", codex.argv);
}

/// Codex takes `-c` over its `config.toml`, so the option is left out where the owner's own says
/// something about it.
#[tokio::test]
async fn codex_configuration_that_names_the_plan_tool_wins() {
    let mut rig = rig().await;
    let config = rig.cfg.home.join(".codex/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    for (text, added) in [
        ("[tools.update_plan]\nenabled = false\n", false),
        ("tools.update_plan.enabled = true\n", false),
        (
            "profile = \"quiet\"\n[profiles.quiet.tools]\nupdate_plan = { enabled = false }\n",
            false,
        ),
        ("[tools]\nweb_search = true\n", true),
    ] {
        std::fs::write(&config, text).unwrap();
        let codex = launched(&mut rig, json!({"agent": "codex"})).await;
        assert_eq!(codex.argv.iter().any(|a| a == PLAN), added, "{text}");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    }
}

fn running(id: &str) -> switchyard_proto::Session {
    serde_json::from_value(json!({
        "id": id, "name": "n", "agent": "claude", "host": "local", "workspace_kind": "scratch",
        "path": "/tmp/nowhere", "tmux_target": "", "state": "running",
        // Its first event changes nothing but its progress.
        "agent_started": true,
        "created_at": "2026-12-23T00:00:00Z"
    }))
    .unwrap()
}

#[tokio::test]
async fn fifty_agents_send_one_change_in_two_seconds_each() {
    // Longer than the test takes, so that no second change falls due while it runs.
    let mut rig = rig_with(|cfg| cfg.progress_interval = Duration::from_secs(3600)).await;
    let ids: Vec<String> = (0..50).map(|i| format!("s{i}")).collect();
    for id in &ids {
        rig.store().upsert_session(&running(id)).unwrap();
    }
    let mut events = Client::connect(&rig.cfg.socket_path).await;
    events.call(1, "events.subscribe", Value::Null).await;
    for n in 0..4 {
        for id in &ids {
            tool(
                &mut rig,
                id,
                "Bash",
                json!({"command": format!("step {n}")}),
                json!({}),
            )
            .await;
        }
    }
    // What was published before this answer arrives before it.
    events.send(2, "system.ping", Value::Null).await;
    let mut changes: HashMap<String, u32> = HashMap::new();
    loop {
        let line = events.recv().await.expect("the connection stays");
        if line["id"] == 2 {
            break;
        }
        if line["params"]["type"] == "session_changed" {
            let id = line["params"]["data"]["id"].as_str().unwrap().to_string();
            assert_eq!(
                line["params"]["data"]["progress"]["activity"],
                "Runs: step 0"
            );
            *changes.entry(id).or_default() += 1;
        }
    }
    assert_eq!(changes.len(), 50);
    assert!(changes.values().all(|n| *n == 1), "{changes:?}");
    // The newest is what a list shows.
    assert_eq!(progress(&mut rig, "s7").await["activity"], "Runs: step 3");
}

/// Version 0.152 brought the setting; an older Codex would refuse to start with it.
#[tokio::test]
async fn an_older_codex_does_not_get_the_plan_option() {
    let mut rig = rig().await;
    for (version, added) in [("0.151.9", false), ("0.152.0", true), ("unknown", false)] {
        std::fs::write(rig.cfg.home.join(".fake-codex-version"), version).unwrap();
        let codex = launched(&mut rig, json!({"agent": "codex"})).await;
        assert_eq!(codex.argv.iter().any(|a| a == PLAN), added, "{version}");
    }
}

#[tokio::test]
async fn a_tool_call_does_not_rewrite_the_lists_and_finished_subagents_go() {
    let mut rig = rig_with(|c| c.progress_interval = Duration::from_millis(50)).await;
    let id = agent(&mut rig, json!({})).await;
    create_step(&mut rig, &id, "1", "read").await;
    let file = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(&id)
        .join("progress.json");
    until("the list is kept", || file.is_file()).await;
    let lists = std::fs::read(&file).unwrap();
    for n in 0..5 {
        let command = json!({"command": format!("run {n}")});
        tool(&mut rig, &id, "Bash", command, json!({})).await;
    }
    let activity = file.with_file_name("activity.json");
    until("the last action is kept", || {
        std::fs::read_to_string(&activity).is_ok_and(|t| t.contains("run 4"))
    })
    .await;
    assert_eq!(
        std::fs::read(&file).unwrap(),
        lists,
        "the lists did not change"
    );

    // Sixty subagents that finish their step, and one that does not.
    for n in 0..61 {
        let agent_id = format!("sub-{n:02}");
        for (tool_name, input, response) in [
            (
                "TaskCreate",
                json!({"subject": "s"}),
                json!({"task": {"id": format!("t{n}")}}),
            ),
            (
                "TaskUpdate",
                json!({"taskId": format!("t{n}"), "status": if n == 0 { "in_progress" } else { "completed" }}),
                json!({}),
            ),
        ] {
            let payload = json!({"tool_name": tool_name, "tool_input": input,
                "tool_response": response, "agent_id": agent_id, "agent_type": "explore"});
            rig.event(&id, "PostToolUse", payload).await;
        }
    }
    let all = rig.ok("sessions.progress", json!({"id": id})).await;
    let workers: Vec<&str> = all["lists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["worker"].as_str().unwrap())
        .collect();
    assert_eq!(workers.len(), 21, "main and twenty: {workers:?}");
    for kept in ["main", "sub-00", "sub-60"] {
        assert!(workers.contains(&kept), "{kept}: {workers:?}");
    }
    assert!(!workers.contains(&"sub-01"), "{workers:?}");
}

/// Reads the pipe until a writer has come and gone. Waits for one at most ten seconds: opening it
/// the usual way would wait for ever.
fn drain(pipe: &std::path::Path) -> Result<(), String> {
    use std::io::{ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    let mut open = std::fs::OpenOptions::new();
    let opened = open.read(true).custom_flags(libc::O_NONBLOCK).open(pipe);
    let mut file = opened.map_err(|e| format!("opening the pipe: {e}"))?;
    let until = std::time::Instant::now() + Duration::from_secs(10);
    let mut written = false;
    let mut part = [0; 4096];
    while std::time::Instant::now() < until {
        match file.read(&mut part) {
            Ok(0) if written => return Ok(()),
            Ok(0) => {}
            Ok(_) => written = true,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(e) => return Err(format!("reading the pipe: {e}")),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    // A writer that comes now finds no pipe to wait at.
    let _ = std::fs::remove_file(pipe);
    Err(if written {
        "the progress was begun but not finished within 10 seconds".into()
    } else {
        "nobody wrote the progress of the slow agent within 10 seconds".into()
    })
}

/// A disk that does not answer for one agent holds up no hook of another.
#[tokio::test]
async fn a_slow_disk_of_one_agent_stops_no_other() {
    let mut rig = rig().await;
    let slow = agent(&mut rig, json!({})).await;
    let other = agent(&mut rig, json!({})).await;
    let dir = rig.cfg.data_dir.join("sessions").join(&slow);
    std::fs::create_dir_all(&dir).unwrap();
    // Opening a pipe for writing waits for a reader.
    let pipe = dir.join("progress.new");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let (done, told) = std::sync::mpsc::channel::<()>();
    let release = {
        let pipe = pipe.clone();
        // Also when the test fails: a writer that waits would hang it.
        std::thread::spawn(move || {
            let _ = told.recv_timeout(Duration::from_secs(3));
            drain(&pipe)
        })
    };
    let started = std::time::Instant::now();
    create_step(&mut rig, &slow, "1", "read").await;
    create_step(&mut rig, &other, "1", "read").await;
    assert_eq!(progress(&mut rig, &other).await["total"], 1);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    done.send(()).unwrap();
    release.join().unwrap().unwrap();
}
