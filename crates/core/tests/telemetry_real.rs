//! Not part of the suite: Core sends to a real collector, and every metric and every panel of the
//! dashboard is asked for in its Prometheus. `scripts/telemetry-real.sh` starts the collector of
//! `docs/telemetry/compose.yaml` and runs this.
//!
//! SWITCHYARD_TEST_OTLP=http://127.0.0.1:4318 SWITCHYARD_TEST_PROMETHEUS=http://127.0.0.1:9090 \
//!   cargo test -p switchyard-core --test telemetry_real -- --ignored --nocapture
//!
//! It takes a few minutes: Core sends once a minute. The collector has to be a fresh one, since
//! the expected figures are those of this run alone.

mod common;
use common::direct::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Two sends and some room for a slow computer.
const WAIT: Duration = Duration::from_secs(300);

/// What one query has to answer.
#[derive(Debug, Clone, Copy)]
enum Want {
    Is(f64),
    AtLeast(f64),
    Above(f64),
}

impl Want {
    fn holds(self, value: f64) -> bool {
        match self {
            Want::Is(n) => (value - n).abs() < 1e-9,
            Want::AtLeast(n) => value >= n,
            Want::Above(n) => value > n,
        }
    }
}

/// Every metric of the spec's table, with what the events below must have added up to.
const EXPECTED: &[(&str, Want)] = &[
    ("sum(switchyard_agents)", Want::AtLeast(2.0)),
    (
        r#"sum(switchyard_agent_time_seconds_total{state="working"})"#,
        Want::Above(0.0),
    ),
    (
        r#"sum(switchyard_agent_time_seconds_total{state="waiting"})"#,
        Want::AtLeast(2.0),
    ),
    (
        r#"sum(switchyard_wait_duration_seconds_count{agent="claude",reason="terminal"})"#,
        Want::AtLeast(1.0),
    ),
    (
        r#"sum(switchyard_turn_duration_seconds_count{agent="claude",outcome="ok"})"#,
        Want::Is(1.0),
    ),
    (
        r#"sum(switchyard_turn_duration_seconds_count{agent="claude",outcome="error"})"#,
        Want::Is(1.0),
    ),
    (
        r#"sum(switchyard_turn_duration_seconds_count{agent="codex",outcome="ok"})"#,
        Want::Is(1.0),
    ),
    (
        r#"sum(switchyard_turn_tool_calls_count{agent="claude"})"#,
        Want::Is(2.0),
    ),
    (
        r#"sum(switchyard_turn_tool_calls_sum{agent="claude"})"#,
        Want::Is(4.0),
    ),
    (
        r#"sum(switchyard_tool_calls_total{tool="Bash",failed="false"})"#,
        Want::Is(3.0),
    ),
    (
        r#"sum(switchyard_tool_calls_total{tool="Read",failed="true"})"#,
        Want::Is(1.0),
    ),
    (
        r#"sum(switchyard_subagents_total{type="Explore"})"#,
        Want::Is(1.0),
    ),
    (
        r#"sum(switchyard_failures_total{kind="turn"})"#,
        Want::Is(1.0),
    ),
    ("sum(switchyard_limit_stops_total)", Want::Is(1.0)),
    (
        r#"sum(switchyard_tokens_total{agent="claude",type="input"})"#,
        Want::Is(1000.0),
    ),
    (
        r#"sum(switchyard_tokens_total{agent="claude",type="output"})"#,
        Want::Is(500.0),
    ),
    (
        r#"sum(switchyard_tokens_total{agent="claude",type="cache_read"})"#,
        Want::Is(10000.0),
    ),
    (
        r#"sum(switchyard_tokens_total{agent="claude",type="cache_write"})"#,
        Want::Is(3000.0),
    ),
    (
        r#"sum(switchyard_tokens_total{agent="codex",type="input"})"#,
        Want::Is(1500.0),
    ),
    (
        r#"sum(switchyard_tokens_total{agent="codex",type="output"})"#,
        Want::Is(300.0),
    ),
    (
        r#"sum(switchyard_tokens_total{agent="codex",type="cache_read"})"#,
        Want::Is(500.0),
    ),
    (
        r#"sum(switchyard_cost_total{agent="claude"})"#,
        Want::Above(0.0),
    ),
    (
        r#"sum(switchyard_cost_total{agent="codex"})"#,
        Want::Above(0.0),
    ),
    (
        r#"max(switchyard_limit_used_ratio{agent="claude"})"#,
        Want::Is(0.37),
    ),
];

#[tokio::test]
#[ignore = "needs a real collector: scripts/telemetry-real.sh"]
async fn a_real_collector_gets_every_metric_and_every_panel_has_a_row() {
    let otlp = std::env::var("SWITCHYARD_TEST_OTLP").expect("SWITCHYARD_TEST_OTLP");
    let prometheus =
        std::env::var("SWITCHYARD_TEST_PROMETHEUS").expect("SWITCHYARD_TEST_PROMETHEUS");
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let mut rig = rig_with(|c| c.usage_interval = Duration::from_secs(2)).await;
    // Sent anyway: whatever the computer says about the tools' own telemetry.
    rig.ok(
        "settings.save",
        json!({"settings": {"telemetry": {"on": true, "endpoint": otlp,
            "own": {"claude": "send", "codex": "send"}}}}),
    )
    .await;
    let tested = rig.ok("telemetry.test", json!({})).await;
    assert_eq!(tested["ok"], true, "{tested}");
    // Tokens are counted from the first send on, so the logs are written after it.
    first_send(&mut rig).await;

    let claude = id_of(&rig.scratch(json!({})).await);
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let _claude_yard = rig.yard(&claude).await;
    let _codex_yard = rig.yard(&codex).await;
    claude_works(&mut rig, &claude).await;
    codex_works(&mut rig, &codex).await;
    write_claude_log(&rig.cfg.home, &claude);

    let started = Instant::now();
    let panels = panel_queries();
    loop {
        let mut wrong = Vec::new();
        for (query, want) in EXPECTED {
            let found = values(&http, &prometheus, query).await;
            if !found.iter().any(|v| want.holds(*v)) {
                wrong.push(format!("{query}: {want:?}, found {found:?}"));
            }
        }
        for (title, query) in &panels {
            let found = values(&http, &prometheus, query).await;
            if !found.iter().any(|v| v.is_finite()) {
                wrong.push(format!("panel {title:?} has no row: {query}"));
            }
        }
        if wrong.is_empty() {
            break;
        }
        assert!(
            started.elapsed() < WAIT,
            "after {WAIT:?}:\n{}\nstatus: {}",
            wrong.join("\n"),
            rig.ok("telemetry.status", json!({})).await
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    // No name was switched on.
    let named = values(
        &http,
        &prometheus,
        r#"count({__name__=~"switchyard.*",agent_name!=""}) or count({__name__=~"switchyard.*",repository!=""})"#,
    )
    .await;
    assert!(named.is_empty(), "series with names: {named:?}");
    let status = rig.ok("telemetry.status", json!({})).await;
    assert_eq!(status["state"], "ok", "{status}");
    println!(
        "{} metrics and {} panel queries answered, {}",
        EXPECTED.len(),
        panels.len(),
        status
    );
}

async fn first_send(rig: &mut Rig) {
    let started = Instant::now();
    loop {
        let status = rig.ok("telemetry.status", json!({})).await;
        if status.get("last_sent_at").is_some() {
            return;
        }
        assert!(started.elapsed() < WAIT, "nothing was sent: {status}");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// A turn with tools, a subagent and a wait for the owner, then one that a limit ends.
async fn claude_works(rig: &mut Rig, id: &str) {
    rig.event(id, "UserPromptSubmit", json!({"prompt": "work"}))
        .await;
    for tool in ["Bash", "Bash"] {
        rig.event(id, "PostToolUse", json!({"tool_name": tool}))
            .await;
    }
    rig.event(id, "PostToolUseFailure", json!({"tool_name": "Read"}))
        .await;
    for event in ["SubagentStart", "SubagentStop"] {
        rig.event(id, event, json!({"agent_type": "Explore"})).await;
    }
    rig.event(
        id,
        "Notification",
        json!({"notification_type": "permission_prompt", "message": "may I?"}),
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    rig.event(id, "PostToolUse", json!({"tool_name": "Bash"}))
        .await;
    rig.event(id, "Stop", json!({"last_assistant_message": "Done."}))
        .await;

    rig.event(id, "UserPromptSubmit", json!({"prompt": "again"}))
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    rig.event(id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let resets_at = chrono::Utc::now() + chrono::Duration::hours(2);
    rig.ok(
        "hook.status_line",
        json!({"session_id": id, "auto_continue": true, "rate_limits":
            {"five_hour": {"used_percentage": 37.0, "resets_at": resets_at.timestamp()}}}),
    )
    .await;
}

/// One turn, and the log that says what it used.
async fn codex_works(rig: &mut Rig, id: &str) {
    const CONVERSATION: &str = "0199c0de-0000-7000-8000-00000000c0de";
    rig.event(
        id,
        "UserPromptSubmit",
        json!({"session_id": CONVERSATION, "prompt": "work"}),
    )
    .await;
    // Core may have named the conversation itself at the start.
    let conversation = rig.session(id).await["conversation_id"]
        .as_str()
        .unwrap_or(CONVERSATION)
        .to_string();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let now = chrono::Utc::now().to_rfc3339();
    let dir = rig.cfg.home.join(".codex/sessions/2026/01/02");
    std::fs::create_dir_all(&dir).unwrap();
    let lines = [
        json!({"type": "turn_context", "timestamp": now, "payload": {"model": "gpt-5.1"}}),
        json!({"type": "event_msg", "timestamp": now, "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": 2000, "cached_input_tokens": 500,
                "output_tokens": 300},
            "last_token_usage": {"input_tokens": 2000}}}}),
    ];
    write_lines(
        &dir.join(format!("rollout-2026-01-02T03-04-05-{conversation}.jsonl")),
        &lines,
    );
    rig.event(id, "Stop", json!({"last_assistant_message": "Done."}))
        .await;
}

fn write_claude_log(home: &Path, id: &str) {
    // Where the stand-in CLI left its own.
    let dir = home.join(".claude/projects/fake");
    std::fs::create_dir_all(&dir).unwrap();
    let line = json!({"type": "assistant", "timestamp": chrono::Utc::now().to_rfc3339(),
        "requestId": "r1", "message": {"id": "m1", "model": "claude-fable-5-1",
            "usage": {"input_tokens": 1000, "output_tokens": 500,
                "cache_read_input_tokens": 10000, "cache_creation_input_tokens": 3000}}});
    write_lines(&dir.join(format!("{id}.jsonl")), &[line]);
}

fn write_lines(path: &Path, lines: &[Value]) {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(path, text).unwrap();
}

/// Every query of the dashboard, with its variables filled in, beside its panel's title.
fn panel_queries() -> Vec<(String, String)> {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/telemetry/grafana-dashboard.json");
    let dashboard: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut queries = Vec::new();
    for panel in dashboard["panels"].as_array().unwrap() {
        for target in panel["targets"].as_array().unwrap() {
            let query = target["expr"]
                .as_str()
                .unwrap()
                .replace("$__rate_interval", "4m")
                .replace("$__range", "15m")
                .replace("$agent", ".*");
            queries.push((panel["title"].as_str().unwrap().to_string(), query));
        }
    }
    assert!(!queries.is_empty());
    queries
}

/// The values that an instant query answers; none when it answers no series.
async fn values(http: &reqwest::Client, prometheus: &str, query: &str) -> Vec<f64> {
    let encoded: String = query.bytes().map(|byte| format!("%{byte:02X}")).collect();
    let url = format!("{prometheus}/api/v1/query?query={encoded}");
    let response = http.get(url).send().await.expect("Prometheus answers");
    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(status.is_success(), "{query}: {status} {body}");
    let answer: Value = serde_json::from_str(&body).unwrap();
    answer["data"]["result"]
        .as_array()
        .unwrap_or_else(|| panic!("{query}: {body}"))
        .iter()
        .filter_map(|series| series["value"][1].as_str()?.parse().ok())
        .collect()
}
