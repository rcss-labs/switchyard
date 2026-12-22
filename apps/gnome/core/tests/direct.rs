//! The direct terminal as the app's controller sees it, against the fake Core.
mod common;
use app_core::controller::{Change, StopAll};
use app_core::terminalhost::{QuitReason, STOP_ALL_LIMIT};
use app_core::testing::{sample_data, FakeData};
use common::*;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::*;

fn direct() -> FakeData {
    let mut data = sample_data();
    data.direct_terminal = true;
    data
}

#[test]
fn old_core_without_the_capability_registers_nothing_and_asks_nothing() {
    let mut old = sample_data();
    old.direct_terminal = false;
    let r = rig(old);
    start_and_load(&r);
    let state = r.controller.snapshot();
    assert!(!state.direct_terminal());
    assert!(state.capabilities.is_empty());
    r.controller.set_on_screen(Some("ag-docdb".into()));
    std::thread::sleep(Duration::from_millis(150));
    assert!(!r
        .core
        .methods_called()
        .iter()
        .any(|m| m.starts_with("terminals.") || m.starts_with("runs.")));
}

#[test]
fn a_core_with_the_capability_registers_this_app_with_its_id_and_the_agent_on_screen() {
    let r = rig(direct());
    start_and_load(&r);
    wait_until("registered", || {
        r.core.last_params("terminals.register").is_some()
    });
    assert!(r.controller.snapshot().direct_terminal());
    let first = r.core.last_params("terminals.register").unwrap();
    assert_eq!(first["client_id"], json!(r.controller.client_id()));
    assert!(first["client_id"].as_str().unwrap().len() >= 8);
    assert!(first["on_screen"].is_null());

    r.controller.set_on_screen(Some("ag-docdb".into()));
    wait_until("on screen sent", || {
        r.core.last_params("terminals.register").unwrap()["on_screen"] == json!("ag-docdb")
    });

    // The registration ends with the connection: after a reconnect it is made again, with the screen.
    let before = r
        .core
        .methods_called()
        .iter()
        .filter(|m| *m == "terminals.register")
        .count();
    r.core.kick_clients();
    wait_until("registered again", || {
        r.core
            .methods_called()
            .iter()
            .filter(|m| *m == "terminals.register")
            .count()
            > before
    });
    assert_eq!(
        r.core.last_params("terminals.register").unwrap()["on_screen"],
        json!("ag-docdb")
    );
}

#[test]
fn terminal_wanted_reaches_the_window_as_a_change() {
    let r = rig(direct());
    let changes = collect_changes(&r.controller);
    start_and_load(&r);
    r.core.push_event(&Event::TerminalWanted {
        session_id: "ag-flaky".into(),
    });
    loop {
        match changes
            .recv_timeout(Duration::from_secs(5))
            .expect("a change")
        {
            Change::TerminalWanted(id) => {
                assert_eq!(id, "ag-flaky");
                break;
            }
            _ => continue,
        }
    }
}

#[test]
fn interrupted_shows_continue_and_calls_it() {
    let mut data = direct();
    {
        let s = &mut data.sessions[0];
        s.state = SessionState::WaitingOnMe;
        s.waiting_reason = Some(WaitingReason::Interrupted);
    }
    let id = data.sessions[0].id.clone();
    let r = rig(data);
    start_and_load(&r);
    let result = blocking::<Session>(|done| r.controller.continue_agent(&id, done)).unwrap();
    assert_eq!(result.state, SessionState::Running);
    assert_eq!(
        r.core.last_params("sessions.continue"),
        Some(json!({"id": id}))
    );
    wait_for_state(&r.controller, "the change arrives", |s| {
        s.agents[&id].waiting_reason.is_none()
    });
}

#[test]
fn quit_waits_for_stop_all_at_most_10s() {
    assert_eq!(STOP_ALL_LIMIT, Duration::from_secs(10));
    // Answers in time: the numbers come back, and the reason is the one given.
    let mut data = direct();
    data.sessions[0].terminal = TerminalStatus::Live;
    let r = rig(data);
    start_and_load(&r);
    let got = blocking::<StopAll>(|done| {
        r.controller
            .stop_all_runs(QuitReason::Update, Duration::from_secs(5), move |a| {
                done(Ok(a))
            })
    })
    .unwrap();
    assert_eq!(
        got,
        StopAll::Stopped {
            stopped: 1,
            remaining: 0
        }
    );
    assert_eq!(
        r.core.last_params("runs.stop_all"),
        Some(json!({"reason": "update"}))
    );

    // Core that does not answer: the app goes on at the limit, once, and a late answer is ignored.
    r.core.data().stop_all_delay = Duration::from_millis(700);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = calls.clone();
    let started = Instant::now();
    r.controller
        .stop_all_runs(QuitReason::Quit, Duration::from_millis(150), move |a| {
            sink.lock().unwrap().push((a, Instant::now()));
        });
    wait_until("limit reached", || !calls.lock().unwrap().is_empty());
    let (answer, at) = calls.lock().unwrap()[0].clone();
    assert_eq!(answer, StopAll::TimedOut);
    assert!(
        at - started < Duration::from_millis(600),
        "{:?}",
        at - started
    );
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(
        calls.lock().unwrap().len(),
        1,
        "a late answer does not call again"
    );
}

#[test]
fn a_core_that_refuses_stop_all_is_reported_and_does_not_hold_the_quit() {
    let mut old = sample_data();
    old.direct_terminal = false; // method not found
    let r = rig(old);
    start_and_load(&r);
    let got = blocking::<StopAll>(|done| {
        r.controller
            .stop_all_runs(QuitReason::Quit, Duration::from_secs(5), move |a| {
                done(Ok(a))
            })
    })
    .unwrap();
    assert!(matches!(got, StopAll::Failed(_)), "{got:?}");
}
