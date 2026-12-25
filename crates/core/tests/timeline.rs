//! `timeline.get`: what every agent did, from the states Core recorded and the details beside them.

mod common;
use chrono::{DateTime, Duration, DurationRound, Timelike, Utc};
use common::direct::*;
use serde_json::{json, Value};
use std::sync::OnceLock;
use switchyard_proto::Session;

/// A whole minute ten hours ago; every time of a test counts from it.
fn start() -> DateTime<Utc> {
    static START: OnceLock<DateTime<Utc>> = OnceLock::new();
    *START.get_or_init(|| {
        let minute = Utc::now().duration_trunc(Duration::minutes(1)).unwrap();
        minute - Duration::hours(10)
    })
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

/// A line with fields of its own.
fn record_of(id: &str, at: DateTime<Utc>, kind: &str, more: Value) -> String {
    let mut line = json!({"at": iso(at), "session_id": id, "kind": kind});
    for (key, value) in more.as_object().unwrap() {
        line[key] = value.clone();
    }
    format!("{line}\n")
}

/// The line of a pull request's state.
fn pull(id: &str, at: DateTime<Utc>, number: u64, state: &str, more: Value) -> String {
    let mut fields = json!({"text": state, "repo": "acme/tool", "number": number});
    for (key, value) in more.as_object().unwrap() {
        fields[key] = value.clone();
    }
    record_of(id, at, "pull_request", fields)
}

/// The two lines of something the owner was asked, or of the like.
fn asked(id: &str, from: i64, to: i64, wait: &str) -> [String; 2] {
    let one = |minute, end: bool| {
        let fields = json!({"wait": wait, "end": end});
        record_of(id, after(minute), "question", fields)
    };
    [one(from, false), one(to, true)]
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
            let mut text = m["text"].as_str().unwrap_or_default().to_string();
            if let Some(count) = m["count"].as_u64() {
                text = format!("{text} ({count})");
            }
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
            pull(
                "one",
                after(100),
                41,
                "open",
                json!({"first": "opened", "opened_at": iso(after(99))}),
            ),
            pull("one", after(110), 41, "checks failed", json!({})),
            pull("one", after(120), 41, "open", json!({})),
            pull("one", after(130), 41, "merged", json!({})),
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
            mark("pull_opened", "#41 opened", 99, None),
            mark("checks_failed", "#41 checks failed", 110, None),
            mark("merged", "#41 merged", 130, None),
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
    // The sums are those of the pieces.
    assert_eq!(lane(&got, "one")["worked_seconds"], 4800);
}

#[tokio::test]
async fn the_waited_time_is_that_in_which_something_was_asked() {
    let mut rig = rig().await;
    record(&rig, "one", "waiting_on_me", after(0));
    record(&rig, "one", "done", after(10));
    record(&rig, "two", "waiting_on_me", after(5));
    record(&rig, "two", "done", after(53));
    record(&rig, "three", "running", after(20));
    record(&rig, "three", "done", after(30));
    // Finished, and nothing asked.
    record(&rig, "four", "waiting_on_me", after(400));
    record(&rig, "four", "done", after(500));
    details(
        &rig,
        &[
            asked("one", 0, 10, "question"),
            asked("two", 5, 53, "terminal"),
        ]
        .concat(),
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        got["waited"],
        json!({"seconds": 3180, "added_seconds": 3480, "longest": {"session_id": "two",
            "from": iso(after(5)), "seconds": 2880, "reason": "terminal"}})
    );
    assert_eq!(pieces(&got, "four")[0], piece("your_turn", 400, 500));
    assert_eq!(lane(&got, "four")["your_turn_seconds"], 6000);
    assert_eq!(lane(&got, "four")["waited_seconds"], 0);
    assert_eq!(lane(&got, "two")["waited_seconds"], 2880);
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
            entry(5, 0, 2),
            entry(10, 0, 1),
            entry(20, 1, 1),
            entry(30, 0, 1),
            entry(53, 0, 0),
        ]
    );
    assert!(got.get("notes").is_none(), "{got}");
    assert_eq!(lane(&got, "one")["project"], "api");
    assert_eq!(lane(&got, "one")["name"], "agent one");
}

#[tokio::test]
async fn a_question_is_waited_time_whatever_the_pull_request_does() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "waiting_on_me", after(60));
    record(&rig, "one", "running", after(180));
    record(&rig, "one", "waiting_on_me", after(200));
    let mut lines = vec![pull(
        "one",
        after(30),
        7,
        "open",
        json!({"first": "opened"}),
    )];
    lines.extend(asked("one", 60, 180, "question"));
    details(&rig, &lines);
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        pieces(&got, "one"),
        [
            piece("worked", 0, 60),
            piece("waited", 60, 180),
            piece("worked", 180, 200),
            piece("review", 200, 600),
        ]
    );
    assert_eq!(lane(&got, "one")["pieces"][1]["reason"], "question");
    assert_eq!(lane(&got, "one")["waited_seconds"], 7200);
    assert_eq!(lane(&got, "one")["your_turn_seconds"], 0);
}

#[tokio::test]
async fn an_open_question_wins_over_a_limit() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "waiting_on_me", after(100));
    record(&rig, "one", "done", after(170));
    let mut lines = vec![
        line("one", after(30), "limit", false, None),
        line("one", after(170), "limit", true, None),
    ];
    lines.extend(asked("one", 100, 170, "question"));
    details(&rig, &lines);
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        pieces(&got, "one")[..3],
        [
            piece("worked", 0, 30),
            piece("limit", 30, 100),
            piece("waited", 100, 170),
        ]
    );
}

#[tokio::test]
async fn without_the_log_of_questions_a_wait_is_your_turn_and_the_answer_says_so() {
    let mut rig = rig().await;
    record(&rig, "one", "waiting_on_me", after(0));
    record(&rig, "one", "done", after(100));
    details(&rig, &[line("one", after(50), "circles", false, None)]);
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(pieces(&got, "one")[0], piece("your_turn", 0, 100));
    let note = got["notes"][0].as_str().unwrap_or_default();
    assert!(
        note.starts_with("Before ")
            && note.ends_with(" Switchyard did not record whether an agent asked or had finished."),
        "{got}"
    );
    // The log began inside what was asked for: from which hour is known.
    let hour = after(50)
        .with_timezone(&chrono::Local)
        .format("%H:%M")
        .to_string();
    assert!(note.contains(&hour), "{got}");
}

#[tokio::test]
async fn a_question_over_a_stop_of_core_ends_when_its_answer_was_seen() {
    let mut rig = rig().await;
    record(&rig, "one", "waiting_on_me", after(0));
    record(&rig, "one", "done", after(180));
    let minute = Duration::minutes(1);
    let store = rig.store();
    store.note_core_alive(after(100), minute).unwrap();
    store.note_core_alive(after(102), minute).unwrap();
    store
        .note_core_alive(Utc::now(), Duration::days(1))
        .unwrap();
    details(&rig, &asked("one", 0, 180, "question"));
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        pieces(&got, "one")[..2],
        [piece("waited", 0, 100), piece("waited", 102, 180)]
    );
    assert_eq!(lane(&got, "one")["pieces"][1]["reason"], "question");
    assert_eq!(marks(&got, "one"), [mark("question", "", 0, Some(180))]);
}

#[tokio::test]
async fn a_broken_line_is_skipped() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(100));
    details(
        &rig,
        &[
            "not a line {\n".to_string(),
            line("one", after(5), "subagent", false, Some("kept")),
            "{\"at\": \"cut of".to_string(),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(marks(&got, "one"), [mark("subagent", "kept", 5, None)]);
}

#[tokio::test]
async fn a_short_piece_alone_joins_the_longer_one_beside_it_unless_it_waited() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "waiting_on_me", after(100));
    record(&rig, "one", "done", after(101));
    record(&rig, "one", "waiting_on_me", after(400));
    record(&rig, "one", "done", after(401));
    details(&rig, &asked("one", 400, 401, "question"));
    let got = timeline(&mut rig, json!({"resolution_seconds": 120})).await;
    assert_eq!(
        pieces(&got, "one"),
        [
            piece("worked", 0, 100),
            piece("ended", 100, 400),
            piece("waited", 400, 401),
            piece("ended", 401, 600),
        ]
    );
    assert_eq!(lane(&got, "one")["your_turn_seconds"], 60);
}

#[tokio::test]
async fn an_answer_that_would_be_too_big_is_drawn_coarser_and_keeps_the_waits() {
    let mut rig = rig().await;
    let mut lines = Vec::new();
    for n in 0..16 {
        let id = format!("s{n}");
        for minute in 0..500 {
            let state = ["running", "done"][minute as usize % 2];
            record(&rig, &id, state, after(minute));
        }
        record(&rig, &id, "waiting_on_me", after(550));
        record(&rig, &id, "done", after(551));
        lines.extend(asked(&id, 550, 551, "question"));
    }
    details(&rig, &lines);
    let got = timeline(&mut rig, json!({"resolution_seconds": 30})).await;
    let lanes = got["lanes"].as_array().unwrap();
    let of = |l: &Value| l["pieces"].as_array().unwrap().clone();
    let all: usize = lanes.iter().map(|l| of(l).len()).sum();
    assert!(all <= 7000, "{all}");
    assert!(got.to_string().len() < 1_000_000);
    for lane in lanes {
        assert!(of(lane).iter().any(|p| p["kind"] == "waited"), "{lane}");
        assert_eq!(lane["worked_seconds"], 250 * 60);
    }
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
    assert_eq!(lane(&got, "one")["your_turn_seconds"], 5 * 60);
}

/// (from, to) in minutes, rounded down.
fn spans(value: &Value) -> Vec<(i64, i64)> {
    let minute = |v: &Value| {
        let at: DateTime<Utc> = v.as_str().unwrap().parse().unwrap();
        (at - start()).num_minutes()
    };
    let spans = value.as_array().unwrap().iter();
    spans
        .map(|s| (minute(&s["from"]), minute(&s["to"])))
        .collect()
}

#[tokio::test]
async fn a_fitted_answer_begins_at_a_round_time_and_folds_long_empty_times() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(200));
    record(&rig, "one", "done", after(250));
    // Shorter than 15 percent of the axis: it stays.
    record(&rig, "one", "running", after(280));
    // Its turn is over: that it stays so is nothing that happens.
    record(&rig, "one", "waiting_on_me", after(300));
    record(&rig, "one", "running", after(500));
    record(&rig, "one", "done", after(600));
    let got = timeline(&mut rig, json!({"fit": true, "resolution_seconds": 1})).await;
    let from: DateTime<Utc> = got["from"].as_str().unwrap().parse().unwrap();
    let before = after(200) - from;
    assert!(
        from.minute().is_multiple_of(15) && from.second() == 0,
        "{got}"
    );
    assert!(
        before >= Duration::zero() && before < Duration::minutes(15),
        "{got}"
    );
    let breaks = spans(&got["breaks"]);
    assert_eq!(breaks.len(), 1, "{got}");
    // A little of it stays on both sides.
    assert!((301..310).contains(&breaks[0].0), "{breaks:?}");
    assert!((490..500).contains(&breaks[0].1), "{breaks:?}");
    // The sums are those of the span asked for, fitted or not.
    let plain = timeline(&mut rig, json!({"resolution_seconds": 1})).await;
    assert_eq!(plain["from"], iso(start()));
    assert!(plain.get("breaks").is_none(), "{plain}");
    for sum in ["worked_seconds", "your_turn_seconds"] {
        assert_eq!(lane(&got, "one")[sum], lane(&plain, "one")[sum]);
    }
}

#[tokio::test]
async fn a_fitted_answer_to_an_empty_span_is_that_span() {
    let mut rig = rig().await;
    let got = timeline(&mut rig, json!({"fit": true})).await;
    assert_eq!(got["from"], iso(start()));
    assert!(got.get("breaks").is_none(), "{got}");
}

#[tokio::test]
async fn a_fitted_answer_joins_what_would_be_a_few_pixels_but_keeps_the_waits() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    let states = [
        // Several short ones are what most of them was, and never "mixed".
        (100, "waiting_on_me"),
        (106, "running"),
        (108, "waiting_on_me"),
        (114, "failed"),
        (116, "running"),
        // A wait is kept, and one 3 pixels after it belongs to it.
        (200, "waiting_on_me"),
        (203, "running"),
        (206, "waiting_on_me"),
        (212, "running"),
        (600, "done"),
    ];
    for (minute, state) in states {
        record(&rig, "one", state, after(minute));
    }
    let agent = |minute, end| line("one", after(minute), "subagent", end, Some("first"));
    let tag = |minute, name: &str| record_of("one", after(minute), "tag", json!({"text": name}));
    let lines = [
        asked("one", 200, 203, "question").to_vec(),
        asked("one", 206, 212, "question").to_vec(),
        vec![
            agent(300, false),
            tag(301, "v1"),
            tag(312, "v2"),
            agent(330, true),
        ],
    ];
    details(&rig, &lines.concat());
    // One pixel is a minute.
    let got = timeline(&mut rig, json!({"fit": true, "resolution_seconds": 60})).await;
    assert_eq!(
        pieces(&got, "one")[..5],
        [
            piece("worked", 0, 100),
            piece("your_turn", 100, 116),
            piece("worked", 116, 200),
            piece("waited", 200, 212),
            piece("worked", 212, 600)
        ],
        "{got}"
    );
    // The events are told, not drawn: each by itself, and no subagents.
    let kinds: Vec<_> = marks(&got, "one").into_iter().map(|m| (m.0, m.2)).collect();
    let kinds: Vec<_> = kinds.iter().map(|(k, at)| (k.as_str(), *at)).collect();
    assert_eq!(
        kinds,
        [
            ("question", 200),
            ("question", 206),
            ("tag", 301),
            ("tag", 312)
        ]
    );
}

#[tokio::test]
async fn a_joined_wait_says_how_many_it_is_and_takes_in_no_more_than_it_waited() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    // Three waits of 5 minutes close to each other, then ten of one minute with 7 between them.
    let near = [(100, 105), (107, 112), (114, 119)];
    let chain = (0..10).map(|n| (200 + 8 * n, 201 + 8 * n));
    let waits: Vec<(i64, i64)> = near.into_iter().chain(chain).collect();
    let mut lines = Vec::new();
    for (from, to) in &waits {
        record(&rig, "one", "waiting_on_me", after(*from));
        record(&rig, "one", "running", after(*to));
        lines.extend(asked("one", *from, *to, "question"));
    }
    record(&rig, "one", "done", after(600));
    details(&rig, &lines);
    // One pixel is a minute.
    let got = timeline(&mut rig, json!({"fit": true, "resolution_seconds": 60})).await;
    assert_eq!(got["fit"], true, "{got}");
    let all = lane(&got, "one")["pieces"].as_array().unwrap();
    let drawn: Vec<_> = all.iter().filter(|p| p["kind"] == "waited").collect();
    assert_eq!(drawn.len(), 11, "{got}");
    assert_eq!(drawn[0]["from"], iso(after(100)));
    assert_eq!(drawn[0]["to"], iso(after(119)));
    assert_eq!(
        (&drawn[0]["waits"], &drawn[0]["waited_seconds"]),
        (&json!(3), &json!(900))
    );
    assert!(drawn[1].get("waits").is_none(), "{got}");
    let plain = timeline(&mut rig, json!({"resolution_seconds": 60})).await;
    assert!(plain.get("fit").is_none(), "{plain}");
}

#[tokio::test]
async fn a_restart_in_an_idle_time_makes_one_break() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "waiting_on_me", after(60));
    record(&rig, "one", "running", after(560));
    record(&rig, "one", "done", after(600));
    let (store, minute) = (rig.store(), Duration::minutes(1));
    store.note_core_alive(after(299), minute).unwrap();
    store.note_core_alive(after(301), minute).unwrap();
    store
        .note_core_alive(Utc::now(), Duration::days(1))
        .unwrap();
    let got = timeline(&mut rig, json!({"fit": true, "resolution_seconds": 1})).await;
    assert_eq!(got["gaps"].as_array().unwrap().len(), 1, "{got}");
    let breaks = spans(&got["breaks"]);
    assert_eq!(breaks.len(), 1, "{breaks:?}");
    assert!(breaks[0].0 < 70 && breaks[0].1 > 550, "{breaks:?}");
}

#[tokio::test]
async fn a_removed_agent_that_did_next_to_nothing_is_short_and_moves_no_axis() {
    let mut rig = rig().await;
    let second = Duration::seconds(1);
    for (id, minute, seconds) in [("gone", 50, 30), ("long", 300, 90), ("here", 300, 30)] {
        record(&rig, id, "running", after(minute));
        record(&rig, id, "done", after(minute) + second * seconds);
    }
    for id in ["gone", "long"] {
        rig.store().delete_session(id).unwrap();
    }
    let got = timeline(&mut rig, json!({"fit": true})).await;
    assert_eq!(lane(&got, "gone")["short"], true, "{got}");
    assert!(lane(&got, "long").get("short").is_none(), "{got}");
    assert!(lane(&got, "here").get("short").is_none(), "{got}");
    let from: DateTime<Utc> = got["from"].as_str().unwrap().parse().unwrap();
    assert!(from > after(280), "{got}");
}

// Only its last seconds are in the span: how long it was there is not known from them.
#[tokio::test]
async fn an_agent_that_the_span_cuts_is_not_short() {
    let mut rig = rig().await;
    let second = Duration::seconds(1);
    record(&rig, "cut", "running", after(-120));
    record(&rig, "cut", "done", after(0) + second * 20);
    record(&rig, "gone", "running", after(1));
    record(&rig, "gone", "done", after(1) + second * 20);
    for id in ["cut", "gone"] {
        rig.store().delete_session(id).unwrap();
    }
    for fit in [true, false] {
        let got = timeline(&mut rig, json!({ "fit": fit })).await;
        assert!(lane(&got, "cut").get("short").is_none(), "{got}");
        assert_eq!(lane(&got, "gone")["short"], true, "{got}");
    }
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

#[tokio::test]
async fn an_agent_left_out_of_the_lanes_still_keeps_its_time_from_being_folded() {
    let mut rig = rig().await;
    for n in 0..200 {
        let id = format!("s{n}");
        record(&rig, &id, "running", after(0));
        record(&rig, &id, "done", after(10));
    }
    record(&rig, "late", "running", after(300));
    record(&rig, "late", "done", after(302));
    let got = timeline(&mut rig, json!({"fit": true})).await;
    assert_eq!(got["more_lanes"], 1);
    let breaks = spans(&got["breaks"]);
    assert_eq!(breaks.len(), 2, "{breaks:?}");
    assert!(breaks[0].1 < 300 && breaks[1].0 >= 302, "{breaks:?}");
}

#[tokio::test]
async fn each_pull_request_of_an_agent_is_followed_by_itself() {
    let mut rig = rig().await;
    record(&rig, "one", "done", after(0));
    record(&rig, "one", "running", after(300));
    details(
        &rig,
        &[
            // There before Core looked: nobody saw it being opened.
            pull("one", after(10), 40, "open", json!({"first": "seen open"})),
            pull("one", after(20), 41, "draft", json!({"first": "seen open"})),
            pull("one", after(30), 40, "merged", json!({})),
            pull("one", after(100), 41, "closed", json!({})),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        pieces(&got, "one")[..3],
        [
            piece("ended", 0, 10),
            piece("review", 10, 100),
            piece("ended", 100, 300)
        ]
    );
    assert_eq!(marks(&got, "one"), [mark("merged", "#40 merged", 30, None)]);
}

#[tokio::test]
async fn lines_of_an_earlier_version_are_read_without_guessing() {
    let mut rig = rig().await;
    record(&rig, "one", "waiting_on_me", after(0));
    record(&rig, "one", "done", after(100));
    details(
        &rig,
        &[
            line("one", after(1), "question", false, None),
            line("one", after(20), "question", true, None),
            line("one", after(40), "pull_request", false, Some("open")),
            // The same pull request, by name: the unnamed line is over with it.
            pull("one", after(150), 41, "merged", json!({})),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        marks(&got, "one"),
        [
            mark("question", "", 1, Some(20)),
            mark("merged", "#41 merged", 150, None),
        ]
    );
    assert_eq!(
        lane(&got, "one")["pieces"][1]["reason"],
        "terminal",
        "{got}"
    );
    let last = pieces(&got, "one").pop().unwrap();
    assert_eq!((last.0.as_str(), last.1), ("ended", 150), "{got}");
}

#[tokio::test]
async fn a_wait_is_of_the_kind_its_line_says() {
    let mut rig = rig().await;
    record(&rig, "one", "waiting_on_me", after(0));
    record(&rig, "one", "done", after(100));
    let wait = |minute, wait: &str, end: bool| {
        let fields = json!({"wait": wait, "end": end});
        record_of("one", after(minute), "question", fields)
    };
    details(
        &rig,
        &[
            wait(0, "interrupted", false),
            wait(100, "interrupted", true),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        lane(&got, "one")["pieces"][0]["reason"],
        "interrupted",
        "{got}"
    );
}

#[tokio::test]
async fn a_tag_is_marked_once_and_as_seen_unless_the_plan_log_has_it() {
    let mut rig = rig().await;
    rig.stop_core().await;
    let change = json!({"at": iso(after(20)), "group": "p", "goal": "a:one",
        "step": "tag:v2.3.0", "title": "Tag v2.3.0", "from": "todo", "to": "done"});
    std::fs::write(
        rig.cfg.data_dir.join("plan-log.jsonl"),
        format!("{change}\n"),
    )
    .unwrap();
    rig.start_core().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(300));
    let held = |minute, kind: &str, name: &str| {
        let fields = json!({"text": name, "repo": "acme/tool", "number": 41});
        record_of("one", after(minute), kind, fields)
    };
    details(
        &rig,
        &[
            held(50, "tag", "v2.3.0"),
            held(60, "tag", "v2.4.0"),
            held(90, "release", "v2.4.0"),
        ],
    );
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(
        marks(&got, "one"),
        [
            mark("tag", "v2.3.0", 20, None),
            mark("tag", "v2.4.0 seen", 60, None),
        ]
    );
}

#[tokio::test]
async fn marks_closer_than_one_pixel_are_one_that_counts_them() {
    let mut rig = rig().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(300));
    let agent = |minute, name: &str, end| line("one", after(minute), "subagent", end, Some(name));
    details(
        &rig,
        &[
            agent(5, "first", false),
            agent(8, "second", false),
            agent(10, "first", true),
            agent(30, "second", true),
            agent(100, "third", false),
            agent(101, "fourth", false),
            agent(102, "third", true),
            agent(200, "fifth", false),
            pull("one", after(201), 41, "merged", json!({})),
            pull("one", after(202), 42, "checks failed", json!({})),
        ],
    );
    let got = timeline(&mut rig, json!({"resolution_seconds": 600})).await;
    assert_eq!(
        marks(&got, "one"),
        [
            mark("subagent", "first (2)", 5, Some(30)),
            // One of the two has no end, so neither has the mark.
            mark("subagent", "third (2)", 100, None),
            // The most important of those there says what the mark is.
            mark("checks_failed", "#42 checks failed (3)", 200, None),
        ]
    );
}

#[tokio::test]
async fn many_marks_of_many_agents_are_joined_further() {
    let mut rig = rig().await;
    let mut lines = Vec::new();
    for n in 0..10 {
        let id = format!("s{n}");
        record(&rig, &id, "running", after(0));
        record(&rig, &id, "done", after(590));
        for minute in 0..450 {
            let at = after(minute);
            lines.push(line(&id, at, "circles", false, None));
            lines.push(line(&id, at, "circles", true, None));
        }
    }
    details(&rig, &lines);
    let got = timeline(&mut rig, json!({"resolution_seconds": 1})).await;
    let lanes = got["lanes"].as_array().unwrap();
    let count = |l: &Value| l["marks"].as_array().unwrap().len();
    let all: usize = lanes.iter().map(count).sum();
    assert!(all <= 3000, "{all}");
    assert!(lanes.iter().all(|l| count(l) > 100), "{all}");
    let stand_for: u64 = lanes[0]["marks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["count"].as_u64().unwrap_or(1))
        .sum();
    assert_eq!(stand_for, 450);
}

#[tokio::test]
async fn working_time_is_never_drawn_as_waiting_to_make_an_answer_smaller() {
    let mut rig = rig().await;
    let mut lines = Vec::new();
    for n in 0..16 {
        let id = format!("s{n}");
        for minute in 0..500 {
            let state = ["running", "waiting_on_me"][minute as usize % 2];
            record(&rig, &id, state, after(minute));
        }
        record(&rig, &id, "done", after(500));
        for minute in (1..500).step_by(2) {
            lines.extend(asked(&id, minute, minute + 1, "question"));
        }
    }
    details(&rig, &lines);
    let got = timeline(&mut rig, json!({"resolution_seconds": 30})).await;
    for lane in got["lanes"].as_array().unwrap() {
        let time = |v: &Value| v.as_str().unwrap().parse::<DateTime<Utc>>().unwrap();
        let drawn: i64 = lane["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["kind"] == "waited")
            .map(|p| (time(&p["to"]) - time(&p["from"])).num_seconds())
            .sum();
        assert_eq!(drawn, 250 * 60);
        assert_eq!(lane["waited_seconds"], 250 * 60);
    }
}

#[tokio::test]
async fn short_pieces_with_only_a_wait_beside_them_are_not_drawn_as_waiting() {
    let mut rig = rig().await;
    // A start of short pieces, then a wait.
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(1));
    record(&rig, "one", "waiting_on_me", after(2));
    record(&rig, "one", "done", after(100));
    // Work, a stop of Core, a moment of work, then a wait.
    record(&rig, "two", "running", after(150));
    record(&rig, "two", "waiting_on_me", after(203));
    record(&rig, "two", "done", after(300));
    let minute = Duration::minutes(1);
    let store = rig.store();
    store.note_core_alive(after(198), minute).unwrap();
    store.note_core_alive(after(200), minute).unwrap();
    store
        .note_core_alive(Utc::now(), Duration::days(1))
        .unwrap();
    details(
        &rig,
        &[
            asked("one", 2, 100, "question"),
            asked("two", 203, 300, "question"),
        ]
        .concat(),
    );
    let got = timeline(&mut rig, json!({"resolution_seconds": 600})).await;
    assert_eq!(
        pieces(&got, "one")[..2],
        [piece("mixed", 0, 2), piece("waited", 2, 100)],
        "{got}"
    );
    assert_eq!(
        pieces(&got, "two")[..3],
        [
            piece("worked", 150, 198),
            piece("worked", 200, 203),
            piece("waited", 203, 300)
        ],
        "{got}"
    );
}

/// The step of the one worked piece of the first 40 minutes, with `changes` in the plan log as
/// (minute, step, from, to).
async fn named_step(changes: &[(i64, &str, &str, &str)]) -> Value {
    let mut rig = rig().await;
    rig.stop_core().await;
    let log: Vec<String> = changes
        .iter()
        .map(|(minute, step, from, to)| {
            let mut line = json!({"at": iso(after(*minute)), "group": "p", "goal": "a:one",
                "step": step, "title": step, "to": to});
            if !from.is_empty() {
                line["from"] = json!(from);
            }
            format!("{line}\n")
        })
        .collect();
    std::fs::write(rig.cfg.data_dir.join("plan-log.jsonl"), log.concat()).unwrap();
    rig.start_core().await;
    record(&rig, "one", "running", after(0));
    record(&rig, "one", "done", after(40));
    let got = timeline(&mut rig, json!({})).await;
    assert_eq!(pieces(&got, "one")[0], piece("worked", 0, 40), "{got}");
    lane(&got, "one")["pieces"][0]["step"].clone()
}

#[tokio::test]
async fn a_piece_names_the_step_that_was_in_progress_longest_in_it() {
    let step = named_step(&[
        (0, "first", "", "running"),
        (10, "first", "running", "done"),
        (10, "second", "todo", "running"),
        (15, "second", "running", "done"),
        (15, "third", "todo", "running"),
        (21, "third", "running", "waiting"),
        (30, "third", "waiting", "running"),
        (37, "third", "running", "done"),
    ])
    .await;
    assert_eq!(step, "third");
}

#[tokio::test]
async fn a_step_whose_start_is_not_known_is_not_given_to_another() {
    // A log of 0.1.18: nothing says when the first began.
    let step = named_step(&[
        (20, "first", "running", "done"),
        (20, "second", "todo", "running"),
        (40, "second", "running", "done"),
    ])
    .await;
    assert_eq!(step, Value::Null);
    // Said to be done without ever being in progress.
    let step = named_step(&[
        (0, "first", "todo", "running"),
        (10, "first", "running", "done"),
        (30, "second", "todo", "done"),
        (30, "third", "todo", "running"),
        (35, "third", "running", "done"),
    ])
    .await;
    assert_eq!(step, Value::Null);
}

#[tokio::test]
async fn the_line_for_all_of_an_agents_work_is_no_step_of_it() {
    let step = named_step(&[(0, "work", "", "running"), (40, "work", "running", "done")]).await;
    assert_eq!(step, Value::Null);
    let step = named_step(&[
        (0, "work", "", "running"),
        (10, "first", "todo", "running"),
        (30, "first", "running", "done"),
        (40, "work", "running", "done"),
    ])
    .await;
    assert_eq!(step, "first");
}
