//! `pulls.*` through the controller: what the app shows follows the answers and the event.

mod common;

use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::pulls;
use app_core::testing::{sample_data, sample_pull, FakeCore, FakePulls};
use app_core::RpcResult;
use common::wait_until;
use serde_json::json;
use std::sync::mpsc;
use std::time::Duration;
use switchyard_proto::{method, Event, PullState, PullView};

fn start() -> (tempfile::TempDir, FakeCore, Controller, String) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    let id = data.sessions[0].id.clone();
    data.pulls = Some(FakePulls::sample(&id, false));
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    controller.start();
    wait_until("the app to know the agents", || {
        controller.snapshot().loaded_once && pulls::supported(&controller.snapshot())
    });
    (dir, core, controller, id)
}

fn ask(controller: &Controller, method: &str, params: serde_json::Value) -> RpcResult<PullView> {
    let (tx, rx) = mpsc::channel();
    controller.request::<PullView>(method, params, move |r| {
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(10)).expect("an answer")
}

#[test]
fn answers_and_the_event_are_what_is_shown() {
    let (_dir, core, controller, id) = start();
    assert!(
        controller.snapshot().pulls.is_empty(),
        "nothing is asked for by itself"
    );
    ask(&controller, method::PULLS_GET, json!({"id": id})).unwrap();
    assert_eq!(
        controller.snapshot().pulls[&id]
            .pull
            .as_ref()
            .unwrap()
            .number,
        415
    );

    let mut merged = sample_pull(&id, false);
    merged.pull.as_mut().unwrap().state = PullState::Merged;
    core.push_event(&Event::PullRequestChanged(Box::new(merged)));
    wait_until("the event", || {
        controller.snapshot().pulls[&id]
            .pull
            .as_ref()
            .unwrap()
            .state
            == PullState::Merged
    });
    core.push_event(&Event::SessionRemoved { id: id.clone() });
    wait_until("the agent to go", || controller.snapshot().pulls.is_empty());
    controller.stop();
}

#[test]
fn a_merge_without_an_answer_ends() {
    let (_dir, core, controller, id) = start();
    core.data().silent.push(method::PULLS_MERGE.into());
    controller.set_write_timeout(Duration::from_millis(200));
    let lost = ask(
        &controller,
        method::PULLS_MERGE,
        json!({"id": id, "method": "squash", "head_sha": "4f2a9c1"}),
    );
    assert_eq!(lost, Err(app_core::RpcError::TimedOut));
    controller.stop();
}
