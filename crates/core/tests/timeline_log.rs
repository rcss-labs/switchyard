//! `timeline.jsonl`: kept from now for the timeline of 0.1.16.

mod common;

use chrono::{Duration, Utc};
use common::direct::{id_of, rig, Rig};
use serde_json::{json, Value};

fn lines(rig: &Rig) -> Vec<Value> {
    std::fs::read_to_string(rig.cfg.data_dir.join("timeline.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// `kind` and whether it ends, of each line of one agent.
fn of(rig: &Rig, id: &str) -> Vec<(String, bool)> {
    lines(rig)
        .iter()
        .filter(|l| l["session_id"] == id)
        .map(|l| {
            let kind = l["kind"].as_str().unwrap().to_string();
            (kind, l["end"] == true)
        })
        .collect()
}

#[tokio::test]
async fn a_question_writes_its_start_and_end() {
    let mut rig = rig().await;
    let folder = rig.root.join("home/shop");
    std::fs::create_dir_all(&folder).unwrap();
    let session = rig
        .create(
            json!({"kind": "folder", "path": folder}),
            json!({"first_prompt": "x", "agent": "claude"}),
        )
        .await;
    let id = id_of(&session);
    let call = json!({"tool_name": "Bash", "tool_input": {"command": "deploy --password hunter2"}});
    rig.event(&id, "PermissionRequest", call.clone()).await;
    rig.event(&id, "PostToolUse", call).await;
    let worker = json!({"agent_id": "a1", "agent_type": "Explore"});
    rig.event(&id, "SubagentStart", worker.clone()).await;
    // A subagent's hooks say nothing about the agent itself.
    assert_eq!(rig.session(&id).await["state"], "running");
    rig.event(&id, "SubagentStop", worker).await;

    let pair = |kind: &str| [(kind.to_string(), false), (kind.to_string(), true)];
    let expected = [pair("question"), pair("subagent")].concat();
    assert_eq!(of(&rig, &id), expected, "{:?}", lines(&rig));
    let all = lines(&rig);
    assert!(all.iter().all(|l| l["at"].is_string()), "{all:?}");
    assert!(all[0]["text"].is_string(), "{all:?}");
    assert_eq!(all[2]["text"], "Explore");
    let file = std::fs::read_to_string(rig.cfg.data_dir.join("timeline.jsonl")).unwrap();
    assert!(!file.contains("hunter2"), "{file}");
}

async fn restarted_with(text: String) -> Rig {
    let mut rig = rig().await;
    rig.stop_core().await;
    std::fs::write(rig.cfg.data_dir.join("timeline.jsonl"), text).unwrap();
    rig.start_core().await;
    rig
}

fn line(days_ago: i64, id: &str) -> String {
    let at = Utc::now() - Duration::days(days_ago);
    format!("{}\n", json!({"at": at, "session_id": id, "kind": "limit"}))
}

#[tokio::test]
async fn lines_older_than_thirty_days_are_dropped() {
    let rig = restarted_with(line(31, "old") + &line(29, "kept")).await;
    let ids: Vec<Value> = lines(&rig)
        .iter()
        .map(|l| l["session_id"].clone())
        .collect();
    assert_eq!(ids, ["kept"]);
}

#[tokio::test]
async fn a_broken_line_is_skipped() {
    let rig = restarted_with(format!("not json\n{}{{\"at\":", line(1, "kept"))).await;
    let ids: Vec<Value> = lines(&rig)
        .iter()
        .map(|l| l["session_id"].clone())
        .collect();
    assert_eq!(ids, ["kept"]);
}

#[tokio::test]
async fn a_wait_says_its_kind() {
    let mut rig = rig().await;
    let folder = rig.root.join("home/shop");
    std::fs::create_dir_all(&folder).unwrap();
    let session = rig
        .create(
            json!({"kind": "folder", "path": folder}),
            json!({"first_prompt": "x", "agent": "claude"}),
        )
        .await;
    let id = id_of(&session);
    let call = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    let done = |call: &Value| call.clone();
    rig.event(&id, "PermissionRequest", done(&call)).await;
    rig.event(&id, "PostToolUse", done(&call)).await;
    let notice = json!({"notification_type": "permission_prompt"});
    rig.event(&id, "Notification", notice).await;
    rig.event(&id, "PostToolUse", done(&call)).await;
    // Its terminal and Core go away in the middle of a turn: the run is interrupted.
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go on"}))
        .await;
    let yard = rig.yard(&id).await;
    let mut cli = yard.vanish().await;
    rig.stop_core().await;
    cli.end();
    rig.start_core().await;
    rig.wait_for(&id, "interrupted", |s| s["waiting_reason"] == "interrupted")
        .await;
    let waits: Vec<(Value, bool)> = lines(&rig)
        .iter()
        .filter(|l| l["kind"] == "question")
        .map(|l| (l["wait"].clone(), l["end"] == true))
        .collect();
    let pair = |wait: &str| [(json!(wait), false), (json!(wait), true)];
    let mut expected = [pair("question"), pair("terminal")].concat();
    expected.push((json!("interrupted"), false));
    assert_eq!(waits, expected, "{:?}", lines(&rig));
}

#[tokio::test]
async fn a_question_in_place_of_a_terminal_one_has_lines_of_its_own() {
    let mut rig = rig().await;
    let folder = rig.root.join("home/shop");
    std::fs::create_dir_all(&folder).unwrap();
    let session = rig
        .create(
            json!({"kind": "folder", "path": folder}),
            json!({"first_prompt": "x", "agent": "claude"}),
        )
        .await;
    let id = id_of(&session);
    let notice = json!({"notification_type": "permission_prompt"});
    rig.event(&id, "Notification", notice).await;
    let call = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    rig.event(&id, "PermissionRequest", call).await;
    let waits: Vec<(Value, bool, bool)> = lines(&rig)
        .iter()
        .filter(|l| l["kind"] == "question")
        .map(|l| (l["wait"].clone(), l["end"] == true, l["text"].is_string()))
        .collect();
    assert_eq!(
        waits,
        [
            (json!("terminal"), false, false),
            (json!("terminal"), true, false),
            (json!("question"), false, true),
        ],
        "{:?}",
        lines(&rig)
    );
}
