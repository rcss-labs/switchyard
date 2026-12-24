//! The update flow of the app against the fake Core (docs/api.md, "Updates").
mod common;
use app_core::controller::Change;
use app_core::testing::{sample_data, FakeData, InstallOutcome};
use app_core::updates::Banner;
use common::*;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::*;

fn offer(version: &str) -> AvailableUpdate {
    AvailableUpdate {
        version: version.into(),
        notes: "- faster\n- **safer**".into(),
        url: "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0".into(),
        published_at: None,
        size: 52_000_000,
    }
}

fn data_with_update(outcome: InstallOutcome) -> FakeData {
    let mut data = sample_data();
    data.update.status = UpdateStatus {
        current_version: "0.1.0".into(),
        available: Some(offer("0.2.0")),
        ..Default::default()
    };
    data.update.outcome = outcome;
    data.update.step_delay = Duration::from_millis(20);
    data
}

fn succeeds() -> InstallOutcome {
    InstallOutcome::Succeeds {
        new_version: "0.2.0".into(),
    }
}

/// Every update status the app went through, in order.
fn record_statuses(r: &Rig) -> Arc<Mutex<Vec<UpdateStatus>>> {
    let seen: Arc<Mutex<Vec<UpdateStatus>>> = Arc::default();
    let sink = seen.clone();
    let controller = r.controller.clone();
    r.controller.set_listener(Arc::new(move |change| {
        if matches!(change, Change::State) {
            if let Some(status) = controller.snapshot().update {
                let mut seen = sink.lock().unwrap();
                if seen.last() != Some(&status) {
                    seen.push(status);
                }
            }
        }
    }));
    seen
}

fn press_update_now(r: &Rig) -> UpdateStatus {
    blocking(|done| r.controller.install_update("0.2.0", false, done)).expect("install accepted")
}

#[test]
fn the_status_is_loaded_when_the_connection_is_ready_and_offers_an_update() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    wait_for_state(&r.controller, "update status", |s| s.update.is_some());
    let s = r.controller.snapshot();
    assert_eq!(s.update.as_ref().unwrap().current_version, "0.1.0");
    assert!(matches!(
        s.update_banner(),
        Some(Banner::Available { ref version, .. }) if version == "0.2.0"
    ));
    assert!(!s.updates_unsupported);
    assert!(s.load_errors.is_empty());
}

#[test]
fn a_core_without_the_update_methods_shows_no_update_ui_and_no_error() {
    let mut data = sample_data();
    data.update.supported = false;
    let r = rig(data);
    start_and_load(&r);
    wait_for_state(&r.controller, "unsupported", |s| s.updates_unsupported);
    let s = r.controller.snapshot();
    assert!(s.update.is_none() && s.update_banner().is_none());
    assert!(s.update_menu_entry().is_none());
    assert!(s.load_errors.is_empty());
}

#[test]
fn the_status_is_loaded_again_after_a_reconnect() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    r.core.data().update.status.available = Some(offer("0.3.0"));
    r.core.kick_clients();
    wait_for_state(
        &r.controller,
        "the newer offer",
        |s| matches!(s.update_banner(), Some(Banner::Available { ref version, .. }) if version == "0.3.0"),
    );
    let loads = r
        .core
        .methods_called()
        .iter()
        .filter(|m| *m == "updates.status")
        .count();
    assert_eq!(loads, 2);
}

#[test]
fn update_changed_events_move_the_banner_and_an_unknown_phase_means_idle() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.core.push_event(&Event::UpdateChanged(UpdateStatus {
        current_version: "0.1.0".into(),
        available: Some(offer("0.2.0")),
        ..Default::default()
    }));
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    // A phase this app does not know, as a newer Core might send it.
    r.core.push_raw_event(json!({
        "type": "update_changed",
        "data": {"current_version": "0.1.0", "phase": "verifying",
                 "available": {"version": "0.2.0"}}
    }));
    r.core.push_event(&Event::SessionRemoved {
        id: "nothing".into(),
    });
    r.core.push_raw_event(json!({
        "type": "update_changed",
        "data": {"current_version": "0.1.0", "phase": "downloading", "progress": 7,
                 "available": {"version": "0.2.0"}}
    }));
    wait_for_state(&r.controller, "downloading", |s| {
        matches!(
            s.update_banner(),
            Some(Banner::Downloading {
                percent: Some(7),
                ..
            })
        )
    });
}

#[test]
fn a_notice_of_an_unknown_kind_is_ignored_and_the_next_event_still_arrives() {
    let r = rig(sample_data());
    start_and_load(&r);
    // The status is read on its own: its answer must not come after the event pushed below.
    wait_for_state(&r.controller, "update status", |s| s.update.is_some());
    r.core.push_raw_event(json!({
        "type": "notice",
        "data": {"kind": "from_the_future", "title": "t", "body": "b", "session_id": null}
    }));
    r.core.push_event(&Event::UpdateChanged(UpdateStatus {
        current_version: "0.1.0".into(),
        available: Some(offer("0.2.0")),
        ..Default::default()
    }));
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
}

#[test]
fn an_update_available_notice_reaches_the_listener() {
    let r = rig(sample_data());
    start_and_load(&r);
    let changes = collect_changes(&r.controller);
    r.core.push_event(&Event::Notice {
        kind: NoticeKind::UpdateAvailable,
        title: "Switchyard 0.2.0 is available".into(),
        body: "Open Switchyard to update.".into(),
        session_id: None,
        connector: None,
        question_id: None,
    });
    let notice = loop {
        match changes
            .recv_timeout(Duration::from_secs(5))
            .expect("a notice")
        {
            Change::Notice(n) => break n,
            Change::State | Change::TerminalWanted(_) | Change::TerminalType(_) => {}
        }
    };
    assert_eq!(notice.kind, NoticeKind::UpdateAvailable);
}

#[test]
fn update_now_shows_progress_then_installing_then_reads_as_restarting_and_ends_in_a_relaunch() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    let seen = record_statuses(&r);

    press_update_now(&r);
    assert!(r.core.last_params("updates.install").unwrap()["version"] == "0.2.0");
    assert!(r.controller.snapshot().update_ui.pressed_install);

    wait_for_state(&r.controller, "the new version", |s| {
        s.is_connected()
            && s.update
                .as_ref()
                .is_some_and(|u| u.current_version == "0.2.0")
    });
    let seen = seen.lock().unwrap().clone();
    let progress: Vec<u8> = seen
        .iter()
        .filter(|s| s.phase == UpdatePhase::Downloading)
        .filter_map(|s| s.progress)
        .collect();
    assert!(
        progress.len() >= 2 && progress.windows(2).all(|w| w[0] <= w[1]),
        "{progress:?}"
    );
    assert!(seen.iter().any(|s| s.phase == UpdatePhase::Installing));

    let s = r.controller.snapshot();
    assert!(
        s.update_ui.restarting_since.is_none(),
        "reconnecting ends the restarting state"
    );
    assert_eq!(s.relaunch_target().as_deref(), Some("0.2.0"));
    assert!(matches!(s.update_banner(), Some(Banner::Updated { .. })));
}

#[test]
fn losing_the_connection_while_installing_reads_as_restarting_then_falls_back() {
    let r = rig(data_with_update(succeeds()));
    // Keep Core away after the restart so the disconnected state lasts.
    r.core.data().update.step_delay = Duration::from_millis(10);
    start_and_load(&r);
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    r.core.stop_accepting();
    let saw = Arc::new(Mutex::new(false));
    let flag = saw.clone();
    let c = r.controller.clone();
    r.controller.set_listener(Arc::new(move |_| {
        let s = c.snapshot();
        if !s.is_connected() && s.core_restarting(Instant::now()) {
            *flag.lock().unwrap() = true;
        }
    }));
    press_update_now(&r);
    wait_until("disconnected while restarting", || *saw.lock().unwrap());
    let s = r.controller.snapshot();
    assert!(s.core_restarting(Instant::now()));
    assert!(!s.core_restarting(Instant::now() + Duration::from_secs(91)));
}

#[test]
fn a_plain_disconnect_is_not_a_restart() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    r.core.stop_accepting();
    r.core.kick_clients();
    wait_for_state(&r.controller, "disconnected", |s| !s.is_connected());
    assert!(!r.controller.snapshot().core_restarting(Instant::now()));
}

#[test]
fn a_core_that_got_newer_without_this_app_pressing_update_asks_for_a_restart_instead() {
    let r = rig(sample_data());
    r.core.data().update.status.current_version = "0.2.0".into();
    start_and_load(&r);
    wait_for_state(&r.controller, "banner", |s| s.update_banner().is_some());
    let s = r.controller.snapshot();
    assert!(
        matches!(s.update_banner(), Some(Banner::Updated { ref version }) if version == "0.2.0")
    );
    assert_eq!(s.relaunch_target(), None);
}

#[test]
fn cancelling_the_password_prompt_ends_idle_with_the_error_and_try_again_works() {
    let r = rig(data_with_update(InstallOutcome::Cancelled));
    start_and_load(&r);
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    press_update_now(&r);
    wait_for_state(&r.controller, "failure", |s| {
        matches!(s.update_banner(), Some(Banner::Failed { .. }))
    });
    let s = r.controller.snapshot();
    let Some(Banner::Failed { error, version, .. }) = s.update_banner() else {
        panic!("expected a failure")
    };
    assert_eq!(version, "0.2.0");
    assert!(error.contains("cancelled"), "{error}");
    assert!(
        !s.update_ui.pressed_install,
        "a failed install must not restart the app later"
    );
    assert!(s.is_connected());

    r.core.data().update.outcome = succeeds();
    press_update_now(&r);
    wait_for_state(&r.controller, "the new version", |s| {
        s.update
            .as_ref()
            .is_some_and(|u| u.current_version == "0.2.0")
    });
}

#[test]
fn a_blocker_replaces_update_now() {
    let mut data = data_with_update(succeeds());
    data.update.status.blocker = Some("This is a developer build.".into());
    let r = rig(data);
    start_and_load(&r);
    wait_for_state(&r.controller, "blocked", |s| {
        matches!(s.update_banner(), Some(Banner::Blocked { .. }))
    });
}

#[test]
fn installing_a_version_that_is_no_longer_offered_is_refused_and_forgotten() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    let err = blocking::<UpdateStatus>(|done| r.controller.install_update("0.9.9", false, done))
        .unwrap_err();
    assert!(err.is_conflict(), "{err:?}");
    assert!(!r.controller.snapshot().update_ui.pressed_install);
}

#[test]
fn check_now_asks_core_and_shows_when_it_looked() {
    let mut data = sample_data();
    data.update.found_by_check = Some(offer("0.2.0"));
    let r = rig(data);
    start_and_load(&r);
    wait_for_state(&r.controller, "status", |s| s.update.is_some());
    assert!(r
        .controller
        .snapshot()
        .update
        .unwrap()
        .last_checked
        .is_none());
    let status = blocking(|done| r.controller.check_for_updates(done)).unwrap();
    assert!(status.last_checked.is_some());
    let s = r.controller.snapshot();
    assert!(s.update.as_ref().unwrap().last_checked.is_some());
    assert!(matches!(s.update_banner(), Some(Banner::Available { .. })));
}

#[test]
fn later_hides_the_banner_until_a_newer_version_is_offered() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    wait_for_state(&r.controller, "offer", |s| s.update_banner().is_some());
    r.controller.dismiss_update();
    assert!(r.controller.snapshot().update_banner().is_none());
    assert!(
        r.controller
            .snapshot()
            .update_banner_ignoring_later()
            .is_some(),
        "Settings still shows it"
    );
    r.controller.show_update_again();
    assert!(r.controller.snapshot().update_banner().is_some());
    r.controller.dismiss_update();
    r.core.push_event(&Event::UpdateChanged(UpdateStatus {
        current_version: "0.1.0".into(),
        available: Some(offer("0.3.0")),
        ..Default::default()
    }));
    wait_for_state(&r.controller, "newer offer", |s| {
        s.update_banner().is_some()
    });
}

#[test]
fn saving_settings_keeps_the_updates_switch() {
    let r = rig(sample_data());
    start_and_load(&r);
    let mut settings = r.controller.snapshot().settings.unwrap();
    assert!(settings.check_for_updates);
    settings.check_for_updates = false;
    blocking::<Value>(|done| {
        r.controller
            .request(method::SETTINGS_SAVE, json!({"settings": settings}), done)
    })
    .unwrap();
    assert!(!r.controller.snapshot().settings.unwrap().check_for_updates);
    assert!(!r.core.data().settings.check_for_updates);
    // Another save of the same snapshot (as every settings page does) must not turn it back on.
    let again = r.controller.snapshot().settings.unwrap();
    blocking::<Value>(|done| {
        r.controller
            .request(method::SETTINGS_SAVE, json!({"settings": again}), done)
    })
    .unwrap();
    assert!(!r.core.data().settings.check_for_updates);
}

#[test]
fn stop_agents_is_sent_only_when_the_owner_agreed() {
    let r = rig(data_with_update(succeeds()));
    start_and_load(&r);
    blocking::<UpdateStatus>(|done| r.controller.install_update("0.2.0", true, done)).unwrap();
    assert_eq!(
        r.core.last_params("updates.install"),
        Some(serde_json::json!({"version": "0.2.0", "stop_agents": true}))
    );
}

fn registrations(r: &Rig) -> usize {
    r.core
        .methods_called()
        .iter()
        .filter(|m| *m == "terminals.register")
        .count()
}

/// After an update Core comes back as the new version while the old app still runs for a moment. If it
/// registered again as a terminal host, Core would offer it an agent that starts just before the restart.
#[test]
fn an_app_that_is_being_replaced_does_not_register_as_a_terminal_host_with_the_new_core() {
    let mut data = data_with_update(succeeds());
    data.direct_terminal = true;
    let r = rig(data);
    start_and_load(&r);
    wait_until("the first registration", || registrations(&r) == 1);
    wait_for_state(&r.controller, "the offer", |s| s.update_banner().is_some());

    blocking::<UpdateStatus>(|done| r.controller.install_update("0.2.0", true, done)).unwrap();
    wait_for_state(&r.controller, "the new Core", |s| {
        s.is_connected()
            && s.update
                .as_ref()
                .is_some_and(|u| u.current_version == "0.2.0")
    });
    // The new Core has been connected for a while by now.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        registrations(&r),
        1,
        "registered with the Core that replaces it"
    );
}

/// An install that did not happen leaves this app in place, so it hosts terminals again.
#[test]
fn an_install_that_did_not_happen_gives_the_terminal_host_back_to_this_app() {
    let mut data = data_with_update(InstallOutcome::Cancelled);
    data.direct_terminal = true;
    let r = rig(data);
    start_and_load(&r);
    wait_until("the first registration", || registrations(&r) == 1);
    wait_for_state(&r.controller, "the offer", |s| s.update_banner().is_some());
    blocking::<UpdateStatus>(|done| r.controller.install_update("0.2.0", true, done)).unwrap();
    wait_for_state(&r.controller, "the failure", |s| {
        matches!(s.update_banner(), Some(Banner::Failed { .. }))
    });
    wait_until("registering again", || registrations(&r) >= 2);
}
