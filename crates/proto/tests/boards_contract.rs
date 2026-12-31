//! The wire form of the Jira boards, as `docs/api.md` states it; three apps are built on it.

use serde_json::{json, Value};
use switchyard_proto::model::Settings;
use switchyard_proto::rpc::{method, Event};
use switchyard_proto::*;

fn same<T: serde::de::DeserializeOwned + serde::Serialize>(written: Value) -> T {
    let typed: T = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), written);
    typed
}

#[test]
fn a_board_and_what_is_sent_from_it_are_written_as_documented() {
    let view = same::<BoardView>(json!({
        "id": 7, "name": "Platform board", "kind": "scrum", "sprint": "Sprint 41", "me": "a1",
        "columns": [{"name": "To Do", "status_ids": ["1"], "tickets": [{
            "key": "FIX-1", "title": "Fix login", "url": "https://example.com/browse/FIX-1",
            "status": "To Do", "type_label": "Bug", "priority": "High",
            "assignee": "Bo Example", "assignee_id": "b7", "session_id": "s1"}]}],
        "sends": [{"key": "FIX-7", "title": "Rotate keys", "step": "repository",
            "state": "needs_you", "suggestion": {"primary": null, "also": [],
            "confidence": "none", "reason": "", "method": "none", "problem": null}}],
        "read_at": "2026-12-30T10:00:00Z", "problem": "Jira cannot be reached.", "more": true
    }));
    assert_eq!(view.sends[0].step, SendStep::Repository);
    for (step, state) in [
        ("move", "failed"),
        ("start", "running"),
        ("start", "started"),
    ] {
        same::<BoardSend>(json!({"key": "FIX-7", "title": "t", "step": step, "state": state}));
    }
    // What is absent is left out, not written as null.
    same::<JiraBoardChoice>(json!({"id": 7, "name": "Platform board"}));
    same::<JiraBoardChoice>(json!({"id": 7, "name": "Platform board", "in_progress": "3"}));
    same::<BoardsAvailable>(json!({"boards": [{"id": 7, "name": "b", "kind": "kanban",
        "project": "FIX"}], "more": false}));
    same::<BoardStatus>(json!({"id": "3", "name": "In Progress"}));
    same::<AvailableBoards>(json!({"query": "plat"}));
    same::<BoardId>(json!({"id": 7}));
    same::<SendTicket>(json!({"board_id": 7, "key": "FIX-1", "repo_path": "/r",
        "base_branch": "main"}));
    same::<BoardKey>(json!({"board_id": 7, "key": "FIX-1"}));
    same::<MoveTicket>(json!({"board_id": 7, "key": "FIX-1", "to": ["3", "5"]}));
    same::<TicketMoved>(json!({"moved": false, "choose": [{"id": "3", "name": "In Progress"}]}));
}

#[test]
fn the_names_and_the_setting_are_the_documented_ones() {
    assert_eq!(CAPABILITY_JIRA_BOARDS, "jira_boards");
    assert_eq!(CAPABILITY_BOARD_MOVES, "board_moves");
    assert_eq!(
        [
            method::BOARDS_AVAILABLE,
            method::BOARDS_LIST,
            method::BOARDS_REFRESH,
            method::BOARDS_STATUSES,
            method::BOARDS_SEND,
            method::BOARDS_RETRY,
            method::BOARDS_REMOVE,
            method::BOARDS_MOVE,
        ],
        [
            "boards.available",
            "boards.list",
            "boards.refresh",
            "boards.statuses",
            "boards.send",
            "boards.retry",
            "boards.remove",
            "boards.move",
        ]
    );
    assert_eq!(
        serde_json::to_value(Event::BoardsChanged { id: 7 }).unwrap(),
        json!({"type": "boards_changed", "data": {"id": 7}})
    );
    // Apps hide the feature when the field is missing, so it is written while it is empty.
    let settings = serde_json::to_value(Settings::default()).unwrap();
    assert_eq!(settings["jira_boards"], json!([]));
    let read: Settings = serde_json::from_value(json!({})).unwrap();
    assert!(read.jira_boards.is_empty());
}
