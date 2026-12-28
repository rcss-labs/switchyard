//! The sender of telemetry, its status, `telemetry.test` and the preview, with a stand-in for
//! the collector. Core's clock is moved instead of waiting for a minute.

mod common;
use chrono::{DateTime, TimeDelta, Utc};
use common::collector::Collector;
use common::direct::{rig, until, Rig};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};
use switchyard_proto::TokenUsage;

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
    collector.answer(200, "");
    let tested = r.ok("telemetry.test", json!({})).await;
    assert_eq!(tested, json!({"ok": true, "answer": "200"}));
    let sent = collector.requests();
    assert_eq!(sent.len(), 3);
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
    let long = format!(
        "a\u{1b}[31m\n\u{202e}\u{200b}\u{2066}\u{feff}b{}",
        "x".repeat(100_000)
    );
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

    // A sentence of the collector's own ends once.
    collector.answer(400, "bad point. ");
    forward(&r, 61);
    status_when(&mut r, "one full stop", |s| {
        s["problem"] == "The collector did not accept the data: bad point."
    })
    .await;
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

/// The values of `metric` of the points that have all of `with`.
fn values(body: &str, metric: &str, with: &[(&str, &str)]) -> Vec<String> {
    let body: Value = serde_json::from_str(body).unwrap();
    let metrics = body["resourceMetrics"][0]["scopeMetrics"][0]["metrics"].as_array();
    let mut found = Vec::new();
    for one in metrics.into_iter().flatten() {
        if one["name"] != metric {
            continue;
        }
        let data = one.get("sum").or_else(|| one.get("gauge")).unwrap();
        for point in data["dataPoints"].as_array().unwrap() {
            let attributes = point["attributes"].as_array().unwrap();
            let has = |(key, value): &(&str, &str)| {
                attributes
                    .iter()
                    .any(|a| a["key"] == *key && a["value"]["stringValue"] == *value)
            };
            if with.iter().all(has) {
                let number = point.get("asInt").or_else(|| point.get("asDouble"));
                found.push(match number.unwrap() {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                });
            }
        }
    }
    found
}

/// The input tokens of Claude Code's agents in a request.
fn input(body: &str) -> Vec<String> {
    let with = [("agent", "claude"), ("type", "input")];
    values(body, "switchyard.tokens", &with)
}

fn usage(input: u64) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        output_tokens: 1,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        estimated_cost_usd: 0.5,
        unpriced_models: Vec::new(),
    }
}

/// What the agent has used by now, as the reader of the tools' logs stores it.
fn used(r: &Rig, agent: &Value, tokens: u64) {
    let day = Utc::now().date_naive();
    r.store()
        .set_usage_total(
            agent["id"].as_str().unwrap(),
            switchyard_proto::AgentKind::Claude,
            day,
            &usage(tokens),
        )
        .unwrap();
}

fn counted_file(r: &Rig) -> String {
    std::fs::read_to_string(r.cfg.data_dir.join("telemetry.json")).unwrap_or_default()
}

async fn saved(r: &Rig, what: &str) {
    until(what, || counted_file(r).contains(what)).await;
}

/// Waits a minute and gives the request that follows.
async fn next_send(r: &Rig, collector: &Collector) -> String {
    let before = collector.requests().len();
    forward(r, 61);
    sends(collector, before + 1).await;
    collector.requests()[before].body.clone()
}

#[tokio::test]
async fn tokens_the_collector_did_not_take_are_sent_after_a_restart() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    let agent = r.scratch(json!({})).await;
    used(&r, &agent, 7);
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    // The first look counts nothing and is saved at once.
    saved(&r, "\"input\":7").await;

    collector.answer(503, "");
    used(&r, &agent, 107);
    assert_eq!(input(&next_send(&r, &collector).await), ["100"]);
    status_when(&mut r, "waiting", |s| s["state"] == "waiting").await;
    assert!(counted_file(&r).contains("\"input\":7"));

    r.stop_core().await;
    collector.answer(200, "{}");
    let before = collector.requests().len();
    r.start_core().await;
    sends(&collector, before + 1).await;
    assert_eq!(input(&collector.requests()[before].body), ["100"]);
    saved(&r, "\"input\":107").await;

    // Taken by the collector, so not sent again.
    r.stop_core().await;
    let before = collector.requests().len();
    r.start_core().await;
    sends(&collector, before + 1).await;
    assert!(input(&collector.requests()[before].body).is_empty());
}

#[tokio::test]
async fn tokens_of_the_time_off_are_not_counted() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    let agent = r.scratch(json!({})).await;
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    saved(&r, "counted").await;
    used(&r, &agent, 100);
    assert_eq!(input(&next_send(&r, &collector).await), ["100"]);
    saved(&r, "\"input\":100").await;

    save(&mut r, false, &collector.url).await;
    tokio::time::sleep(THREE_TICKS).await;
    used(&r, &agent, 150);
    let file = counted_file(&r);
    let preview = r.ok("telemetry.preview", json!({})).await;
    assert_eq!(input(preview["body"].as_str().unwrap()), ["100"]);
    assert_eq!(counted_file(&r), file);

    let before = collector.requests().len();
    save(&mut r, true, &collector.url).await;
    sends(&collector, before + 1).await;
    assert_eq!(input(&collector.requests()[before].body), ["100"]);
    saved(&r, "\"input\":150").await;
    used(&r, &agent, 170);
    assert_eq!(input(&next_send(&r, &collector).await), ["120"]);

    // Also when Core is started again while the switch is off.
    saved(&r, "\"input\":170").await;
    save(&mut r, false, &collector.url).await;
    r.stop_core().await;
    r.start_core().await;
    used(&r, &agent, 300);
    let before = collector.requests().len();
    save(&mut r, true, &collector.url).await;
    sends(&collector, before + 1).await;
    assert!(input(&collector.requests()[before].body).is_empty());
}

#[tokio::test]
async fn the_preview_shows_the_next_request_and_changes_nothing() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    let agent = r.scratch(json!({})).await;
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    saved(&r, "counted").await;
    used(&r, &agent, 40);
    let file = counted_file(&r);
    for _ in 0..2 {
        let preview = r.ok("telemetry.preview", json!({})).await;
        let body = preview["body"].as_str().unwrap();
        assert_eq!(input(body), ["40"]);
        let agents = values(body, "switchyard.agents", &[("agent", "claude")]);
        assert!(agents.contains(&"1".to_string()), "{body}");
    }
    assert_eq!(counted_file(&r), file);
    assert_eq!(collector.requests().len(), 1);
    assert_eq!(input(&next_send(&r, &collector).await), ["40"]);
}

#[tokio::test]
async fn a_changed_address_shows_nothing_of_the_old_ones_answers() {
    let old = Collector::start().await;
    let new = Collector::start().await;
    new.answer(401, "");
    let mut r = rig().await;
    save(&mut r, true, &old.url).await;
    status_when(&mut r, "answered", |s| s["last_answer"] == "200").await;
    old.never_answer();
    forward(&r, 61);
    sends(&old, 2).await;
    save(&mut r, true, &new.url).await;
    let now = status(&mut r).await;
    assert_eq!(now["state"], "ok");
    assert_eq!(now["figures"], 0);
    assert!(now.get("last_answer").is_none() && now.get("last_sent_at").is_none());
    // The send to the old one is given up after 10 seconds; only then comes the new one's.
    let began = Instant::now();
    while status(&mut r).await["state"] != "problem" {
        assert!(began.elapsed() < Duration::from_secs(20), "never refused");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let refused = status(&mut r).await;
    assert_eq!(refused["last_answer"], "401");
    assert_eq!(new.requests().len(), 1);
}

#[tokio::test]
async fn more_than_a_megabyte_is_not_posted() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    let agent = r.scratch(json!({})).await;
    save(&mut r, true, &collector.url).await;
    sends(&collector, 1).await;
    saved(&r, "counted").await;
    let models: BTreeMap<String, TokenUsage> = (0..1500)
        .map(|n| (format!("model-{n:0>90}"), usage(1)))
        .collect();
    let day = Utc::now().date_naive();
    r.store()
        .set_usage_day(
            agent["id"].as_str().unwrap(),
            switchyard_proto::AgentKind::Claude,
            day,
            &usage(1500),
            &models,
        )
        .unwrap();
    forward(&r, 61);
    let status = status_when(&mut r, "too much", |s| s["state"] == "problem").await;
    assert_eq!(
        status["problem"],
        "There are too many figures to send: more than 1 MB."
    );
    assert!(status["next_try_at"].is_string());
    assert_eq!(collector.requests().len(), 1);
}

#[tokio::test]
async fn a_count_that_cannot_be_saved_is_a_problem_the_status_shows() {
    let collector = Collector::start().await;
    let mut r = rig().await;
    std::fs::create_dir_all(r.cfg.data_dir.join("telemetry.json/in-the-way")).unwrap();
    save(&mut r, true, &collector.url).await;
    let status = status_when(&mut r, "not saved", |s| s["state"] == "problem").await;
    assert_eq!(
        status["problem"],
        "Switchyard cannot save telemetry.json; after a restart tokens could be counted wrongly."
    );
}
