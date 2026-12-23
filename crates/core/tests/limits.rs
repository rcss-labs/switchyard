//! The limits of the plans: real Core behind its socket, made-up status line input and Codex
//! logs. The clock of Core is moved forward instead of waiting.

mod common;
use chrono::{DateTime, TimeDelta, Utc};
use common::direct::{id_of, notices, rig, Rig, Yard};
use common::Client;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn later(rig: &Rig, seconds: i64) {
    rig.cfg.clock_ahead.fetch_add(seconds, Ordering::SeqCst);
}

const MINUTE: i64 = 60;

/// Core's time.
fn now(rig: &Rig) -> DateTime<Utc> {
    Utc::now() + TimeDelta::seconds(rig.cfg.clock_ahead.load(Ordering::SeqCst))
}

async fn claude(rig: &mut Rig) -> String {
    id_of(&rig.scratch(json!({"agent": "claude"})).await)
}

async fn reads(rig: &mut Rig, id: &str, used: f64, resets_at: DateTime<Utc>) {
    let limits = json!({"five_hour": {"used_percentage": used,
        "resets_at": resets_at.timestamp()}});
    let params = json!({"session_id": id, "rate_limits": limits, "auto_continue": true});
    rig.ok("hook.status_line", params).await;
}

async fn windows(rig: &mut Rig, agent: &str) -> Vec<Value> {
    let limits = rig.ok("limits.get", Value::Null).await;
    let tools = limits["tools"].as_array().unwrap().clone();
    let tool = tools.into_iter().find(|t| t["agent"] == agent).unwrap();
    tool["windows"].as_array().unwrap().clone()
}

async fn codex_windows(rig: &mut Rig, count: usize) -> Vec<Value> {
    for _ in 0..200 {
        let found = windows(rig, "codex").await;
        if found.len() == count {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never {count} windows of Codex");
}

fn codex_log(rig: &Rig, conversation: &str, lines: &[Value]) {
    let day = rig.cfg.home.join(".codex/sessions/2026/01/02");
    std::fs::create_dir_all(&day).unwrap();
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let name = format!("rollout-2026-01-02T03-04-05-{conversation}.jsonl");
    std::fs::write(day.join(name), text).unwrap();
}

fn token_count(at: DateTime<Utc>, primary: Value, secondary: Value) -> Value {
    json!({"timestamp": at.to_rfc3339(), "type": "event_msg", "payload": {"type": "token_count",
        "info": null, "rate_limits": {"primary": primary, "secondary": secondary,
        "plan_type": "plus", "credits": {"has_credits": false, "unlimited": false}}}})
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_windows_are_named_by_their_minutes() {
    let mut rig = rig().await;
    let resets = (now(&rig) + TimeDelta::days(2)).timestamp();
    let week = json!({"used_percent": 11.0, "window_minutes": 10080, "resets_at": resets});
    let hours = json!({"used_percent": 42.0, "window_minutes": 300, "resets_at": resets});
    // The week stands first.
    codex_log(&rig, "c-1", &[token_count(now(&rig), week, hours)]);
    later(&rig, 6 * MINUTE);
    let found = codex_windows(&mut rig, 2).await;
    assert_eq!(found[0]["id"], "five_hours");
    assert_eq!(found[0]["used_percent"], 42.0);
    assert_eq!(found[1]["id"], "week");
    let limits = rig.ok("limits.get", Value::Null).await;
    let codex = &limits["tools"][1];
    assert_eq!(
        (&codex["source"], &codex["plan"], &codex["credits"]),
        (&json!("log"), &json!("plus"), &json!(false))
    );
    // Claude Code has not told anything.
    assert_eq!(limits["tools"][0]["source"], "none");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_log_with_resets_in_seconds_is_read() {
    let mut rig = rig().await;
    let at = now(&rig);
    let window = json!({"used_percent": 5.0, "window_minutes": 299, "resets_in_seconds": 3600});
    codex_log(&rig, "c-1", &[token_count(at, window, Value::Null)]);
    later(&rig, 6 * MINUTE);
    let found = codex_windows(&mut rig, 1).await;
    assert_eq!(found[0]["id"], "other");
    let resets: DateTime<Utc> = found[0]["resets_at"].as_str().unwrap().parse().unwrap();
    assert!((resets - (at + TimeDelta::hours(1))).num_seconds().abs() <= 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn full_at_is_said_only_before_the_reset() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let resets = now(&rig) + TimeDelta::hours(2);
    reads(&mut rig, &id, 50.0, resets).await;
    assert_eq!(windows(&mut rig, "claude").await[0]["outlook"], "unknown");
    later(&rig, 10 * MINUTE);
    // 10 points in 10 minutes: full in 40.
    reads(&mut rig, &id, 60.0, resets).await;
    let window = windows(&mut rig, "claude").await.remove(0);
    assert_eq!(window["outlook"], "full_before_reset", "{window}");
    let full: DateTime<Utc> = window["full_at"].as_str().unwrap().parse().unwrap();
    assert!(
        (full - (now(&rig) + TimeDelta::minutes(40)))
            .num_seconds()
            .abs()
            <= 5
    );

    // A new window that is used slowly is enough.
    let resets = resets + TimeDelta::hours(5);
    reads(&mut rig, &id, 2.0, resets).await;
    later(&rig, 10 * MINUTE);
    reads(&mut rig, &id, 3.0, resets).await;
    let window = windows(&mut rig, "claude").await.remove(0);
    assert_eq!(window["outlook"], "enough", "{window}");
    assert!(window.get("full_at").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_passed_reset_drops_the_figure() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let resets = now(&rig) + TimeDelta::minutes(5);
    reads(&mut rig, &id, 97.0, resets).await;
    later(&rig, 6 * MINUTE);
    let window = windows(&mut rig, "claude").await.remove(0);
    assert!(window.get("used_percent").is_none(), "{window}");
    assert_eq!(window["reached"], false);
    assert!(window.get("resets_at").is_some());
}

/// An agent in a terminal of an app that a limit stops; it is new again in five minutes.
async fn stopped(rig: &mut Rig) -> (String, Client, Yard, DateTime<Utc>) {
    let mut app = Client::connect(&rig.cfg.socket_path).await;
    app.call(1, "events.subscribe", Value::Null).await;
    app.call(2, "terminals.register", json!({"client_id": "app"}))
        .await;
    let id = claude(rig).await;
    let yard = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let resets = now(rig) + TimeDelta::minutes(5);
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    // The status line follows the failed turn.
    reads(rig, &id, 100.0, resets).await;
    (id, app, yard, resets)
}

async fn switch_on(rig: &mut Rig) {
    let settings = json!({"settings": {"continue_after_limit": true}});
    rig.ok("settings.save", settings).await;
}

/// The `terminal_type` events the app gets, as they come.
async fn next_typed(app: &mut Client) -> Value {
    loop {
        let line = app.recv_forever().await.expect("Core");
        if line["params"]["type"] == "terminal_type" {
            return line["params"]["data"].clone();
        }
    }
}

/// What Switchyard types; a busy computer is waited for.
async fn typed(app: &mut Client) -> Value {
    let wait = Duration::from_secs(20);
    tokio::time::timeout(wait, next_typed(app))
        .await
        .expect("typed")
}

/// Nothing is typed: there is nothing to wait for but time.
async fn nothing_typed(app: &mut Client, why: &str) {
    let wait = Duration::from_millis(700);
    let typed = tokio::time::timeout(wait, next_typed(app)).await;
    assert!(typed.is_err(), "{why}: {typed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_is_off_at_first_and_types_nothing() {
    let mut rig = rig().await;
    let (id, mut app, _yard, resets) = stopped(&mut rig).await;
    let s = rig.session(&id).await;
    assert_eq!(s["limit_stop"]["window"], "five_hours", "{s}");
    let limits = rig.ok("limits.get", Value::Null).await;
    assert_eq!(limits["waiting"][0]["session_id"], id.as_str());
    assert!(limits["waiting"][0]["continues_at"].is_string());
    assert_eq!(limits["tools"][0]["windows"][0]["reached"], true);
    assert_eq!(limits["tools"][0]["continues_itself"], true);
    later(&rig, (resets - now(&rig)).num_seconds() + 10 * MINUTE);
    nothing_typed(&mut app, "nothing").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_waits_for_claudes_own() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let (id, mut app, _yard, _) = stopped(&mut rig).await;
    // Two minutes after the reset Claude Code may still go on by itself.
    later(&rig, 7 * MINUTE);
    nothing_typed(&mut app, "nothing").await;
    later(&rig, 2 * MINUTE);
    let told = typed(&mut app).await;
    assert_eq!(told["session_id"], id.as_str());
    assert_eq!(told["client_id"], "app");
    assert_eq!(told["reason"], "limit_reset");
    assert_eq!(
        told["steps"],
        json!([{"paste": "Continue where you stopped."}, {"key": "enter"}])
    );
    nothing_typed(&mut app, "once").await;

    // Claude Code said that it goes on: its own message is no message of the owner, and it
    // types first.
    let (id, mut app, _yard, _) = stopped(&mut rig).await;
    let fired = json!({"notification_type": "quota_auto_resume_fired"});
    rig.event(&id, "Notification", fired).await;
    rig.event(
        &id,
        "UserPromptSubmit",
        json!({"prompt": "Your limit has reset."}),
    )
    .await;
    assert!(rig.session(&id).await.get("limit_stop").is_none());
    later(&rig, 10 * MINUTE);
    nothing_typed(&mut app, "nothing").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn continue_stops_after_three() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let (id, mut app, _yard, _) = stopped(&mut rig).await;
    for round in 1..=4 {
        // Claude Code says that it will not: one minute is enough then.
        let stale = json!({"notification_type": "quota_auto_resume_stale"});
        rig.event(&id, "Notification", stale).await;
        later(&rig, 7 * MINUTE);
        if round > 3 {
            nothing_typed(&mut app, "not a fourth time").await;
            break;
        }
        typed(&mut app).await;
        assert_eq!(rig.session(&id).await["limit_stop"]["continued"], round);
        let prompt = json!({"prompt": "Continue where you stopped."});
        rig.event(&id, "UserPromptSubmit", prompt).await;
        let resets = now(&rig) + TimeDelta::minutes(5);
        reads(&mut rig, &id, 100.0, resets).await;
        rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
            .await;
    }
    assert_eq!(rig.session(&id).await["limit_stop"]["continued"], 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owners_message_ends_the_mark() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let (id, mut app, _yard, _) = stopped(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "wait, not yet"}))
        .await;
    assert!(rig.session(&id).await.get("limit_stop").is_none());
    rig.event(&id, "Stop", json!({})).await;
    later(&rig, 10 * MINUTE);
    nothing_typed(&mut app, "nothing").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nearly_full_window_is_said_once_and_the_other_tool_suggested() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let resets = now(&rig) + TimeDelta::hours(2);
    for used in [91.0, 91.0, 93.0] {
        reads(&mut rig, &id, used, resets).await;
    }
    let said = notices(&mut listener, "limit_near", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Claude Code, 5 hours"), "{said:?}");

    let window = json!({"used_percent": 20.0, "window_minutes": 300,
        "resets_at": resets.timestamp()});
    codex_log(&rig, "c-1", &[token_count(now(&rig), window, Value::Null)]);
    later(&rig, 6 * MINUTE);
    codex_windows(&mut rig, 1).await;
    let limits = rig.ok("limits.get", Value::Null).await;
    assert!(limits.get("suggested_agent").is_none(), "off at first");
    let settings = json!({"settings": {"suggest_agent_by_limits": true}});
    rig.ok("settings.save", settings).await;
    let limits = rig.ok("limits.get", Value::Null).await;
    assert_eq!(limits["suggested_agent"], "codex", "{limits}");
}

/// Codex has no hook for a turn that a limit ends; its log says it.
#[tokio::test(flavor = "multi_thread")]
async fn a_codex_turn_that_a_limit_ended_is_found_in_its_log() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    rig.event(
        &id,
        "UserPromptSubmit",
        json!({"session_id": "c-9", "prompt": "go"}),
    )
    .await;
    later(&rig, 30);
    let at = now(&rig);
    let resets = (at + TimeDelta::hours(1)).timestamp();
    let window = json!({"used_percent": 100.0, "window_minutes": 300, "resets_at": resets});
    let end = json!({"timestamp": at.to_rfc3339(), "type": "event_msg", "payload": {
        "type": "task_complete", "error": {"codex_error_info": "usage_limit_exceeded"}}});
    codex_log(&rig, "c-9", &[token_count(at, window, Value::Null), end]);
    let s = rig
        .wait_for(&id, "stopped for the limit", |s| {
            s["limit_stop"]["resets_at"].is_string()
        })
        .await;
    assert_eq!(s["state"], "waiting_on_me", "{s}");
    assert_eq!(s["limit_stop"]["window"], "five_hours");
}

/// A pasted file waits at the prompt: Switchyard's line and its Return would send it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_given_to_a_stopped_agent_keeps_switchyard_from_typing() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let (id, mut app, _yard, _) = stopped(&mut rig).await;
    let file = rig.root.join("note.txt");
    std::fs::write(&file, "see this").unwrap();
    rig.ok("sessions.attach", json!({"id": id, "paths": [file]}))
        .await;
    later(&rig, 10 * MINUTE);
    nothing_typed(&mut app, "nothing").await;
    assert!(rig.session(&id).await.get("limit_stop").is_some());
}
