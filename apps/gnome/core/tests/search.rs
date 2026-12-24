//! `search.*` through the controller.

mod common;

use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::testing::{sample_data, FakeCore, FakeSearch};
use common::wait_until;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;
use switchyard_proto::{method, Event, SearchStatus, Session};

#[test]
fn the_index_and_a_continued_agent_are_known() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    data.search = Some(FakeSearch::sample());
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    controller.start();
    wait_until("the app to know the agents", || {
        let state = controller.snapshot();
        state.loaded_once && app_core::search::supported(&state.capabilities)
    });
    let ask = |method: &str, params: Value| {
        let (tx, rx) = mpsc::channel();
        controller.request::<Value>(method, params, move |r| {
            let _ = tx.send(r);
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("an answer")
            .unwrap()
    };
    ask(method::SEARCH_STATUS, json!({}));
    let projects = controller.snapshot().search_status.unwrap().projects;
    assert!(projects.contains(&"shop-api".to_string()));
    core.push_event(&Event::SearchIndexChanged(SearchStatus {
        indexing: true,
        ..SearchStatus::default()
    }));
    wait_until("the event", || {
        controller
            .snapshot()
            .search_status
            .is_some_and(|s| s.indexing)
    });
    assert_eq!(
        controller.snapshot().search_status.unwrap().projects,
        projects,
        "an event names none"
    );
    let session: Session =
        serde_json::from_value(ask(method::SEARCH_CONTINUE, json!({"key": "claude:aa1"}))).unwrap();
    assert!(controller.agent(&session.id).is_some());
    controller.stop();
}
