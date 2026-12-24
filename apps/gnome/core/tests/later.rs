//! The ticket check and "What agents should know" over the socket, against the fake Core.

mod common;
use app_core::testing::{sample_data, FakeData};
use common::*;
use serde_json::json;
use std::time::Duration;
use switchyard_proto::*;

fn check(id: &str, missing: &str) -> TicketCheck {
    TicketCheck {
        item_id: id.into(),
        state: ReadyState::Ready,
        found: vec![],
        missing: vec![missing.into()],
        question: None,
        ask: None,
        asked_at: None,
        checked_at: None,
        problem: None,
    }
}

fn view(project: &str, line: &str) -> TeachView {
    TeachView {
        project: project.into(),
        state: TeachState::Idle,
        looked_at: None,
        days: 30,
        problem: None,
        notes: vec![],
        entries: vec![TeachEntry {
            id: "e1".into(),
            said: line.into(),
            conversations: 2,
            line: line.into(),
            state: TeachEntryState::Open,
            files: vec![],
            branch: None,
            pull_url: None,
        }],
    }
}

fn data() -> FakeData {
    let mut data = sample_data();
    data.direct_terminal = true;
    data.later.on = true;
    for id in ["item-do-4710", "item-gh-240"] {
        data.later.checks.insert(id.into(), check(id, id));
    }
    data.later.teach.insert("/p".into(), view("/p", "old"));
    data
}

fn missing(rig: &Rig, id: &str) -> Vec<String> {
    let state = rig.controller.snapshot();
    state
        .ticket_checks
        .get(id)
        .map(|c| c.missing.clone())
        .unwrap_or_default()
}

fn pause() {
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
fn a_check_stays_with_its_item_and_a_late_answer_goes_over_no_event() {
    let mut data = data();
    data.later
        .late
        .insert("inbox.ready".into(), Duration::from_millis(300));
    let r = rig(data);
    start_and_load(&r);
    r.controller.check_ticket("item-do-4710", false);
    std::thread::sleep(Duration::from_millis(100));
    r.core.push_event(&Event::TicketCheckChanged(Box::new(check(
        "item-do-4710",
        "newer",
    ))));
    r.controller.check_ticket("item-gh-240", false);
    pause();
    assert_eq!(missing(&r, "item-do-4710"), ["newer"]);
    assert_eq!(missing(&r, "item-gh-240"), ["item-gh-240"]);
    r.controller.ticket_asked("item-gh-240");
    assert!(r.controller.snapshot().ticket_checks["item-gh-240"]
        .asked_at
        .is_some());
}

#[test]
fn what_agents_should_know_is_listed_and_followed_and_an_older_list_is_dropped() {
    let r = rig(data());
    start_and_load(&r);
    let line = |r: &Rig| {
        let state = r.controller.snapshot();
        state.teach.get("/p").map(|v| v.entries[0].line.clone())
    };
    r.core
        .data()
        .later
        .late
        .insert("teach.list".into(), Duration::from_millis(300));
    r.controller.load_teach("/p", false);
    std::thread::sleep(Duration::from_millis(100));
    r.core
        .data()
        .later
        .teach
        .insert("/p".into(), view("/p", "new"));
    r.controller.load_teach("/p", false);
    pause();
    assert_eq!(line(&r).as_deref(), Some("new"));

    // A change elsewhere lists again; a project that was never opened only gets its count.
    r.core
        .data()
        .later
        .teach
        .insert("/p".into(), view("/p", "newest"));
    for project in ["/p", "/q"] {
        r.core.push_event(&Event::TeachChanged {
            project: project.into(),
            open: 3,
        });
    }
    wait_for_state(&r.controller, "the list again", |s| {
        s.teach["/p"].entries[0].line == "newest" && s.teach_open.get("/q") == Some(&3)
    });
    assert!(!r.controller.snapshot().teach.contains_key("/q"));

    let done = blocking::<()>(|done| {
        r.controller
            .change_teach("teach.add", json!({"project": "/p", "id": "e1"}), done)
    });
    assert!(done.is_ok());
    wait_for_state(&r.controller, "the entry", |s| {
        s.teach["/p"].entries[0].state == TeachEntryState::Branch
            && s.teach_open.get("/p") == Some(&0)
    });
    r.core.data().later.teach_failure = Some((-32012, "GitHub is not reachable.".into()));
    r.controller.load_teach("/p", true);
    wait_for_state(&r.controller, "the reason", |s| {
        s.teach_problems.get("/p").map(String::as_str) == Some("GitHub is not reachable.")
    });
}

#[test]
fn a_long_add_is_not_lost_to_a_list_answered_before_it() {
    let r = rig(data());
    start_and_load(&r);
    r.controller.load_teach("/p", false);
    wait_for_state(&r.controller, "the list", |s| s.teach.contains_key("/p"));
    r.core
        .data()
        .later
        .late
        .insert("teach.add".into(), Duration::from_millis(600));
    let (tx, rx) = std::sync::mpsc::channel();
    r.controller.change_teach(
        "teach.add",
        json!({"project": "/p", "id": "e1"}),
        move |result| {
            let _ = tx.send(result);
        },
    );
    std::thread::sleep(Duration::from_millis(100));
    // Core is still at it: a list says the entry is open.
    r.core
        .data()
        .later
        .teach
        .insert("/p".into(), view("/p", "meanwhile"));
    r.controller.load_teach("/p", false);
    wait_for_state(&r.controller, "the newer list", |s| {
        s.teach["/p"].entries[0].line == "meanwhile"
    });
    r.core.data().later.teach.get_mut("/p").unwrap().entries[0].state = TeachEntryState::Branch;
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    wait_for_state(&r.controller, "what the add did", |s| {
        s.teach["/p"].entries[0].state == TeachEntryState::Branch
    });
}

#[test]
fn an_older_core_is_asked_nothing() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.check_ticket("item-do-4710", true);
    r.controller.load_teach("/p", false);
    pause();
    let data = r.core.data();
    assert!(!data
        .requests
        .iter()
        .any(|(m, _)| m == "inbox.ready" || m.starts_with("teach.")));
}
