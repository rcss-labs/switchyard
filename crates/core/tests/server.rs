mod common;
use common::*;
use serde_json::{json, Value};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::Duration;
use switchyard_core::admin::AdminTokens;
use switchyard_core::api::{NotIntegrated, Scope};
use switchyard_core::bus::EventBus;
use switchyard_core::server::{Server, ServerConfig};
use switchyard_proto::{error_code, Event};
use switchyard_runner::secure_socket::{current_uid, BindError};

fn code(v: &Value) -> i64 {
    v["error"]["code"]
        .as_i64()
        .unwrap_or_else(|| panic!("no error in {v}"))
}

#[tokio::test]
async fn ping_returns_the_version() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    let r = c.call(1, "system.ping", Value::Null).await;
    assert_eq!(r["result"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(r["id"], 1);
}

#[tokio::test]
async fn socket_is_private() {
    let h = start();
    assert_eq!(std::fs::metadata(&h.socket).unwrap().mode() & 0o777, 0o600);
    assert_eq!(std::fs::metadata(h.dir.path()).unwrap().mode() & 0o077, 0);
}

#[tokio::test]
async fn bad_input_gets_the_right_error_codes() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    c.send_raw("{not json").await;
    let r = c.recv().await.unwrap();
    assert_eq!(code(&r), error_code::PARSE);
    assert_eq!(r["id"], Value::Null);

    assert_eq!(
        code(&c.call(2, "no.such", json!({})).await),
        error_code::METHOD_NOT_FOUND
    );
    assert_eq!(
        code(&c.call(3, "sessions.get", json!({"id": 5})).await),
        error_code::INVALID_PARAMS
    );
    assert_eq!(
        code(&c.call(4, "sessions.get", json!({})).await),
        error_code::INVALID_PARAMS
    );

    c.send_raw(r#"{"jsonrpc":"1.0","id":9,"method":"system.ping"}"#)
        .await;
    assert_eq!(code(&c.recv().await.unwrap()), -32600);
    c.send_raw(r#"{"jsonrpc":"2.0","id":"str","method":"system.ping"}"#)
        .await;
    assert_eq!(code(&c.recv().await.unwrap()), -32600);
    // A notification gets no answer; the next request is answered normally.
    c.send_raw(r#"{"jsonrpc":"2.0","method":"system.ping"}"#)
        .await;
    assert!(c
        .call(5, "system.ping", Value::Null)
        .await
        .get("result")
        .is_some());
}

#[tokio::test]
async fn oversized_lines_are_refused_and_the_connection_closed() {
    let h = start_with(|c| c.max_line_bytes = 1024);
    let mut c = Client::connect(&h.socket).await;
    c.send_raw(&"x".repeat(5000)).await;
    let r = c.recv().await.unwrap();
    assert_eq!(code(&r), error_code::PARSE);
    assert!(c.recv().await.is_none(), "connection must close");
    // The daemon is still fine for others.
    let mut c2 = Client::connect(&h.socket).await;
    assert!(c2
        .call(1, "system.ping", Value::Null)
        .await
        .get("result")
        .is_some());
}

#[tokio::test]
async fn admin_methods_need_a_valid_token() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    let r = c.call(1, "policies.delete", json!({"name": "x"})).await;
    assert_eq!(code(&r), error_code::ADMIN_REQUIRED);
    let r = c
        .call(
            2,
            "policies.delete",
            json!({"name": "x", "admin_token": "forged"}),
        )
        .await;
    assert_eq!(code(&r), error_code::ADMIN_REQUIRED);
    assert!(
        h.api.calls.lock().unwrap().is_empty(),
        "the api must not see unauthorised calls"
    );

    let unlock = c.call(3, "admin.unlock", Value::Null).await;
    let token = unlock["result"]["admin_token"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(unlock["result"]["expires_at"].is_string());
    let r = c
        .call(
            4,
            "policies.delete",
            json!({"name": "x", "admin_token": token}),
        )
        .await;
    assert_eq!(r["result"], json!({}));

    // `always` approvals need the token inside DecideApproval.
    let always = json!({"id": "a", "decision": "always", "answered_from": "app"});
    assert_eq!(
        code(&c.call(5, "approvals.decide", always).await),
        error_code::ADMIN_REQUIRED
    );
    let once = json!({"id": "a", "decision": "once", "answered_from": "app"});
    assert_eq!(
        code(&c.call(6, "approvals.decide", once).await),
        error_code::INTERNAL
    ); // reached the fake api
}

#[tokio::test]
async fn admin_tokens_expire() {
    use std::sync::atomic::{AtomicI64, Ordering};
    let dir = private_tempdir();
    let socket = dir.path().join("core.sock");
    let offset = Arc::new(AtomicI64::new(0));
    let (base, o) = (chrono::Utc::now(), offset.clone());
    let server = Server::bind_with(
        ServerConfig::new(socket.clone()),
        Arc::new(FakeApi::default()),
        EventBus::new(),
        move |ttl| {
            AdminTokens::new(
                ttl,
                Arc::new(move || base + chrono::Duration::seconds(o.load(Ordering::SeqCst))),
            )
        },
    )
    .unwrap();
    tokio::spawn(server.run());
    let mut c = Client::connect(&socket).await;
    let token = c.call(1, "admin.unlock", Value::Null).await["result"]["admin_token"]
        .as_str()
        .unwrap()
        .to_string();
    let params = json!({"name": "x", "admin_token": token});
    assert!(c
        .call(2, "policies.delete", params.clone())
        .await
        .get("result")
        .is_some());
    offset.store(301, Ordering::SeqCst); // five minutes plus a second
    assert_eq!(
        code(&c.call(3, "policies.delete", params).await),
        error_code::ADMIN_REQUIRED
    );
}

#[tokio::test]
async fn unintegrated_handlers_say_so() {
    let dir = private_tempdir();
    let socket = dir.path().join("core.sock");
    let server = Server::bind(
        ServerConfig::new(socket.clone()),
        Arc::new(NotIntegrated),
        EventBus::new(),
    )
    .unwrap();
    tokio::spawn(server.run());
    let mut c = Client::connect(&socket).await;
    let r = c.call(1, "sessions.list", Value::Null).await;
    assert_eq!(code(&r), error_code::INTERNAL);
    assert!(r["error"]["message"]
        .as_str()
        .unwrap()
        .contains("not integrated"));
}

#[tokio::test]
async fn slow_requests_do_not_block_fast_ones_on_the_same_connection() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    c.send(1, "sessions.get", json!({"id": "slow"})).await;
    c.send(2, "system.ping", Value::Null).await;
    let first = c.recv().await.unwrap();
    assert_eq!(first["id"], 2, "the fast answer must overtake the slow one");
    assert_eq!(c.recv().await.unwrap()["id"], 1);
}

#[tokio::test]
async fn subscribers_receive_events() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    assert_eq!(
        c.call(1, "events.subscribe", Value::Null).await["result"],
        json!({})
    );
    h.bus.publish(&Event::InboxChanged { unseen: 7 });
    let ev = c.recv().await.unwrap();
    assert_eq!(ev["method"], "event");
    assert_eq!(
        ev["params"],
        json!({"type": "inbox_changed", "data": {"unseen": 7}})
    );
    assert!(ev.get("id").is_none());
}

#[tokio::test]
async fn a_slow_subscriber_cannot_block_others() {
    let h = start();
    let mut fast = Client::connect(&h.socket).await;
    fast.call(1, "events.subscribe", Value::Null).await;

    // The slow client subscribes and then never reads.
    let mut slow = Client::connect(&h.socket).await;
    slow.call(1, "events.subscribe", Value::Null).await;
    assert_eq!(h.bus.subscriber_count(), 2);

    let big = "x".repeat(8000);
    let started = std::time::Instant::now();
    let reader = tokio::spawn(async move {
        let mut seen = 0;
        while seen < 2000 {
            if fast.recv().await.is_none() {
                break;
            }
            seen += 1;
        }
        seen
    });
    for i in 0..2000 {
        h.bus.publish(&Event::Notice {
            kind: switchyard_proto::NoticeKind::AgentFinished,
            title: format!("t{i}"),
            body: big.clone(),
            session_id: None,
        });
        tokio::task::yield_now().await;
    }
    // The slow client never reads, so a blocked publisher would wait for good. The limit is far above
    // what a busy machine needs for these 16 MB.
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "publishing must not block"
    );
    assert_eq!(
        reader.await.unwrap(),
        2000,
        "the fast client gets every event"
    );
    assert_eq!(
        h.bus.subscriber_count(),
        1,
        "the slow client was disconnected"
    );
}

#[tokio::test]
async fn a_second_core_never_replaces_a_live_one() {
    let h = start();
    let err = Server::bind(
        ServerConfig::new(h.socket.clone()),
        Arc::new(FakeApi::default()),
        EventBus::new(),
    )
    .err()
    .expect("must refuse");
    assert!(matches!(
        err,
        BindError::AlreadyRunning(_) | BindError::LockHeld(_)
    ));
    let mut c = Client::connect(&h.socket).await;
    assert!(c
        .call(1, "system.ping", Value::Null)
        .await
        .get("result")
        .is_some());
}

#[tokio::test]
async fn a_stale_socket_from_a_crashed_core_is_replaced() {
    let dir = private_tempdir();
    let socket = dir.path().join("core.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let server = Server::bind(
        ServerConfig::new(socket.clone()),
        Arc::new(FakeApi::default()),
        EventBus::new(),
    )
    .unwrap();
    tokio::spawn(server.run());
    let mut c = Client::connect(&socket).await;
    assert!(c
        .call(1, "system.ping", Value::Null)
        .await
        .get("result")
        .is_some());
}

#[tokio::test]
async fn peers_with_another_uid_are_dropped() {
    let h = start_with(|c| c.expected_uid = current_uid() + 1);
    let mut c = Client::connect(&h.socket).await;
    c.send(1, "system.ping", Value::Null).await;
    assert!(c.recv().await.is_none(), "no response for a foreign uid");
    assert!(h.api.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn shutdown_closes_clients_and_removes_the_socket() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    c.call(1, "events.subscribe", Value::Null).await;
    h.stop.shutdown();
    tokio::time::timeout(Duration::from_secs(5), h.task)
        .await
        .unwrap()
        .unwrap();
    assert!(c.recv().await.is_none());
    assert!(!h.socket.exists());
    assert_eq!(h.bus.subscriber_count(), 0);
}

#[tokio::test]
async fn local_scope_reaches_the_api_with_local_scope() {
    let h = start();
    let mut c = Client::connect(&h.socket).await;
    c.call(1, "sessions.list", Value::Null).await;
    assert_eq!(
        h.api.calls.lock().unwrap()[0],
        (Scope::Local, "sessions.list".to_string())
    );
}
