//! Not part of the suite: Core sends to a real collector, and every metric and every panel of the
//! dashboard is asked for in its Prometheus. `scripts/telemetry-real.sh` starts the collector of
//! `docs/telemetry/compose.yaml` and runs this.
//!
//! SWITCHYARD_TEST_OTLP=http://127.0.0.1:4318 SWITCHYARD_TEST_PROMETHEUS=http://127.0.0.1:9090 \
//!   cargo test -p switchyard-core --test telemetry_real -- --ignored --nocapture
//!
//! It takes a few minutes: Core sends once a minute. The tests share the collector, and each asks
//! only for the figures of its own installation.

mod common;
use common::direct::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Two sends and some room for a slow computer.
const WAIT: Duration = Duration::from_secs(200);

/// What one query has to answer, added up over its series.
#[derive(Debug, Clone, Copy)]
enum Want {
    Is(f64),
    Between(f64, f64),
}

impl Want {
    fn holds(self, found: &[f64]) -> bool {
        let sum: f64 = found.iter().sum();
        !found.is_empty()
            && match self {
                Want::Is(n) => (sum - n).abs() < 1e-9,
                Want::Between(low, high) => (low..=high).contains(&sum),
            }
    }
}

/// What `the_work` has to add up to: the series, its labels, and the value.
const EXPECTED: &[(&str, &str, Want)] = &[
    (
        "switchyard_agents",
        r#"agent="claude",state="waiting""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_agents",
        r#"agent="codex",state="waiting""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_agents",
        r#"agent="claude",state="failed""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_agents",
        r#"agent="claude",state="working""#,
        Want::Is(0.0),
    ),
    // Real time: at least the pauses of the work, and no more than a slow computer needs.
    (
        "switchyard_agent_time_seconds_total",
        r#"state="working""#,
        Want::Between(3.0, 600.0),
    ),
    (
        "switchyard_agent_time_seconds_total",
        r#"state="waiting""#,
        Want::Between(7.0, 900.0),
    ),
    (
        "switchyard_agent_time_seconds_total",
        r#"state="limit""#,
        Want::Between(1.0, 60.0),
    ),
    (
        "switchyard_wait_duration_seconds_count",
        r#"reason="terminal""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_wait_duration_seconds_count",
        r#"reason="question""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_wait_duration_seconds_count",
        r#"reason="your_turn""#,
        Want::Is(2.0),
    ),
    (
        "switchyard_wait_duration_seconds_count",
        r#"reason="interrupted""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_wait_duration_seconds_sum",
        r#"reason="terminal""#,
        Want::Between(3.0, 60.0),
    ),
    (
        "switchyard_wait_duration_seconds_sum",
        r#"reason="question""#,
        Want::Between(2.0, 60.0),
    ),
    (
        "switchyard_wait_duration_seconds_sum",
        r#"reason="your_turn""#,
        Want::Between(2.0, 60.0),
    ),
    (
        "switchyard_wait_duration_seconds_sum",
        r#"reason="interrupted""#,
        Want::Between(2.0, 60.0),
    ),
    (
        "switchyard_wait_duration_seconds_bucket",
        r#"reason="terminal",le=~"1|1[.]0""#,
        Want::Is(0.0),
    ),
    (
        "switchyard_wait_duration_seconds_bucket",
        r#"reason="terminal",le=~"60|60[.]0""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_turn_duration_seconds_count",
        r#"agent="claude",outcome="ok""#,
        Want::Is(3.0),
    ),
    (
        "switchyard_turn_duration_seconds_count",
        r#"agent="claude",outcome="error""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_turn_duration_seconds_count",
        r#"agent="claude",outcome="interrupted""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_turn_duration_seconds_count",
        r#"agent="codex",outcome="ok""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_turn_duration_seconds_sum",
        r#"agent="claude",outcome="ok""#,
        Want::Between(5.0, 60.0),
    ),
    (
        "switchyard_turn_duration_seconds_bucket",
        r#"agent="claude",outcome="ok",le=~"1|1[.]0""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_turn_duration_seconds_bucket",
        r#"agent="claude",outcome="ok",le=~"60|60[.]0""#,
        Want::Is(3.0),
    ),
    (
        "switchyard_turn_tool_calls_count",
        r#"agent="claude""#,
        Want::Is(5.0),
    ),
    (
        "switchyard_turn_tool_calls_sum",
        r#"agent="claude""#,
        Want::Is(4.0),
    ),
    (
        "switchyard_turn_tool_calls_bucket",
        r#"agent="claude",le=~"0|0[.]0""#,
        Want::Is(4.0),
    ),
    (
        "switchyard_tool_calls_total",
        r#"tool="Bash",failed="false""#,
        Want::Is(3.0),
    ),
    (
        "switchyard_tool_calls_total",
        r#"tool="Read",failed="true""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_subagents_total",
        r#"type="Explore""#,
        Want::Is(1.0),
    ),
    ("switchyard_failures_total", r#"kind="turn""#, Want::Is(1.0)),
    (
        "switchyard_failures_total",
        r#"kind="agent""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_limit_stops_total",
        r#"agent="claude""#,
        Want::Is(1.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="claude-fable-5-1",type="input""#,
        Want::Is(1000.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="claude-fable-5-1",type="output""#,
        Want::Is(500.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="claude-fable-5-1",type="cache_read""#,
        Want::Is(10000.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="claude-fable-5-1",type="cache_write""#,
        Want::Is(3000.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="gpt-5.1",type="input""#,
        Want::Is(1500.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="gpt-5.1",type="output""#,
        Want::Is(300.0),
    ),
    (
        "switchyard_tokens_total",
        r#"model="gpt-5.1",type="cache_read""#,
        Want::Is(500.0),
    ),
    // 1000 x $10, 500 x $50, 10000 x $0.25 and 3000 x $12.50 a million.
    (
        "switchyard_cost_total",
        r#"model="claude-fable-5-1""#,
        Want::Is(0.075),
    ),
    // 1500 x $1.25, 500 x $0.125 and 300 x $10 a million.
    (
        "switchyard_cost_total",
        r#"model="gpt-5.1""#,
        Want::Is(0.0049375),
    ),
    (
        "switchyard_limit_used_ratio",
        r#"agent="claude",window="five_hours""#,
        Want::Is(0.37),
    ),
];

/// Panels whose figures the work fixes, with their values from the smallest. They are asked for at
/// the time of the last send, where `increase()` has nothing to stretch.
const PANELS_EXACT: &[(&str, &[f64])] = &[
    ("Tool calls", &[4.0]),
    ("Tokens", &[16800.0]),
    ("Estimated cost", &[0.0799375]),
    ("Waits by reason", &[1.0, 1.0, 1.0, 2.0]),
    ("Turns by outcome", &[1.0, 1.0, 4.0]),
    ("Failed tool calls", &[1.0]),
    ("Subagents by type", &[1.0]),
    ("Failures by kind", &[1.0, 1.0]),
    ("Stops by a plan limit", &[1.0]),
];

struct Collector {
    otlp: String,
    prometheus: String,
    http: reqwest::Client,
}

impl Collector {
    fn from_env() -> Self {
        Self {
            otlp: std::env::var("SWITCHYARD_TEST_OTLP").expect("SWITCHYARD_TEST_OTLP"),
            prometheus: std::env::var("SWITCHYARD_TEST_PROMETHEUS")
                .expect("SWITCHYARD_TEST_PROMETHEUS"),
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
        }
    }

    /// The setting with this collector's address; sent anyway, whatever the computer says about
    /// the tools' own telemetry.
    fn settings(&self, on: bool, names: bool) -> Value {
        json!({"settings": {"telemetry": {"on": on, "endpoint": self.otlp,
            "names": {"agents": names, "repositories": names},
            "own": {"claude": "send", "codex": "send"}}}})
    }

    async fn get(&self, path: &str) -> Value {
        let url = format!("{}{path}", self.prometheus);
        let response = self.http.get(url).send().await.expect("Prometheus answers");
        let status = response.status();
        let body = response.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {body}");
        serde_json::from_str(&body).unwrap()
    }

    /// The values that an instant query answers, now or at `time`; none without a series.
    async fn values(&self, query: &str, time: Option<f64>) -> Vec<f64> {
        let time = time.map_or(String::new(), |t| format!("&time={t:.3}"));
        let answer = self
            .get(&format!("/api/v1/query?query={}{time}", encoded(query)))
            .await;
        answer["data"]["result"]
            .as_array()
            .unwrap_or_else(|| panic!("{query}: {answer}"))
            .iter()
            .filter_map(|series| series["value"][1].as_str()?.parse().ok())
            .collect()
    }

    /// The label sets of the series that match.
    async fn series(&self, selector: &str) -> Vec<serde_json::Map<String, Value>> {
        let path = format!("/api/v1/series?match%5B%5D={}", encoded(selector));
        let answer = self.get(&path).await;
        serde_json::from_value(answer["data"].clone()).unwrap()
    }

    /// The time of the newest send of an installation that Prometheus has.
    async fn last_send(&self, installation: &str) -> Option<f64> {
        let query =
            format!(r#"max(timestamp(switchyard_agents{{service_instance_id="{installation}"}}))"#);
        self.values(&query, None).await.first().copied()
    }
}

fn encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

#[tokio::test]
#[ignore = "needs a real collector: scripts/telemetry-real.sh"]
async fn test_is_answered_ok_by_the_real_collector() {
    let collector = Collector::from_env();
    let mut rig = rig().await;
    rig.ok("settings.save", collector.settings(false, false))
        .await;
    let tested = rig.ok("telemetry.test", json!({})).await;
    assert_eq!(tested["ok"], true, "{tested}");
    assert!(
        tested["answer"].as_str().unwrap().starts_with("200"),
        "{tested}"
    );
}

#[tokio::test]
#[ignore = "needs a real collector: scripts/telemetry-real.sh"]
async fn the_real_collector_takes_every_metric() {
    let collector = Collector::from_env();
    let (mut rig, installation) = switched_on(&collector).await;
    // Their terminals stay open to the end: a closed one would be an interruption.
    let _yards = the_work(&mut rig).await;

    let started = Instant::now();
    let first = loop {
        match wrong(&collector, &installation).await {
            Ok(at) => break at,
            Err(wrong) => assert!(
                started.elapsed() < WAIT,
                "after {WAIT:?}:\n{}\nstatus: {}",
                wrong.join("\n"),
                rig.ok("telemetry.status", json!({})).await
            ),
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    };

    // The next send says the same: nothing is counted again.
    next_send(&mut rig).await;
    let started = Instant::now();
    loop {
        let found = wrong(&collector, &installation).await;
        if matches!(found, Ok(at) if at > first) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "after the next send: {found:?}"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    // With the names on, the two rows of the dashboard have their figures too.
    rig.ok("settings.save", collector.settings(true, true))
        .await;
    let rows = panel_queries(&installation, true);
    let started = Instant::now();
    loop {
        let mut empty = Vec::new();
        for (title, query) in &rows {
            if !above_zero(&collector.values(query, None).await) {
                empty.push(format!("panel {title:?}: {query}"));
            }
        }
        if empty.is_empty() {
            break;
        }
        assert!(started.elapsed() < WAIT, "{}", empty.join("\n"));
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    let status = rig.ok("telemetry.status", json!({})).await;
    assert_eq!(status["state"], "ok", "{status}");
}

#[tokio::test]
#[ignore = "needs a real collector: scripts/telemetry-real.sh"]
async fn no_marker_reaches_prometheus() {
    let collector = Collector::from_env();
    let (mut rig, installation) = switched_on(&collector).await;

    let repo = git_repo(&rig.root, "marker-repository");
    let params = json!({"name": "marker-agent-name", "first_prompt": "marker-first-prompt",
        "workspace": {"kind": "worktree", "repo_path": repo, "branch": "feat/marker-branch"}});
    let id = id_of(&rig.ok("sessions.create", params).await);
    rig.wait_for(&id, "prepared", |s| s["state"] != "preparing")
        .await;
    let _yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "marker-prompt"}))
        .await;
    for tool in ["mcp__marker_server__marker_tool", "MarkerCustomTool"] {
        rig.event(
            &id,
            "PostToolUse",
            json!({"tool_name": tool, "tool_input": {"command": "marker-command",
                "file_path": "/tmp/marker-file"}}),
        )
        .await;
    }
    for event in ["SubagentStart", "SubagentStop"] {
        rig.event(&id, event, json!({"agent_type": "marker-subagent"}))
            .await;
    }
    rig.event(
        &id,
        "Notification",
        json!({"notification_type": "permission_prompt", "message": "marker-question"}),
    )
    .await;
    rig.event(&id, "PostToolUse", json!({"tool_name": "Bash"}))
        .await;
    rig.event(
        &id,
        "Stop",
        json!({"last_assistant_message": "marker-answer. Shall marker-ask go on?"}),
    )
    .await;

    let own = format!(r#"{{service_instance_id="{installation}"}}"#);
    let custom = format!(
        r#"count(switchyard_tool_calls_total{{service_instance_id="{installation}",tool="custom"}}) and count(switchyard_subagents_total{{service_instance_id="{installation}",type="custom"}})"#
    );
    let started = Instant::now();
    while collector.values(&custom, None).await.is_empty() {
        assert!(started.elapsed() < WAIT, "the custom names never arrived");
        tokio::time::sleep(Duration::from_secs(3)).await;
    }

    let mine = collector.series(&own).await;
    assert!(!mine.is_empty());
    let holds_custom = mine
        .iter()
        .any(|labels| labels.values().any(|v| v == "custom"));
    assert!(holds_custom, "{mine:?}");
    // Every label of every series, `target_info` among them.
    let all = collector.series(r#"{__name__=~".+"}"#).await;
    assert!(all.iter().any(|labels| labels["__name__"] == "target_info"));
    for labels in &all {
        for (label, value) in labels {
            let value = value.as_str().unwrap().to_lowercase();
            assert!(!value.contains("marker"), "{label} in {labels:?}");
        }
    }
}

/// A Core that sends to the collector, after its first send, and its installation's id. Tokens are
/// counted from the first send on, so the logs are written after it.
async fn switched_on(collector: &Collector) -> (Rig, String) {
    let mut rig = rig_with(|c| c.usage_interval = Duration::from_secs(2)).await;
    rig.ok("settings.save", collector.settings(true, false))
        .await;
    next_send(&mut rig).await;
    let preview = rig.ok("telemetry.preview", json!({})).await;
    let body: Value = serde_json::from_str(preview["body"].as_str().unwrap()).unwrap();
    let installation = body["resourceMetrics"][0]["resource"]["attributes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["key"] == "service.instance.id")
        .and_then(|a| a["value"]["stringValue"].as_str())
        .unwrap()
        .to_string();
    assert!(!installation.is_empty());
    (rig, installation)
}

/// Waits until `last_sent_at` moves.
async fn next_send(rig: &mut Rig) {
    let before = rig.ok("telemetry.status", json!({})).await["last_sent_at"].clone();
    let started = Instant::now();
    loop {
        let status = rig.ok("telemetry.status", json!({})).await;
        if !status["last_sent_at"].is_null() && status["last_sent_at"] != before {
            return;
        }
        assert!(started.elapsed() < WAIT, "nothing was sent: {status}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The time of the last send when Prometheus has every expected figure of it, else what differs.
async fn wrong(collector: &Collector, installation: &str) -> Result<f64, Vec<String>> {
    let Some(at) = collector.last_send(installation).await else {
        return Err(vec!["no send has arrived".into()]);
    };
    let mut wrong = Vec::new();
    for (series, labels, want) in EXPECTED {
        let query = format!(r#"{series}{{{labels},service_instance_id="{installation}"}}"#);
        let found = collector.values(&query, None).await;
        if !want.holds(&found) {
            wrong.push(format!("{series}{{{labels}}}: {want:?}, found {found:?}"));
        }
    }
    let panels = panel_queries(installation, false);
    for (title, query) in &panels {
        let found = collector.values(query, Some(at)).await;
        if !above_zero(&found) {
            wrong.push(format!("panel {title:?} shows nothing: {found:?}: {query}"));
        }
    }
    for (title, want) in PANELS_EXACT {
        let (_, query) = panels
            .iter()
            .find(|(t, _)| t == title)
            .unwrap_or_else(|| panic!("no panel {title:?}"));
        let mut found = collector.values(query, Some(at)).await;
        found.sort_by(f64::total_cmp);
        let same = found.len() == want.len()
            // The counts are rounded by their query; the money is not.
            && found.iter().zip(*want).all(|(a, b)| (a - b).abs() < 1e-9);
        if !same {
            wrong.push(format!("panel {title:?}: {want:?}, found {found:?}"));
        }
    }
    if wrong.is_empty() {
        Ok(at)
    } else {
        Err(wrong)
    }
}

fn above_zero(found: &[f64]) -> bool {
    found.iter().any(|v| v.is_finite() && *v > 0.0)
}

/// A fixed piece of work of three agents; gives the terminals that stay open.
async fn the_work(rig: &mut Rig) -> [Yard; 2] {
    let repo = git_repo(&rig.root, "sample-repo");
    let workspace = json!({"kind": "worktree", "repo_path": repo, "branch": "feat/sample"});
    let claude = id_of(&rig.create(workspace, json!({})).await);
    let claude_yard = claude_works(rig, &claude).await;
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let codex_yard = rig.yard(&codex).await;
    codex_works(rig, &codex).await;
    let failing = rig.scratch(json!({})).await;
    fails(rig, &failing).await;
    write_claude_log(&rig.cfg.home, &claude);
    [claude_yard, codex_yard]
}

/// Six turns: tools and a subagent, a wait of each reason, a limit, an interruption and a
/// terminal that is closed while it works.
async fn claude_works(rig: &mut Rig, id: &str) -> Yard {
    let pause = |seconds| tokio::time::sleep(Duration::from_secs(seconds));
    let prompt = json!({"prompt": "work"});
    let yard = rig.yard(id).await;

    // A wait in the terminal.
    rig.event(id, "UserPromptSubmit", prompt.clone()).await;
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
    pause(3).await;
    rig.event(id, "PostToolUse", json!({"tool_name": "Bash"}))
        .await;
    rig.event(id, "Stop", json!({"last_assistant_message": "Done."}))
        .await;
    // The owner's turn, then a question.
    pause(2).await;
    rig.event(id, "UserPromptSubmit", prompt.clone()).await;
    pause(2).await;
    rig.event(
        id,
        "Stop",
        json!({"last_assistant_message": "Shall I go on?"}),
    )
    .await;
    pause(2).await;
    // A turn that a limit ends. Waiting for the plan is no wait for the owner.
    rig.event(id, "UserPromptSubmit", prompt.clone()).await;
    rig.event(id, "StopFailure", json!({"error": "rate_limit"}))
        .await;
    let resets_at = chrono::Utc::now() + chrono::Duration::hours(2);
    rig.ok(
        "hook.status_line",
        json!({"session_id": id, "auto_continue": true, "rate_limits":
            {"five_hour": {"used_percentage": 37.0, "resets_at": resets_at.timestamp()}}}),
    )
    .await;
    pause(2).await;
    // A turn that the owner interrupts.
    rig.event(id, "UserPromptSubmit", prompt.clone()).await;
    rig.event(id, "Interrupt", json!({})).await;
    // The terminal is closed while the agent works.
    rig.event(id, "UserPromptSubmit", prompt.clone()).await;
    yard.close_terminal();
    yard.ended().await;
    pause(2).await;
    let yard = rig.yard(id).await;
    rig.event(id, "UserPromptSubmit", prompt).await;
    rig.event(id, "Stop", json!({"last_assistant_message": "Done."}))
        .await;
    // By now the stand-in CLI has left its empty log, which the test's replaces.
    pause(2).await;
    yard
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

/// An agent whose CLI ends with an error while it works.
async fn fails(rig: &mut Rig, session: &Value) {
    let id = id_of(session);
    let yard = rig.yard(&id).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "work"}))
        .await;
    let dir = Path::new(session["path"].as_str().unwrap()).join(".switchyard");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("exit"), "3").unwrap();
    rig.wait_for(&id, "failed", |s| s["state"] == "failed")
        .await;
    drop(yard);
}

/// A repository with one commit, in a folder of this name.
fn git_repo(root: &Path, name: &str) -> PathBuf {
    let repo = root.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["commit", "-q", "--allow-empty", "-m", "init"][..],
    ] {
        let status = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&repo)
            .env("HOME", root.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    repo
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

/// The queries of the dashboard with their variables filled in, for one installation, beside their
/// panels' titles: those in the folded rows, or all others.
fn panel_queries(installation: &str, in_rows: bool) -> Vec<(String, String)> {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/telemetry/grafana-dashboard.json");
    let dashboard: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mine = format!(r#"agent=~".*",service_instance_id="{installation}""#);
    let top = dashboard["panels"].as_array().unwrap().iter();
    let panels: Vec<&Value> = if in_rows {
        top.filter_map(|panel| panel["panels"].as_array())
            .flatten()
            .collect()
    } else {
        top.filter(|panel| panel["type"] != "row").collect()
    };
    let mut queries = Vec::new();
    for panel in panels {
        for target in panel["targets"].as_array().unwrap() {
            let query = target["expr"].as_str().unwrap();
            assert!(query.contains(r#"agent=~"$agent""#), "{query}");
            let query = query
                .replace(r#"agent=~"$agent""#, &mine)
                .replace("$__rate_interval", "4m")
                .replace("$__range", "15m");
            queries.push((panel["title"].as_str().unwrap().to_string(), query));
        }
    }
    assert!(!queries.is_empty());
    queries
}
