//! Moving a ticket to another column of its Jira board.

mod common;

use app_core::boards::*;
use app_core::client::ClientConfig;
use app_core::controller::Controller;
use app_core::testing::{enable_boards, sample_data, FakeCore, FakeData};
use app_core::{RpcError, RpcResult};
use common::wait_until;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::*;

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

fn keys(view: &BoardView, column: usize) -> Vec<&str> {
    view.columns[column]
        .tickets
        .iter()
        .map(|t| t.key.as_str())
        .collect()
}

fn board() -> BoardView {
    let mut data = sample_data();
    enable_boards(&mut data);
    data.boards.unwrap().views.remove(0)
}

#[test]
fn a_ticket_can_go_to_every_other_column_that_has_statuses() {
    let mut view = board();
    view.columns.push(BoardColumn {
        name: "Nowhere".into(),
        status_ids: vec![],
        tickets: vec![],
    });
    let names = |key| -> Vec<String> {
        move_targets(&view, key)
            .iter()
            .map(|c| c.name.clone())
            .collect()
    };
    assert_eq!(names("FIX-1"), ["Done"]);
    assert_eq!(names("FIX-3"), ["To Do"]);
    assert!(names("GONE-1").is_empty());
}

#[test]
fn a_ticket_on_its_way_stands_in_the_new_column() {
    let view = board();
    let mut moves = Moves::new();
    moves.insert(
        (1, "FIX-1".into()),
        Moving {
            to: ids(&["Done"]),
            asking: false,
        },
    );
    let shown = placed(&view, &moves);
    assert_eq!(keys(&shown, 0), ["FIX-2"]);
    assert_eq!(keys(&shown, 1), ["FIX-3", "FIX-1"]);
    // Another board's ticket of that key stays.
    let other = placed(
        &view,
        &Moves::from([((2, "FIX-1".into()), moves[&(1, "FIX-1".into())].clone())]),
    );
    assert_eq!(keys(&other, 0), ["FIX-1", "FIX-2"]);
}

#[test]
fn a_refusal_is_said_in_cores_own_words() {
    let refused = RpcError::Rpc {
        code: error_code::CONFLICT,
        message: "FIX-1 cannot go there.".into(),
    };
    assert_eq!(move_problem(&refused), "FIX-1 cannot go there.");
    assert_eq!(
        move_problem(&RpcError::Disconnected),
        "not connected to Switchyard Core"
    );
}

struct Rig {
    core: FakeCore,
    controller: Controller,
    answers: Arc<Mutex<Vec<RpcResult<TicketMoved>>>>,
    _dir: tempfile::TempDir,
}

fn rig(edit: impl FnOnce(&mut FakeData)) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let mut data = sample_data();
    enable_boards(&mut data);
    data.boards.as_mut().unwrap().moves = true;
    edit(&mut data);
    let core = FakeCore::start(&socket, data);
    let controller = Controller::new(ClientConfig::new(&socket));
    controller.start();
    wait_until("the app to be ready", || controller.snapshot().loaded_once);
    controller.boards_show(true);
    wait_until("the boards", || controller.snapshot().boards.is_some());
    Rig {
        core,
        controller,
        answers: Arc::default(),
        _dir: dir,
    }
}

impl Rig {
    fn move_to(&self, key: &str, to: &[&str]) {
        let answers = self.answers.clone();
        let ticket = MoveTicket {
            board_id: 1,
            key: key.into(),
            to: ids(to),
        };
        self.controller
            .move_ticket(ticket, move |result| answers.lock().unwrap().push(result));
    }

    fn answered(&self, count: usize) {
        wait_until("the answer", || self.answers.lock().unwrap().len() == count);
    }

    /// The keys of a column as the page shows them.
    fn column(&self, at: usize) -> Vec<String> {
        let state = self.controller.snapshot();
        let view = placed(&state.boards.as_ref().unwrap()[0], &state.board_moves);
        keys(&view, at).iter().map(|k| k.to_string()).collect()
    }

    fn sent(&self) -> Vec<serde_json::Value> {
        let data = self.core.data();
        data.requests
            .iter()
            .filter(|(m, _)| m == method::BOARDS_MOVE)
            .map(|(_, p)| p.clone())
            .collect()
    }
}

#[test]
fn a_slow_move_shows_at_once_is_sent_once_and_lets_another_ticket_move() {
    let rig = rig(|data| {
        data.method_delays
            .insert(method::BOARDS_MOVE.into(), Duration::from_millis(500));
    });
    rig.move_to("FIX-1", &["Done"]);
    assert_eq!(rig.column(1), ["FIX-3", "FIX-1"]);
    rig.move_to("FIX-1", &["Done"]);
    rig.move_to("FIX-2", &["Done"]);
    assert_eq!(rig.column(1), ["FIX-3", "FIX-1", "FIX-2"]);
    rig.answered(2);
    assert!(rig.controller.snapshot().board_moves.is_empty());
    // The two answers come at the same time, in either order.
    let mut there = rig.column(1);
    there.sort();
    assert_eq!(there, ["FIX-1", "FIX-2", "FIX-3"]);
    assert_eq!(
        rig.sent(),
        [
            serde_json::json!({"board_id": 1, "key": "FIX-1", "to": ["Done"]}),
            serde_json::json!({"board_id": 1, "key": "FIX-2", "to": ["Done"]}),
        ]
    );
    rig.controller.stop();
}

fn two_statuses(data: &mut FakeData) {
    let fake = data.boards.as_mut().unwrap();
    fake.views[0].columns[1].status_ids = ids(&["Done", "Closed"]);
    fake.move_choose = ["Done", "Closed"]
        .map(|id| BoardStatus {
            id: id.into(),
            name: id.into(),
        })
        .into();
}

#[test]
fn a_status_to_choose_keeps_the_card_until_it_is_chosen_or_cancelled() {
    let rig = rig(two_statuses);
    rig.move_to("FIX-1", &["Done", "Closed"]);
    rig.answered(1);
    assert_eq!(
        rig.answers.lock().unwrap()[0]
            .as_ref()
            .unwrap()
            .choose
            .len(),
        2
    );
    assert!(rig.controller.snapshot().board_moves[&(1, "FIX-1".into())].asking);
    assert_eq!(rig.column(1), ["FIX-3", "FIX-1"]);
    rig.controller.cancel_move(1, "FIX-1");
    assert_eq!(rig.column(0), ["FIX-1", "FIX-2"]);

    rig.move_to("FIX-1", &["Done", "Closed"]);
    rig.answered(2);
    rig.move_to("FIX-1", &["Closed"]);
    rig.answered(3);
    assert_eq!(rig.sent()[2]["to"], serde_json::json!(["Closed"]));
    assert!(rig.controller.snapshot().board_moves.is_empty());
    assert_eq!(rig.column(1), ["FIX-3", "FIX-1"]);
    rig.controller.stop();
}

#[test]
fn a_refused_move_puts_the_ticket_back() {
    let rig = rig(|data| {
        data.boards.as_mut().unwrap().move_refusal = Some("Not from here.".into());
    });
    rig.move_to("FIX-1", &["Done"]);
    rig.answered(1);
    let error = rig.answers.lock().unwrap()[0].clone().unwrap_err();
    assert_eq!(move_problem(&error), "Not from here.");
    assert_eq!(rig.column(0), ["FIX-1", "FIX-2"]);
    rig.controller.stop();
}

#[test]
fn a_move_without_an_answer_ends_and_puts_the_ticket_back() {
    let rig = rig(|data| {
        data.silent.push(method::BOARDS_MOVE.into());
    });
    rig.controller.set_move_timeout(Duration::from_millis(200));
    rig.move_to("FIX-1", &["Done"]);
    assert_eq!(rig.column(1), ["FIX-3", "FIX-1"]);
    rig.answered(1);
    assert_eq!(rig.answers.lock().unwrap()[0], Err(RpcError::TimedOut));
    assert_eq!(rig.column(0), ["FIX-1", "FIX-2"]);
    rig.controller.stop();
}
