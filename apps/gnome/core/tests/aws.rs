//! The AWS card's talk with Core, against the fake Core.

mod common;
use app_core::aws::AwsChange;
use app_core::connectors::{ConnectRequest, Service};
use app_core::testing::{enable_aws, sample_data, FakeData};
use app_core::RpcResult;
use common::*;
use serde_json::json;
use std::sync::mpsc;
use std::time::Duration;

fn with_aws() -> FakeData {
    let mut data = sample_data();
    enable_aws(&mut data);
    data
}

fn ready(data: FakeData) -> Rig {
    let rig = rig(data);
    start_and_load(&rig);
    rig
}

fn asked(rig: &Rig, method: &str) -> usize {
    rig.core
        .methods_called()
        .iter()
        .filter(|m| *m == method)
        .count()
}

fn save(rig: &Rig, changes: Vec<AwsChange>) {
    let (tx, rx) = mpsc::channel::<RpcResult<()>>();
    rig.controller.save_aws(changes, move |r| {
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
}

#[test]
fn the_profiles_are_read_from_a_core_that_has_aws_and_again_when_connectors_change() {
    let rig = ready(with_aws());
    wait_for_state(&rig.controller, "profiles", |s| {
        s.aws.as_ref().is_some_and(|a| a.profiles.len() == 4)
    });
    let before = asked(&rig, "aws.profiles");
    rig.core.data().aws.as_mut().unwrap().profiles.truncate(1);
    rig.core
        .push_event(&switchyard_proto::Event::ConnectorsChanged {});
    wait_for_state(&rig.controller, "new profiles", |s| {
        s.aws.as_ref().is_some_and(|a| a.profiles.len() == 1)
    });
    assert!(asked(&rig, "aws.profiles") > before);
}

#[test]
fn a_core_without_aws_is_not_asked() {
    let rig = ready(sample_data());
    wait_until("the list", || asked(&rig, "connectors.list") > 0);
    rig.controller.load_aws();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(asked(&rig, "aws.profiles"), 0);
    assert!(rig.controller.snapshot().aws.is_none());
}

#[test]
fn changes_are_saved_as_one_whole_object_and_core_answers_after_them() {
    let mut data = with_aws();
    data.settings.aws.cost_min_usd = 2.5;
    let rig = ready(data);
    wait_for_state(&rig.controller, "profiles", |s| s.aws.is_some());
    let choice = |name: &str, on| AwsChange::Profile {
        name: name.into(),
        on,
    };
    save(
        &rig,
        vec![
            choice("production-admin", true),
            choice("production", false),
            AwsChange::TagValue("yes".into()),
        ],
    );
    let sent = rig.core.data().aws_saved.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["cost_min_usd"], 2.5);
    assert_eq!(sent[0]["tag_key"], "switchyard");
    assert_eq!(
        sent[0]["profiles"],
        json!([{"name": "sandbox", "on": false}, {"name": "production-admin", "on": true},
               {"name": "production", "on": false}])
    );
    // By the time it is done, what Core made of it is there.
    let state = rig.controller.snapshot();
    let aws = state.aws.unwrap();
    assert!(aws.profiles[2].on && !aws.profiles[0].on);
    assert_eq!(state.settings.unwrap().aws.tag_value, "yes");
}

#[test]
fn what_could_not_be_read_again_leaves_the_last_answer() {
    let rig = ready(with_aws());
    wait_for_state(&rig.controller, "profiles", |s| s.aws.is_some());
    rig.core.data().failing_methods.push("aws.profiles".into());
    rig.controller.load_aws();
    wait_for_state(&rig.controller, "the failure", |s| s.aws_error.is_some());
    assert_eq!(rig.controller.snapshot().aws.unwrap().profiles.len(), 4);
    // A save whose answer about the profiles fails says that what is shown is from before it.
    save(&rig, vec![AwsChange::Alarms(false)]);
    let state = rig.controller.snapshot();
    assert!(state.aws_is_older_than_the_save());
    rig.core.data().failing_methods.clear();
    rig.controller.load_aws();
    wait_for_state(&rig.controller, "a new answer", |s| {
        !s.aws_is_older_than_the_save()
    });
}

#[test]
fn connecting_sends_no_token() {
    let mut data = sample_data();
    data.aws = Some(app_core::testing::aws_profiles());
    let rig = ready(data);
    let (tx, rx) = mpsc::channel::<RpcResult<()>>();
    let request = ConnectRequest {
        service: Service::Aws,
        token: None,
        site: None,
        email: None,
        unchecked: false,
    };
    let _handle = rig.controller.connect(request, move |r| {
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    wait_for_state(&rig.controller, "enabled", |s| {
        s.settings.as_ref().is_some_and(|s| {
            s.enabled_sources
                .contains(&switchyard_proto::SourceKind::Aws)
        })
    });
}

#[test]
fn a_refused_connect_keeps_the_command_to_run() {
    let mut data = sample_data();
    let mut aws = app_core::testing::aws_profiles();
    aws.profiles.truncate(2);
    aws.profiles[0].command = aws.profiles[1].command.clone();
    data.aws = Some(aws);
    let rig = ready(data);
    let (tx, rx) = mpsc::channel::<RpcResult<()>>();
    let request = ConnectRequest {
        service: Service::Aws,
        token: None,
        site: None,
        email: None,
        unchecked: false,
    };
    let _handle = rig.controller.connect(request, move |r| {
        let _ = tx.send(r);
    });
    match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        Err(app_core::RpcError::RefusedCommand { message, command }) => {
            assert_eq!(message, "The SSO login is expired.");
            assert_eq!(command, "aws sso login --profile staging");
        }
        other => panic!("{other:?}"),
    }
}
