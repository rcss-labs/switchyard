//! What `routines.*` puts on the wire. The apps mirror it by hand, so the words are pinned here.

use serde_json::{json, Value};
use switchyard_proto::*;

fn round<T: serde::Serialize + serde::de::DeserializeOwned>(wire: Value) -> T {
    let read: T = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), wire);
    read
}

fn input() -> Value {
    json!({
        "name": "Morning check",
        "prompt": "Look at the disks.",
        "schedule": {"kind": "weekly", "days": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"],
                     "times": ["09:00", "17:30"]},
        "workspace": {"kind": "own"},
        "connections": ["c-1"],
    })
}

#[test]
fn a_routine_with_its_last_run_and_a_proposal() {
    let mut wire = input();
    let more = json!({
        "id": "r-1", "enabled": true, "approved": true,
        "next_run": "2027-01-04T09:00:00Z", "waits_for_app": false,
        "last_run": {"id": "run-1", "routine_id": "r-1", "at": "2027-01-01T09:00:00Z",
                     "by_hand": false, "state": "needs_you", "reason": "No key.",
                     "session_id": "s-1", "said": "Done."},
        "proposal": {"by": "Disk watch", "at": "2027-01-02T10:00:00Z", "routine": {
            "id": "r-1", "name": "Morning check", "prompt": "More.",
            "schedule": {"kind": "once", "at": "2027-01-04T09:00"},
            "agent": "codex", "host": "box",
            "workspace": {"kind": "worktree", "repo_path": "/repo", "base_branch": "main"},
            "connections": [], "remote_control": true}},
    });
    for (field, value) in more.as_object().unwrap() {
        wire[field.as_str()] = value.clone();
    }
    let routine: Routine = round(wire);
    assert_eq!(routine.last_run.unwrap().state, RunState::NeedsYou);
}

#[test]
fn what_the_calls_take_and_give() {
    round::<SaveRoutine>(json!({"routine": input()}));
    let folder = json!({"kind": "folder", "path": "/srv/x"});
    round::<RoutineWorkspace>(folder);
    round::<EnableRoutine>(json!({"id": "r-1", "on": false}));
    round::<ProposeRoutine>(json!({"routine": input()}));
    round::<ProposeRoutine>(json!({"id": "r-1", "routine": input()}));
    round::<ProposalAnswer>(json!({"id": "r-1", "at": "2027-01-02T10:00:00Z"}));
    round::<RoutineConnection>(json!({"id": "c-1", "name": "db", "kind": "postgres"}));
    for state in [
        "starting",
        "running",
        "waiting",
        "finished",
        "failed",
        "skipped",
        "needs_you",
    ] {
        round::<RunState>(json!(state));
    }
}

#[test]
fn the_names_of_methods_the_event_the_notice_and_the_capability() {
    assert_eq!(
        [
            METHOD_ROUTINES_LIST,
            METHOD_ROUTINES_SAVE,
            METHOD_ROUTINES_DELETE,
            METHOD_ROUTINES_ENABLE,
            METHOD_ROUTINES_RUN_NOW,
            METHOD_ROUTINES_RUNS,
            METHOD_ROUTINES_PROPOSE,
            METHOD_ROUTINES_APPROVE,
            METHOD_ROUTINES_REJECT,
            METHOD_ROUTINES_CONNECTIONS,
            METHOD_ROUTINES_PROBLEM,
        ],
        [
            "routines.list",
            "routines.save",
            "routines.delete",
            "routines.enable",
            "routines.run_now",
            "routines.runs",
            "routines.propose",
            "routines.approve",
            "routines.reject",
            "routines.connections",
            "routines.problem",
        ]
    );
    assert_eq!(CAPABILITY_ROUTINES, "routines");
    round::<Event>(json!({"type": "routines_changed", "data": {}}));
    round::<NoticeKind>(json!("routine_proposed"));
    round::<SessionRoutine>(json!({"id": "r-1", "name": "Morning check", "run_id": "run-1"}));
}
