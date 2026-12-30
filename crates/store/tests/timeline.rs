//! The pieces and sums of the timeline, from the recorded states.

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use switchyard_proto::*;
use switchyard_store::{Recorded, RecordedLane, Store};

fn ts() -> DateTime<Utc> {
    at(0, 0)
}

/// A time of one day.
fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 22, hour, minute, 0).unwrap()
}

fn session(id: &str, state: SessionState) -> Session {
    Session {
        account: None,
        engines: Vec::new(),
        switching: None,
        on_limit: None,
        files: None,
        running: 0,
        id: id.into(),
        name: "s".into(),
        source_item_id: None,
        agent: AgentKind::Codex,
        host: LOCAL_HOST.into(),
        workspace_kind: WorkspaceKind::Scratch,
        path: "/tmp/x".into(),
        repo_path: None,
        branch: None,
        base_branch: None,
        graduated_to: None,
        tmux_target: "t".into(),
        state,
        waiting_reason: Some(WaitingReason::Question),
        pr_url: None,
        pull_needs_you: false,
        failure_reason: None,
        conversation_id: None,
        agent_started: false,
        remote_control: false,
        other_agents: Vec::new(),
        opened_by: None,
        earlier_conversations: Vec::new(),
        circles: None,
        circles_quiet: false,
        routine: None,
        collisions: 0,
        limit_stop: None,
        terminal: Default::default(),
        interruption: None,
        last_message: None,
        question: None,
        pinned: false,
        last_event_at: None,
        created_at: ts(),
        ended_at: None,
        progress: None,
        copy_removed_at: None,
        usage: TokenUsage::default(),
    }
}

fn record(store: &Store, id: &str, state: SessionState, when: DateTime<Utc>) {
    store.upsert_session_at(&session(id, state), when).unwrap();
}

fn lane<'a>(recorded: &'a Recorded, id: &str) -> &'a RecordedLane {
    let found = recorded.lanes.iter().find(|l| l.id == id);
    found.unwrap_or_else(|| panic!("no lane {id}"))
}

fn spans(lane: &RecordedLane) -> Vec<(DateTime<Utc>, DateTime<Utc>, SessionState)> {
    lane.spans.iter().map(|s| (s.from, s.to, s.state)).collect()
}

use SessionState::{Done, Running, WaitingOnMe};

#[test]
fn pieces_follow_the_recorded_states() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, at(8, 0));
    record(&store, "a", WaitingOnMe, at(9, 0));
    record(&store, "a", Running, at(9, 30));
    record(&store, "a", Done, at(11, 0));
    let recorded = store.timeline(at(8, 30), at(14, 0), at(12, 0)).unwrap();
    assert_eq!(
        spans(lane(&recorded, "a")),
        [
            (at(8, 30), at(9, 0), Running),
            (at(9, 0), at(9, 30), WaitingOnMe),
            (at(9, 30), at(11, 0), Running),
            // Now is the right edge.
            (at(11, 0), at(12, 0), Done),
        ]
    );
    let lane = lane(&recorded, "a");
    assert_eq!((lane.worked_seconds, lane.waited_seconds), (7200, 1800));
    assert_eq!(recorded.states_since, Some(at(8, 0)));
}

#[test]
fn a_gap_of_core_is_not_counted_as_work_or_wait() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, at(8, 0));
    store
        .note_core_alive(at(9, 0), Duration::minutes(3))
        .unwrap();
    store
        .note_core_alive(at(10, 0), Duration::minutes(3))
        .unwrap();
    let recorded = store.timeline(at(0, 0), at(11, 0), at(11, 0)).unwrap();
    assert_eq!(recorded.gaps, [(at(9, 0), at(10, 0))]);
    let lane = lane(&recorded, "a");
    assert_eq!(
        spans(lane),
        [
            (at(8, 0), at(9, 0), Running),
            (at(10, 0), at(11, 0), Running)
        ]
    );
    assert_eq!(lane.worked_seconds, 7200);
}

#[test]
fn the_sums_equal_those_of_usage_history() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, at(8, 0));
    record(&store, "b", WaitingOnMe, at(8, 10));
    record(&store, "a", WaitingOnMe, at(8, 47));
    // The clock was set back, and a gap was noted.
    record(&store, "a", Running, at(8, 20));
    store
        .note_core_alive(at(9, 0), Duration::minutes(3))
        .unwrap();
    store
        .note_core_alive(at(9, 40), Duration::minutes(3))
        .unwrap();
    record(&store, "a", Done, at(10, 5));
    record(&store, "b", Running, at(10, 30));
    store.delete_session("b").unwrap();

    let (from, to, now) = (at(0, 0), at(23, 0), at(23, 0));
    let day = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let history = store.usage_history(day, day, (from, to), now).unwrap();
    let recorded = store.timeline(from, to, now).unwrap();
    assert_eq!(recorded.lanes.len(), history.sessions.len());
    for used in &history.sessions {
        let lane = lane(&recorded, &used.id);
        assert_eq!(
            used.worked_seconds,
            Some(lane.worked_seconds),
            "{}",
            used.id
        );
        assert_eq!(
            used.waited_seconds,
            Some(lane.waited_seconds),
            "{}",
            used.id
        );
    }
}

#[test]
fn a_clock_set_back_leaves_one_piece_out_and_counts_no_time_twice() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, at(10, 0));
    record(&store, "a", WaitingOnMe, at(11, 0));
    record(&store, "a", Running, at(10, 30));
    let recorded = store.timeline(at(0, 0), at(12, 0), at(12, 0)).unwrap();
    let lane = lane(&recorded, "a");
    assert_eq!(lane.left_out, 1);
    assert_eq!(
        spans(lane),
        [
            (at(10, 0), at(11, 0), Running),
            (at(11, 0), at(12, 0), Running)
        ]
    );
    assert_eq!((lane.worked_seconds, lane.waited_seconds), (7200, 0));
}

#[test]
fn a_removed_agent_keeps_its_lane_and_is_not_said_to_work_on() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, Utc::now() - Duration::hours(2));
    store.delete_session("a").unwrap();
    let now = Utc::now() + Duration::hours(5);
    let recorded = store.timeline(now - Duration::hours(24), now, now).unwrap();
    let lane = lane(&recorded, "a");
    assert!(!lane.live);
    assert_eq!(lane.name.as_deref(), Some("s"));
    assert_eq!(lane.agent, Some(AgentKind::Codex));
    // Worked until it was removed, not until now.
    assert!(
        (7200..7210).contains(&lane.worked_seconds),
        "{}",
        lane.worked_seconds
    );
}

#[test]
fn what_began_before_the_span_and_what_ended_before_it() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, at(1, 0));
    let recorded = store.timeline(at(8, 0), at(9, 0), at(12, 0)).unwrap();
    let lane = lane(&recorded, "a");
    assert_eq!(spans(lane), [(at(8, 0), at(9, 0), Running)]);
    assert!(!lane.changed);
}

#[test]
fn a_removed_agent_ends_at_the_time_of_the_removal() {
    let store = Store::open_in_memory().unwrap();
    record(&store, "a", Running, at(8, 0));
    store.delete_session_at("a", at(9, 0)).unwrap();
    let recorded = store.timeline(at(0, 0), at(12, 0), at(12, 0)).unwrap();
    assert_eq!(lane(&recorded, "a").worked_seconds, 3600);
}
