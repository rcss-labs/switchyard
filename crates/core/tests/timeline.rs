//! `timeline.get`: what every agent did, from the states Core recorded and the details beside them.

mod common;
use chrono::{DateTime, Duration, DurationRound, Utc};
use common::direct::*;
use serde_json::{json, Value};
use switchyard_proto::Session;

/// A whole minute ten hours ago; every time of a test counts from it.
fn start() -> DateTime<Utc> {
    let hour = Utc::now().duration_trunc(Duration::minutes(1)).unwrap();
    hour - Duration::hours(10)
}

fn after(minutes: i64) -> DateTime<Utc> {
    start() + Duration::minutes(minutes)
}

fn iso(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Records that the agent came into `state` at `at`.
fn record(rig: &Rig, id: &str, state: &str, at: DateTime<Utc>) {
    let session: Session = serde_json::from_value(json!({"id": id, "name": format!("agent {id}"),
        "source_item_id": null, "host": "local", "workspace_kind": "folder",
        "repo_path": "/code/api", "path": "/code/api", "branch": null, "base_branch": null,
        "agent": "claude", "state": state, "waiting_reason": null, "pr_url": null,
        "created_at": iso(start()), "updated_at": iso(at), "ended_at": null, "tmux_target": ""}))
    .unwrap();
    rig.store().upsert_session_at(&session, at).unwrap();
}

/// A line of `timeline.jsonl`.
fn line(id: &str, at: DateTime<Utc>, kind: &str, end: bool, text: Option<&str>) -> String {
    let mut line = json!({"at": iso(at), "session_id": id, "kind": kind});
    if end {
        line["end"] = json!(true);
    }
    if let Some(text) = text {
        line["text"] = json!(text);
    }
    format!("{line}\n")
}

fn details(rig: &Rig, lines: &[String]) {
    std::fs::write(rig.cfg.data_dir.join("timeline.jsonl"), lines.concat()).unwrap();
}

async fn timeline(rig: &mut Rig, more: Value) -> Value {
    let mut params = json!({"from": iso(start()), "to": iso(after(600))});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    rig.ok("timeline.get", params).await
}

fn lane<'a>(timeline: &'a Value, id: &str) -> &'a Value {
    let lanes = timeline["lanes"].as_array().unwrap();
    let found = lanes.iter().find(|l| l["session_id"] == id);
    found.unwrap_or_else(|| panic!("no lane {id}: {timeline}"))
}

/// (kind, the minute it begins, the minute it ends)
fn pieces(timeline: &Value, id: &str) -> Vec<(String, i64, i64)> {
    let minute = |v: &Value| {
        let at: DateTime<Utc> = v.as_str().unwrap().parse().unwrap();
        (at - start()).num_minutes()
    };
    let pieces = lane(timeline, id)["pieces"].as_array().unwrap();
    pieces
        .iter()
        .map(|p| {
            let kind = p["kind"].as_str().unwrap().to_string();
            (kind, minute(&p["from"]), minute(&p["to"]))
        })
        .collect()
}

fn piece(kind: &str, from: i64, to: i64) -> (String, i64, i64) {
    (kind.to_string(), from, to)
}

/// (kind, text, the minute it begins, the minute it ends)
fn marks(timeline: &Value, id: &str) -> Vec<(String, String, i64, Option<i64>)> {
    let minute = |v: &Value| {
        let at = v.as_str()?.parse::<DateTime<Utc>>().unwrap();
        Some((at - start()).num_minutes())
    };
    let marks = lane(timeline, id)["marks"].as_array().unwrap();
    marks
        .iter()
        .map(|m| {
            let text = m["text"].as_str().unwrap_or_default().to_string();
            let kind = m["kind"].as_str().unwrap().to_string();
            (kind, text, minute(&m["at"]).unwrap(), minute(&m["end"]))
        })
        .collect()
}

fn mark(kind: &str, text: &str, at: i64, end: Option<i64>) -> (String, String, i64, Option<i64>) {
    (kind.to_string(), text.to_string(), at, end)
}

#[tokio::test]
async fn marks_come_from_the_timeline_file_and_the_plan_log() {
    let mut rig = rig().await;
    rig.stop_core().await;
    let change = |minute: i64, step: &str, title: &str, from: &str, to: &str| {
        let line = json!({"at": iso(after(minute)), "group": "p", "goal": "a:one",
            "step": step, "title": title, "from": from, "to": to});
        format!("{line}\n")
    };
    let log = [
        change(20, "build", "Build it", "todo", "running"),
        change(50, "build", "Build it", "running", "done"),
        change(55, "tag:v2.3.0", "Tag v2.3.0", "todo", "done"),
        // Seen by Core, and marked from the timeline file.
        change(56, "merge:41", "Merged", "waiting", "done"),
    ];
    std::fs::write(rig.cfg.data_dir.join("plan-log.jsonl"), log.concat()).unwrap();
    rig.start_core().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "waiting_on_me", after(60));
    record(&rig, "one", "done", after(300));
    details(
        &rig,
        &[
            line("one", after(5), "subagent", false, Some("Find the callers")),
            "not a line {\n".to_string(),
            line("one", after(15), "subagent", true, Some("Find the callers")),
            line(
                "one",
                after(60),
                "question",
                false,
                Some("Allow terraform fmt?"),
            ),
            line("one", after(70), "question", true, None),
            line("one", after(80), "circles", false, None),
            line("one", after(100), "pull_request", false, Some("open")),
            line(
                "one",
                after(110),
                "pull_request",
                false,
                Some("checks failed"),
            ),
            line("one", after(120), "pull_request", false, Some("open")),
            line("one", after(130), "pull_request", false, Some("merged")),
            "{\"at\": \"cut of".to_string(),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        marks(&got, "one"),
        [
            mark("subagent", "Find the callers", 5, Some(15)),
            mark("step", "Build it", 50, None),
            mark("tag", "v2.3.0", 55, None),
            mark("question", "Allow terraform fmt?", 60, Some(70)),
            mark("circles", "", 80, None),
            mark("pull_opened", "", 100, None),
            mark("checks_failed", "", 110, None),
            mark("merged", "", 130, None),
        ]
    );
    assert_eq!(got["details_since"], json!(iso(after(5))), "{got}");
    assert_eq!(got["states_since"], json!(iso(after(0))));
    // The step in progress, and why it waited.
    let pieces = &lane(&got, "one")["pieces"];
    assert_eq!(pieces[0]["step"], "Build it", "{got}");
    let asked = pieces
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == "waited");
    assert_eq!(asked.unwrap()["reason"], "question", "{got}");
}

#[tokio::test]
async fn a_subagent_or_a_question_without_an_end_is_given_none() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(100));
    details(
        &rig,
        &[
            line("one", after(5), "subagent", false, Some("never ends")),
            line("one", after(6), "question", false, Some("Never answered?")),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        marks(&got, "one"),
        [
            mark("subagent", "never ends", 5, None),
            mark("question", "Never answered?", 6, None),
        ]
    );
}

#[tokio::test]
async fn review_is_a_done_agent_with_an_open_pull_request() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(60));
    details(
        &rig,
        &[
            line("one", after(40), "pull_request", false, Some("open")),
            line("one", after(200), "pull_request", false, Some("merged")),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    let (kind, from, _) = pieces(&got, "one").pop().unwrap();
    assert_eq!((kind.as_str(), from), ("ended", 200), "{got}");
    assert_eq!(
        pieces(&got, "one")[..2],
        [piece("worked", 0, 60), piece("review", 60, 200)]
    );
    assert_eq!(lane(&got, "one")["worked_seconds"], 3600);
}

#[tokio::test]
async fn a_limit_stop_colours_the_time_it_lasted() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(100));
    details(
        &rig,
        &[
            line("one", after(30), "limit", false, None),
            line("one", after(50), "limit", true, None),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        pieces(&got, "one")[..3],
        [
            piece("worked", 0, 30),
            piece("limit", 30, 50),
            piece("worked", 50, 100)
        ]
    );
    // The sums stay those of the recorded states.
    assert_eq!(lane(&got, "one")["worked_seconds"], 6000);
}

#[tokio::test]
async fn the_longest_wait_names_its_agent() {
    let mut rig = rig().await;
    record(&rig, "one", "waiting_on_me", after(0));
    record(&rig, "one", "done", after(10));
    record(&rig, "two", "waiting_on_me", after(20));
    record(&rig, "two", "done", after(68));
    record(&rig, "three", "running", after(20));
    record(&rig, "three", "done", after(30));
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        got["waited"],
        json!({"seconds": 3480, "longest": {"session_id": "two",
            "from": iso(after(20)), "seconds": 2880}})
    );
    let counts: Vec<(Value, Value, Value)> = got["at_once"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["at"].clone(), a["working"].clone(), a["waiting"].clone()))
        .collect();
    let entry = |minute, working: u32, waiting: u32| {
        (json!(iso(after(minute))), json!(working), json!(waiting))
    };
    assert_eq!(
        counts,
        [
            entry(0, 0, 1),
            entry(10, 0, 0),
            entry(20, 1, 1),
            entry(30, 0, 1),
            entry(68, 0, 0),
        ]
    );
    // An agent that stated nothing and has no details.
    assert!(got.get("details_since").is_none(), "{got}");
    assert_eq!(lane(&got, "one")["project"], "/code/api");
    assert_eq!(lane(&got, "one")["name"], "agent one");
}

#[tokio::test]
async fn short_pieces_are_joined_and_the_sums_stay() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    for minute in 100..110 {
        let state = ["waiting_on_me", "running"][minute as usize % 2];
        record(&rig, "one", state, after(minute));
    }
    record(&rig, "one", "done", after(200));
    let got = timeline(&mut rig, json!({"resolution_seconds": 120})).await;
    assert_eq!(
        pieces(&got, "one")[..3],
        [
            piece("worked", 0, 100),
            piece("mixed", 100, 109),
            piece("worked", 109, 200)
        ]
    );
    assert_eq!(lane(&got, "one")["worked_seconds"], 195 * 60);
    assert_eq!(lane(&got, "one")["waited_seconds"], 5 * 60);
}

#[tokio::test]
async fn a_span_over_31_days_is_refused() {
    let mut rig = rig().await;
    let month = |days| json!({"from": iso(start() - Duration::days(days)), "to": iso(start())});
    rig.ok("timeline.get", month(31)).await;
    let (code, _) = rig.err("timeline.get", month(32)).await;
    assert_eq!(code, -32602);
    let (code, _) = rig
        .err(
            "timeline.get",
            json!({"from": iso(after(1)), "to": iso(after(0))}),
        )
        .await;
    assert_eq!(code, -32602);
}

#[tokio::test]
async fn two_hundred_lanes_keep_the_busiest() {
    let mut rig = rig().await;
    for n in 0..203 {
        let id = format!("s{n}");
        record(&rig, &id, "running", after(0));
        // The first three did the least.
        record(&rig, &id, "done", after(if n < 3 { 1 } else { 10 }));
    }
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(got["lanes"].as_array().unwrap().len(), 200);
    assert_eq!(got["more_lanes"], 3);
    let kept = got["lanes"].as_array().unwrap();
    assert!(kept.iter().all(|l| l["worked_seconds"] == 600), "{got}");
    // What is left out of the lanes still counts.
    assert_eq!(got["at_once"][0]["working"], 203);
}
