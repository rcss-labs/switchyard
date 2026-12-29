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
    let soon = (now(&rig) + TimeDelta::hours(2)).timestamp();
    let hours = json!({"used_percent": 42.0, "window_minutes": 300, "resets_at": soon});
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
    later(&rig, 2 * 60 * MINUTE);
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

/// Core has seen that the reset, `delay` minutes before the line would be due, is past.
async fn seen(rig: &mut Rig, id: &str, resets: DateTime<Utc>, delay: i64) {
    let due = DateTime::from_timestamp(resets.timestamp(), 0).unwrap() + TimeDelta::minutes(delay);
    for _ in 0..200 {
        let limits = rig.ok("limits.get", Value::Null).await;
        let found = limits["waiting"].as_array().unwrap().iter().any(|w| {
            let at = w["continues_at"].as_str();
            w["session_id"] == id
                && at.is_some_and(|at| at.parse::<DateTime<Utc>>().unwrap() != due)
        });
        if found {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("Core never saw the reset");
}

/// The reset passes, and Core has seen it.
async fn reset_passes(rig: &mut Rig, id: &str, resets: DateTime<Utc>) {
    later(rig, (resets - now(rig)).num_seconds() + 1);
    seen(rig, id, resets, 3).await;
}

/// The app's answer to a `terminal_type`.
async fn answer(rig: &mut Rig, told: &Value, reason: Option<&str>) {
    let params = json!({"type_id": told["type_id"], "typed": reason.is_none(), "reason": reason});
    rig.ok("terminals.typed", params).await;
}

async fn continued(rig: &mut Rig, id: &str) -> Value {
    rig.session(id).await["limit_stop"]["continued"].clone()
}

async fn listener(rig: &Rig) -> Client {
    let mut client = Client::connect(&rig.cfg.socket_path).await;
    client.call(1, "events.subscribe", Value::Null).await;
    client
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
    let (id, mut app, _yard, resets) = stopped(&mut rig).await;
    // Two minutes after the reset Claude Code may still go on by itself.
    reset_passes(&mut rig, &id, resets).await;
    later(&rig, 2 * MINUTE);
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
    let (id, mut app, _yard, mut resets) = stopped(&mut rig).await;
    for round in 1..=4 {
        // Claude Code says that it will not: one minute is enough then.
        let stale = json!({"notification_type": "quota_auto_resume_stale"});
        rig.event(&id, "Notification", stale).await;
        later(&rig, 7 * MINUTE);
        if round <= 3 {
            seen(&mut rig, &id, resets, 1).await;
            later(&rig, 2 * MINUTE);
        }
        if round > 3 {
            nothing_typed(&mut app, "not a fourth time").await;
            break;
        }
        let told = typed(&mut app).await;
        answer(&mut rig, &told, None).await;
        assert_eq!(continued(&mut rig, &id).await, round);
        let prompt = json!({"prompt": "Continue where you stopped."});
        rig.event(&id, "UserPromptSubmit", prompt).await;
        resets = now(&rig) + TimeDelta::minutes(5);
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
    // The apps hear of it at once, or the switch would seem to do nothing.
    let changed_to = |wanted: Value| {
        move |line: &Value| {
            line["params"]["type"] == "limits_changed"
                && line["params"]["data"]["suggested_agent"] == wanted
        }
    };
    next_of(&mut listener, changed_to(json!("codex"))).await;
    let settings = json!({"settings": {"suggest_agent_by_limits": false}});
    rig.ok("settings.save", settings).await;
    next_of(&mut listener, changed_to(Value::Null)).await;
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
    // A look that came before the log was written is repeated after a time of Core's clock.
    let mut s = rig.session(&id).await;
    for _ in 0..200 {
        if s["limit_stop"]["resets_at"].is_string() {
            break;
        }
        later(&rig, 15);
        tokio::time::sleep(Duration::from_millis(100)).await;
        s = rig.session(&id).await;
    }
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
    let mut said = listener(&rig).await;
    // No time is told for a line that will not be typed: move on until the owner is told.
    let mut told = Vec::new();
    for _ in 0..40 {
        later(&rig, 5 * MINUTE);
        told = notices(&mut said, "limit_waits", 0).await;
        if !told.is_empty() {
            break;
        }
    }
    assert_eq!(told.len(), 1);
    nothing_typed(&mut app, "nothing").await;
    assert!(rig.session(&id).await.get("limit_stop").is_some());
}

/// A tool call or the end of a turn says that the agent went on; a subagent's says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_call_or_the_end_of_a_turn_after_the_mark_ends_it() {
    let mut rig = rig().await;
    for event in ["PostToolUse", "Stop"] {
        let (id, _app, _yard, _) = stopped(&mut rig).await;
        rig.event(&id, event, json!({"agent_id": "a1", "tool_name": "Read"}))
            .await;
        assert!(rig.session(&id).await.get("limit_stop").is_some());
        rig.event(&id, event, json!({"tool_name": "Read"})).await;
        assert!(
            rig.session(&id).await.get("limit_stop").is_none(),
            "{event}"
        );
    }
}

/// What a computer that slept finds: the reset is long past, and Claude Code gets its time all
/// the same.
#[tokio::test(flavor = "multi_thread")]
async fn the_time_counts_from_when_the_reset_was_seen() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let (id, mut app, _yard, resets) = stopped(&mut rig).await;
    later(&rig, 90 * MINUTE);
    seen(&mut rig, &id, resets, 3).await;
    nothing_typed(&mut app, "at once").await;
    later(&rig, 3 * MINUTE);
    typed(&mut app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_the_app_typed_counts_and_is_said() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let mut said = listener(&rig).await;
    let (id, mut app, _yard, resets) = stopped(&mut rig).await;
    reset_passes(&mut rig, &id, resets).await;
    later(&rig, 3 * MINUTE);
    let told = typed(&mut app).await;
    assert!(told["submitted_at"].is_string(), "{told}");
    assert_eq!(continued(&mut rig, &id).await, 0);
    assert!(notices(&mut said, "limit_continued", 0).await.is_empty());
    answer(&mut rig, &told, None).await;
    assert_eq!(continued(&mut rig, &id).await, 1);
    let said = notices(&mut said, "limit_continued", 1).await;
    assert_eq!(said.len(), 1, "{said:?}");
    let again = json!({"type_id": told["type_id"], "typed": true});
    assert_eq!(rig.err("terminals.typed", again).await.0, -32001);
}

/// The owner has something in the prompt line, or the app never answers: nothing was typed.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_not_typed_is_the_owners_to_do() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    for reason in [Some("owner_input"), None] {
        let mut said = listener(&rig).await;
        let (id, mut app, _yard, resets) = stopped(&mut rig).await;
        reset_passes(&mut rig, &id, resets).await;
        later(&rig, 3 * MINUTE);
        let told = typed(&mut app).await;
        match reason {
            Some(reason) => answer(&mut rig, &told, Some(reason)).await,
            None => later(&rig, 31),
        }
        let said = notices(&mut said, "limit_waits", 1).await;
        let name = rig.session(&id).await["name"].as_str().unwrap().to_string();
        assert_eq!(said, [format!("The limit is over. {name} waits for you.")]);
        assert_eq!(continued(&mut rig, &id).await, 0);
        later(&rig, 10 * MINUTE);
        nothing_typed(&mut app, "no second try").await;
        rig.event(&id, "Stop", json!({})).await;
    }
}

/// The agent's log, written `seconds` from now, as far as the file system says.
/// Dates the conversation file that the fake CLI leaves. A second file of the same name would
/// not do: which of the two Core finds is up to the order in which the file system lists them.
async fn transcript(rig: &Rig, id: &str, seconds: u64) {
    let file = rig.conversation_files().join(format!("fake/{id}.jsonl"));
    // Not before the CLI has written it: that would date it anew.
    common::direct::until("the conversation file", || {
        std::fs::metadata(&file).is_ok_and(|m| m.len() > 0)
    })
    .await;
    let file = std::fs::File::options().write(true).open(file).unwrap();
    let at = std::time::SystemTime::now() + Duration::from_secs(seconds);
    file.set_modified(at).unwrap();
}

/// Hooks may be lost while Core is away: before it types, it looks whether the agent went on.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_core_looks_before_it_types() {
    for went_on in [true, false] {
        let mut rig = rig().await;
        switch_on(&mut rig).await;
        let (id, _app, yard, resets) = stopped(&mut rig).await;
        let launch = yard.launch();
        transcript(&rig, &id, if went_on { 600 } else { 0 }).await;
        let cli = yard.vanish().await;
        rig.stop_core().await;
        rig.start_core().await;
        let mut conn = Client::connect(&rig.cfg.socket_path).await;
        let adopt = json!({"session_id": id, "run_id": launch.run_id,
            "generation": launch.generation, "pid": cli.pid(), "pgid": cli.pid(),
            "process_start_time": common::direct::start_time(cli.pid())});
        conn.call(1, "runs.adopt", adopt).await;
        let mut app = listener(&rig).await;
        app.call(2, "terminals.register", json!({"client_id": "app"}))
            .await;
        reset_passes(&mut rig, &id, resets).await;
        later(&rig, 3 * MINUTE);
        match went_on {
            true => {
                rig.wait_for(&id, "the mark ended", |s| s.get("limit_stop").is_none())
                    .await;
                nothing_typed(&mut app, "it went on").await;
            }
            false => {
                typed(&mut app).await;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_figure_that_cannot_be_is_not_told() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let resets = now(&rig) + TimeDelta::hours(2);
    reads(&mut rig, &id, 140.0, resets).await;
    reads(&mut rig, &id, -3.0, resets).await;
    reads(&mut rig, &id, 40.0, resets + TimeDelta::days(300)).await;
    assert_eq!(windows(&mut rig, "claude").await, Vec::<Value>::new());
    reads(&mut rig, &id, 30.0, resets).await;
    assert_eq!(windows(&mut rig, "claude").await[0]["used_percent"], 30.0);
}

/// A figure that only repeats stays as old as it is, and what was once foreseen is not said as
/// if it were still to come.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_projection_is_not_repeated() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let resets = now(&rig) + TimeDelta::hours(4);
    // 20 points in 10 minutes: full 20 minutes later.
    reads(&mut rig, &id, 40.0, resets).await;
    later(&rig, 10 * MINUTE);
    reads(&mut rig, &id, 60.0, resets).await;
    let first = windows(&mut rig, "claude").await.remove(0);
    assert!(first.get("full_at").is_some(), "{first}");
    later(&rig, 40 * MINUTE);
    let mut said = listener(&rig).await;
    reads(&mut rig, &id, 60.0, resets).await;
    let window = windows(&mut rig, "claude").await.remove(0);
    assert_eq!(window["as_of"], first["as_of"], "{window}");
    assert!(window.get("full_at").is_none(), "{window}");
    assert!(notices(&mut said, "limit_near", 0).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_with_no_known_reset_is_said_again_another_day() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let mut said = listener(&rig).await;
    let failed = json!({"error": "rate_limit"});
    for _ in 0..2 {
        rig.event(&id, "StopFailure", failed.clone()).await;
    }
    later(&rig, 25 * 60 * MINUTE);
    rig.event(&id, "StopFailure", failed).await;
    let said = notices(&mut said, "limit_reached", 2).await;
    assert_eq!(said.len(), 2, "{said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_agent_is_forgotten_and_the_file_is_the_owners_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = rig().await;
    let (id, _app, yard, _) = stopped(&mut rig).await;
    let file = rig.cfg.data_dir.join("limits.json");
    let kept = || std::fs::read_to_string(&file).unwrap();
    assert!(kept().contains(&id));
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    yard.close_terminal();
    yard.ended().await;
    rig.ok("sessions.discard", json!({"id": id})).await;
    rig.ok("sessions.remove", json!({"ids": [id]})).await;
    assert!(!kept().contains(&id), "{}", kept());
}

/// A program that was just started may still be loading, or ask something.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_typed_into_an_agent_that_was_started_again() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let mut said = listener(&rig).await;
    let (id, mut app, yard, resets) = stopped(&mut rig).await;
    yard.close_terminal();
    yard.ended().await;
    later(&rig, (resets - now(&rig)).num_seconds() + 1);
    let _again = Yard::claim(&rig.cfg, &id, json!({"client_id": "app"}))
        .await
        .unwrap();
    later(&rig, 5 * MINUTE);
    // Seen as past, then Claude Code's own time: move on until the owner is told.
    let mut told = Vec::new();
    for _ in 0..40 {
        later(&rig, 5 * MINUTE);
        told = notices(&mut said, "limit_waits", 0).await;
        if !told.is_empty() {
            break;
        }
    }
    assert_eq!(told.len(), 1);
    nothing_typed(&mut app, "after a relaunch").await;
    // It still waits for the limit's sake, until it works again.
    assert!(rig.session(&id).await.get("limit_stop").is_some());
}

async fn next_of(events: &mut Client, wanted: impl Fn(&Value) -> bool) {
    let find = async { while !wanted(&events.recv_forever().await.expect("Core")) {} };
    let found = tokio::time::timeout(Duration::from_secs(20), find).await;
    found.expect("limits_changed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_at_that_has_passed_is_taken_back() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let resets = now(&rig) + TimeDelta::hours(4);
    reads(&mut rig, &id, 40.0, resets).await;
    later(&rig, 10 * MINUTE);
    let mut events = listener(&rig).await;
    reads(&mut rig, &id, 60.0, resets).await;
    let changed = |full: bool| {
        move |line: &Value| {
            let window = &line["params"]["data"]["tools"][0]["windows"][0];
            line["params"]["type"] == "limits_changed" && window.get("full_at").is_some() == full
        }
    };
    // The first figure may still be on its way: move on until the second is told.
    later(&rig, MINUTE);
    next_of(&mut events, changed(true)).await;
    later(&rig, 30 * MINUTE);
    let window = windows(&mut rig, "claude").await.remove(0);
    assert!(window.get("full_at").is_none(), "{window}");
    assert_eq!(window["outlook"], "unknown", "{window}");
    next_of(&mut events, changed(false)).await;
}

/// A paused Codex engine is still an agent of its host: its logs are read while Claude works.
#[tokio::test(flavor = "multi_thread")]
async fn limits_of_codex_are_read_while_it_is_paused() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let store = rig.store();
    let mut session = store
        .list_sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap();
    let paused = json!({"agent": "codex", "conversation_id": "c-paused"});
    session
        .engines
        .push(serde_json::from_value(paused).unwrap());
    store.upsert_session(&session).unwrap();
    // The reads of an idle computer are minutes apart: a read of a paused Codex engine is not.
    let resets = (now(&rig) + TimeDelta::hours(2)).timestamp();
    let window = json!({"used_percent": 42.0, "window_minutes": 300, "resets_at": resets});
    codex_log(
        &rig,
        "c-paused",
        &[token_count(now(&rig), window, Value::Null)],
    );
    later(&rig, MINUTE);
    let found = codex_windows(&mut rig, 1).await;
    assert_eq!(found[0]["used_percent"], 42.0);
}

/// What an agent of another engine is told about a limit on its computer: whether `engine` is
/// at one, and its reset when that is known.
async fn told_of(rig: &mut Rig, other: &str, engine: &str) -> (bool, Option<DateTime<Utc>>) {
    let options = rig
        .ok("sessions.switch_options", json!({"id": other}))
        .await;
    let found = options
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["agent"] == engine)
        .unwrap()
        .clone();
    let resets = found["resets_at"].as_str().map(|at| at.parse().unwrap());
    (found["limit_reached"] == true, resets)
}

async fn claude_at_its_limit(rig: &mut Rig, other: &str) -> (bool, Option<DateTime<Utc>>) {
    told_of(rig, other, "claude").await
}

/// Core reads logs in the background: the reset is waited for.
async fn reset_is_told(rig: &mut Rig, other: &str, resets: DateTime<Utc>) {
    // By the clock: under load one look takes long.
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        let (_, until) = claude_at_its_limit(rig, other).await;
        if until.is_some_and(|until| near(until, resets)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the reset in the log was never read");
}

fn claude_log(rig: &Rig, id: &str, resets: DateTime<Utc>) {
    let line = json!({"type": "assistant", "error": "rate_limit",
        "quotaLimits": {"resetsAt": resets.timestamp()}});
    let folder = rig.conversation_files().join("fake");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
}

/// An agent of Claude Code that a limit stops with no word of its reset, and one of Codex.
async fn stopped_and_another(rig: &mut Rig) -> (String, String) {
    let id = claude(rig).await;
    let other = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    assert!(!claude_at_its_limit(rig, &other).await.0);
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    (id, other)
}

fn near(at: DateTime<Utc>, expected: DateTime<Utc>) -> bool {
    (at - expected).num_seconds().abs() <= 60
}

async fn reads_both(rig: &mut Rig, id: &str, five: DateTime<Utc>, week: DateTime<Utc>) {
    let full = |at: DateTime<Utc>| json!({"used_percentage": 100.0, "resets_at": at.timestamp()});
    let limits = json!({"five_hour": full(five), "seven_day": full(week)});
    let params = json!({"session_id": id, "rate_limits": limits, "auto_continue": true});
    rig.ok("hook.status_line", params).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_time_it_is_five_hours() {
    let mut rig = rig().await;
    let (_, other) = stopped_and_another(&mut rig).await;
    // A guess is not told as the time of a reset.
    assert_eq!(claude_at_its_limit(&mut rig, &other).await, (true, None));
    // What is known is kept over a restart of Core.
    rig.stop_core().await;
    rig.start_core().await;
    later(&rig, 5 * 60 * MINUTE - MINUTE);
    assert_eq!(claude_at_its_limit(&mut rig, &other).await, (true, None));
    later(&rig, 3 * MINUTE);
    assert_eq!(claude_at_its_limit(&mut rig, &other).await, (false, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_agents_stop_counts_for_all_on_that_computer() {
    let mut rig = rig().await;
    let (_, other) = stopped_and_another(&mut rig).await;
    let third = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    assert!(claude_at_its_limit(&mut rig, &other).await.0);
    assert!(claude_at_its_limit(&mut rig, &third).await.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_time_learned_later_replaces_the_guess() {
    let mut rig = rig().await;
    let (_, other) = stopped_and_another(&mut rig).await;
    // Another agent of Claude Code, which no limit stopped, tells the reset.
    let second = claude(&mut rig).await;
    let resets = now(&rig) + TimeDelta::hours(2);
    reads(&mut rig, &second, 100.0, resets).await;
    let until = claude_at_its_limit(&mut rig, &other).await.1.unwrap();
    assert!(near(until, resets), "{until}");
    later(&rig, 2 * 60 * MINUTE + 2 * MINUTE);
    assert!(!claude_at_its_limit(&mut rig, &other).await.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fuller_figure_keeps_it_spent() {
    let mut rig = rig().await;
    let (id, other) = stopped_and_another(&mut rig).await;
    let soon = now(&rig) + TimeDelta::minutes(5);
    reads(&mut rig, &id, 100.0, soon).await;
    let week = now(&rig) + TimeDelta::days(2);
    reads_both(&mut rig, &id, soon, week).await;
    later(&rig, 6 * MINUTE);
    let until = claude_at_its_limit(&mut rig, &other).await.1.unwrap();
    assert!(near(until, week), "{until}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_reset_is_read_from_claudes_log() {
    let mut rig = rig().await;
    let id = claude(&mut rig).await;
    let _yard = rig.yard(&id).await;
    let other = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let resets = now(&rig) + TimeDelta::hours(3);
    let log = rig.conversation_files().join(format!("fake/{id}.jsonl"));
    common::direct::until("the conversation file", || {
        std::fs::metadata(&log).is_ok_and(|m| m.len() > 0)
    })
    .await;
    claude_log(&rig, &id, resets);
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    reset_is_told(&mut rig, &other, resets).await;
}

/// Claude Code may write the line of its limit after it has told the hook.
#[tokio::test(flavor = "multi_thread")]
async fn a_reset_written_after_the_event_is_read() {
    let mut rig = rig().await;
    let (id, other) = stopped_and_another(&mut rig).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let resets = now(&rig) + TimeDelta::hours(3);
    claude_log(&rig, &id, resets);
    reset_is_told(&mut rig, &other, resets).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_log_is_asked_again_after_core_starts() {
    let mut rig = rig().await;
    let (id, other) = stopped_and_another(&mut rig).await;
    rig.stop_core().await;
    let resets = now(&rig) + TimeDelta::hours(3);
    claude_log(&rig, &id, resets);
    rig.start_core().await;
    reset_is_told(&mut rig, &other, resets).await;
}

fn moved_to(rig: &Rig, id: &str, host: &str) {
    let store = rig.store();
    let sessions = store.list_sessions().unwrap();
    let mut session = sessions.into_iter().find(|s| s.id == id).unwrap();
    session.host = host.into();
    store.upsert_session(&session).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn this_computers_figures_are_not_a_hosts_limit() {
    let mut rig = rig().await;
    let here = claude(&mut rig).await;
    let ours = now(&rig) + TimeDelta::hours(4);
    reads(&mut rig, &here, 100.0, ours).await;
    let there = claude(&mut rig).await;
    let other = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    moved_to(&rig, &there, "box");
    moved_to(&rig, &other, "box");
    rig.event(&there, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    assert_eq!(claude_at_its_limit(&mut rig, &other).await, (true, None));
    let theirs = now(&rig) + TimeDelta::hours(2);
    reads(&mut rig, &there, 100.0, theirs).await;
    let until = claude_at_its_limit(&mut rig, &other).await.1.unwrap();
    assert!(near(until, theirs), "{until}");
}

/// With bought credits Codex works on at a full window.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_window_with_credits_is_no_limit_until_it_stops() {
    let mut rig = rig().await;
    let other = claude(&mut rig).await;
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let resets = now(&rig) + TimeDelta::hours(2);
    let window =
        json!({"used_percent": 100.0, "window_minutes": 300, "resets_at": resets.timestamp()});
    let mut count = token_count(now(&rig), window, Value::Null);
    count["payload"]["rate_limits"]["credits"]["has_credits"] = json!(true);
    codex_log(&rig, "c-1", &[count]);
    later(&rig, 6 * MINUTE);
    codex_windows(&mut rig, 1).await;
    assert_eq!(told_of(&mut rig, &other, "codex").await, (false, None));
    rig.event(&codex, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let (reached, until) = told_of(&mut rig, &other, "codex").await;
    assert!(reached && near(until.unwrap(), resets), "{until:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_begun_after_the_stop_ends_a_guess() {
    let mut rig = rig().await;
    let (_, other) = stopped_and_another(&mut rig).await;
    let second = claude(&mut rig).await;
    // A window that was running already says nothing.
    let running = now(&rig) + TimeDelta::hours(1);
    reads(&mut rig, &second, 10.0, running).await;
    assert!(claude_at_its_limit(&mut rig, &other).await.0);
    later(&rig, 61 * MINUTE);
    let begun = now(&rig) + TimeDelta::hours(5);
    reads(&mut rig, &second, 2.0, begun).await;
    assert!(!claude_at_its_limit(&mut rig, &other).await.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_time_too_far_away_is_not_believed() {
    let mut rig = rig().await;
    let (_, other) = stopped_and_another(&mut rig).await;
    later(&rig, -60 * MINUTE);
    assert!(!claude_at_its_limit(&mut rig, &other).await.0);
    later(&rig, 60 * MINUTE);
    let second = claude(&mut rig).await;
    let week = now(&rig) + TimeDelta::days(4);
    let soon = now(&rig) + TimeDelta::hours(1);
    reads_both(&mut rig, &second, soon, week).await;
    assert!(claude_at_its_limit(&mut rig, &other).await.0);
    later(&rig, -5 * 24 * 60 * MINUTE);
    assert!(!claude_at_its_limit(&mut rig, &other).await.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_is_over_a_minute_after_its_reset() {
    let mut rig = rig().await;
    let (id, other) = stopped_and_another(&mut rig).await;
    let resets = now(&rig) + TimeDelta::minutes(5);
    reads(&mut rig, &id, 100.0, resets).await;
    later(&rig, (resets - now(&rig)).num_seconds() + 30);
    assert!(claude_at_its_limit(&mut rig, &other).await.0);
    later(&rig, MINUTE);
    assert!(!claude_at_its_limit(&mut rig, &other).await.0);
}

/// Codex tells no hook of its limit: its log is looked at before its exit counts as finished.
#[tokio::test(flavor = "multi_thread")]
async fn codex_leaving_at_its_limit_is_not_done() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "codex"})).await;
    let id = id_of(&s);
    let _yard = rig.yard(&id).await;
    let prompt = json!({"session_id": "c-9", "prompt": "go"});
    rig.event(&id, "UserPromptSubmit", prompt).await;
    // Core's own look at the logs is not due again for a while.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let end = json!({"timestamp": now(&rig).to_rfc3339(), "type": "event_msg", "payload": {
        "type": "task_complete", "error": {"codex_error_info": "usage_limit_exceeded"}}});
    codex_log(&rig, "c-9", &[end]);
    let dir = std::path::Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    std::fs::write(dir.join("exit"), "0").unwrap();
    let ended = rig
        .wait_for(&id, "the end at the limit", |s| {
            s["state"] == "done" || s["waiting_reason"] == "interrupted"
        })
        .await;
    assert_eq!(ended["waiting_reason"], "interrupted", "{ended}");
    assert!(ended["limit_stop"].is_object(), "{ended}");
}

#[tokio::test(flavor = "multi_thread")]
async fn exit_at_a_limit_is_interrupted_and_stays_stopped() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "claude"})).await;
    let id = id_of(&s);
    let _yard = rig.yard(&id).await;
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let dir = std::path::Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    std::fs::write(dir.join("exit"), "0").unwrap();
    let ended = rig
        .wait_for(&id, "the program's end", |s| {
            s.get("terminal").is_none() && s["state"] != "running"
        })
        .await;
    assert_eq!(ended["state"], "waiting_on_me", "{ended}");
    assert_eq!(ended["waiting_reason"], "interrupted", "{ended}");
    assert!(ended["limit_stop"].is_object(), "{ended}");
    let (_, why) = rig.claim_error(&id, json!({"client_id": "app"})).await;
    assert!(why.contains("left stopped"), "{why}");
}

fn codex_full(rig: &Rig, minutes: u32, resets: DateTime<Utc>, credits: bool) {
    let window =
        json!({"used_percent": 100.0, "window_minutes": minutes, "resets_at": resets.timestamp()});
    let mut count = token_count(now(rig), window, Value::Null);
    count["payload"]["rate_limits"]["credits"]["has_credits"] = json!(credits);
    codex_log(rig, "c-1", &[count]);
}

/// Codex's windows are a month long or more on some plans.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_monthly_window_keeps_codex_spent() {
    let mut rig = rig().await;
    let other = claude(&mut rig).await;
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let resets = now(&rig) + TimeDelta::days(20);
    codex_full(&rig, 43200, resets, false);
    later(&rig, 6 * MINUTE);
    codex_windows(&mut rig, 1).await;
    rig.event(&codex, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let (reached, until) = told_of(&mut rig, &other, "codex").await;
    assert!(reached && near(until.unwrap(), resets), "{until:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_begun_after_a_stop_is_no_limit_with_credits() {
    let mut rig = rig().await;
    let other = claude(&mut rig).await;
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    codex_full(&rig, 300, now(&rig) + TimeDelta::hours(2), true);
    later(&rig, 6 * MINUTE);
    codex_windows(&mut rig, 1).await;
    rig.event(&codex, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    assert!(told_of(&mut rig, &other, "codex").await.0);
    // The agent still waits, and others work on with the credits in the next window.
    later(&rig, 3 * 60 * MINUTE);
    let next = now(&rig) + TimeDelta::hours(5);
    codex_full(&rig, 300, next, true);
    later(&rig, 6 * MINUTE);
    for _ in 0..200 {
        let found = windows(&mut rig, "codex").await;
        let resets = found[0]["resets_at"].as_str().unwrap();
        if near(resets.parse().unwrap(), next) {
            assert_eq!(told_of(&mut rig, &other, "codex").await, (false, None));
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the next window was never read");
}

/// A Codex agent with a conversation whose program is running.
async fn codex_at_work(rig: &mut Rig) -> (String, std::path::PathBuf, Yard) {
    let s = rig.scratch(json!({"agent": "codex"})).await;
    let id = id_of(&s);
    let yard = rig.yard(&id).await;
    let prompt = json!({"session_id": "c-9", "prompt": "go"});
    rig.event(&id, "UserPromptSubmit", prompt).await;
    rig.event(&id, "Stop", json!({})).await;
    let exit = std::path::Path::new(s["path"].as_str().unwrap()).join(".switchyard/exit");
    (id, exit, yard)
}

/// A switch or a finish may begin while Codex's log is read after its exit.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_held_for_a_change_is_not_marked_done() {
    let mut rig = rig().await;
    let (id, exit, _yard) = codex_at_work(&mut rig).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let change = engine.switch_for_test(&id).unwrap();
    std::fs::write(exit, "0").unwrap();
    rig.wait_terminal(&id, "none").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_ne!(rig.session(&id).await["state"], "done");
    drop(change);
    rig.wait_for(&id, "done", |s| s["state"] == "done").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn core_ending_before_the_log_is_read_is_no_interruption() {
    let mut rig = rig().await;
    let (id, exit, _yard) = codex_at_work(&mut rig).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let change = engine.switch_for_test(&id).unwrap();
    std::fs::write(exit, "0").unwrap();
    rig.wait_terminal(&id, "none").await;
    rig.stop_core().await;
    rig.start_core().await;
    let s = rig.session(&id).await;
    assert!(s.get("interruption").is_none(), "{s}");
    drop(change);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_words_of_a_switch_that_waits_do_not_start_the_count_anew() {
    let mut rig = rig().await;
    switch_on(&mut rig).await;
    let (id, mut app, _yard, resets) = stopped(&mut rig).await;
    reset_passes(&mut rig, &id, resets).await;
    later(&rig, 4 * MINUTE);
    let told = typed(&mut app).await;
    answer(&mut rig, &told, None).await;
    assert_eq!(continued(&mut rig, &id).await, 1);

    let words = "Finish the task you are on and start no new one. Wait for commands you left \
                 running in the background, or say that they still run. Then stop, and say what \
                 is done, what is left and what to know for going on. Codex takes over from you.";
    rig.event(&id, "UserPromptSubmit", json!({"prompt": words}))
        .await;
    rig.event(&id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    assert_eq!(continued(&mut rig, &id).await, 1);
}

/// The logs were asked for while Codex worked, and the answer came after a switch.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_in_the_log_of_codex_is_not_one_of_the_engine_after_it() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.codex_stopped_for_test(&id);
    let s = rig.session(&id).await;
    assert_eq!(s["state"], "running", "{s}");
    assert!(s.get("limit_stop").is_none(), "{s}");
}

/// Core is stopped after the owner's /exit, before the log of Codex was looked at.
#[tokio::test(flavor = "multi_thread")]
async fn codex_that_was_left_is_finished_after_a_restart_of_core() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"agent": "codex"})).await;
    let id = id_of(&s);
    let _yard = rig.yard(&id).await;
    let prompt = json!({"session_id": "c-9", "prompt": "go"});
    rig.event(&id, "UserPromptSubmit", prompt).await;
    codex_log(&rig, "c-9", &[]);
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let held = engine.switch_for_test(&id).unwrap();
    let dir = std::path::Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    std::fs::write(dir.join("exit"), "0").unwrap();
    let left = rig
        .wait_for(&id, "the program's end", |s| s.get("terminal").is_none())
        .await;
    assert_eq!(left["state"], "running", "not looked at yet: {left}");
    rig.stop_core().await;
    drop(held);
    drop(engine);

    rig.start_core().await;
    let app = rig.app("app-1", Some(&id)).await;
    rig.wait_for(&id, "finished", |s| s["state"] == "done")
        .await;
    assert_eq!(app.wanted(), Vec::<String>::new());

    // Once: an agent that is taken up again later is not finished by it.
    let record = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    common::direct::until("the exit is dealt with", || {
        let kept = std::fs::read_to_string(&record);
        !kept.is_ok_and(|kept| kept.contains("\"unread_exit\":true"))
    })
    .await;
}
