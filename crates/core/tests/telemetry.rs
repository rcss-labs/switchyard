//! Telemetry as a whole: a real Core, agents that report through hooks and logs, and a stand-in
//! for the owner's collector. What leaves is read where it arrives.
//!
//! A test makes Core send by saving a setting that differs (the address gets a new path), which
//! by the design sends at once; no test waits for the 60 seconds.

mod common;

use common::direct::{id_of, rig, rig_with, RemoteHost, Rig, Yard};
use common::PATIENCE;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

// ---- the stand-in collector ----

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Ok,
    /// Answers with this status.
    Status(u16),
    /// Accepts, reads and never answers.
    Hang,
}

#[derive(Clone)]
struct Received {
    head: String,
    path: String,
    body: String,
}

#[derive(Default)]
struct Kept {
    mode: Mutex<Mode>,
    connections: Mutex<usize>,
    requests: Mutex<Vec<Received>>,
}

struct Collector {
    port: u16,
    kept: Arc<Kept>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Collector {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Collector {
    async fn start() -> Collector {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let kept = Arc::new(Kept::default());
        let task = tokio::spawn({
            let kept = kept.clone();
            async move {
                while let Ok((stream, _)) = listener.accept().await {
                    *kept.connections.lock().unwrap() += 1;
                    tokio::spawn(serve(stream, kept.clone()));
                }
            }
        });
        Collector { port, kept, task }
    }

    fn set(&self, mode: Mode) {
        *self.kept.mode.lock().unwrap() = mode;
    }

    fn connections(&self) -> usize {
        *self.kept.connections.lock().unwrap()
    }

    fn requests(&self) -> Vec<Received> {
        self.kept.requests.lock().unwrap().clone()
    }

    async fn at_path(&self, path: &str) -> Received {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
            if let Some(r) = self.requests().into_iter().find(|r| r.path == path) {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let seen: Vec<String> = self.requests().into_iter().map(|r| r.path).collect();
        panic!("nothing was sent to {path}; seen: {seen:?}");
    }
}

async fn serve(mut stream: TcpStream, kept: Arc<Kept>) {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    let (head, length, start) = loop {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&bytes[..at]).into_owned();
            let length = head
                .lines()
                .find_map(|l| {
                    let (name, value) = l.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            break (head, length, at + 4);
        }
    };
    while bytes.len() < start + length {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    let path = head.split_whitespace().nth(1).unwrap_or_default().into();
    let body = String::from_utf8_lossy(&bytes[start..start + length]).into_owned();
    let mode = *kept.mode.lock().unwrap();
    kept.requests
        .lock()
        .unwrap()
        .push(Received { head, path, body });
    let status = match mode {
        Mode::Ok => 200,
        Mode::Status(status) => status,
        Mode::Hang => return std::future::pending().await,
    };
    let answer = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\
         connection: close\r\n\r\n{{}}"
    );
    let _ = stream.write_all(answer.as_bytes()).await;
}

// ---- what a request holds ----

/// A metric's name and the attributes of one data point.
type Series = (String, BTreeMap<String, String>);

#[derive(Debug, Clone)]
struct Point {
    /// `sum`, `gauge` or `histogram`.
    kind: &'static str,
    /// The value, or a histogram's count.
    value: f64,
    /// A histogram's sum.
    sum: f64,
    buckets: Vec<f64>,
}

fn number(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or_else(|| panic!("not a number: {v}"))
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn attributes(point: &Value) -> BTreeMap<String, String> {
    list(&point["attributes"])
        .iter()
        .map(|a| {
            let value = a["value"].as_object().and_then(|o| o.values().next());
            let value = match value {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            (a["key"].as_str().unwrap().to_string(), value)
        })
        .collect()
}

fn series(body: &str) -> BTreeMap<Series, Point> {
    let body: Value = serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {body}"));
    let mut all = BTreeMap::new();
    for resource in list(&body["resourceMetrics"]) {
        for scope in list(&resource["scopeMetrics"]) {
            for metric in list(&scope["metrics"]) {
                let name = metric["name"].as_str().unwrap().to_string();
                for kind in ["sum", "gauge", "histogram"] {
                    for p in list(&metric[kind]["dataPoints"]) {
                        let histogram = kind == "histogram";
                        let value = if histogram {
                            number(&p["count"])
                        } else if p["asInt"].is_null() {
                            number(&p["asDouble"])
                        } else {
                            number(&p["asInt"])
                        };
                        let point = Point {
                            kind,
                            value,
                            sum: if histogram { number(&p["sum"]) } else { 0.0 },
                            buckets: list(&p["bucketCounts"]).iter().map(number).collect(),
                        };
                        let key = (name.clone(), attributes(p));
                        let twice = all.insert(key.clone(), point);
                        assert!(twice.is_none(), "a series is in a request twice: {key:?}");
                    }
                }
            }
        }
    }
    all
}

/// The sum over the series of a metric whose attributes hold all of `with`.
fn total(body: &str, metric: &str, with: &[(&str, &str)]) -> f64 {
    series(body)
        .iter()
        .filter(|((name, attributes), _)| {
            name == metric
                && with
                    .iter()
                    .all(|(k, v)| attributes.get(*k).map(String::as_str) == Some(*v))
        })
        .map(|(_, p)| p.value)
        .sum()
}

/// Every running total of `first` is in `second`, and there at least as large.
fn assert_no_total_fell(first: &str, second: &str) {
    let second = series(second);
    let mut compared = 0;
    for (key, before) in series(first) {
        if before.kind == "gauge" {
            continue;
        }
        let after = second
            .get(&key)
            .unwrap_or_else(|| panic!("a running total is gone: {key:?}"));
        let not_less = |a: f64, b: f64| a >= b - 1e-6;
        assert!(
            not_less(after.value, before.value)
                && not_less(after.sum, before.sum)
                && after.buckets.len() == before.buckets.len()
                && after
                    .buckets
                    .iter()
                    .zip(&before.buckets)
                    .all(|(a, b)| not_less(*a, *b)),
            "a running total fell: {key:?}: {before:?} then {after:?}"
        );
        compared += 1;
    }
    assert!(compared > 0, "there was no running total to compare");
}

// ---- the owner's switch ----

#[derive(Clone, Copy, Default)]
struct Names {
    agents: bool,
    repositories: bool,
    hosts: bool,
    custom_tools: bool,
}

struct Switch {
    collector: Collector,
    names: Names,
    claude: &'static str,
    saves: u32,
}

impl Switch {
    async fn new() -> Switch {
        Switch {
            collector: Collector::start().await,
            names: Names::default(),
            claude: "auto",
            saves: 0,
        }
    }

    /// Saves the setting with an address that no earlier save had, and gives its request's path.
    async fn save(&mut self, rig: &mut Rig, on: bool) -> String {
        self.saves += 1;
        let path = format!("/n{}", self.saves);
        let names = self.names;
        let telemetry = json!({
            "on": on,
            "endpoint": format!("http://127.0.0.1:{}{path}", self.collector.port),
            "names": {"agents": names.agents, "repositories": names.repositories,
                      "hosts": names.hosts, "custom_tools": names.custom_tools},
            "own": {"claude": self.claude, "codex": "auto"},
        });
        rig.ok(
            "settings.save",
            json!({"settings": {"telemetry": telemetry}}),
        )
        .await;
        format!("{path}/v1/metrics")
    }

    /// Switches on, or saves again, and gives the request that this made Core send.
    async fn send(&mut self, rig: &mut Rig) -> String {
        let path = self.save(rig, true).await;
        self.collector.at_path(&path).await.body
    }

    /// Sends until a request says what is expected: tokens are read on their own schedule.
    async fn send_until(&mut self, rig: &mut Rig, what: &str, ok: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + PATIENCE;
        loop {
            let body = self.send(rig).await;
            if ok(&body) {
                return body;
            }
            assert!(Instant::now() < end, "never sent {what}: {body}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

// ---- agents and what they do ----

/// Variables of whoever runs the tests that would change what Core finds about the tools.
fn without_the_callers_telemetry() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for (name, _) in std::env::vars_os() {
            let Some(text) = name.to_str() else { continue };
            if text.starts_with("OTEL_")
                || [
                    "CLAUDE_CODE_ENABLE_TELEMETRY",
                    "CLAUDE_CONFIG_DIR",
                    "CODEX_HOME",
                ]
                .contains(&text)
            {
                std::env::remove_var(&name);
            }
        }
    });
}

async fn computer() -> Rig {
    without_the_callers_telemetry();
    rig().await
}

/// A Core that knows another computer, under `host`.
async fn core_with_host(host: &str, user: &str) -> (Rig, RemoteHost) {
    without_the_callers_telemetry();
    let mut remote = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        c.usage_interval = Duration::from_millis(200);
        c.user = user.into();
        remote = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    rig.add_host(host).await;
    (rig, remote.unwrap())
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

/// A repository with one commit at `$HOME/<name>`.
fn repository(rig: &Rig, name: &str) -> PathBuf {
    let repo = rig.cfg.home.join(name);
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("one"), "one").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "one"]);
    repo
}

/// An agent in a worktree of its own, with a terminal that runs the fake CLI.
async fn agent_in(rig: &mut Rig, repo: &Path, branch: &str, extra: Value) -> (String, Yard) {
    let workspace =
        json!({"kind": "worktree", "repo_path": repo, "branch": branch, "base_branch": "main"});
    let id = id_of(&rig.create(workspace, extra).await);
    let yard = rig.yard(&id).await;
    (id, yard)
}

/// Two turns through every part of a hook payload that carries the owner's words: seven marker
/// words here, and five tool calls of which one fails, one subagent, one failed turn.
async fn two_turns(rig: &mut Rig, id: &str) {
    let input = json!({"command": "echo mkcommand", "file_path": "/mkpath/mkfile.rs",
        "content": "mkresponse"});
    let question = json!({"questions": [{"question": "mkquestion?", "header": "mkquestion",
        "options": [{"label": "mkanswer"}, {"label": "no"}]}]});
    let turn_one = [
        ("SessionStart", json!({})),
        ("UserPromptSubmit", json!({"prompt": "mkprompt"})),
        (
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_input": input,
                   "tool_response": {"stdout": "mkresponse"}}),
        ),
        (
            "PostToolUse",
            json!({"tool_name": "Write", "tool_input": input,
                   "tool_response": {"filePath": "/mkpath/mkfile.rs"}}),
        ),
        (
            "PostToolUseFailure",
            json!({"tool_name": "mcp__mkmcp__verb", "tool_input": input, "error": "mkresponse"}),
        ),
        (
            "SubagentStart",
            json!({"agent_id": "a1", "agent_type": "mksubagent"}),
        ),
        (
            "SubagentStop",
            json!({"agent_id": "a1", "agent_type": "mksubagent",
                   "last_assistant_message": "mkanswer"}),
        ),
        (
            "PermissionRequest",
            json!({"tool_name": "AskUserQuestion", "tool_input": question}),
        ),
        (
            "PostToolUse",
            json!({"tool_name": "AskUserQuestion", "tool_input": question}),
        ),
        ("Stop", json!({"last_assistant_message": "mkanswer?"})),
    ];
    let turn_two = [
        ("UserPromptSubmit", json!({"prompt": "mkprompt"})),
        (
            "Notification",
            json!({"notification_type": "permission_prompt", "message": "mkquestion mkcommand"}),
        ),
        (
            "PostToolUse",
            json!({"tool_name": "Read", "tool_input": input}),
        ),
        (
            "StopFailure",
            json!({"error": "mkanswer", "error_details": "mkresponse"}),
        ),
    ];
    for (event, payload) in turn_one.into_iter().chain(turn_two) {
        rig.event(id, event, payload).await;
    }
}

fn assert_holds_two_turns_of(body: &str, agents: f64) {
    let counted = |metric: &str, with: &[(&str, &str)]| total(body, metric, with);
    assert_eq!(
        counted("switchyard.turn.duration", &[]),
        2.0 * agents,
        "{body}"
    );
    assert_eq!(
        counted("switchyard.tool.calls", &[]),
        5.0 * agents,
        "{body}"
    );
    assert_eq!(
        counted("switchyard.tool.calls", &[("failed", "true")]),
        agents,
        "{body}"
    );
    assert_eq!(counted("switchyard.subagents", &[]), agents, "{body}");
    assert_eq!(
        counted("switchyard.failures", &[("kind", "turn")]),
        agents,
        "{body}"
    );
}

/// Writes a Claude transcript with one answer of each of `inputs` tokens (and one output token
/// each), where the fake CLI leaves its own, and waits until Core has read it.
async fn used(rig: &mut Rig, id: &str, inputs: &[u64]) {
    let dir = rig.cfg.home.join(".claude/projects/fake");
    std::fs::create_dir_all(&dir).unwrap();
    let lines: String = inputs
        .iter()
        .enumerate()
        .map(|(n, input)| {
            let line = json!({"type": "assistant", "timestamp": chrono::Utc::now().to_rfc3339(),
                "requestId": format!("r{n}"), "message": {"id": format!("m{n}"),
                "model": "claude-opus-5-5",
                "content": [{"type": "text", "text": "mktranscript"}],
                "usage": {"input_tokens": input, "output_tokens": 1}}});
            format!("{line}\n")
        })
        .collect();
    std::fs::write(dir.join(format!("{id}.jsonl")), lines).unwrap();
    read(rig, id, inputs.iter().sum()).await;
}

/// The same for Codex, as one rollout with a total.
async fn codex_used(rig: &mut Rig, id: &str, input: u64) {
    let dir = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(id)
        .join(".switchyard/sessions/2026/12/22");
    std::fs::create_dir_all(&dir).unwrap();
    let context = json!({"type": "turn_context", "payload": {"model": "gpt-5"}});
    let count = json!({"type": "event_msg", "timestamp": chrono::Utc::now().to_rfc3339(),
        "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": 0,
                                  "output_tokens": 1},
            "last_token_usage": {"input_tokens": input}}}});
    std::fs::write(dir.join("rollout-a.jsonl"), format!("{context}\n{count}\n")).unwrap();
    read(rig, id, input).await;
}

async fn read(rig: &mut Rig, id: &str, input: u64) {
    rig.core.as_ref().unwrap().engine.ingest_usage();
    rig.wait_for(id, "its usage is read", |s| {
        s["usage"]["input_tokens"] == input
    })
    .await;
}

fn input_tokens(body: &str, agent: &str) -> f64 {
    total(
        body,
        "switchyard.tokens",
        &[("agent", agent), ("type", "input")],
    )
}

// ---- nothing private ----

/// The twelve of the design (prompt, answer, question, command, file, path, branch, repository,
/// name, host, MCP tool, subagent type), then what else went in: a tool's response, the text of
/// a log, the computer's account.
const MARKERS: [&str; 15] = [
    "mkprompt",
    "mkanswer",
    "mkquestion",
    "mkcommand",
    "mkfile",
    "mkpath",
    "mkbranch",
    "mkrepo",
    "mkname",
    "mkhost",
    "mkmcp",
    "mksubagent",
    "mkresponse",
    "mktranscript",
    "mkowner",
];

struct Scene {
    rig: Rig,
    switch: Switch,
    ids: [String; 2],
    _yard: Yard,
    _host: RemoteHost,
}

/// A local agent with a repository and an agent on another computer, each with a marker in every
/// place, and two turns of each, with telemetry on from before the first of them.
async fn marked(names: Names) -> (Scene, String) {
    let (mut rig, host) = core_with_host("mkhost", "mkowner").await;
    let mut switch = Switch::new().await;
    switch.names = names;
    switch.send(&mut rig).await;
    let repo = repository(&rig, "mkpath/mkrepo");
    let extra = json!({"name": "mkname", "first_prompt": "mkprompt"});
    let (local, yard) = agent_in(&mut rig, &repo, "mkbranch", extra).await;
    let remote = id_of(
        &rig.scratch(json!({"host": "mkhost", "name": "mkname far", "first_prompt": "mkprompt"}))
            .await,
    );
    two_turns(&mut rig, &local).await;
    two_turns(&mut rig, &remote).await;
    used(&mut rig, &local, &[100]).await;
    let body = switch
        .send_until(&mut rig, "the tokens", |b| {
            input_tokens(b, "claude") == 100.0
        })
        .await;
    let scene = Scene {
        rig,
        switch,
        ids: [local, remote],
        _yard: yard,
        _host: host,
    };
    (scene, body)
}

/// Everything that left or is shown to leave, and the file.
async fn everything(scene: &mut Scene) -> Vec<(&'static str, String)> {
    let preview = scene.rig.ok("telemetry.preview", json!({})).await;
    let preview = preview["body"].as_str().unwrap().to_string();
    assert!(!series(&preview).is_empty(), "an empty preview");
    let status = scene.rig.ok("telemetry.status", json!({})).await;
    let file = std::fs::read_to_string(scene.rig.cfg.data_dir.join("telemetry.json"))
        .expect("telemetry.json is written while on");
    let mut all = vec![
        ("the preview", preview),
        ("the status", status.to_string()),
        ("telemetry.json", file),
    ];
    for request in scene.switch.collector.requests() {
        // The address has a path of the test's own, and no word of the owner's.
        all.push(("a request's head", request.head));
        all.push(("a request", request.body));
    }
    all
}

fn assert_only(all: &[(&'static str, String)], allowed: &[&str]) {
    for (place, text) in all {
        let text = text.to_lowercase();
        for marker in MARKERS {
            assert!(
                allowed.contains(&marker) || !text.contains(marker),
                "{marker} is in {place}: {text}"
            );
        }
    }
}

fn assert_no_id(all: &[(&'static str, String)], ids: &[String]) {
    for (place, text) in all.iter().filter(|(place, _)| *place != "telemetry.json") {
        for id in ids {
            assert!(!text.contains(id), "an agent's id is in {place}: {text}");
        }
    }
}

#[tokio::test]
async fn nothing_private_leaves_with_the_defaults() {
    let (mut scene, body) = marked(Names::default()).await;
    // Something did leave, of both agents.
    assert_holds_two_turns_of(&body, 2.0);
    assert!(total(&body, "switchyard.tool.calls", &[("tool", "custom")]) >= 2.0);
    let all = everything(&mut scene).await;
    assert_only(&all, &[]);
    assert_no_id(&all, &scene.ids);
}

#[tokio::test]
async fn each_switch_lets_through_its_own_marker_only() {
    let off = Names::default();
    let runs: [(Names, &[&str]); 4] = [
        (
            Names {
                agents: true,
                ..off
            },
            &["mkname"],
        ),
        (
            Names {
                repositories: true,
                ..off
            },
            &["mkrepo"],
        ),
        (Names { hosts: true, ..off }, &["mkhost"]),
        (
            Names {
                custom_tools: true,
                ..off
            },
            &["mkmcp", "mksubagent"],
        ),
    ];
    for (names, allowed) in runs {
        let (mut scene, body) = marked(names).await;
        for marker in allowed {
            assert!(
                body.contains(marker),
                "{marker} was not let through: {body}"
            );
        }
        let all = everything(&mut scene).await;
        assert_only(&all, allowed);
        assert_no_id(&all, &scene.ids);
    }
}

// ---- no delay ----

async fn hooks(rig: &mut Rig, id: &str) -> (Duration, Duration) {
    let (mut all, mut longest) = (Duration::ZERO, Duration::ZERO);
    for _ in 0..200 {
        let began = Instant::now();
        rig.event(id, "PostToolUse", json!({"tool_name": "Read"}))
            .await;
        let took = began.elapsed();
        all += took;
        longest = longest.max(took);
    }
    (all, longest)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_collector_that_never_answers_delays_no_hook() {
    let mut rig = computer().await;
    let mut switch = Switch::new().await;
    switch.collector.set(Mode::Hang);
    let id = id_of(&rig.scratch(json!({})).await);
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    // What warms up costs neither side.
    hooks(&mut rig, &id).await;
    let mut seen = Vec::new();
    // A loaded computer can spoil one measurement; a hook that waits spoils all of them.
    for _ in 0..3 {
        switch.save(&mut rig, false).await;
        let (off, longest_off) = hooks(&mut rig, &id).await;
        // Measured while a send hangs.
        switch.send(&mut rig).await;
        let (on, longest_on) = hooks(&mut rig, &id).await;
        if on <= off.mul_f64(1.5) && longest_on <= longest_off + Duration::from_millis(50) {
            return;
        }
        seen.push(format!(
            "200 calls: off {off:?} (longest {longest_off:?}), on {on:?} (longest {longest_on:?})"
        ));
    }
    panic!("telemetry delays hook.event: {seen:#?}");
}

// ---- away, back and restarted ----

#[tokio::test]
async fn away_and_back_brings_the_totals_whole() {
    let mut rig = computer().await;
    let mut switch = Switch::new().await;
    switch.send(&mut rig).await;
    let repo = repository(&rig, "shop");
    let (id, _yard) = agent_in(&mut rig, &repo, "feat", json!({})).await;
    two_turns(&mut rig, &id).await;
    used(&mut rig, &id, &[100]).await;
    let before = switch
        .send_until(&mut rig, "the first tokens", |b| {
            input_tokens(b, "claude") == 100.0
        })
        .await;

    switch.collector.set(Mode::Status(503));
    for tick in 0..3 {
        two_turns(&mut rig, &id).await;
        used(&mut rig, &id, &[100, 10 * (tick + 1)]).await;
        switch.send(&mut rig).await;
    }
    let end = Instant::now() + PATIENCE;
    loop {
        let status = rig.ok("telemetry.status", json!({})).await;
        if status["state"] == "waiting" {
            break;
        }
        assert!(Instant::now() < end, "never waiting: {status}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    switch.collector.set(Mode::Ok);
    let after = switch
        .send_until(&mut rig, "all tokens", |b| {
            input_tokens(b, "claude") == 130.0
        })
        .await;
    assert_eq!(total(&after, "switchyard.turn.duration", &[]), 8.0);
    assert_eq!(total(&after, "switchyard.tool.calls", &[]), 20.0);
    assert_eq!(total(&after, "switchyard.subagents", &[]), 4.0);
    assert_no_total_fell(&before, &after);
}

#[tokio::test]
async fn a_restart_counts_tokens_once() {
    let mut rig = computer().await;
    let mut switch = Switch::new().await;
    switch.send(&mut rig).await;
    let id = id_of(&rig.scratch(json!({})).await);
    used(&mut rig, &id, &[100]).await;
    let before = switch
        .send_until(&mut rig, "the first tokens", |b| {
            input_tokens(b, "claude") == 100.0
        })
        .await;

    rig.stop_core().await;
    let line = |n: u32, input: u64| {
        let line = json!({"type": "assistant", "timestamp": chrono::Utc::now().to_rfc3339(),
            "requestId": format!("r{n}"), "message": {"id": format!("m{n}"),
            "model": "claude-opus-5-5", "usage": {"input_tokens": input, "output_tokens": 1}}});
        format!("{line}\n")
    };
    let log = rig
        .cfg
        .home
        .join(format!(".claude/projects/fake/{id}.jsonl"));
    std::fs::write(log, line(0, 100) + &line(1, 20)).unwrap();
    rig.start_core().await;
    read(&mut rig, &id, 120).await;

    // A Core that just started counts from zero: what it sends is what grew while it was away.
    let after = switch
        .send_until(&mut rig, "what grew", |b| input_tokens(b, "claude") > 0.0)
        .await;
    let again = switch.send(&mut rig).await;
    assert_eq!(input_tokens(&after, "claude"), 20.0, "{after}");
    assert_eq!(input_tokens(&again, "claude"), 20.0, "{again}");
    assert_eq!(
        input_tokens(&before, "claude") + input_tokens(&again, "claude"),
        120.0
    );
    let output = [("type", "output")];
    assert_eq!(
        total(&before, "switchyard.tokens", &output) + total(&again, "switchyard.tokens", &output),
        2.0
    );
}

// ---- off ----

#[tokio::test]
async fn off_writes_no_file_and_opens_no_connection() {
    let mut rig = computer().await;
    let mut switch = Switch::new().await;
    switch.save(&mut rig, false).await;
    let id = id_of(&rig.scratch(json!({})).await);
    two_turns(&mut rig, &id).await;
    used(&mut rig, &id, &[100]).await;
    switch.save(&mut rig, false).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(switch.collector.connections(), 0);
    assert!(!rig.cfg.data_dir.join("telemetry.json").exists());
    let status = rig.ok("telemetry.status", json!({})).await;
    assert_eq!(status["state"], "off", "{status}");
}

#[tokio::test]
async fn the_preview_works_while_off() {
    let mut rig = computer().await;
    let mut switch = Switch::new().await;
    switch.save(&mut rig, false).await;
    let id = id_of(&rig.scratch(json!({})).await);
    two_turns(&mut rig, &id).await;
    let preview = rig.ok("telemetry.preview", json!({})).await;
    assert_eq!(preview["path"], "/v1/metrics");
    assert_holds_two_turns_of(preview["body"].as_str().unwrap(), 1.0);
    assert_eq!(switch.collector.connections(), 0);
    assert!(!rig.cfg.data_dir.join("telemetry.json").exists());
}

// ---- not twice ----

/// What Claude Code sends itself, and Switchyard therefore leaves out.
const CLAUDES_OWN: [&str; 4] = [
    "switchyard.tokens",
    "switchyard.cost",
    "switchyard.tool.calls",
    "switchyard.subagents",
];

#[tokio::test]
async fn what_claude_sends_itself_is_left_out_of_claudes_agents() {
    let (mut rig, _host) = core_with_host("box", "tester").await;
    let settings = json!({"env": {"CLAUDE_CODE_ENABLE_TELEMETRY": "1",
        "OTEL_METRICS_EXPORTER": "otlp", "OTEL_LOGS_EXPORTER": "otlp"}});
    std::fs::create_dir_all(rig.cfg.home.join(".claude")).unwrap();
    std::fs::write(
        rig.cfg.home.join(".claude/settings.json"),
        settings.to_string(),
    )
    .unwrap();
    let mut switch = Switch::new().await;
    switch.send(&mut rig).await;
    let claude = id_of(&rig.scratch(json!({})).await);
    let codex = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    two_turns(&mut rig, &claude).await;
    two_turns(&mut rig, &codex).await;
    used(&mut rig, &claude, &[100]).await;
    codex_used(&mut rig, &codex, 50).await;

    let left = switch
        .send_until(&mut rig, "Codex's tokens", |b| {
            input_tokens(b, "codex") == 50.0
        })
        .await;
    for metric in CLAUDES_OWN {
        assert_eq!(
            total(&left, metric, &[("agent", "claude")]),
            0.0,
            "{metric}: {left}"
        );
        assert!(
            !series(&left).keys().any(|(name, attributes)| name == metric
                && attributes.get("agent").map(String::as_str) == Some("claude")),
            "{metric} of Claude is there, if only as zero: {left}"
        );
    }
    let codexes = [("agent", "codex")];
    assert_eq!(total(&left, "switchyard.tool.calls", &codexes), 5.0);
    assert_eq!(total(&left, "switchyard.subagents", &codexes), 1.0);
    for agent in [("agent", "claude"), ("agent", "codex")] {
        assert_eq!(total(&left, "switchyard.turn.duration", &[agent]), 2.0);
        assert!(series(&left)
            .keys()
            .any(|(name, attributes)| name == "switchyard.agent.time"
                && attributes[agent.0] == agent.1));
    }
    let status = rig.ok("telemetry.status", json!({})).await;
    let tool = list(&status["tools"])
        .iter()
        .find(|t| t["agent"] == "claude")
        .unwrap_or_else(|| panic!("no finding for claude: {status}"));
    assert_eq!(tool["sends_itself"], true, "{status}");

    switch.claude = "send";
    let sent = switch
        .send_until(&mut rig, "Claude's tokens", |b| {
            input_tokens(b, "claude") == 100.0
        })
        .await;
    let claudes = [("agent", "claude")];
    assert!(total(&sent, "switchyard.cost", &claudes) > 0.0, "{sent}");
    assert_eq!(total(&sent, "switchyard.tool.calls", &claudes), 5.0);
    assert_eq!(total(&sent, "switchyard.subagents", &claudes), 1.0);

    // Core cannot look on a host: the same finding counts there.
    switch.claude = "auto";
    let far = id_of(&rig.scratch(json!({"host": "box"})).await);
    two_turns(&mut rig, &far).await;
    let left = switch.send(&mut rig).await;
    for metric in CLAUDES_OWN {
        assert_eq!(total(&left, metric, &claudes), 0.0, "{metric}: {left}");
    }
    assert_eq!(total(&left, "switchyard.turn.duration", &claudes), 4.0);
    switch.claude = "send";
    let sent = switch.send(&mut rig).await;
    assert_eq!(
        total(
            &sent,
            "switchyard.tool.calls",
            &[("agent", "claude"), ("host", "host")]
        ),
        5.0,
        "{sent}"
    );
}

// ---- a removed agent ----

#[tokio::test]
async fn a_removed_agent_takes_nothing_out_of_a_total() {
    for repositories in [false, true] {
        let mut rig = computer().await;
        let mut switch = Switch::new().await;
        switch.names.repositories = repositories;
        switch.send(&mut rig).await;
        // Each in a repository of its own: with the switch on, a series is one agent's only.
        let (gone_repo, kept_repo) = (repository(&rig, "alpha"), repository(&rig, "beta"));
        let (gone, _one) = agent_in(&mut rig, &gone_repo, "one", json!({})).await;
        let (kept, _two) = agent_in(&mut rig, &kept_repo, "two", json!({})).await;
        for (id, tokens) in [(&gone, 100), (&kept, 30)] {
            two_turns(&mut rig, id).await;
            used(&mut rig, id, &[tokens]).await;
        }
        let before = switch
            .send_until(&mut rig, "both agents' tokens", |b| {
                input_tokens(b, "claude") == 130.0
            })
            .await;
        assert_holds_two_turns_of(&before, 2.0);
        if repositories {
            let gones = [("repository", "alpha")];
            assert_eq!(total(&before, "switchyard.tool.calls", &gones), 5.0);
        }

        let steps = json!({"open_draft_pr": false, "comment_back": false,
            "export_to_obsidian": false, "remove_worktree": false});
        rig.ok("sessions.finish", json!({"id": gone, "steps": steps}))
            .await;
        let removed = rig.ok("sessions.remove", json!({"ids": [gone]})).await;
        assert_eq!(removed["removed"], json!([gone]), "{removed}");

        let after = switch.send(&mut rig).await;
        assert_no_total_fell(&before, &after);
        // Once more: the sender has now seen that the agent is gone.
        let later = switch.send(&mut rig).await;
        assert_no_total_fell(&after, &later);
        assert_eq!(input_tokens(&later, "claude"), 130.0, "{later}");
    }
}
