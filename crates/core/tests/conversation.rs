//! Reading the conversation of a paused engine through Core (`sessions.conversation`). The
//! conversations are invented.

mod common;
use common::direct::{id_of, rig, Rig};
use serde_json::{json, Value};

const ID: &str = "aaaaaaaa-0000-0000-0000-000000000002";

/// A Claude conversation of `lines` owner messages: "message 0" to "message {lines - 1}".
fn claude_log(rig: &Rig, lines: usize) {
    let project = rig.conversation_files().join("-work-shop");
    std::fs::create_dir_all(&project).unwrap();
    let text: String = (0..lines)
        .map(|n| {
            let line = json!({"type": "user", "timestamp": "2026-12-01T10:00:00Z",
                              "message": {"content": format!("message {n}")}});
            format!("{line}\n")
        })
        .collect();
    std::fs::write(project.join(format!("{ID}.jsonl")), text).unwrap();
}

/// Stores an engine of the session that is paused: its conversation is not the working one's.
fn pause_engine(rig: &Rig, id: &str, agent: &str, conversation: &str) {
    let store = rig.store();
    let mut session = store
        .list_sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap();
    let tab = json!({"agent": agent, "conversation_id": conversation});
    session.engines.push(serde_json::from_value(tab).unwrap());
    store.upsert_session(&session).unwrap();
}

/// The `n` and the text of every message of a view.
fn placed(view: &Value) -> Vec<(u64, String)> {
    view["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let text = m["text"][0]["text"].as_str().unwrap().to_string();
            (m["n"].as_u64().unwrap(), text)
        })
        .collect()
}

#[tokio::test]
async fn a_paused_conversation_is_read_in_pages() {
    let mut rig = rig().await;
    claude_log(&rig, 130);
    let id = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    pause_engine(&rig, &id, "claude", ID);

    let last = rig
        .ok(
            "sessions.conversation",
            json!({"id": id, "agent": "claude"}),
        )
        .await;
    assert_eq!(last["key"], json!(format!("claude:{ID}")), "{last}");
    let messages = placed(&last);
    assert_eq!(messages.len(), 60, "{last}");
    assert_eq!(messages[0], (70, "message 70".to_string()));
    assert_eq!(messages[59], (129, "message 129".to_string()));
    assert_eq!(last["earlier"], json!(true), "{last}");
    assert_eq!(last["later"], json!(false), "{last}");

    let middle = rig
        .ok(
            "sessions.conversation",
            json!({"id": id, "agent": "claude", "from": 10, "count": 5}),
        )
        .await;
    assert_eq!(
        placed(&middle),
        [
            (10, "message 10"),
            (11, "message 11"),
            (12, "message 12"),
            (13, "message 13"),
            (14, "message 14")
        ]
        .map(|(n, text)| (n, text.to_string()))
    );
    assert_eq!(middle["earlier"], json!(true), "{middle}");
    assert_eq!(middle["later"], json!(true), "{middle}");

    let first = rig
        .ok(
            "sessions.conversation",
            json!({"id": id, "agent": "claude", "from": 0, "count": 5}),
        )
        .await;
    assert_eq!(first["earlier"], json!(false), "{first}");
    assert_eq!(first["later"], json!(true), "{first}");
}

#[tokio::test]
async fn an_engine_without_a_tab_is_not_found() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    let (code, message) = rig
        .err(
            "sessions.conversation",
            json!({"id": id, "agent": "opencode"}),
        )
        .await;
    assert_eq!(code, -32001, "{message}");
}
