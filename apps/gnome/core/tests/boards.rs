//! Jira boards through the controller: when the shown boards are listed again.

mod common;

use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::testing::{enable_boards, sample_data, FakeCore};
use common::wait_until;
use std::time::Duration;
use switchyard_proto::{method, Event, SessionState};

fn listed(core: &FakeCore) -> usize {
    core.methods_called()
        .iter()
        .filter(|m| *m == method::BOARDS_LIST)
        .count()
}

#[test]
fn an_agent_of_a_ticket_that_appears_or_changes_state_lists_the_shown_boards() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    enable_boards(&mut data);
    let mut agent = data.sessions[0].clone();
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    controller.start();
    wait_until("the app to know the agents", || {
        controller.snapshot().loaded_once
    });
    controller.boards_show(true);
    wait_until("the boards", || controller.snapshot().boards.is_some());
    let mut expected = listed(&core);
    let mut push = |agent: &switchyard_proto::Session, again: bool, what: &str| {
        core.push_event(&Event::SessionChanged(agent.clone()));
        if again {
            expected += 1;
            wait_until(what, || listed(&core) >= expected);
        } else {
            std::thread::sleep(Duration::from_millis(200));
        }
        assert_eq!(listed(&core), expected, "{what}");
    };

    agent.id = "s-of-a-ticket".into();
    agent.source_item_id = Some("jira:FIX-1".into());
    agent.state = SessionState::Running;
    push(&agent, true, "it appears");
    push(&agent, false, "nothing of it changed");
    agent.state = SessionState::Review;
    push(&agent, true, "its state changed");
    agent.id = "s-of-no-ticket".into();
    agent.source_item_id = None;
    push(&agent, false, "an agent without a ticket");

    controller.boards_show(false);
    agent.id = "s-of-a-ticket".into();
    agent.source_item_id = Some("jira:FIX-1".into());
    agent.state = SessionState::Done;
    push(&agent, false, "the page is not shown");
    controller.stop();
}
