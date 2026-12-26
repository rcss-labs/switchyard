//! `launcher.query` against a real Core: what the desktop's search is answered.

mod common;
use common::direct::{rig, Rig};
use common::Client;
use serde_json::{json, Value};
use switchyard_core::dispatch::Dispatcher;
use switchyard_core::{api::Scope, bus::EventBus};

/// Stores a finished agent and a ticket, as Core keeps them.
fn seed(rig: &Rig) {
    let store = rig.store();
    let session = json!({"id": "s1", "name": "login fix", "agent": "claude", "host": "local",
        "workspace_kind": "scratch", "path": rig.root.join("s1"), "tmux_target": "t",
        "state": "done", "created_at": "2026-03-04T10:00:00Z"});
    store
        .upsert_session(&serde_json::from_value(session).unwrap())
        .unwrap();
    let item = json!({"id": "jira:DO-1", "source": "jira", "external_id": "DO-1",
        "url": "https://x.example/DO-1", "title": "Login page is blank", "body": "",
        "status": "open", "seen": false, "dismissed": false,
        "updated_at": "2026-03-04T10:00:00Z"});
    store
        .upsert_source_item(&serde_json::from_value(item).unwrap())
        .unwrap();
}

async fn found(rig: &mut Rig, words: &str) -> Vec<(String, String)> {
    let answer = rig.ok("launcher.query", json!({"words": words})).await;
    let entries = answer["entries"].as_array().unwrap();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    entries
        .iter()
        .map(|e| (text(&e["kind"]), text(&e["title"])))
        .collect()
}

fn pair(kind: &str, title: &str) -> (String, String) {
    (kind.into(), title.into())
}

#[tokio::test]
async fn the_method_answers_and_ping_names_it() {
    let mut rig = rig().await;
    seed(&rig);
    let ping = rig.ok("system.ping", Value::Null).await;
    let capabilities = ping["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("launcher")), "{ping}");
    assert_eq!(found(&mut rig, "login").await, [pair("agent", "login fix")]);
    // A removed agent is not found.
    let removed = rig.ok("sessions.remove", json!({"ids": ["s1"]})).await;
    assert_eq!(removed["removed"], json!(["s1"]), "{removed}");
    assert!(found(&mut rig, "login").await.is_empty());
}

#[tokio::test]
async fn a_host_link_cannot_ask() {
    let rig = rig().await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    let dispatcher = Dispatcher::new(engine, EventBus::new(), "1".into());
    let host = Scope::Host("box".into());
    let refused = dispatcher
        .call(&host, None, "launcher.query", json!({"words": "yard"}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, -32601);
    let mut owner = Client::connect(&rig.cfg.socket_path).await;
    let answer = owner
        .call(1, "launcher.query", json!({"words": "yard"}))
        .await;
    assert!(answer["result"]["entries"].is_array(), "{answer}");
}

#[tokio::test]
async fn the_two_switches_are_saved_and_kept_by_a_save_that_does_not_send_them() {
    let mut rig = rig().await;
    seed(&rig);
    // Jira and GitHub items are listed without their source being on.
    let agent = pair("agent", "login fix");
    assert_eq!(found(&mut rig, "login").await, std::slice::from_ref(&agent));

    let switches = json!({"agents": true, "inbox": true});
    rig.ok("settings.save", json!({"settings": {"launcher": switches}}))
        .await;
    let both = [agent.clone(), pair("item", "Login page is blank")];
    assert_eq!(found(&mut rig, "login").await, both);

    rig.ok(
        "settings.save",
        json!({"settings": {"poll_interval_seconds": 90}}),
    )
    .await;
    let settings = rig.ok("settings.get", Value::Null).await;
    assert_eq!(settings["launcher"], switches);
    assert_eq!(found(&mut rig, "login").await, both);

    // A dismissed item is not offered.
    rig.ok("inbox.dismiss", json!({"id": "jira:DO-1"})).await;
    assert_eq!(found(&mut rig, "login").await, [agent]);

    // Names off switches both off.
    let off = json!({"agents": false, "inbox": true});
    rig.ok("settings.save", json!({"settings": {"launcher": off}}))
        .await;
    assert!(found(&mut rig, "login").await.is_empty());
}

/// How often `connectors_changed` came: it waits long for the `expected` ones, then a moment for
/// one too many.
async fn told(watcher: &mut Client, expected: usize) -> usize {
    let mut count = 0;
    loop {
        let wait = std::time::Duration::from_millis(if count < expected { 20_000 } else { 500 });
        let Ok(Some(line)) = tokio::time::timeout(wait, watcher.recv_forever()).await else {
            return count;
        };
        count += usize::from(line["params"]["type"] == "connectors_changed");
    }
}

/// The apps read the settings again at `connectors_changed`; the Mac then takes the names out of
/// its search index, also when another program switched them off.
#[tokio::test]
async fn a_changed_switch_is_told_to_every_app() {
    let mut rig = rig().await;
    let mut watcher = Client::connect(&rig.cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;
    let same = json!({"settings": {"launcher": {"agents": true, "inbox": false}}});
    rig.ok("settings.save", same).await;
    assert_eq!(told(&mut watcher, 0).await, 0);
    let off = json!({"settings": {"launcher": {"agents": false, "inbox": false}}});
    rig.ok("settings.save", off).await;
    assert_eq!(told(&mut watcher, 1).await, 1);
}
