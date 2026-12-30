//! Routines: an agent starts by itself at its times. The clock is moved by the test, the app and
//! `yard run` are stand-ins.

mod common;

use chrono::{Local, TimeDelta, Utc};
use common::direct::{id_of, rig, App, Rig};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;

const PROMPT: &str = "Look at the disks.";

/// Core's clock as a wall clock shows it, `minutes` from now.
fn wall(rig: &Rig, minutes: i64) -> chrono::DateTime<Local> {
    let ahead = rig.cfg.clock_ahead.load(Ordering::SeqCst);
    (Utc::now() + TimeDelta::seconds(ahead) + TimeDelta::minutes(minutes)).with_timezone(&Local)
}

fn move_clock(rig: &Rig, minutes: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(minutes * 60, Ordering::SeqCst);
}

fn once(rig: &Rig, minutes: i64) -> Value {
    json!({"kind": "once", "at": wall(rig, minutes).format("%Y-%m-%dT%H:%M").to_string()})
}

/// Every day, an hour from now.
fn daily(rig: &Rig) -> Value {
    json!({"kind": "weekly", "days": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"],
           "times": [wall(rig, 60).format("%H:%M").to_string()]})
}

async fn routine(rig: &mut Rig, schedule: Value, more: Value) -> String {
    let mut routine = json!({"name": "Disk watch", "prompt": PROMPT, "schedule": schedule,
                             "workspace": {"kind": "own"}, "connections": []});
    for (field, value) in more.as_object().unwrap() {
        routine[field.as_str()] = value.clone();
    }
    id_of(&rig.ok("routines.save", json!({"routine": routine})).await)
}

async fn shown(rig: &mut Rig, id: &str) -> Value {
    let list = rig.ok("routines.list", json!({})).await;
    let found = list.as_array().unwrap().iter().find(|r| r["id"] == id);
    found
        .cloned()
        .unwrap_or_else(|| panic!("no routine {id}: {list}"))
}

/// The newest first.
async fn runs(rig: &mut Rig, id: &str) -> Vec<Value> {
    let runs = rig.ok("routines.runs", json!({"id": id})).await;
    runs.as_array().unwrap().clone()
}

/// Waits for the routine to have `count` runs of which the newest is in `state`.
async fn run_is(rig: &mut Rig, id: &str, count: usize, state: &str) -> Value {
    let mut seen = Vec::new();
    for _ in 0..400 {
        seen = runs(rig, id).await;
        if seen.len() == count && seen[0]["state"] == state {
            return seen[0].clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never {count} runs with a {state} one: {seen:?}");
}

/// A routine that is due every day, run once by the clock. Gives its id and the session.
async fn first_run(rig: &mut Rig, app: &App, more: Value) -> (String, String) {
    let schedule = daily(rig);
    let id = routine(rig, schedule, more).await;
    move_clock(rig, 61);
    let run = run_is(rig, &id, 1, "running").await;
    let session = run["session_id"].as_str().unwrap().to_string();
    app.hosts(&session).await;
    (id, session)
}

fn next_day(rig: &Rig) {
    move_clock(rig, 24 * 60);
}

async fn sessions(rig: &mut Rig) -> Vec<Value> {
    let list = rig.ok("sessions.list", json!({})).await;
    list.as_array().unwrap().clone()
}

async fn stop(rig: &mut Rig, session: &str, message: &str) {
    let said = json!({"last_assistant_message": message});
    rig.event(session, "Stop", said).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn it_starts_on_time_with_its_prompt() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let schedule = once(&rig, 120);
    let id = routine(&mut rig, schedule, json!({})).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(runs(&mut rig, &id).await.is_empty());
    move_clock(&rig, 121);
    let run = run_is(&mut rig, &id, 1, "running").await;
    let session = run["session_id"].as_str().unwrap().to_string();
    app.hosts(&session).await;
    let argv = app.with_yard(&session, |yard| yard.launch().argv);
    assert!(argv.iter().any(|a| a.contains(PROMPT)), "{argv:?}");
    let session = rig.session(&session).await;
    assert_eq!(session["name"], "Disk watch");
    assert_eq!(session["routine"]["id"], id.as_str());
    assert_eq!(session["routine"]["run_id"], run["id"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn once_runs_once_and_is_switched_off() {
    let mut rig = rig().await;
    let _app = rig.app("desk", None).await;
    let schedule = once(&rig, 120);
    let id = routine(&mut rig, schedule.clone(), json!({})).await;
    move_clock(&rig, 121);
    run_is(&mut rig, &id, 1, "running").await;
    let after = shown(&mut rig, &id).await;
    assert_eq!(after["enabled"], false);
    assert!(after.get("next_run").is_none(), "{after}");
    // Its time is gone: it cannot be switched on, and no new one can be in the past.
    let (_, why) = rig
        .err("routines.enable", json!({"id": id, "on": true}))
        .await;
    assert!(why.contains("passed"), "{why}");
    let again = json!({"name": "n", "prompt": "p", "schedule": schedule,
                       "workspace": {"kind": "own"}});
    let (_, why) = rig.err("routines.save", json!({"routine": again})).await;
    assert!(why.contains("passed"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn run_now_changes_no_schedule() {
    let mut rig = rig().await;
    let _app = rig.app("desk", None).await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({})).await;
    rig.ok("routines.enable", json!({"id": id, "on": false}))
        .await;
    let stored = || std::fs::read(rig.cfg.data_dir.join("routines.json")).unwrap();
    let before = stored();
    rig.ok("routines.run_now", json!({"id": id})).await;
    let run = run_is(&mut rig, &id, 1, "running").await;
    assert_eq!(run["by_hand"], true);
    let stored = std::fs::read(rig.cfg.data_dir.join("routines.json")).unwrap();
    assert_eq!(stored, before);
    let (_, why) = rig.err("routines.run_now", json!({"id": id})).await;
    assert!(why.contains("still active"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_app_it_waits_and_makes_nothing() {
    let mut rig = rig().await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({})).await;
    move_clock(&rig, 61);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(shown(&mut rig, &id).await["waits_for_app"], true);
    assert!(runs(&mut rig, &id).await.is_empty());
    assert!(sessions(&mut rig).await.is_empty());
    let _app = rig.app("desk", None).await;
    run_is(&mut rig, &id, 1, "running").await;
    assert_eq!(shown(&mut rig, &id).await["waits_for_app"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn five_missed_times_give_one_run() {
    let mut rig = rig().await;
    let _app = rig.app("desk", None).await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({})).await;
    move_clock(&rig, 5 * 24 * 60);
    run_is(&mut rig, &id, 1, "running").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(runs(&mut rig, &id).await.len(), 1);
    assert_eq!(sessions(&mut rig).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_turn_does_not_hold_up_the_next_run() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    let long = "x".repeat(400);
    stop(&mut rig, &session, &long).await;
    let run = run_is(&mut rig, &id, 1, "finished").await;
    assert_eq!(run["said"], "x".repeat(300).as_str());
    next_day(&rig);
    run_is(&mut rig, &id, 2, "running").await;
    assert_eq!(sessions(&mut rig).await.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_asks_does_and_the_run_is_skipped() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    stop(&mut rig, &session, "Shall I delete the old logs?").await;
    run_is(&mut rig, &id, 1, "waiting").await;
    next_day(&rig);
    let skipped = run_is(&mut rig, &id, 2, "skipped").await;
    assert!(skipped["reason"].as_str().unwrap().contains("still active"));
    assert_eq!(sessions(&mut rig).await.len(), 1);
    // The owner answers, and the agent goes on and ends its turn.
    rig.event(&session, "UserPromptSubmit", json!({"prompt": "Yes."}))
        .await;
    assert_eq!(runs(&mut rig, &id).await[1]["state"], "running");
    stop(&mut rig, &session, "Deleted.").await;
    assert_eq!(runs(&mut rig, &id).await[1]["state"], "finished");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_at_a_limit_or_an_error_is_not_finished() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    for error in ["rate_limit", "server_error"] {
        let (id, session) = first_run(&mut rig, &app, json!({"name": error})).await;
        rig.event(&session, "StopFailure", json!({"error": error}))
            .await;
        let run = run_is(&mut rig, &id, 1, "waiting").await;
        assert!(run.get("said").is_none(), "{run}");
        assert!(run["reason"].as_str().is_some(), "{run}");
        rig.ok("routines.delete", json!({"id": id})).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_survives_a_restart() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    stop(&mut rig, &session, "All is well.").await;
    run_is(&mut rig, &id, 1, "finished").await;
    drop(app);
    rig.stop_core().await;
    rig.start_core().await;
    let _app = rig.app("desk", None).await;
    let back = shown(&mut rig, &id).await;
    assert_eq!(back["prompt"], PROMPT);
    // The agent was idle when Core stopped: its run stays finished.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(runs(&mut rig, &id).await[0]["state"], "finished");
    next_day(&rig);
    run_is(&mut rig, &id, 2, "running").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_still_counts_after_a_restart_of_core() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    stop(&mut rig, &session, "Shall I delete the old logs?").await;
    run_is(&mut rig, &id, 1, "waiting").await;
    drop(app);
    rig.stop_core().await;
    rig.start_core().await;
    let _app = rig.app("desk", None).await;
    next_day(&rig);
    run_is(&mut rig, &id, 2, "skipped").await;
    assert_eq!(runs(&mut rig, &id).await[1]["state"], "waiting");
}

/// A stop of Core between the run's row and what follows it.
async fn stopped_while_starting(rig: &mut Rig, id: &str, run: &Value) {
    rig.stop_core().await;
    let mut row: switchyard_proto::RoutineRun = serde_json::from_value(run.clone()).unwrap();
    row.state = switchyard_proto::RunState::Starting;
    rig.store().put_routine_run(&row).unwrap();
    // `handled_until` was not written either.
    let file = rig.cfg.data_dir.join("routines.json");
    let mut list: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(list[0]["id"], id);
    list[0]["handled_until"] = json!(row.at - TimeDelta::hours(2));
    std::fs::write(&file, list.to_string()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_after_the_session_was_made_finds_it_again() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    let run = runs(&mut rig, &id).await.remove(0);
    drop(app);
    stopped_while_starting(&mut rig, &id, &run).await;
    rig.start_core().await;
    let _app = rig.app("desk", None).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let back = runs(&mut rig, &id).await;
    assert_eq!(back.len(), 1, "{back:?}");
    assert_eq!(back[0]["session_id"], session.as_str());
    assert_ne!(back[0]["state"], "starting");
    assert_eq!(sessions(&mut rig).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_while_starting_gives_no_second_agent() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    let run = runs(&mut rig, &id).await.remove(0);
    drop(app);
    stopped_while_starting(&mut rig, &id, &run).await;
    // No session carries the run.
    rig.store().delete_session(&session).unwrap();
    rig.start_core().await;
    let _app = rig.app("desk", None).await;
    let failed = run_is(&mut rig, &id, 1, "failed").await;
    assert_eq!(failed["reason"], "Switchyard stopped while this run began.");
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(runs(&mut rig, &id).await.len(), 1);
    assert!(sessions(&mut rig).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_cannot_be_given_makes_no_agent_and_says_so() {
    let mut rig = rig().await;
    let _app = rig.app("desk", None).await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({"connections": ["gone"]})).await;
    move_clock(&rig, 61);
    let run = run_is(&mut rig, &id, 1, "needs_you").await;
    assert!(run["reason"].as_str().is_some());
    assert!(sessions(&mut rig).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn its_own_folder_is_the_same_each_time_and_stays_after_its_agent_ends() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, first) = first_run(&mut rig, &app, json!({})).await;
    let folder = rig.session(&first).await["path"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(folder.ends_with(&format!("routines/{id}")), "{folder}");
    std::fs::write(format!("{folder}/notes.md"), "seen").unwrap();
    // Only a scratch agent can be discarded, which would delete the folder: this one is finished,
    // with everything that finishing can remove.
    rig.err("sessions.discard", json!({"id": first})).await;
    let steps = json!({"open_draft_pr": false, "comment_back": false, "remove_worktree": true,
                       "export_to_obsidian": false});
    rig.ok("sessions.finish", json!({"id": first, "steps": steps}))
        .await;
    run_is(&mut rig, &id, 1, "finished").await;
    next_day(&rig);
    let run = run_is(&mut rig, &id, 2, "running").await;
    let second = rig.session(run["session_id"].as_str().unwrap()).await;
    assert_eq!(second["path"], folder.as_str());
    assert_eq!(
        std::fs::read_to_string(format!("{folder}/notes.md")).unwrap(),
        "seen"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_routine_gets_a_new_branch_each_run() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let repo = rig.root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "--quiet", "--initial-branch=main"][..],
        &[
            "-c",
            "user.name=Bo Example",
            "-c",
            "user.email=bo@example.com",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "start",
        ],
    ] {
        let git = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(git.success());
    }
    let workspace = json!({"kind": "worktree", "repo_path": repo});
    let (id, first) = first_run(&mut rig, &app, json!({"workspace": workspace})).await;
    stop(&mut rig, &first, "Done.").await;
    next_day(&rig);
    let run = run_is(&mut rig, &id, 2, "running").await;
    let first = rig.session(&first).await;
    let second = rig.session(run["session_id"].as_str().unwrap()).await;
    assert_ne!(first["branch"], second["branch"]);
    assert_ne!(first["path"], second["path"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_file_is_set_aside() {
    let mut rig = rig().await;
    rig.stop_core().await;
    let file = rig.cfg.data_dir.join("routines.json");
    std::fs::write(&file, "[{").unwrap();
    rig.start_core().await;
    assert_eq!(rig.ok("routines.list", json!({})).await, json!([]));
    let kept = rig.cfg.data_dir.join("routines.json.bad");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "[{");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_run_is_not_saved() {
    let mut rig = rig().await;
    let good = json!({"name": "n", "prompt": "p", "schedule": daily(&rig),
                      "workspace": {"kind": "own"}});
    for (field, value) in [
        ("prompt", json!("  ")),
        ("agent", json!("opencode")),
        ("host", json!("nowhere")),
        (
            "schedule",
            json!({"kind": "weekly", "days": [], "times": ["09:00"]}),
        ),
        ("workspace", json!({"kind": "folder", "path": ""})),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        rig.err("routines.save", json!({"routine": bad})).await;
    }
    assert_eq!(rig.ok("routines.list", json!({})).await, json!([]));
}
