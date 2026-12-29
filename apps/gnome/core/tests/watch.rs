//! Circles, collisions and limits through the controller: what is asked for, what the events do, and
//! which `terminal_type` is this app's.

mod common;

use app_core::client::ClientConfig;
use app_core::controller::{Change, Controller};
use app_core::limits::{NotTyped, TypeReason, TypeRequest};
use app_core::testing::{sample_data, FakeCore, FakeData, FakeWatch};
use chrono::Utc;
use common::wait_until;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{method, Event, Step};

type Typed = Arc<Mutex<Vec<TypeRequest>>>;

fn start(
    edit: impl FnOnce(&mut FakeData),
) -> (tempfile::TempDir, FakeCore, Controller, String, Typed) {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    let first = data.sessions[0].id.clone();
    let second = data.sessions[1].id.clone();
    data.watch = Some(FakeWatch::sample(&first, &second));
    edit(&mut data);
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    let typed: Typed = Arc::default();
    let seen = typed.clone();
    controller.set_listener(Arc::new(move |change| {
        if let Change::TerminalType(request) = change {
            seen.lock().unwrap().push(request);
        }
    }));
    controller.start();
    wait_until("the app to know the agents", || {
        controller.snapshot().loaded_once
    });
    (dir, core, controller, first, typed)
}

fn asked(core: &FakeCore, method: &str) -> usize {
    core.methods_called()
        .iter()
        .filter(|m| *m == method)
        .count()
}

#[test]
fn what_core_watches_is_read_and_follows_its_events() {
    let (_dir, core, controller, ..) = start(|_| {});
    wait_until("the cards and the limits", || {
        let s = controller.snapshot();
        s.collisions.len() == 2 && s.collision_notes.len() == 1 && s.limits.is_some()
    });
    let mut limits = controller.snapshot().limits.unwrap();
    limits.tools.truncate(1);
    core.push_event(&Event::LimitsChanged(limits));
    wait_until("the new limits", || {
        controller.snapshot().limits.unwrap().tools.len() == 1
    });
    core.data().watch.as_mut().unwrap().collisions.truncate(1);
    core.push_event(&Event::CollisionsChanged {});
    wait_until("the list again", || {
        controller.snapshot().collisions.len() == 1
    });
    controller.stop();
}

#[test]
fn an_older_answer_does_not_take_back_what_an_event_said() {
    let (_dir, core, controller, ..) = start(|data| {
        data.method_delays
            .insert(method::LIMITS_GET.into(), Duration::from_millis(500));
    });
    wait_until("the question to leave", || {
        asked(&core, method::LIMITS_GET) == 1
    });
    core.push_event(&Event::LimitsChanged(Default::default()));
    wait_until("the event", || controller.snapshot().limits.is_some());
    std::thread::sleep(Duration::from_millis(800));
    assert!(controller.snapshot().limits.unwrap().tools.is_empty());
    controller.stop();
}

#[test]
fn an_older_core_is_asked_nothing() {
    let (_dir, core, controller, ..) = start(|data| data.watch = None);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(asked(&core, method::LIMITS_GET), 0);
    assert_eq!(asked(&core, method::COLLISIONS_LIST), 0);
    assert!(controller.snapshot().limits.is_none());
    controller.stop();
}

#[test]
fn only_this_apps_requests_are_typed_and_each_once() {
    let (_dir, core, controller, id, typed) = start(|_| {});
    let at = Utc::now();
    let event = |type_id: &str, client_id: String, reason: &str| Event::TerminalType {
        type_id: type_id.into(),
        submitted_at: Some(at),
        session_id: id.clone(),
        client_id,
        steps: vec![Step::Paste("Continue".into()), Step::Key("enter".into())],
        reason: reason.into(),
    };
    let own = controller.client_id();
    core.push_event(&event("t0", "another-app".into(), "limit_reset"));
    core.push_event(&event("t1", own.clone(), "something_else"));
    core.push_event(&event("t2", own.clone(), "limit_reset"));
    core.push_event(&event("t2", own.clone(), "limit_reset"));
    core.push_event(&event("t3", own, "limit_reset"));
    wait_until("both", || typed.lock().unwrap().len() == 2);
    let ids: Vec<String> = typed
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.type_id.clone())
        .collect();
    assert_eq!(ids, ["t2", "t3"]);
    assert_eq!(typed.lock().unwrap()[0].submitted_at, Some(at));
    assert_eq!(
        asked(&core, method::TERMINALS_TYPED),
        0,
        "no answer for others"
    );

    controller.typed("t2", Err(NotTyped::OwnerInput));
    wait_until("the answer", || asked(&core, method::TERMINALS_TYPED) == 1);
    assert_eq!(
        core.last_params(method::TERMINALS_TYPED).unwrap(),
        json!({"type_id": "t2", "typed": false, "reason": "owner_input"})
    );
    controller.typed("t3", Ok(()));
    wait_until("the other", || asked(&core, method::TERMINALS_TYPED) == 2);
    assert_eq!(
        core.last_params(method::TERMINALS_TYPED).unwrap(),
        json!({"type_id": "t3", "typed": true})
    );
    controller.stop();
}

#[test]
fn wind_down_and_check_empty_are_asked_of_this_app_without_a_limit() {
    let (_dir, core, controller, id, typed) = start(|_| {});
    assert!(controller.agent(&id).unwrap().limit_stop.is_none());
    let event = |type_id: &str, reason: &str| Event::TerminalType {
        type_id: type_id.into(),
        submitted_at: Some(Utc::now()),
        session_id: id.clone(),
        client_id: controller.client_id(),
        steps: vec![],
        reason: reason.into(),
    };
    core.push_event(&event("w1", "wind_down"));
    core.push_event(&event("x1", "something_else"));
    core.push_event(&event("c1", "check_empty"));
    wait_until("both", || typed.lock().unwrap().len() == 2);
    let reasons: Vec<(String, TypeReason)> = typed
        .lock()
        .unwrap()
        .iter()
        .map(|r| (r.type_id.clone(), r.reason))
        .collect();
    assert_eq!(
        reasons,
        [
            ("w1".to_string(), TypeReason::WindDown),
            ("c1".to_string(), TypeReason::CheckEmpty)
        ]
    );
    controller.stop();
}
