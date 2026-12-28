//! Search old work through Core. The conversations are invented.

mod common;
use common::direct::{id_of, rig, Rig};
use common::Client;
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

/// Sends one request line on a connection of its own and prints the line that comes back.
const SEND: &str = r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; print $s "$ARGV[1]\n"; alarm 20; print scalar <$s>"#;

#[tokio::test]
async fn a_conversation_continued_by_an_agent_is_told_like_any_other_opening() {
    let mut rig = rig().await;
    conversation(&rig, &rig.root.display().to_string());
    let key = hit(&mut rig).await["key"].clone();
    let planner = id_of(&rig.scratch(json!({"name": "planner"})).await);
    // The test process is the planner's run, so its child is a process of that agent.
    let _run = rig.yard(&planner).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;

    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "search.continue",
        "params": {"key": key}});
    let mut perl = std::process::Command::new("perl");
    perl.args(["-MIO::Socket::UNIX", "-e", SEND])
        .arg(&rig.cfg.socket_path)
        .arg(request.to_string());
    let said = tokio::task::spawn_blocking(move || perl.output().unwrap())
        .await
        .unwrap();
    let answer: Value = serde_json::from_slice(&said.stdout).unwrap();
    let opened = &answer["result"];
    let by_planner = json!({"agent": "planner", "host": "local"});
    assert_eq!(opened["opened_by"], by_planner, "{answer}");
    let session = rig.session(&id_of(opened)).await;
    assert_eq!(session["opened_by"], by_planner, "{session}");
    assert_eq!(session["conversation_id"], ID, "{session}");
    let notices = common::direct::notices(&mut listener, "agent_opened", 1).await;
    let name = session["name"].as_str().unwrap();
    assert_eq!(
        notices,
        [format!("planner opened the Claude Code agent {name}")]
    );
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

/// An app searches again when it hears that the index changed, and every search wakes a look over
/// the files: a slow look that found nothing new must not be told, or the two never end.
#[tokio::test]
async fn a_slow_look_that_changed_nothing_is_not_announced() {
    let mut rig = rig().await;
    conversation(&rig, "/work/shop");
    hit(&mut rig).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    // Whatever the first filling still says.
    told(&mut listener).await;

    // Another writer holds the index, so the next look takes more than a second.
    let other = rusqlite::Connection::open(rig.cfg.data_dir.join("search.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    rig.ok("search.query", json!({"words": "invoice"})).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    other.execute_batch("COMMIT").unwrap();
    assert_eq!(told(&mut listener).await, Vec::<Value>::new());
}

/// The `search_index_changed` events of the next second.
async fn told(listener: &mut Client) -> Vec<Value> {
    let mut events = Vec::new();
    while let Ok(Some(line)) =
        tokio::time::timeout(Duration::from_secs(1), listener.recv_forever()).await
    {
        if line["params"]["type"] == "search_index_changed" {
            events.push(line["params"]["data"].clone());
        }
    }
    events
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

#[tokio::test]
async fn a_hit_in_a_paused_conversation_names_its_agent() {
    let mut rig = rig().await;
    conversation(&rig, &rig.root.display().to_string());
    let id = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    pause_engine(&rig, &id, "claude", ID);
    assert_eq!(hit(&mut rig).await["session_id"], json!(id));
}

#[tokio::test]
async fn a_paused_conversation_is_not_continued_by_a_second_agent() {
    let mut rig = rig().await;
    conversation(&rig, &rig.root.display().to_string());
    let id = id_of(&rig.scratch(json!({"agent": "codex"})).await);
    pause_engine(&rig, &id, "claude", ID);
    hit(&mut rig).await;
    let key = format!("claude:{ID}");
    let (code, message) = rig.err("search.continue", json!({"key": key})).await;
    assert_eq!(code, -32005, "{message}");
}
