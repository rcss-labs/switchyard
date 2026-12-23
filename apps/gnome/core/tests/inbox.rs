//! Opening an item: what is there is shown at once, and the item is read whole behind it.

mod common;
use app_core::testing::{sample_data, slack_detail, FakeData};
use common::*;
use std::time::Duration;
use switchyard_proto::*;

fn sections(rig: &Rig, id: &str) -> usize {
    rig.controller
        .snapshot()
        .shown_item(id)
        .and_then(|item| item.detail)
        .map_or(0, |detail| detail.sections.len())
}

fn settled(rig: &Rig, id: &str) {
    wait_for_state(&rig.controller, "the item was read", |s| {
        s.readings.get(id).is_some_and(|r| !r.opening)
    });
}

#[test]
fn opening_reads_the_item_whole_marks_it_seen_and_a_reload_keeps_it() {
    let r = rig(sample_data());
    start_and_load(&r);
    assert_eq!(sections(&r, "item-do-4710"), 0, "the list is short");

    r.controller.open_item("item-do-4710");
    let at_once = r.controller.snapshot();
    assert!(at_once.shown_item("item-do-4710").unwrap().seen);
    assert_eq!(
        at_once.readings["item-do-4710"].changes,
        ["status: Backlog to To Do"],
        "what had changed stays on screen although opening marks it seen"
    );
    settled(&r, "item-do-4710");
    assert_eq!(sections(&r, "item-do-4710"), 6);

    r.controller.load_inbox();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(sections(&r, "item-do-4710"), 6);
    assert!(!r.controller.snapshot().is_stale("item-do-4710"));
}

#[test]
fn a_late_answer_fills_its_own_item_and_no_other() {
    let mut data: FakeData = sample_data();
    data.open_delays
        .insert("item-do-4710".into(), Duration::from_millis(200));
    let r = rig(data);
    start_and_load(&r);
    r.controller.open_item("item-do-4710");
    r.controller.open_item("item-gh-240");
    settled(&r, "item-gh-240");
    settled(&r, "item-do-4710");
    let s = r.controller.snapshot();
    let kind = |id: &str| s.shown_item(id).unwrap().detail.unwrap().type_label;
    assert_eq!(kind("item-gh-240"), "Pull request");
    assert_eq!(kind("item-do-4710"), "Task");
}

#[test]
fn an_older_core_is_told_the_item_was_seen_and_not_asked_to_open_again() {
    let mut data = sample_data();
    data.open_supported = false;
    let r = rig(data);
    start_and_load(&r);
    r.controller.open_item("item-do-4710");
    wait_until("mark_seen", || {
        r.core.methods_called().contains(&"inbox.mark_seen".into())
    });
    settled(&r, "item-do-4710");
    assert_eq!(r.controller.snapshot().readings["item-do-4710"].error, None);

    r.controller.open_item("item-gh-240");
    wait_until("the second mark_seen", || {
        let calls = r.core.methods_called();
        calls.iter().filter(|m| *m == "inbox.mark_seen").count() == 2
    });
    let opens = r.core.methods_called();
    assert_eq!(opens.iter().filter(|m| *m == "inbox.open").count(), 1);
}

#[test]
fn a_source_that_does_not_answer_says_so_until_it_does() {
    let mut data = sample_data();
    data.open_errors
        .insert("item-do-4710".into(), "Jira did not answer.".into());
    let r = rig(data);
    start_and_load(&r);
    r.controller.open_item("item-do-4710");
    settled(&r, "item-do-4710");
    assert_eq!(
        r.controller.snapshot().readings["item-do-4710"]
            .error
            .as_deref(),
        Some("Jira did not answer.")
    );
    assert_eq!(sections(&r, "item-do-4710"), 6, "the stored item is shown");

    r.core.data().open_errors.clear();
    r.controller.open_item("item-do-4710");
    wait_for_state(&r.controller, "the error to go", |s| {
        s.readings["item-do-4710"].error.is_none() && !s.readings["item-do-4710"].opening
    });
}

#[test]
fn a_summary_tried_again_is_working_and_is_read_again_when_it_is_there() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.open_item("item-sl-3");
    settled(&r, "item-sl-3");
    let state = |r: &Rig| {
        let item = r.controller.snapshot().shown_item("item-sl-3").unwrap();
        item.detail.unwrap().digest.unwrap().state
    };
    assert_eq!(state(&r), DigestState::Failed);

    r.controller.retry_digest("item-sl-3");
    assert_eq!(state(&r), DigestState::Working, "said at once");
    wait_until("inbox.digest", || {
        r.core.methods_called().contains(&"inbox.digest".into())
    });
    std::thread::sleep(Duration::from_millis(100));

    // Core finishes the summary and says that the inbox changed.
    {
        let mut data = r.core.data();
        let item = data.inbox.iter_mut().find(|i| i.id == "item-sl-3").unwrap();
        item.detail = Some(slack_detail("ready"));
    }
    r.core.push_event(&Event::InboxChanged { unseen: 0 });
    wait_for_state(&r.controller, "the item to be out of date", |s| {
        s.is_stale("item-sl-3")
    });
    r.controller.open_item("item-sl-3");
    wait_for_state(&r.controller, "the summary", |s| {
        let detail = s.shown_item("item-sl-3").unwrap().detail.unwrap();
        detail.sections.len() == 4
    });
}

#[test]
fn a_late_list_does_not_bring_back_what_was_dismissed() {
    let r = rig(sample_data());
    start_and_load(&r);
    let asked = |r: &Rig| {
        let data = r.core.data();
        data.requests.iter().filter(|q| q.0 == "inbox.list").count()
    };
    let before = asked(&r);
    r.core.data().list_delay = Duration::from_millis(400);
    r.controller.load_inbox();
    std::thread::sleep(Duration::from_millis(100));
    r.core.data().list_delay = Duration::ZERO;
    r.controller.request::<serde_json::Value>(
        method::INBOX_DISMISS,
        serde_json::json!({"id": "item-do-4710"}),
        |_| {},
    );
    std::thread::sleep(Duration::from_millis(700));
    assert!(asked(&r) > before);
    let s = r.controller.snapshot();
    let item = s.inbox.iter().find(|i| i.id == "item-do-4710").unwrap();
    assert!(item.dismissed);
}
