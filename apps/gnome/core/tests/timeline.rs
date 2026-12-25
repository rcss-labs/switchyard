//! The timeline of all agents: what it says, which rows it has, its axis and its bars.

use app_core::timeline::{self, Look, Scale, Span};
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde_json::{json, Value};
use switchyard_proto::timeline::{Lane, Timeline};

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

/// "10:05" of the day of the tests.
fn t(clock: &str) -> DateTime<Utc> {
    at(&format!("2026-12-23T{clock}:00Z"))
}

fn piece(from: &str, to: &str, kind: &str) -> Value {
    json!({"from": t(from), "to": t(to), "kind": kind})
}

fn lane(id: &str, pieces: Vec<Value>) -> Value {
    let waited: i64 = pieces
        .iter()
        .filter(|p| p["kind"] == "waited")
        .map(|p| (at(p["to"].as_str().unwrap()) - at(p["from"].as_str().unwrap())).num_seconds())
        .sum();
    json!({"session_id": id, "name": id, "pieces": pieces, "marks": [],
        "worked_seconds": 0, "waited_seconds": waited, "your_turn_seconds": 0})
}

fn answer(lanes: Vec<Value>) -> Timeline {
    timeline::read(
        json!({"from": t("08:00"), "to": t("14:00"), "gaps": [], "lanes": lanes,
        "at_once": [], "waited": {"seconds": 0, "added_seconds": 0}}),
    )
    .unwrap()
}

/// A bar of a span of 600 minutes over 600 pixels: a pixel is a minute.
fn bar(pieces: Vec<Value>) -> Vec<(Look, String, String)> {
    let data = answer(vec![lane("a", pieces)]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    };
    let clock = |at: DateTime<Utc>| at.format("%H:%M").to_string();
    timeline::bar(&data.lanes[0], &Scale::new(&axis, 600.0))
        .iter()
        .map(|s| (s.look, clock(s.from), clock(s.to)))
        .collect()
}

fn seg(look: Look, from: &str, to: &str) -> (Look, String, String) {
    (look, from.into(), to.into())
}

#[test]
fn the_sentence_and_the_longest_wait() {
    let mut data = timeline::read(fixture()).unwrap();
    assert_eq!(timeline::sentence(&data), "Agents waited for you 48 min");
    assert_eq!(
        timeline::longest_words(&data, zone()).as_deref(),
        Some("Longest: 48 min (retry-api, 15:14)")
    );
    data.waited = Default::default();
    assert_eq!(timeline::sentence(&data), "No agent waited for you.");
    assert_eq!(timeline::longest_words(&data, zone()), None);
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
fn a_row_says_how_long_it_waited() {
    let data = answer(vec![
        lane("a", vec![piece("09:00", "09:12", "waited")]),
        lane("b", vec![piece("09:00", "09:12", "worked")]),
    ]);
    let says = |lane: &Lane, from| timeline::row_words(lane, t(from), zone());
    assert_eq!(says(&data.lanes[0], "08:00"), "waited for you 12 min");
    assert_eq!(says(&data.lanes[1], "08:00"), "did not wait");
    let mut short: Lane = data.lanes[0].clone();
    short.waited_seconds = 40;
    assert_eq!(says(&short, "08:00"), "did not wait");
    // One that lies before the axis says when it was.
    assert_eq!(says(&data.lanes[1], "10:00"), "23 Dec 11:00");
}

#[test]
fn agents_that_exist_come_first_then_removed_ones_the_most_active_first() {
    let mut removed = lane("gone-long", vec![piece("08:00", "13:00", "worked")]);
    removed["removed"] = true.into();
    let mut blink = lane("gone-blink", vec![]);
    blink["pieces"] = json!([{"from": "2026-12-23T09:00:00Z", "to": "2026-12-23T09:00:30Z",
        "kind": "worked"}]);
    blink["removed"] = true.into();
    let mut flagged = lane("gone-flagged", vec![piece("09:00", "09:05", "worked")]);
    flagged["removed"] = true.into();
    flagged["short"] = true.into();
    let data = answer(vec![
        removed,
        blink,
        flagged,
        lane("little", vec![piece("09:00", "09:05", "worked")]),
        lane("much", vec![piece("09:00", "11:00", "worked")]),
        lane("nothing", vec![]),
        lane("only-ended", vec![piece("09:00", "11:00", "ended")]),
    ]);
    let rows = timeline::rows(&data);
    let ids =
        |lanes: &[&Lane]| -> Vec<String> { lanes.iter().map(|l| l.session_id.clone()).collect() };
    assert_eq!(ids(&rows.shown), ["much", "little", "gone-long"]);
    // Core's own word, and the same for a Core without it.
    assert_eq!(ids(&rows.short), ["gone-flagged", "gone-blink"]);
    assert_eq!(timeline::short_words(2), "2 agents ran for under a minute.");
    assert_eq!(timeline::short_words(1), "1 agent ran for under a minute.");
}

#[test]
fn a_narrow_piece_goes_into_its_neighbour() {
    let pieces = vec![
        piece("09:00", "10:00", "worked"),
        piece("10:00", "10:05", "your_turn"),
        piece("10:05", "11:00", "worked"),
        piece("11:00", "11:03", "failed"),
    ];
    assert_eq!(bar(pieces), [seg(Look::Worked, "09:00", "11:03")]);
    // At the start of a bar it goes into what follows.
    let pieces = vec![
        piece("09:00", "09:03", "worked"),
        piece("09:03", "10:00", "your_turn"),
    ];
    assert_eq!(bar(pieces), [seg(Look::YourTurn, "09:00", "10:00")]);
}

#[test]
fn many_narrow_pieces_together_stay_to_be_seen() {
    let pieces = (0..20)
        .map(|i| {
            let kind = if i % 4 == 0 { "worked" } else { "your_turn" };
            let from = t("09:00") + Duration::minutes(i * 2);
            json!({"from": from, "to": from + Duration::minutes(2), "kind": kind})
        })
        .collect();
    assert_eq!(bar(pieces), [seg(Look::YourTurn, "09:00", "09:40")]);
}

#[test]
fn a_wait_is_never_folded_away_and_close_waits_are_one() {
    let pieces = vec![
        piece("09:00", "10:00", "worked"),
        piece("10:00", "10:02", "waited"),
        piece("10:02", "10:10", "worked"),
        piece("10:10", "10:12", "waited"),
        piece("10:12", "11:00", "worked"),
        piece("11:00", "11:01", "waited"),
    ];
    assert_eq!(
        bar(pieces),
        [
            seg(Look::Worked, "09:00", "10:00"),
            seg(Look::Waited, "10:00", "10:12"),
            seg(Look::Worked, "10:12", "11:00"),
            seg(Look::Waited, "11:00", "11:01"),
        ]
    );
}

#[test]
fn what_was_not_recorded_inside_a_bar_is_a_piece_of_its_own() {
    let pieces = vec![
        piece("09:00", "10:00", "worked"),
        piece("10:30", "11:00", "mixed"),
        piece("11:00", "12:00", "ended"),
        piece("12:00", "13:00", "worked"),
    ];
    assert_eq!(
        bar(pieces),
        [
            seg(Look::Worked, "09:00", "10:00"),
            seg(Look::Unrecorded, "10:00", "10:30"),
            seg(Look::Worked, "10:30", "11:00"),
            seg(Look::Ended, "11:00", "12:00"),
            seg(Look::Worked, "12:00", "13:00"),
        ]
    );
}

#[test]
fn an_ended_piece_is_no_part_of_a_bar_at_its_ends() {
    let pieces = vec![
        piece("08:00", "09:00", "ended"),
        piece("09:00", "10:00", "worked"),
        piece("10:30", "12:00", "ended"),
    ];
    assert_eq!(bar(pieces), [seg(Look::Worked, "09:00", "10:00")]);
}

#[test]
fn a_narrow_piece_goes_into_the_longer_neighbour_and_not_into_a_wait() {
    let pieces = vec![
        piece("09:00", "09:10", "worked"),
        piece("09:10", "09:13", "failed"),
        piece("09:13", "10:00", "your_turn"),
    ];
    assert_eq!(
        bar(pieces),
        [
            seg(Look::Worked, "09:00", "09:10"),
            seg(Look::YourTurn, "09:10", "10:00"),
        ]
    );
    let pieces = vec![
        piece("09:00", "09:30", "waited"),
        piece("09:30", "09:33", "worked"),
    ];
    assert_eq!(
        bar(pieces),
        [
            seg(Look::Waited, "09:00", "09:30"),
            seg(Look::Worked, "09:30", "09:33"),
        ]
    );
}

#[test]
fn the_pointer_finds_a_narrow_wait_and_nothing_beside_the_bar() {
    let data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "10:00", "worked"),
            piece("10:00", "10:01", "waited"),
            piece("10:01", "11:00", "worked"),
        ],
    )]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    };
    let scale = Scale::new(&axis, 600.0);
    let bar = timeline::bar(&data.lanes[0], &scale);
    // A wait is drawn 6 pixels wide, over what follows it.
    assert_eq!(timeline::drawn(&bar[1], &scale), (120.0, 126.0));
    assert_eq!(timeline::segment_at(&bar, &scale, 124.0), Some(1));
    assert_eq!(timeline::segment_at(&bar, &scale, 130.0), Some(2));
    assert_eq!(timeline::segment_at(&bar, &scale, 30.0), None);
    assert_eq!(timeline::segment_at(&bar, &scale, 300.0), None);
}

#[test]
fn the_legend_names_only_what_is_in_the_picture() {
    let looks = [
        Look::Unrecorded,
        Look::Failed,
        Look::Waited,
        Look::Worked,
        Look::Waited,
    ];
    let words: Vec<&str> = timeline::legend(looks.into_iter())
        .into_iter()
        .filter_map(timeline::look_word)
        .collect();
    assert_eq!(words, ["worked", "waited for you", "failed"]);
    assert_eq!(timeline::look_word(Look::YourTurn), Some("finished, idle"));
    assert_eq!(timeline::look_word(Look::Limit), Some("at a limit"));
    assert_eq!(timeline::look_word(Look::Review), Some("in review"));
}

#[test]
fn the_axis_starts_at_a_round_time_before_the_first_activity() {
    let data = answer(vec![lane("a", vec![piece("10:59", "13:00", "worked")])]);
    let rows = timeline::rows(&data);
    let axis = timeline::axis(&data, &rows.shown, zone()).unwrap();
    assert_eq!((axis.from, axis.to), (t("10:45"), t("14:00")));
    assert!(axis.breaks.is_empty());
    // Never before what Core answered: a fitting Core has said where to begin.
    let mut fitted = data.clone();
    fitted.from = t("10:50");
    let rows = timeline::rows(&fitted);
    assert_eq!(
        timeline::axis(&fitted, &rows.shown, zone()).unwrap().from,
        t("10:50")
    );
    assert_eq!(timeline::axis(&data, &[], zone()), None);
}

#[test]
fn a_break_of_core_is_one_narrow_band_and_times_go_over_it() {
    let mut data = answer(vec![
        lane("a", vec![piece("08:00", "09:00", "worked")]),
        lane("b", vec![piece("13:00", "14:00", "worked")]),
    ]);
    data.breaks = vec![switchyard_proto::timeline::TimeSpan {
        from: t("09:00"),
        to: t("13:00"),
    }];
    let rows = timeline::rows(&data);
    let axis = timeline::axis(&data, &rows.shown, zone()).unwrap();
    let scale = Scale::new(&axis, 228.0);
    assert_eq!(scale.x(t("08:00")), 0.0);
    assert_eq!(scale.x(t("09:00")), 100.0);
    assert_eq!(scale.x(t("11:00")), 114.0);
    assert_eq!(scale.x(t("13:00")), 128.0);
    assert_eq!(scale.x(t("14:00")), 228.0);
    assert_eq!(scale.time_at(114.0), t("11:00"));
    assert_eq!(scale.time_at(178.0), t("13:30"));
    assert_eq!(scale.breaks(), [(100.0, 128.0, t("09:00"), t("13:00"))]);
    assert_eq!(timeline::break_label(t("09:00"), t("13:00")), "4 h");
    assert_eq!(
        timeline::break_label(t("09:00"), at("2026-12-24T04:05:00Z")),
        "19 h"
    );
    assert_eq!(
        timeline::break_words(t("09:00"), t("13:00")),
        "Nothing happened for 4 h"
    );
}

#[test]
fn the_axis_has_round_times_that_never_overlap() {
    let axis = timeline::Axis {
        from: t("10:45"),
        to: t("13:30"),
        breaks: vec![],
    };
    let ticks = timeline::ticks(&Scale::new(&axis, 736.0), zone(), true, 90.0);
    let words: Vec<&str> = ticks.iter().map(|t| t.words.as_str()).collect();
    assert_eq!(words, ["13:00", "13:30", "14:00", "14:30", "15:00", "now"]);
    assert_eq!(ticks.last().unwrap().x, 736.0);
    for pair in ticks.windows(2) {
        assert!(pair[1].x - pair[0].x >= 44.0);
    }
    // A span of days says the days; one that does not end now says when it ends.
    let axis = timeline::Axis {
        from: at("2026-12-20T22:00:00Z"),
        to: at("2026-12-23T22:00:00Z"),
        breaks: vec![],
    };
    let ticks = timeline::ticks(&Scale::new(&axis, 450.0), zone(), false, 90.0);
    let words: Vec<&str> = ticks.iter().map(|t| t.words.as_str()).collect();
    assert_eq!(words, ["21 Dec", "22 Dec", "23 Dec", "24 Dec"]);
}

#[test]
fn a_piece_says_from_to_how_long_why_the_step_and_the_events() {
    let data = timeline::read(fixture()).unwrap();
    let lane = &data.lanes[0];
    let axis = timeline::axis(&data, &[lane], zone()).unwrap();
    let bar = timeline::bar(lane, &Scale::new(&axis, 2000.0));
    assert_eq!(
        timeline::segment_words(lane, &bar, 1, zone()),
        "15:14 to 16:02 (48 min): waited for you: something asked in its terminal\n\
         Question: Allow terraform fmt?"
    );
    assert_eq!(
        timeline::segment_words(lane, &bar, 0, zone()),
        "14:00 to 15:14 (1 h 14 min): worked\nstep: Retry the upstream call"
    );
    // At most four events, the most telling first; subagents are none.
    let mut all = vec![bar[0].clone()];
    all[0].to = bar.last().unwrap().to;
    let words = timeline::segment_words(lane, &all, 0, zone());
    let events: Vec<&str> = words.lines().skip(2).collect();
    assert_eq!(
        events,
        [
            "Checks failed: #41",
            "Question: Allow terraform fmt?",
            "Merged: #41",
            "Tag: v2.3.0"
        ]
    );
}

#[test]
fn where_the_record_begins_is_said_when_the_span_begins_before_it() {
    let mut data = timeline::read(fixture()).unwrap();
    data.states_since = Some(t("16:06"));
    assert_eq!(
        timeline::since_words(&data, t("08:00"), zone()).as_deref(),
        Some("Nothing recorded before 23 Dec 18:06.")
    );
    assert_eq!(timeline::since_words(&data, t("17:00"), zone()), None);
    data.states_since = None;
    assert_eq!(timeline::since_words(&data, t("08:00"), zone()), None);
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
fn several_marks_in_one_say_how_many() {
    let t = timeline::read(fixture()).unwrap();
    assert_eq!(
        timeline::mark_words(&t.lanes[0].marks[2]),
        "Going in circles: The same test failed 4 times"
    );
    assert_eq!(
        timeline::mark_words(&t.lanes[0].marks[0]),
        "Subagent (3): Find the callers"
    );
}
