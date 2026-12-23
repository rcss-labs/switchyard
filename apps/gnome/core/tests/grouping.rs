//! Pins and project colours are stored by Core; an older one is offered neither.

mod common;
use app_core::testing::sample_data;
use common::*;
use serde_json::{json, Value};
use switchyard_proto::rpc::method;
use switchyard_proto::ProjectColor;

const INFRA: &str = "/home/dev/IdeaProjects/infra";

fn call(rig: &Rig, method: &str, params: Value) {
    blocking::<Value>(|done| rig.controller.request(method, params, done)).unwrap();
}

#[test]
fn a_pin_and_a_colour_go_to_core_and_finish_takes_the_pin() {
    let r = rig(sample_data());
    start_and_load(&r);
    wait_for_state(&r.controller, "projects are offered", |s| {
        s.projects_supported
    });

    call(
        &r,
        method::SESSIONS_PIN,
        json!({"id": "ag-certs", "pinned": true}),
    );
    assert!(r.controller.snapshot().agents["ag-certs"].pinned);
    call(
        &r,
        method::PROJECTS_SET_COLOR,
        json!({"path": INFRA, "color": "blue"}),
    );
    assert_eq!(
        r.controller.snapshot().project_colors.get(INFRA),
        Some(&ProjectColor::Blue)
    );

    call(&r, method::SESSIONS_FINISH, json!({"id": "ag-certs"}));
    wait_for_state(&r.controller, "the pin went", |s| {
        !s.agents["ag-certs"].pinned
    });

    // Another app of the owner changes a colour: the list is read again.
    r.core
        .data()
        .project_colors
        .insert(INFRA.into(), ProjectColor::Pink);
    r.core
        .push_event(&switchyard_proto::rpc::Event::ProjectsChanged {});
    wait_for_state(&r.controller, "the colour of the other app", |s| {
        s.project_colors.get(INFRA) == Some(&ProjectColor::Pink)
    });
}

#[test]
fn an_older_core_offers_no_pins_or_colours() {
    let mut data = sample_data();
    data.projects_supported = false;
    let r = rig(data);
    start_and_load(&r);
    wait_until("the app asked", || {
        r.core
            .data()
            .requests
            .iter()
            .any(|(m, _)| m == method::PROJECTS_LIST)
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!r.controller.snapshot().projects_supported);
}
