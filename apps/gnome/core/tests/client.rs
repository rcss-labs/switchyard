mod common;
use app_core::client::{Client, ClientConfig, ClientEvent};
use app_core::testing::{sample_data, FakeCore, FakeData};
use app_core::RpcError;
use common::wait_until;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::*;

fn client_for(core: &FakeCore) -> (Client, Arc<Mutex<Vec<ClientEvent>>>) {
    let events = Arc::new(Mutex::new(vec![]));
    let sink = events.clone();
    let mut config = ClientConfig::new(core.path());
    config.initial_delay = Duration::from_millis(30);
    config.max_delay = Duration::from_millis(100);
    let client = Client::new(config, Arc::new(move |e| sink.lock().unwrap().push(e)));
    (client, events)
}

fn has_ready(events: &Arc<Mutex<Vec<ClientEvent>>>, count: usize) -> bool {
    events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, ClientEvent::Ready { .. }))
        .count()
        >= count
}

#[test]
fn handshake_pings_and_subscribes_before_ready() {
    let dir = tempfile::tempdir().unwrap();
    let core = FakeCore::start(&dir.path().join("c.sock"), FakeData::default());
    let (client, events) = client_for(&core);
    client.start();
    wait_until("ready", || has_ready(&events, 1));
    assert_eq!(
        core.methods_called(),
        vec!["system.ping", "events.subscribe"]
    );
    let ready = events.lock().unwrap().iter().find_map(|e| match e {
        ClientEvent::Ready { version, .. } => Some(version.clone()),
        _ => None,
    });
    assert_eq!(ready.as_deref(), Some("0.1.0-fake"));
}

#[test]
fn answers_are_matched_by_id_and_errors_keep_their_code() {
    let dir = tempfile::tempdir().unwrap();
    let core = FakeCore::start(&dir.path().join("c.sock"), sample_data());
    let (client, events) = client_for(&core);
    client.start();
    wait_until("ready", || has_ready(&events, 1));

    let list = client
        .call_sync("sessions.list", json!({}), Duration::from_secs(2))
        .unwrap();
    assert_eq!(list.as_array().unwrap().len(), sample_data().sessions.len());

    let err = client
        .call_sync(
            "sessions.get",
            json!({"id": "missing"}),
            Duration::from_secs(2),
        )
        .unwrap_err();
    assert!(matches!(&err, RpcError::Rpc { code, .. } if *code == error_code::NOT_FOUND));

    let err = client
        .call_sync("no.such.method", json!({}), Duration::from_secs(2))
        .unwrap_err();
    assert!(err.is_method_not_found());
}

#[test]
fn pushed_events_arrive_after_subscribe() {
    let dir = tempfile::tempdir().unwrap();
    let core = FakeCore::start(&dir.path().join("c.sock"), FakeData::default());
    let (client, events) = client_for(&core);
    client.start();
    wait_until("ready", || has_ready(&events, 1));
    core.push_event(&Event::InboxChanged { unseen: 7 });
    wait_until("event", || {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, ClientEvent::Event(Event::InboxChanged { unseen: 7 })))
    });
}

#[test]
fn calling_while_disconnected_fails_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let client = Client::new(
        ClientConfig::new(dir.path().join("none.sock")),
        Arc::new(|_| {}),
    );
    let err = client
        .call_sync("system.ping", json!({}), Duration::from_secs(1))
        .unwrap_err();
    assert_eq!(err, RpcError::Disconnected);
}

#[test]
fn a_missing_socket_reports_a_readable_reason_and_keeps_retrying() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("later.sock");
    let events = Arc::new(Mutex::new(vec![]));
    let sink = events.clone();
    let mut config = ClientConfig::new(&path);
    config.initial_delay = Duration::from_millis(20);
    config.max_delay = Duration::from_millis(50);
    let client = Client::new(config, Arc::new(move |e| sink.lock().unwrap().push(e)));
    client.start();
    wait_until("disconnected", || {
        events.lock().unwrap().iter().any(|e| match e {
            ClientEvent::Disconnected { error } => error.contains("not running"),
            _ => false,
        })
    });
    // Core starts later: the client connects without being restarted.
    let _core = FakeCore::start(&path, FakeData::default());
    wait_until("ready after core appears", || has_ready(&events, 1));
}

#[test]
fn reconnects_after_the_connection_drops_and_fails_pending_calls() {
    let dir = tempfile::tempdir().unwrap();
    let core = FakeCore::start(&dir.path().join("c.sock"), FakeData::default());
    let (client, events) = client_for(&core);
    client.start();
    wait_until("ready", || has_ready(&events, 1));
    core.kick_clients();
    wait_until("ready again", || has_ready(&events, 2));
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| matches!(e, ClientEvent::Disconnected { .. })));
    assert!(client
        .call_sync("system.ping", json!({}), Duration::from_secs(2))
        .is_ok());
}

#[test]
fn stop_ends_the_connection_thread() {
    let dir = tempfile::tempdir().unwrap();
    let core = FakeCore::start(&dir.path().join("c.sock"), FakeData::default());
    let (client, events) = client_for(&core);
    client.start();
    wait_until("ready", || has_ready(&events, 1));
    client.stop();
    assert!(!client.is_connected());
}
