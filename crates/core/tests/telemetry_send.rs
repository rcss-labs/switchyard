//! The sender of telemetry, its status, `telemetry.test` and the preview, with a stand-in for
//! the collector. Core's clock is moved instead of waiting for a minute.

mod common;
use chrono::{DateTime, TimeDelta, Utc};
use common::collector::Collector;
use common::direct::{rig, until, Rig};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

/// Longer than the sender's tick, so that what would happen has happened.
const THREE_TICKS: Duration = Duration::from_millis(3200);
const NOT_ALLOWED: &str = "Use https, or http to this computer.";

async fn save(r: &mut Rig, on: bool, endpoint: &str) {
    let telemetry = json!({"on": on, "endpoint": endpoint});
    r.ok(
        "settings.save",
        json!({"settings": {"telemetry": telemetry}}),
    )
    .await;
}

async fn status(r: &mut Rig) -> Value {
    r.ok("telemetry.status", json!({})).await
}

/// Waits for a status, which Core sets a moment after the collector has the request.
async fn status_when(r: &mut Rig, what: &str, check: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..200 {
        let status = status(r).await;
        if check(&status) {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never {what}: {}", status(r).await);
}

fn forward(r: &Rig, seconds: i64) {
    r.cfg.clock_ahead.fetch_add(seconds, Ordering::SeqCst);
}

async fn sends(collector: &Collector, n: usize) {
    until("the collector is sent to", || {
        collector.requests().len() >= n
    })
    .await;
}

/// How long from Core's now to the next try.
fn next_in(ahead: &AtomicI64, status: &Value) -> TimeDelta {
    let next: DateTime<Utc> = status["next_try_at"].as_str().unwrap().parse().unwrap();
    next - Utc::now() - TimeDelta::seconds(ahead.load(Ordering::SeqCst))
}

fn about(left: TimeDelta, seconds: i64) -> bool {
    (seconds - 10..=seconds).contains(&left.num_seconds())
}

#[tokio::test]
async fn on_sends_to_v1_metrics_within_a_tick() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    let asked = Instant::now();
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    assert!(asked.elapsed() < Duration::from_secs(5));
    let sent = &collector.requests()[0];
    assert_eq!(sent.line, "POST /v1/metrics HTTP/1.1");
    assert!(sent.headers.contains("content-type: application/json"));

    let status = status_when(&mut r, "sent", |s| s["last_answer"] == "200").await;
    assert_eq!(status["state"], "ok");
    assert!(status["last_sent_at"].is_string());
    assert!(status.get("problem").is_none() && status.get("next_try_at").is_none());
    assert_eq!(status["tools"][0]["agent"], "claude");
    assert_eq!(status["tools"][1]["agent"], "codex");

    // Once a minute, not once a tick.
    tokio::time::sleep(THREE_TICKS).await;
    assert_eq!(collector.requests().len(), 1);
    forward(&r, 61);
    sends(&collector, 2).await;
}

#[tokio::test]
async fn off_opens_no_connection() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    save(&mut r, false, &collector.url).await;
    tokio::time::sleep(THREE_TICKS).await;
    forward(&r, 120);
    tokio::time::sleep(THREE_TICKS).await;
    assert_eq!(collector.connections(), 0);
    assert!(!r.cfg.data_dir.join("telemetry.json").exists());
    assert_eq!(status(&mut r).await["state"], "off");
}

#[tokio::test]
async fn the_pace_doubles_and_a_success_resets_it() {
    let collector = Collector::start().await;
    collector.answer(503, "");
    let mut r = rig().await;
    let ahead = r.cfg.clock_ahead.clone();
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    let status = status_when(&mut r, "waiting", |s| s["state"] == "waiting").await;
    assert!(about(next_in(&ahead, &status), 60), "{status}");
    let problem = status["problem"].as_str().unwrap();
    assert!(
        problem.starts_with("The collector does not answer. The figures are kept; next try "),
        "{problem}"
    );

    forward(&r, 61);
    sends(&collector, 2).await;
    status_when(&mut r, "slower", |s| about(next_in(&ahead, s), 120)).await;
    // Not before its time.
    forward(&r, 61);
    tokio::time::sleep(THREE_TICKS).await;
    assert_eq!(collector.requests().len(), 2);

    collector.answer(200, "{}");
    forward(&r, 60);
    sends(&collector, 3).await;
    let status = status_when(&mut r, "ok", |s| s["state"] == "ok").await;
    assert!(status.get("problem").is_none() && status.get("next_try_at").is_none());

    collector.answer(503, "");
    forward(&r, 61);
    sends(&collector, 4).await;
    status_when(&mut r, "a minute again", |s| {
        s["state"] == "waiting" && about(next_in(&ahead, s), 60)
    })
    .await;
}

#[tokio::test]
async fn retry_after_is_kept_and_capped() {
    let collector = Collector::start().await;
    collector.answer_with(429, &[("retry-after", "300")], "");
    let mut r = rig().await;
    let ahead = r.cfg.clock_ahead.clone();
    save(&mut r, true, &collector.url).await;
    let status = status_when(&mut r, "waiting", |s| s["state"] == "waiting").await;
    assert!(about(next_in(&ahead, &status), 300), "{status}");
    assert!(status["problem"]
        .as_str()
        .unwrap()
        .starts_with("The collector asks to slow down. Next try "));

    collector.answer_with(429, &[("retry-after", "86400")], "");
    forward(&r, 301);
    sends(&collector, 2).await;
    status_when(&mut r, "capped", |s| about(next_in(&ahead, s), 600)).await;
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let first = Collector::start().await;
    let second = Collector::start().await;
    let there = format!("{}/v1/metrics", second.url);
    first.answer_with(302, &[("location", there.as_str())], "");
    let mut r = rig().await;
    save(&mut r, true, &first.url).await;
    status_when(&mut r, "refused", |s| s["state"] == "problem").await;
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested["ok"], false);
    assert_eq!(second.connections(), 0);
}

#[tokio::test]
async fn a_partial_success_is_not_sent_again() {
    let collector = Collector::start().await;
    collector.answer(
        200,
        r#"{"partialSuccess":{"rejectedDataPoints":"3","errorMessage":"too old"}}"#,
    );
    let mut r = rig().await;
    save(&mut r, true, &collector.url).await;
    let status = status_when(&mut r, "told", |s| s.get("problem").is_some()).await;
    assert_eq!(status["state"], "ok");
    let problem = status["problem"].as_str().unwrap();
    assert!(
        problem.starts_with("The collector dropped 3 of "),
        "{problem}"
    );
    assert!(problem.ends_with(" figures: too old."), "{problem}");
    tokio::time::sleep(THREE_TICKS).await;
    assert_eq!(collector.requests().len(), 1);
}

#[tokio::test]
async fn a_collector_that_never_answers_is_given_up_after_ten_seconds() {
    let collector = Collector::start().await;
    collector.never_answer();
    let mut r = rig().await;
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    let asked = Instant::now();
    // While that send waits, the status is answered and Test is its own request.
    status(&mut r).await;
    assert!(asked.elapsed() < Duration::from_secs(2));
    let tested = r.ok("telemetry.test", json!({})).await;
    assert!(asked.elapsed() >= Duration::from_secs(9));
    assert!(asked.elapsed() < Duration::from_secs(20));
    assert_eq!(tested["ok"], false);
    assert_eq!(tested["answer"], "No answer within 10 seconds.");
    status_when(&mut r, "waiting", |s| s["state"] == "waiting").await;
}

#[tokio::test]
async fn the_preview_sends_nothing_and_works_while_off() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    save(&mut r, false, &collector.url).await;
    let preview = r.ok("telemetry.preview", json!({})).await;
    assert_eq!(preview["path"], "/v1/metrics");
    assert!(preview["body"].is_string());
    assert_eq!(collector.connections(), 0);
    assert!(!r.cfg.data_dir.join("telemetry.json").exists());
}

#[tokio::test]
async fn test_says_what_the_collector_answered() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    save(&mut r, false, &collector.url).await;
    collector.answer(200, "{}");
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested, json!({"ok": true, "answer": "200 {}"}));
    collector.answer(401, "who are you");
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested, json!({"ok": false, "answer": "401 who are you"}));
    let sent = collector.requests();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].line, "POST /v1/metrics HTTP/1.1");
    assert_eq!(sent[0].body, r#"{"resourceMetrics":[]}"#);

    // Nobody listens there.
    save(&mut r, false, "http://127.0.0.1:1").await;
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(
        tested,
        json!({"ok": false, "answer": "No connection to the collector."})
    );
}

#[tokio::test]
async fn the_collectors_text_is_cut_and_plain() {
    let collector = Collector::start().await;
    let long = format!("a\u{1b}[31m\nb{}", "x".repeat(100_000));
    collector.answer(400, &long);
    let mut r = rig().await;
    save(&mut r, true, &collector.url).await;
    let status = status_when(&mut r, "refused", |s| s["state"] == "problem").await;
    let text = format!("a[31mb{}", "x".repeat(194));
    assert_eq!(
        status["problem"],
        format!("The collector did not accept the data: {text}.")
    );
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested["answer"], format!("400 {text}"));
}

#[tokio::test]
async fn a_changed_address_is_used_at_the_next_send() {
    let old = Collector::start().await;
    old.answer(503, "");
    let new = Collector::start().await;
    let mut r = rig().await;
    save(&mut r, true, &old.url).await;
    status_when(&mut r, "waiting", |s| s["state"] == "waiting").await;
    // At once: the slower pace was the old address's.
    save(&mut r, true, &new.url).await;
    sends(&new, 1).await;
    status_when(&mut r, "ok", |s| {
        s["state"] == "ok" && s.get("next_try_at").is_none()
    })
    .await;
    assert_eq!(old.requests().len(), 1);
}

#[tokio::test]
async fn an_address_reqwest_cannot_read_is_not_allowed() {
    let mut r = rig().await;
    save(&mut r, true, "https://999.1.1.1").await;
    let status = status_when(&mut r, "refused", |s| s["state"] == "problem").await;
    assert_eq!(status["problem"], NOT_ALLOWED);
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested, json!({"ok": false, "answer": NOT_ALLOWED}));
}

#[tokio::test]
async fn a_stored_address_that_is_not_allowed_is_never_connected_to() {
    let mut r = rig().await;
    // As a stored setting of another version, or one saved while the switch was off.
    let store = r.store();
    let mut settings = store.get_settings().unwrap().unwrap();
    settings.telemetry.on = true;
    settings.telemetry.endpoint = "http://example.com".into();
    store.put_settings(&settings).unwrap();
    let status = status_when(&mut r, "refused", |s| s["state"] == "problem").await;
    assert_eq!(status["problem"], NOT_ALLOWED);
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested, json!({"ok": false, "answer": NOT_ALLOWED}));
    let preview = r.ok("telemetry.preview", json!({})).await;
    assert_eq!(preview["path"], "/v1/metrics");
}
