//! The timeline of all agents: what it says about the pieces, the waits and the sums.

use app_core::timeline::{self, Span};
use chrono::{DateTime, FixedOffset, Utc};
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("../../../../crates/core/tests/fixtures/timeline.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

fn zone() -> FixedOffset {
    FixedOffset::east_opt(2 * 3600).unwrap()
}

#[test]
fn the_sentence_says_how_long_agents_waited_and_the_longest() {
    let t = timeline::read(fixture()).unwrap();
    assert_eq!(
        timeline::sentence(&t, zone()),
        "Agents waited for you 48 min in this span; the longest was 48 min (retry-api, 15:14)."
    );
    let mut none = t.clone();
    none.waited = Default::default();
    assert_eq!(
        timeline::sentence(&none, zone()),
        "No agent waited for you in this span."
    );
}

#[test]
fn durations_are_recorded_times_in_words() {
    for (seconds, words) in [
        (0, "0 min"),
        (30, "under 1 min"),
        (2880, "48 min"),
        (7200, "2 h"),
        (18720, "5 h 12 min"),
        (273_600, "3 days 4 h"),
    ] {
        assert_eq!(timeline::duration(seconds), words);
    }
}

#[test]
fn a_piece_says_from_to_and_why_in_local_time() {
    let t = timeline::read(fixture()).unwrap();
    let pieces = &t.lanes[0].pieces;
    assert_eq!(
        timeline::piece_words(&pieces[1], zone()),
        "Waited for you: something asked in its terminal \u{b7} 15:14 to 16:02 \u{b7} 48 min"
    );
    assert_eq!(
        timeline::piece_words(&pieces[0], zone()),
        "Worked \u{b7} 14:00 to 15:14 \u{b7} 1 h 14 min \u{b7} step: Retry the upstream call"
    );
    // A span over more than a day says the day.
    assert!(timeline::piece_words(&t.lanes[1].pieces[1], zone()).starts_with("Ended"));
}

#[test]
fn lanes_go_by_project_then_first_activity_and_can_leave_only_the_waiting() {
    let mut value = fixture();
    let mut other = value["lanes"][0].clone();
    other["session_id"] = "s-early".into();
    other["project"] = "/Users/dev/code/aaa".into();
    other["waited_seconds"] = 0.into();
    let mut empty = value["lanes"][0].clone();
    empty["session_id"] = "s-empty".into();
    empty["pieces"] = json!([]);
    empty["marks"] = json!([]);
    value["lanes"].as_array_mut().unwrap().push(other);
    value["lanes"].as_array_mut().unwrap().push(empty);
    let t = timeline::read(value).unwrap();
    let ids = |only| -> Vec<String> {
        let lanes = timeline::lanes(&t, only);
        lanes.iter().map(|l| l.session_id.clone()).collect()
    };
    // The removed agent has no project: last.
    assert_eq!(ids(false), ["s-early", "s-retry", "s-gone"]);
    assert_eq!(ids(true), ["s-retry"]);
    assert_eq!(timeline::lane_name(&t.lanes[1]), "Not available");
}

#[test]
fn places_and_pieces_match() {
    let t = timeline::read(fixture()).unwrap();
    let (from, to) = (t.from, t.to);
    assert_eq!(timeline::x(from, from, to, 800.0), 0.0);
    assert_eq!(timeline::x(to, from, to, 800.0), 800.0);
    assert_eq!(
        timeline::time_at(400.0, from, to, 800.0),
        at("2026-12-23T20:00:00Z")
    );
    let lane = &t.lanes[0];
    assert_eq!(
        timeline::piece_at(lane, at("2026-12-23T13:30:00Z")),
        Some(1)
    );
    assert_eq!(timeline::piece_at(lane, at("2026-12-23T09:00:00Z")), None);
}

#[test]
fn a_span_ends_now_and_one_pixel_has_its_seconds() {
    let now = at("2026-12-24T08:00:00Z");
    assert_eq!(Span::Day.range(now), (at("2026-12-23T08:00:00Z"), now));
    assert_eq!(Span::Month.range(now).0, at("2026-11-24T08:00:00Z"));
    assert_eq!(
        timeline::resolution(at("2026-12-23T08:00:00Z"), now, 864),
        100
    );
    assert_eq!(timeline::resolution(now, now, 0), 1);
}

#[test]
fn kinds_of_a_later_core_never_break_the_timeline() {
    let mut value = fixture();
    value["lanes"][0]["pieces"][0]["kind"] = "dreaming".into();
    value["lanes"][0]["pieces"][1]["reason"] = "lunch".into();
    value["lanes"][0]["marks"][0]["kind"] = "party".into();
    value["lanes"][0]["agent"] = "another".into();
    let t = timeline::read(value).unwrap();
    assert_eq!(
        t.lanes[0].pieces[0].kind,
        switchyard_proto::timeline::PieceKind::Mixed
    );
    assert_eq!(t.lanes[0].pieces[1].reason, None);
    assert_eq!(t.lanes[0].marks.len(), 7);
    assert!(timeline::read(json!({"lanes": 3})).is_err());
}

#[test]
fn where_the_record_begins_is_said() {
    let t = timeline::read(fixture()).unwrap();
    assert_eq!(
        timeline::since_words(&t, zone()),
        Some("Details since 23 December.".into())
    );
    let mut all = t.clone();
    all.details_since = None;
    all.states_since = None;
    assert_eq!(timeline::since_words(&all, zone()), None);
    all.states_since = Some(at("2026-12-23T18:00:00Z"));
    assert_eq!(
        timeline::since_words(&all, zone()),
        Some("Recorded since 23 December.".into())
    );
}
