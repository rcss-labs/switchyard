//! Search old work through Core. The conversations are invented.

mod common;
use common::direct::{rig, Rig};
use serde_json::{json, Value};
use std::time::Duration;

const ID: &str = "aaaaaaaa-0000-0000-0000-000000000001";

fn conversation(rig: &Rig, folder: &str) {
    let project = rig.conversation_files().join("-work-shop");
    std::fs::create_dir_all(&project).unwrap();
    let line = json!({"type": "user", "cwd": folder, "timestamp": "2026-12-01T10:00:00Z",
                      "message": {"content": "fix the invoice export"}});
    std::fs::write(project.join(format!("{ID}.jsonl")), format!("{line}\n")).unwrap();
}

async fn hit(rig: &mut Rig) -> Value {
    for _ in 0..200 {
        let found = rig.ok("search.query", json!({"words": "invoice"})).await;
        if let Some(hit) = found["hits"].get(0) {
            return hit.clone();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never found");
}

#[tokio::test]
async fn a_conversation_from_outside_is_found_read_and_continued_in_another_folder() {
    let mut rig = rig().await;
    let gone = rig.root.join("gone").display().to_string();
    conversation(&rig, &gone);
    let found = hit(&mut rig).await;
    let key = format!("claude:{ID}");
    assert_eq!(found["key"], json!(key), "{found}");
    assert_eq!(found["folder_exists"], false);
    assert!(found.get("session_id").is_none());
    let view = rig
        .ok(
            "search.conversation",
            json!({"key": key, "words": "export"}),
        )
        .await;
    assert_eq!(view["matches"], json!([0]), "{view}");

    let (code, message) = rig.err("search.continue", json!({"key": key})).await;
    assert_eq!(code, -32005, "{message}");
    let folder = rig.root.display().to_string();
    let session = rig
        .ok("search.continue", json!({"key": key, "folder": folder}))
        .await;
    let id = session["id"].as_str().unwrap().to_string();
    let session = rig
        .wait_for(&id, "prepared", |s| s["state"] != "preparing")
        .await;
    assert_eq!(session["conversation_id"], ID, "{session}");
    assert_eq!(session["state"], "waiting_on_me", "{session}");
    let launch = rig.yard(&id).await.launch();
    let argv = &launch.argv;
    let resumed = argv.windows(2).any(|w| w[0] == "--resume" && w[1] == ID);
    assert!(
        resumed && !argv.iter().any(|a| a == "--session-id"),
        "{argv:?}"
    );

    // Now an agent has it.
    assert_eq!(hit(&mut rig).await["session_id"], json!(id));
    let (code, _) = rig.err("search.continue", json!({"key": key})).await;
    assert_eq!(code, -32005);
    rig.ok("search.rebuild", Value::Null).await;
    hit(&mut rig).await;
    let status = rig.ok("search.status", Value::Null).await;
    assert_eq!(status["projects"], json!(["gone"]), "{status}");
}

#[tokio::test]
async fn a_broken_index_is_made_anew_by_rebuild() {
    let mut rig = rig().await;
    conversation(&rig, "/work/shop");
    std::fs::create_dir_all(&rig.cfg.data_dir).unwrap();
    for name in ["search.db", "search.db-wal", "search.db-shm"] {
        std::fs::write(rig.cfg.data_dir.join(name), "not a database ".repeat(100)).unwrap();
    }
    let (code, _) = rig.err("search.query", json!({"words": "invoice"})).await;
    assert_eq!(code, -32603);
    rig.ok("search.rebuild", Value::Null).await;
    hit(&mut rig).await;
}
