//! Changing an item against the fake Core.

mod common;

use app_core::itemactions::ItemActions;
use app_core::testing::{enable_tickets, sample_data};
use common::*;
use serde_json::json;
use switchyard_proto::*;

const JIRA: &str = "item-do-4710";

fn action(rig: &Rig, item: &str, id: &str) -> ItemAction {
    rig.controller
        .snapshot()
        .shown_item(item)
        .and_then(|i| i.detail)
        .and_then(|d| d.actions.into_iter().find(|a| a.id == id))
        .unwrap_or_else(|| panic!("no action {id}"))
}

fn opened() -> Rig {
    let mut data = sample_data();
    enable_tickets(&mut data);
    let rig = rig(data);
    start_and_load(&rig);
    rig.controller.open_item(JIRA);
    wait_until("the item to be read", || {
        rig.controller
            .snapshot()
            .shown_item(JIRA)
            .is_some_and(|i| i.detail.is_some_and(|d| !d.actions.is_empty()))
    });
    rig
}

fn opens(rig: &Rig) -> usize {
    let methods = rig.core.methods_called();
    methods.iter().filter(|m| *m == "inbox.open").count()
}

fn send(rig: &Rig, actions: &mut ItemActions, id: &str, chosen: Option<&str>) {
    let action = action(rig, JIRA, id);
    let sent = actions.begin_send(JIRA, &action, chosen).expect("sendable");
    let (tx, rx) = std::sync::mpsc::channel();
    rig.controller.act_item(&sent, move |result| {
        let _ = tx.send(result);
    });
    let result = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    actions.sent(&sent, result.as_ref().map(|_| ()));
}

#[test]
fn a_change_shows_the_item_as_the_service_returns_it() {
    let rig = opened();
    let mut actions = ItemActions::default();
    send(&rig, &mut actions, "status", Some("31"));
    let item = rig.controller.snapshot().shown_item(JIRA).unwrap();
    assert_eq!(item.status, "Done");
    assert_eq!(item.detail.unwrap().chips[0].text, "Done");
    assert_eq!(
        rig.core.last_params("inbox.act"),
        Some(json!({"id": JIRA, "action": "status", "value": "31"}))
    );
}

#[test]
fn a_refused_change_is_sent_once_and_the_item_is_read_again() {
    let rig = opened();
    rig.core.data().tickets.act_failure = Some((-32011, "You may not comment here.".into()));
    let before = opens(&rig);
    let mut actions = ItemActions::default();
    actions.set_text(JIRA, "Hello");
    send(&rig, &mut actions, "comment", None);
    assert_eq!(actions.problem(JIRA), Some("You may not comment here."));
    assert_eq!(actions.text(JIRA), "Hello");
    wait_until("the item to be read again", || opens(&rig) == before + 1);
    let acts = rig.core.methods_called();
    assert_eq!(acts.iter().filter(|m| *m == "inbox.act").count(), 1);
}

#[test]
fn a_change_that_could_not_be_read_afterwards_is_read_once_more() {
    let rig = opened();
    rig.core.data().tickets.act_detail_error = Some("Jira did not answer.".into());
    let before = opens(&rig);
    let mut actions = ItemActions::default();
    send(&rig, &mut actions, "status", Some("31"));
    assert_eq!(
        rig.controller.snapshot().readings[JIRA].error.as_deref(),
        Some("Jira did not answer.")
    );
    assert_eq!(opens(&rig), before, "not at once");
    wait_until("one more read", || opens(&rig) == before + 1);
    std::thread::sleep(std::time::Duration::from_millis(3500));
    assert_eq!(opens(&rig), before + 1, "and only one");
}

#[test]
fn templates_are_listed_and_follow_a_change_made_elsewhere() {
    let rig = opened();
    let names = || {
        let state = rig.controller.snapshot();
        let list = state.templates.loaded().cloned().unwrap_or_default();
        list.into_iter().map(|t| t.name).collect::<Vec<_>>()
    };
    wait_until("the templates", || names().len() == 5);
    rig.core
        .data()
        .tickets
        .templates
        .as_mut()
        .unwrap()
        .truncate(1);
    rig.core.push_event(&Event::TemplatesChanged {});
    wait_until("the change", || names() == ["Review a pull request"]);
}

#[test]
fn an_older_core_has_no_templates() {
    let rig = rig(sample_data());
    start_and_load(&rig);
    wait_until("the answer", || {
        rig.controller.snapshot().templates == app_core::state::Remote::Unsupported
    });
}

#[test]
fn a_list_asked_before_a_change_does_not_bring_the_old_one_back() {
    let rig = opened();
    let count = || {
        let state = rig.controller.snapshot();
        state.templates.loaded().map(|list| list.len())
    };
    wait_until("the templates", || count() == Some(5));
    rig.core.data().tickets.late_list = Some(std::time::Duration::from_millis(500));
    rig.controller.load_templates();
    wait_until("the list to be read", || {
        rig.core.data().tickets.late_list.is_none()
    });
    rig.controller.request::<serde_json::Value>(
        method::TEMPLATES_DELETE,
        serde_json::json!({"id": "find-bug"}),
        |_| {},
    );
    wait_until("the delete", || count() == Some(4));
    std::thread::sleep(std::time::Duration::from_millis(900));
    assert_eq!(count(), Some(4));
}
