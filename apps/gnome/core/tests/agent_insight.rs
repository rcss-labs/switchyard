//! The six instruments on agents against the fake Core: what is read and when, and what a click
//! sends.

mod common;

use app_core::controller::Change;
use app_core::files_seen::FilesKey;
use app_core::testing::{enable_insight, sample_data, FakeData};
use common::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::*;

fn started() -> (Rig, String) {
    let mut data = sample_data();
    enable_insight(&mut data);
    let id = data.sessions[0].id.clone();
    let rig = rig(data);
    start_and_load(&rig);
    (rig, id)
}

/// The first agent works: nothing on its screen would take what is pasted.
fn at_work(data: &mut FakeData) {
    let agent = &mut data.sessions[0];
    agent.state = SessionState::Running;
    agent.waiting_reason = None;
    agent.question = None;
}

fn started_at_work() -> (Rig, String) {
    let mut data = sample_data();
    enable_insight(&mut data);
    at_work(&mut data);
    let id = data.sessions[0].id.clone();
    let rig = rig(data);
    start_and_load(&rig);
    (rig, id)
}

fn hear(rig: &Rig) -> Arc<Mutex<Vec<String>>> {
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = told.clone();
    rig.controller.set_listener(Arc::new(move |change| {
        if let Change::TellBundle { id, .. } = change {
            heard.lock().unwrap().push(id);
        }
    }));
    told
}

fn calls(rig: &Rig, method: &str) -> usize {
    let methods = rig.core.methods_called();
    methods.iter().filter(|m| *m == method).count()
}

fn pause() {
    std::thread::sleep(Duration::from_millis(300));
}

fn reconnect(rig: &Rig) {
    let before = calls(rig, "system.ping");
    rig.core.kick_clients();
    wait_until("a new connection", || calls(rig, "system.ping") > before);
    pause();
}

#[test]
fn nothing_is_read_while_nothing_shows_it() {
    let (rig, id) = started();
    pause();
    let methods = [
        "branches.list",
        "running.list",
        "sessions.files",
        "sessions.toolbox",
        "sessions.account",
        "bundles.list",
    ];
    for method in methods {
        assert_eq!(calls(&rig, method), 0, "{method}");
    }
    rig.controller.show_branches(true);
    rig.controller.show_running(true);
    wait_until("the branches", || {
        rig.controller.snapshot().insight.branches.value.is_some()
    });
    wait_until("what runs", || {
        rig.controller.snapshot().insight.running.value.is_some()
    });
    reconnect(&rig);
    wait_until("read again while shown", || {
        calls(&rig, "branches.list") == 2 && calls(&rig, "running.list") == 2
    });
    rig.controller.show_branches(false);
    rig.controller.show_running(false);
    reconnect(&rig);
    assert_eq!(calls(&rig, "branches.list"), 2, "nobody looks");
    assert_eq!(calls(&rig, "running.list"), 2);
    let _ = id;
}

#[test]
fn an_event_reads_again_only_what_is_shown() {
    let (rig, id) = started();
    rig.core.push_event(&Event::BranchesChanged {});
    rig.core.push_event(&Event::ToolboxChanged {
        session_id: id.clone(),
    });
    pause();
    assert_eq!(calls(&rig, "branches.list"), 0);
    assert_eq!(calls(&rig, "sessions.toolbox"), 0);
    rig.controller.show_toolbox(Some(id.clone()));
    wait_until("the tools", || {
        rig.controller.snapshot().insight.toolbox.value.is_some()
    });
    rig.core
        .push_event(&Event::ToolboxChanged { session_id: id });
    wait_until("read again", || calls(&rig, "sessions.toolbox") == 2);
}

#[test]
fn a_fetch_asks_for_the_one_repository() {
    let (rig, _) = started();
    rig.controller.show_branches(true);
    wait_until("the branches", || {
        rig.controller.snapshot().insight.branches.value.is_some()
    });
    rig.controller.fetch_branches("/home/sam/code/shop", None);
    wait_until("it to fetch", || {
        let state = rig.controller.snapshot();
        state.insight.branches.value.unwrap().repos[0].fetching
    });
    assert_eq!(
        rig.core.last_params("branches.fetch").unwrap(),
        serde_json::json!({"repo": "/home/sam/code/shop"})
    );
}

#[test]
fn the_files_are_read_for_the_agent_and_what_is_searched() {
    let (rig, id) = started();
    let mut key = FilesKey::new(&id);
    rig.controller.show_files(Some(key.clone()));
    wait_until("the files", || {
        rig.controller.snapshot().insight.files.value.is_some()
    });
    key.query = "retry".into();
    key.against = Against::All;
    rig.controller.show_files(Some(key));
    wait_until("the search", || {
        let files = rig.controller.snapshot().insight.files.value;
        files.is_some_and(|f| f.read.is_empty() && f.created.len() == 1)
    });
    let sent = rig.core.last_params("sessions.files").unwrap();
    assert_eq!(sent["against"], "all");
    assert_eq!(sent["query"], "retry");
}

#[test]
fn stop_asks_once_then_offers_force_and_a_gone_row_says_so() {
    let (rig, _) = started();
    rig.controller.show_running(true);
    wait_until("what runs", || {
        rig.controller.snapshot().insight.running.value.is_some()
    });
    let rows = || {
        rig.controller
            .snapshot()
            .insight
            .running
            .value
            .unwrap()
            .rows
    };
    let node = rows()[0].id.clone();
    rig.controller.stop_running(&node, false);
    wait_until("force to be offered", || rows()[0].can_force);
    rig.controller.stop_running(&node, true);
    wait_until("it to go", || rows().iter().all(|r| r.id != node));
    rig.controller.stop_running(&node, false);
    wait_until("the words", || {
        let state = rig.controller.snapshot();
        state.insight.stop_note(&node) == Some("It already ended.")
    });
}

#[test]
fn a_bundle_for_a_running_agent_is_told_once_when_it_is_ready() {
    let (rig, id) = started_at_work();
    let told: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let heard = told.clone();
    rig.controller.set_listener(Arc::new(move |change| {
        if let Change::TellBundle { session_id, id } = change {
            heard.lock().unwrap().push((session_id, id));
        }
    }));
    rig.controller.show_bundles(Some(id.clone()));
    wait_until("the bundles", || {
        rig.controller.snapshot().insight.bundles.value.is_some()
    });
    rig.controller.add_bundle(&id, "/tmp/node-3.tar.gz", false);
    wait_until("it to be listed", || {
        let list = rig.controller.snapshot().insight.bundles.value.unwrap();
        list.iter().any(|b| b.name == "node-3.tar.gz")
    });
    let list = rig.controller.snapshot().insight.bundles.value.unwrap();
    let mut bundle = list.last().unwrap().clone();
    assert!(told.lock().unwrap().is_empty(), "not while it unpacks");
    bundle.state = BundleState::Ready;
    let ready = Event::BundleChanged {
        session_id: id.clone(),
        bundle: Box::new(bundle.clone()),
    };
    rig.core.push_event(&ready);
    wait_until("to be told", || !told.lock().unwrap().is_empty());
    rig.core.push_event(&ready);
    pause();
    assert_eq!(*told.lock().unwrap(), [(id.clone(), bundle.id.clone())]);
    let list = rig.controller.snapshot().insight.bundles.value.unwrap();
    assert_eq!(list.last().unwrap().state, BundleState::Ready);
}

#[test]
fn a_refused_bundle_says_why() {
    let (rig, id) = started();
    rig.controller.add_bundle(&id, "/tmp/too-large.zip", false);
    wait_until("the words", || {
        let state = rig.controller.snapshot();
        state
            .insight
            .bundle_problem(&id)
            .is_some_and(|p| p.contains("too large"))
    });
}

#[test]
fn an_older_core_is_asked_nothing() {
    let data = sample_data();
    let id = data.sessions[0].id.clone();
    let rig = rig(data);
    start_and_load(&rig);
    rig.controller.show_branches(true);
    rig.controller.show_running(true);
    rig.controller.show_files(Some(FilesKey::new(&id)));
    rig.controller.show_toolbox(Some(id.clone()));
    rig.controller.show_account(Some(id.clone()));
    rig.controller.show_bundles(Some(id.clone()));
    rig.controller.add_bundle(&id, "/tmp/a.zip", false);
    pause();
    let new = ["branches", "running", "bundles", "sessions.files"];
    let asked = rig.core.methods_called();
    assert!(
        !asked.iter().any(|m| new.iter().any(|n| m.starts_with(n))
            || m == "sessions.toolbox"
            || m == "sessions.account"),
        "{asked:?}"
    );
}

#[test]
fn a_bundle_that_is_ready_before_its_answer_is_told_all_the_same() {
    let mut data = sample_data();
    enable_insight(&mut data);
    at_work(&mut data);
    let id = data.sessions[0].id.clone();
    data.method_delays
        .insert("bundles.add".into(), Duration::from_millis(500));
    let rig = rig(data);
    start_and_load(&rig);
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let heard = told.clone();
    rig.controller.set_listener(Arc::new(move |change| {
        if let Change::TellBundle { id, .. } = change {
            heard.lock().unwrap().push(id);
        }
    }));
    rig.controller.show_bundles(Some(id.clone()));
    wait_until("the bundles", || {
        rig.controller.snapshot().insight.bundles.value.is_some()
    });
    let held = rig.controller.snapshot().insight.bundles.value.unwrap();
    let mut bundle = held[0].clone();
    // The id the fake Core gives the next one.
    bundle.id = format!("new-{}", held.len());
    bundle.state = BundleState::Ready;
    rig.controller.add_bundle(&id, "/tmp/node-3.tar.gz", false);
    wait_until("it to be asked for", || calls(&rig, "bundles.add") == 1);
    rig.core.push_event(&Event::BundleChanged {
        session_id: id.clone(),
        bundle: Box::new(bundle.clone()),
    });
    wait_until("to be told", || !told.lock().unwrap().is_empty());
    pause();
    assert_eq!(*told.lock().unwrap(), [bundle.id.clone()]);
    let list = rig.controller.snapshot().insight.bundles.value.unwrap();
    assert_eq!(list.last().unwrap().state, BundleState::Ready);
}

/// Adds one and gives back its id; nothing shows the bundles.
fn added(rig: &Rig, id: &str) -> String {
    let count = || rig.core.data().insight.bundles[id].len();
    let before = count();
    rig.controller.add_bundle(id, "/tmp/node-3.tar.gz", false);
    wait_until("it to be taken", || count() == before + 1);
    pause();
    format!("new-{before}")
}

fn made_ready(rig: &Rig, id: &str, bundle: &str) -> Bundle {
    let mut data = rig.core.data();
    let list = data.insight.bundles.get_mut(id).unwrap();
    let found = list.iter_mut().find(|b| b.id == bundle).unwrap();
    found.state = BundleState::Ready;
    found.clone()
}

#[test]
fn a_ready_event_that_was_missed_is_made_up_for_after_a_reconnect() {
    let (rig, id) = started_at_work();
    let told = hear(&rig);
    let bundle = added(&rig, &id);
    made_ready(&rig, &id, &bundle);
    reconnect(&rig);
    wait_until("to be told", || !told.lock().unwrap().is_empty());
    reconnect(&rig);
    assert_eq!(*told.lock().unwrap(), [bundle]);
}

#[test]
fn a_bundle_ready_during_a_question_is_told_once_it_is_answered() {
    let (rig, id) = started();
    let told = hear(&rig);
    let bundle = added(&rig, &id);
    let ready = made_ready(&rig, &id, &bundle);
    rig.core.push_event(&Event::BundleChanged {
        session_id: id.clone(),
        bundle: Box::new(ready),
    });
    pause();
    assert!(
        told.lock().unwrap().is_empty(),
        "a question is on its screen"
    );
    let mut data = sample_data();
    at_work(&mut data);
    let agent = data.sessions[0].clone();
    rig.core.push_event(&Event::SessionChanged(agent.clone()));
    wait_until("to be told", || !told.lock().unwrap().is_empty());
    rig.core.push_event(&Event::SessionChanged(agent));
    pause();
    assert_eq!(*told.lock().unwrap(), [bundle]);
}

#[test]
fn nothing_is_read_while_the_window_is_away() {
    let (rig, _) = started();
    rig.controller.set_away(true);
    rig.controller.show_running(true);
    rig.controller.show_branches(true);
    rig.controller.load_running();
    rig.core.push_event(&Event::BranchesChanged {});
    pause();
    assert_eq!(calls(&rig, "running.list"), 0);
    assert_eq!(calls(&rig, "branches.list"), 0);
    // It is back: what is on show is read.
    rig.controller.set_away(false);
    wait_until("the reads", || {
        calls(&rig, "running.list") == 1 && calls(&rig, "branches.list") == 1
    });
}

#[test]
fn a_fetch_and_a_question_to_aws_are_made_once_while_they_run() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let id = data.sessions[0].id.clone();
    let repo = data.insight.branches.repos[0].repo.clone();
    for method in ["branches.fetch", "sessions.account"] {
        data.method_delays
            .insert(method.into(), std::time::Duration::from_millis(300));
    }
    let rig = rig(data);
    start_and_load(&rig);
    rig.controller.show_branches(true);
    rig.controller.fetch_branches(&repo, None);
    rig.controller.fetch_branches(&repo, None);
    rig.controller.show_account(Some(id.clone()));
    rig.controller.load_account(true, true);
    assert_eq!(
        rig.controller.snapshot().insight.asking_aws(),
        Some(id.as_str())
    );
    rig.controller.load_account(true, true);
    rig.controller.load_account(true, false);
    wait_until("the answers", || {
        rig.controller.snapshot().insight.asking_aws().is_none()
    });
    assert_eq!(calls(&rig, "branches.fetch"), 1);
    assert_eq!(
        calls(&rig, "sessions.account"),
        2,
        "the first read and the question"
    );
}

#[test]
fn what_runs_is_read_again_when_a_computer_answers_late_and_only_while_shown() {
    let (rig, _) = started();
    rig.core.push_event(&Event::RunningChanged {});
    pause();
    assert_eq!(calls(&rig, "running.list"), 0);
    rig.controller.show_running(true);
    wait_until("the list", || calls(&rig, "running.list") == 1);
    rig.core.push_event(&Event::RunningChanged {});
    wait_until("it again", || calls(&rig, "running.list") == 2);
}
