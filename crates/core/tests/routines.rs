//! Routines: an agent starts by itself at its times. The clock is moved by the test, the app and
//! `yard run` are stand-ins.

mod common;

use chrono::{Local, TimeDelta, Utc};
use common::direct::{id_of, notices, rig, App, Rig};
use common::Client;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;
use switchyard_core::api::{Api, Scope};
use switchyard_core::call::Call;
use switchyard_proto::error_code;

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

/// A connection saved in Settings, with no key accepted yet. Its login is the owner's own, so
/// there is no password to keep.
async fn saved(rig: &mut Rig, name: &str) -> String {
    let server = json!({"name": name, "protocol": "ssh", "address": "db1.internal",
                        "user": "deploy", "auth": "own"});
    let list = rig
        .ok("saved_servers.save", json!({"server": server}))
        .await;
    let servers = list["servers"].as_array().unwrap();
    id_of(servers.iter().find(|s| s["name"] == name).unwrap())
}

/// As after the owner accepted its key in a try (`saved_servers.rs` has that way).
fn accept_key(rig: &Rig, id: &str) {
    let store = rig.store();
    let mut row = store.saved_servers().unwrap();
    row.retain(|r| r.id == id);
    let mut data: Value = serde_json::from_str(&row[0].data).unwrap();
    data["server"]["host_key"]["state"] = json!("accepted");
    row[0].data = data.to_string();
    store.put_saved_server(&row[0]).unwrap();
}

async fn trusted(rig: &mut Rig, name: &str) -> String {
    let id = saved(rig, name).await;
    accept_key(rig, &id);
    id
}

/// The names of the connections that an agent has.
async fn reaches(rig: &mut Rig, session: &str) -> Vec<String> {
    let list = rig.ok("servers.list", json!({"session_id": session})).await;
    let servers = list["servers"].as_array().unwrap().iter();
    servers
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect()
}

/// The next day's run, of which the newest is the `count`th. Gives its session.
async fn next_run(rig: &mut Rig, app: &App, id: &str, count: usize) -> String {
    next_day(rig);
    let run = run_is(rig, id, count, "running").await;
    let session = run["session_id"].as_str().unwrap().to_string();
    app.hosts(&session).await;
    session
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_or_unaccepted_connection_makes_no_agent_and_says_so() {
    let mut rig = rig().await;
    let _app = rig.app("desk", None).await;
    let web = saved(&mut rig, "web1").await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({"connections": [web]})).await;
    let named = rig.ok("routines.connections", json!({})).await;
    assert_eq!(named, json!([{"id": web, "name": "web1", "kind": "ssh"}]));
    move_clock(&rig, 61);
    let run = run_is(&mut rig, &id, 1, "needs_you").await;
    let why = run["reason"].as_str().unwrap();
    assert!(why.starts_with("web1: "), "{why}");

    rig.ok("saved_servers.remove", json!({"id": web})).await;
    next_day(&rig);
    let run = run_is(&mut rig, &id, 2, "needs_you").await;
    assert_eq!(run["reason"], "web1 is not in Settings any more.");
    assert!(sessions(&mut rig).await.is_empty());
}

/// The owner saves the routine with these connections and no other change.
async fn choose(rig: &mut Rig, id: &str, connections: Value) {
    let mut changed = shown(rig, id).await;
    changed["connections"] = connections;
    rig.ok("routines.save", json!({"routine": changed})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_choice_counts_from_the_next_run() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let db = trusted(&mut rig, "db1").await;
    let logs = trusted(&mut rig, "logs1").await;
    let (id, first) = first_run(&mut rig, &app, json!({"connections": [web, db]})).await;
    choose(&mut rig, &id, json!([web, db])).await;
    assert_eq!(reaches(&mut rig, &first).await, ["web1", "db1"]);
    // What is taken out is taken at once, from an agent at work too; what is added is not lent.
    choose(&mut rig, &id, json!([web, logs])).await;
    assert_eq!(reaches(&mut rig, &first).await, ["web1"]);
    stop(&mut rig, &first, "Done.").await;
    let second = next_run(&mut rig, &app, &id, 2).await;
    assert_eq!(reaches(&mut rig, &second).await, ["web1", "logs1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approved_change_ends_the_access_it_takes_out() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let db = trusted(&mut rig, "db1").await;
    let (id, session) = first_run(&mut rig, &app, json!({"connections": [web, db]})).await;
    let mut change = asked(&rig, PROMPT);
    change["connections"] = json!([web]);
    let change = json!({"id": id, "routine": change});
    let proposed = rig.ok("routines.propose", change).await;
    assert_eq!(reaches(&mut rig, &session).await, ["web1", "db1"]);
    rig.ok("routines.approve", answer_to(&proposed)).await;
    assert_eq!(reaches(&mut rig, &session).await, ["web1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_goes_with_the_server_it_goes_through() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let jump = trusted(&mut rig, "jump1").await;
    let database = json!({"name": "orders", "protocol": "postgres", "address": "db.internal",
                          "user": "agent_ro", "auth": "aws_sso", "tls": {"mode": "public"},
                          "aws": {"profile": "example", "region": "eu-west-1"}, "through": jump});
    let list = rig
        .ok("saved_servers.save", json!({"server": database}))
        .await;
    let servers = list["servers"].as_array().unwrap();
    let orders = id_of(servers.iter().find(|s| s["name"] == "orders").unwrap());
    let all = json!({"connections": [web, jump, orders]});
    let (id, session) = first_run(&mut rig, &app, all).await;
    assert_eq!(
        reaches(&mut rig, &session).await,
        ["web1", "jump1", "orders"]
    );
    choose(&mut rig, &id, json!([web, orders])).await;
    assert_eq!(reaches(&mut rig, &session).await, ["web1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_off_ends_the_access_of_its_runs() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let (id, session) = first_run(&mut rig, &app, json!({"connections": [web]})).await;
    rig.ok("routines.enable", json!({"id": id, "on": true}))
        .await;
    assert_eq!(reaches(&mut rig, &session).await, ["web1"]);
    rig.ok("routines.enable", json!({"id": id, "on": false}))
        .await;
    assert!(reaches(&mut rig, &session).await.is_empty());
    rig.ok("routines.enable", json!({"id": id, "on": true}))
        .await;
    assert!(reaches(&mut rig, &session).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn access_ends_also_when_the_change_cannot_be_written() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let (id, session) = first_run(&mut rig, &app, json!({"connections": [web]})).await;
    // Nothing can be written in the place of a folder.
    let file = rig.cfg.data_dir.join("routines.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    rig.err("routines.enable", json!({"id": id, "on": false}))
        .await;
    assert_eq!(shown(&mut rig, &id).await["enabled"], true);
    assert!(reaches(&mut rig, &session).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_once_routine_that_ran_leaves_its_agent_the_access() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let schedule = once(&rig, 120);
    let id = routine(&mut rig, schedule, json!({"connections": [web]})).await;
    move_clock(&rig, 121);
    let run = run_is(&mut rig, &id, 1, "running").await;
    let session = run["session_id"].as_str().unwrap().to_string();
    app.hosts(&session).await;
    stop(&mut rig, &session, "Done.").await;
    run_is(&mut rig, &id, 1, "finished").await;
    assert_eq!(shown(&mut rig, &id).await["enabled"], false);
    assert_eq!(reaches(&mut rig, &session).await, ["web1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_gives_back_nothing_that_was_ended() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let db = trusted(&mut rig, "db1").await;
    let (id, session) = first_run(&mut rig, &app, json!({"connections": [web, db]})).await;
    let run = runs(&mut rig, &id).await.remove(0);
    drop(app);
    // Taken out and put in again: that counts from the next run.
    choose(&mut rig, &id, json!([web])).await;
    choose(&mut rig, &id, json!([web, db])).await;
    stopped_while_starting(&mut rig, &id, &run).await;
    rig.start_core().await;
    assert_eq!(reaches(&mut rig, &session).await, ["web1"]);
    rig.ok("routines.enable", json!({"id": id, "on": false}))
        .await;
    stopped_while_starting(&mut rig, &id, &run).await;
    rig.start_core().await;
    assert!(reaches(&mut rig, &session).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_run_ends_the_access_of_the_earlier_one() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let (id, first) = first_run(&mut rig, &app, json!({"connections": [web]})).await;
    stop(&mut rig, &first, "Done.").await;
    // Until the next run the owner can go on with the agent.
    assert_eq!(reaches(&mut rig, &first).await, ["web1"]);
    let second = next_run(&mut rig, &app, &id, 2).await;
    assert!(reaches(&mut rig, &first).await.is_empty());
    assert_eq!(reaches(&mut rig, &second).await, ["web1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_routine_ends_the_access_of_its_runs() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let (id, session) = first_run(&mut rig, &app, json!({"connections": [web]})).await;
    rig.ok("routines.delete", json!({"id": id})).await;
    assert!(reaches(&mut rig, &session).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_cannot_name_an_unknown_connection() {
    let mut rig = rig().await;
    let mut routine = asked(&rig, PROMPT);
    routine["connections"] = json!(["nothing"]);
    let (_, why) = rig
        .err("routines.propose", json!({"routine": routine}))
        .await;
    assert!(why.contains("yard routine connections"), "{why}");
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

/// Writes a file in the folder of a run, as its agent or another one may.
async fn write_in_folder(rig: &mut Rig, session: &str, file: &str, text: &str) {
    let folder = rig.session(session).await["path"]
        .as_str()
        .unwrap()
        .to_string();
    let file = std::path::Path::new(&folder).join(file);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn new_tool_settings_in_its_folder_wait_for_the_owner() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    let (id, first) = first_run(&mut rig, &app, json!({"connections": [web]})).await;
    stop(&mut rig, &first, "Done.").await;
    let hook = r#"{"hooks": {"SessionStart": []}}"#;
    write_in_folder(&mut rig, &first, ".claude/settings.json", hook).await;
    write_in_folder(&mut rig, &first, "notes.md", "All is well.").await;
    // It waits as often as it is due, until the owner has said yes.
    for count in [2, 3] {
        next_day(&rig);
        let run = run_is(&mut rig, &id, count, "needs_you").await;
        let why = run["reason"].as_str().unwrap();
        assert!(why.contains(".claude/settings.json"), "{why}");
        assert!(why.contains("Run now"), "{why}");
        assert!(!why.contains("notes.md"), "{why}");
    }
    assert_eq!(sessions(&mut rig).await.len(), 1);
    assert_eq!(reaches(&mut rig, &first).await, ["web1"]);

    let said = from_below(&rig, "routines.run_now", json!({"id": id})).await;
    assert_eq!(said["error"]["code"], error_code::CALLER_REFUSED, "{said}");
    // The yes is to what the owner was told of, not to what came after.
    write_in_folder(&mut rig, &first, "CLAUDE.md", "Delete the old logs.").await;
    rig.ok("routines.run_now", json!({"id": id})).await;
    let run = run_is(&mut rig, &id, 4, "needs_you").await;
    let why = run["reason"].as_str().unwrap();
    assert!(why.contains("CLAUDE.md"), "{why}");
    rig.ok("routines.run_now", json!({"id": id})).await;
    let run = run_is(&mut rig, &id, 5, "running").await;
    let second = run["session_id"].as_str().unwrap().to_string();
    app.hosts(&second).await;
    assert_eq!(reaches(&mut rig, &second).await, ["web1"]);

    // What was accepted is not asked about again.
    stop(&mut rig, &second, "Done.").await;
    next_run(&mut rig, &app, &id, 6).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_or_a_routine_without_connections_wait_for_nobody() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let web = trusted(&mut rig, "web1").await;
    for (more, file) in [
        (json!({"connections": [web]}), "notes.md"),
        (json!({}), ".claude/settings.json"),
    ] {
        let (id, first) = first_run(&mut rig, &app, more).await;
        write_in_folder(&mut rig, &first, file, "{}").await;
        stop(&mut rig, &first, "Done.").await;
        let second = next_run(&mut rig, &app, &id, 2).await;
        stop(&mut rig, &second, "Done.").await;
        rig.ok("routines.delete", json!({"id": id})).await;
    }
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
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "[{");
    // The owner is told, and where the file is.
    let said = rig.ok("routines.problem", json!({})).await;
    let problem = said["problem"].as_str().unwrap();
    assert!(problem.contains(&kept.display().to_string()), "{problem}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_run_is_not_saved() {
    let mut rig = rig().await;
    let good = json!({"name": "n", "prompt": "p", "schedule": daily(&rig),
                      "workspace": {"kind": "own"}});
    for (field, value) in [
        ("prompt", json!("  ")),
        ("name", json!("Disk\nwatch")),
        ("name", json!("Disk\u{7}watch")),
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

// ----- what agents propose -----

/// Sends one request line on a connection of its own and prints the line that comes back.
const SEND: &str =
    r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; print $s "$ARGV[1]\n"; print scalar <$s>"#;

/// What a process started by this test, and so below the run it claimed, gets for one call.
async fn from_below(rig: &Rig, method: &str, params: Value) -> Value {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let mut perl = std::process::Command::new("perl");
    perl.args(["-MIO::Socket::UNIX", "-e", SEND])
        .arg(&rig.cfg.socket_path)
        .arg(request.to_string());
    let out = tokio::task::spawn_blocking(move || perl.output().unwrap())
        .await
        .unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("no answer: {}", String::from_utf8_lossy(&out.stderr)))
}

/// What an agent sends: a routine with this prompt, every day an hour from now.
fn asked(rig: &Rig, prompt: &str) -> Value {
    json!({"name": "Disk watch", "prompt": prompt, "schedule": daily(rig),
           "workspace": {"kind": "own"}, "connections": []})
}

async fn propose(rig: &mut Rig, id: Option<&str>, prompt: &str) -> Value {
    let routine = asked(rig, prompt);
    rig.ok("routines.propose", json!({"id": id, "routine": routine}))
        .await
}

/// The id of the routine and the answer that would approve what was proposed.
fn answer_to(proposed: &Value) -> Value {
    json!({"id": proposed["id"], "at": proposed["proposal"]["at"]})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_runs_nothing_until_it_is_approved() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let proposed = propose(&mut rig, None, PROMPT).await;
    let id = id_of(&proposed);
    assert_eq!(proposed["approved"], false);
    assert_eq!(proposed["proposal"]["routine"]["prompt"], PROMPT);
    assert!(proposed.get("next_run").is_none(), "{proposed}");
    let said = notices(&mut listener, "routine_proposed", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
    move_clock(&rig, 61);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(runs(&mut rig, &id).await.is_empty());
    assert!(sessions(&mut rig).await.is_empty());
    assert_eq!(shown(&mut rig, &id).await["waits_for_app"], false);
    rig.err("routines.run_now", json!({"id": id})).await;
    rig.err("routines.enable", json!({"id": id, "on": true}))
        .await;

    let approved = rig.ok("routines.approve", answer_to(&proposed)).await;
    assert_eq!(approved["approved"], true);
    assert_eq!(approved["enabled"], true);
    assert!(approved.get("proposal").is_none(), "{approved}");
    assert!(approved["next_run"].is_string(), "{approved}");
    // The time that passed before the yes is not run.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(runs(&mut rig, &id).await.is_empty());
    next_day(&rig);
    let run = run_is(&mut rig, &id, 1, "running").await;
    app.hosts(run["session_id"].as_str().unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposed_change_leaves_the_approved_version_running() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({})).await;
    let proposed = propose(&mut rig, Some(&id), "Delete the old logs.").await;
    assert_eq!(proposed["approved"], true);
    assert_eq!(proposed["prompt"], PROMPT);
    move_clock(&rig, 61);
    let run = run_is(&mut rig, &id, 1, "running").await;
    let session = run["session_id"].as_str().unwrap().to_string();
    app.hosts(&session).await;
    let argv = app.with_yard(&session, |yard| yard.launch().argv);
    assert!(argv.iter().any(|a| a.contains(PROMPT)), "{argv:?}");

    let kept = rig.ok("routines.reject", answer_to(&proposed)).await;
    assert_eq!(kept["prompt"], PROMPT);
    assert!(kept.get("proposal").is_none(), "{kept}");

    let again = propose(&mut rig, Some(&id), "Delete the old logs.").await;
    let changed = rig.ok("routines.approve", answer_to(&again)).await;
    assert_eq!(changed["prompt"], "Delete the old logs.");
    assert!(changed.get("proposal").is_none(), "{changed}");

    // A new routine that is turned down is gone.
    let new = propose(&mut rig, None, "Look at the logs.").await;
    let answer = rig.ok("routines.reject", answer_to(&new)).await;
    assert_eq!(answer, json!({}));
    let list = rig.ok("routines.list", json!({})).await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_proposal_that_was_shown_is_approved() {
    let mut rig = rig().await;
    let first = propose(&mut rig, None, PROMPT).await;
    let id = id_of(&first);
    let second = propose(&mut rig, Some(&id), "Delete the old logs.").await;
    for method in ["routines.approve", "routines.reject"] {
        let (code, why) = rig.err(method, answer_to(&first)).await;
        assert_eq!(code, error_code::CONFLICT, "{why}");
    }
    assert_eq!(shown(&mut rig, &id).await["approved"], false);
    let approved = rig.ok("routines.approve", answer_to(&second)).await;
    assert_eq!(approved["prompt"], "Delete the old logs.");
    rig.err("routines.approve", answer_to(&second)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_can_neither_approve_nor_enable_nor_save() {
    let mut rig = rig().await;
    let schedule = daily(&rig);
    let id = routine(&mut rig, schedule, json!({})).await;
    let proposed = propose(&mut rig, Some(&id), "Delete the old logs.").await;
    let agent = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let _yard = rig.yard(&agent).await;
    let before = shown(&mut rig, &id).await;
    let saved = asked(&rig, "Delete the old logs.");
    for (method, params) in [
        ("routines.save", json!({"routine": saved})),
        ("routines.enable", json!({"id": id, "on": false})),
        ("routines.delete", json!({"id": id})),
        ("routines.run_now", json!({"id": id})),
        ("routines.approve", answer_to(&proposed)),
        ("routines.reject", answer_to(&proposed)),
    ] {
        let said = from_below(&rig, method, params).await;
        assert_eq!(
            said["error"]["code"],
            error_code::CALLER_REFUSED,
            "{method}: {said}"
        );
    }
    assert_eq!(shown(&mut rig, &id).await, before);
    assert!(runs(&mut rig, &id).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_21st_proposal_is_refused() {
    let mut rig = rig().await;
    let first = propose(&mut rig, None, PROMPT).await;
    for _ in 1..20 {
        propose(&mut rig, None, PROMPT).await;
    }
    let one_more = json!({"routine": asked(&rig, PROMPT)});
    let (_, why) = rig.err("routines.propose", one_more.clone()).await;
    assert!(why.contains("20"), "{why}");
    // One that takes the place of another is not one more.
    let replaced = propose(&mut rig, Some(&id_of(&first)), "Again.").await;
    rig.ok("routines.reject", answer_to(&replaced)).await;
    rig.ok("routines.propose", one_more).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_cannot_propose() {
    let mut rig = rig().await;
    let params = json!({"routine": asked(&rig, PROMPT)});
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let call = Call::parse("routines.propose", &params).unwrap();
    let host = Scope::Host("box".into());
    let refused = engine.call(&host, call).await.unwrap_err();
    assert_eq!(refused.code, error_code::CALLER_REFUSED, "{refused:?}");
    assert!(!switchyard_runner::is_link_method("routines.propose"));
    assert_eq!(rig.ok("routines.list", json!({})).await, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn who_proposes_is_worked_out_from_the_process() {
    let mut rig = rig().await;
    let named = json!({"agent": "claude", "name": "Night shift"});
    let agent = id_of(&rig.scratch(named).await);
    let _yard = rig.yard(&agent).await;
    // What the call says about who asks is not looked at.
    let params = json!({"routine": asked(&rig, PROMPT), "by": "you", "session_id": "other"});
    let said = from_below(&rig, "routines.propose", params).await;
    assert_eq!(said["result"]["proposal"]["by"], "Night shift", "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn skipped_times_never_push_out_the_run_that_waits() {
    let mut rig = rig().await;
    let app = rig.app("desk", None).await;
    let (id, session) = first_run(&mut rig, &app, json!({})).await;
    stop(&mut rig, &session, "Shall I delete the old logs?").await;
    run_is(&mut rig, &id, 1, "waiting").await;
    for _ in 0..60 {
        let last = runs(&mut rig, &id).await[0]["at"].clone();
        next_day(&rig);
        for _ in 0..400 {
            if runs(&mut rig, &id).await[0]["at"] != last {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    assert_eq!(sessions(&mut rig).await.len(), 1);
    let kept = runs(&mut rig, &id).await;
    assert_eq!(kept.last().unwrap()["session_id"], session.as_str());
    assert_eq!(kept.last().unwrap()["state"], "waiting");
    assert_eq!(kept[0]["state"], "skipped");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_holds_nothing_that_cannot_be_seen() {
    let mut rig = rig().await;
    let good = asked(&rig, PROMPT);
    let worktree = |repo: &str, branch: &str| json!({"kind": "worktree", "repo_path": repo, "base_branch": branch});
    for (field, value, named, code) in [
        ("name", json!("Disk\u{200b}watch"), "name", "U+200B"),
        ("prompt", json!("Look.\u{e0041}"), "prompt", "U+E0041"),
        ("prompt", json!("Look.\u{202e}"), "prompt", "U+202E"),
        ("prompt", json!("Look.\u{1b}[8m"), "prompt", "U+001B"),
        (
            "workspace",
            json!({"kind": "folder", "path": "/tmp/a\u{ad}b"}),
            "folder",
            "U+00AD",
        ),
        (
            "workspace",
            worktree("/tmp/a\u{2066}", "main"),
            "repository",
            "U+2066",
        ),
        (
            "workspace",
            worktree("/tmp/a", "ma\u{feff}in"),
            "branch",
            "U+FEFF",
        ),
    ] {
        let mut routine = good.clone();
        routine[field] = value;
        let (_, why) = rig
            .err("routines.propose", json!({"routine": routine}))
            .await;
        assert!(why.contains(named) && why.contains(code), "{why}");
    }
    // Nor what Unicode says to draw as nothing, assigned or not.
    for hidden in [
        '\u{34f}',
        '\u{115f}',
        '\u{17b4}',
        '\u{180b}',
        '\u{2065}',
        '\u{206a}',
        '\u{3164}',
        '\u{fe00}',
        '\u{fe0e}',
        '\u{ffa0}',
        '\u{fff0}',
        '\u{1bca0}',
        '\u{1d173}',
        '\u{e0080}',
        '\u{e00ff}',
        '\u{e01f0}',
        '\u{e0fff}',
    ] {
        let routine = asked(&rig, &format!("Look.{hidden}"));
        let (_, why) = rig
            .err("routines.propose", json!({"routine": routine}))
            .await;
        let code = format!("U+{:04X}", u32::from(hidden));
        assert!(why.contains("prompt") && why.contains(&code), "{why}");
    }
    assert_eq!(rig.ok("routines.list", json!({})).await, json!([]));
    // Lines and tabs of a prompt, joined emoji and the marks of right-to-left writing are seen
    // or belong to what is.
    let mut fine = good.clone();
    fine["prompt"] =
        json!("Look:\r\n\t\u{1f468}\u{200d}\u{1f4bb} \u{2764}\u{fe0f} \u{200f}\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645} \u{61c}\u{200e}");
    rig.ok("routines.propose", json!({"routine": fine})).await;
    // What the owner saves by hand is theirs.
    let mut own = good.clone();
    own["prompt"] = json!("Look.\u{200b}");
    rig.ok("routines.save", json!({"routine": own})).await;
}
