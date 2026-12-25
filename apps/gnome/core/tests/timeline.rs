//! The timeline of all agents: what it says, which rows it has, its axis and its bars.

use app_core::timeline::{self, Answer, Look, Scale, Span, TickKind};
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde_json::{json, Value};
use switchyard_proto::timeline::Lane;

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

fn answer(lanes: Vec<Value>) -> Answer {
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
    timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0))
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
        timeline::longest_words(&data, false, zone()).as_deref(),
        Some("Longest: 48 min (retry-api, 15:14)")
    );
    assert_eq!(
        timeline::longest_words(&data, true, zone()).as_deref(),
        Some("Longest: 48 min (retry-api, 23 Dec 15:14)")
    );
    data.lanes[0].name = Some("x".repeat(50));
    let cut = format!("({}\u{2026}, 15:14)", "x".repeat(40));
    assert!(timeline::longest_words(&data, false, zone())
        .unwrap()
        .ends_with(&cut));
    data.waited = Default::default();
    assert_eq!(timeline::sentence(&data), "No agent waited for you.");
    assert_eq!(timeline::longest_words(&data, false, zone()), None);
}

#[test]
fn durations_are_recorded_times_in_words() {
    for (seconds, words) in [
        (0, "0 min"),
        (30, "under 1 min"),
        (2880, "48 min"),
        (7200, "2 h"),
        (18720, "5 h 12 min"),
        (273_600, "76 h"),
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
    let says = |lane: &Lane, short| timeline::row_words(lane, short, zone());
    assert_eq!(says(&data.lanes[0], false), "waited for you 12 min");
    assert_eq!(says(&data.lanes[1], false), "did not wait");
    let mut brief: Lane = data.lanes[0].clone();
    brief.waited_seconds = 40;
    assert_eq!(says(&brief, false), "waited for you under 1 min");
    // A short one says its wait if it waited, else when it was.
    assert_eq!(says(&data.lanes[0], true), "waited for you 12 min");
    assert_eq!(says(&data.lanes[1], true), "23 Dec 11:00");
    assert_eq!(
        timeline::row_said(&data.lanes[1]),
        "b: did not wait, worked 0 min, finished and idle 0 min"
    );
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
        piece("10:00", "10:05", "waited"),
        piece("10:05", "10:08", "worked"),
        piece("10:08", "10:12", "waited"),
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
fn a_joined_wait_takes_in_no_more_than_it_waited() {
    // Two waits of 2 minutes with 8 between them: close, but it would mostly not be waiting.
    let pieces = vec![
        piece("09:00", "09:02", "waited"),
        piece("09:02", "09:10", "worked"),
        piece("09:10", "09:12", "waited"),
    ];
    assert_eq!(bar(pieces).len(), 3);
    // One of a minute may take in what its 6 pixels cover anyway, and then no chain goes on.
    let pieces = vec![
        piece("09:00", "09:01", "waited"),
        piece("09:01", "09:05", "worked"),
        piece("09:05", "09:06", "waited"),
        piece("09:06", "09:13", "worked"),
        piece("09:13", "09:14", "waited"),
        piece("09:14", "10:00", "worked"),
    ];
    assert_eq!(
        bar(pieces),
        [
            seg(Look::Waited, "09:00", "09:06"),
            seg(Look::Worked, "09:06", "09:13"),
            seg(Look::Waited, "09:13", "09:14"),
            seg(Look::Worked, "09:14", "10:00"),
        ]
    );
}

#[test]
fn what_a_fitting_core_keeps_apart_is_not_joined_again() {
    let pieces = vec![
        piece("09:00", "09:05", "waited"),
        piece("09:05", "09:08", "worked"),
        piece("09:08", "09:20", "waited"),
    ];
    let mut data = answer(vec![lane("a", pieces)]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    };
    let parts =
        |data: &Answer| timeline::bar(data, &data.lanes[0], &Scale::new(&axis, 600.0)).len();
    assert_eq!(parts(&data), 1);
    data.fit = true;
    assert_eq!(parts(&data), 3);
}

#[test]
fn a_wait_core_has_joined_says_how_many_and_how_long() {
    let mut joined = piece("09:00", "09:30", "waited");
    joined["waits"] = 3.into();
    joined["waited_seconds"] = 900.into();
    let data = answer(vec![lane("a", vec![joined])]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    };
    let bar = timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0));
    assert_eq!(
        timeline::segment_words(&data, &data.lanes[0], &bar, 0, false, zone()).unwrap(),
        "11:00 to 11:30: 3 waits, 15 min in all"
    );
}

#[test]
fn a_joined_wait_says_how_many_and_how_long() {
    let data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "09:05", "waited"),
            piece("09:05", "09:08", "worked"),
            piece("09:08", "09:20", "waited"),
        ],
    )]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    };
    let bar = timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0));
    assert_eq!(
        timeline::segment_words(&data, &data.lanes[0], &bar, 0, false, zone()).unwrap(),
        "11:00 to 11:20: 2 waits, 17 min in all"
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
            seg(Look::Unrecorded, "11:00", "12:00"),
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
    let bar = timeline::bar(&data, &data.lanes[0], &scale);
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
    assert!(!timeline::dated(&axis, zone()));
    // A short one may lie before the axis: it has no bar there.
    let early = answer(vec![lane("b", vec![piece("08:00", "08:01", "worked")])]);
    assert!(timeline::bar(&early, &early.lanes[0], &Scale::new(&axis, 600.0)).is_empty());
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
    assert_eq!(
        timeline::break_words(t("09:00"), t("13:00")),
        "Nothing happened for 4 h"
    );
}

#[test]
fn a_break_says_its_length_rounded_in_hours_then_days() {
    let from = t("00:00");
    for (minutes, words) in [
        (40, "40 min"),
        (19 * 60 + 40, "20 h"),
        (71 * 60, "71 h"),
        (75 * 60, "3 d"),
    ] {
        assert_eq!(
            timeline::break_label(from, from + Duration::minutes(minutes)),
            words
        );
    }
}

fn labels(
    from: &str,
    to: &str,
    breaks: &[(&str, &str)],
    width: f64,
    ends_now: bool,
) -> Vec<(TickKind, String, f64)> {
    let axis = timeline::Axis {
        from: at(from),
        to: at(to),
        breaks: breaks.iter().map(|(a, b)| (at(a), at(b))).collect(),
    };
    timeline::ticks(&Scale::new(&axis, width), zone(), ends_now)
        .into_iter()
        .map(|t| (t.kind, t.words, t.x))
        .collect()
}

fn words(labels: &[(TickKind, String, f64)]) -> Vec<&str> {
    labels.iter().map(|l| l.1.as_str()).collect()
}

#[test]
fn the_axis_has_round_times_that_never_overlap() {
    let found = labels(
        "2026-12-23T10:45:00Z",
        "2026-12-23T13:30:00Z",
        &[],
        736.0,
        true,
    );
    assert_eq!(
        words(&found),
        ["13:00", "13:30", "14:00", "14:30", "15:00", "now"]
    );
    assert_eq!(found.last().unwrap(), &(TickKind::Now, "now".into(), 736.0));
    // A dragged span does not end now.
    let found = labels(
        "2026-12-23T10:45:00Z",
        "2026-12-23T13:30:00Z",
        &[],
        736.0,
        false,
    );
    assert_eq!(words(&found).last(), Some(&"15:30"));
}

#[test]
fn days_are_named_on_an_axis_of_days() {
    // Over more than one day, the first label of a day says it.
    let found = labels(
        "2026-12-23T16:00:00Z",
        "2026-12-24T04:00:00Z",
        &[],
        480.0,
        false,
    );
    assert_eq!(
        words(&found),
        ["23 Dec 18:00", "21:00", "24 Dec 00:00", "03:00", "06:00"]
    );
    // Above 72 hours only days, at midnight.
    let found = labels(
        "2026-12-20T22:00:00Z",
        "2026-12-24T22:00:00Z",
        &[],
        450.0,
        false,
    );
    assert_eq!(
        words(&found),
        ["21 Dec", "22 Dec", "23 Dec", "24 Dec", "25 Dec"]
    );
}

#[test]
fn each_stretch_between_breaks_begins_with_its_date() {
    let found = labels(
        "2026-12-20T08:00:00Z",
        "2026-12-24T12:00:00Z",
        &[("2026-12-20T14:00:00Z", "2026-12-24T06:00:00Z")],
        700.0,
        true,
    );
    let starts: Vec<&str> = found
        .iter()
        .filter(|l| l.0 == TickKind::Start)
        .map(|l| l.1.as_str())
        .collect();
    assert_eq!(starts, ["20 Dec 10:00", "24 Dec 08:00"]);
    // The step comes from the 12 hours that are drawn, not from the 4 days.
    let times: Vec<&str> = found
        .iter()
        .filter(|l| l.0 == TickKind::Time)
        .map(|l| l.1.as_str())
        .collect();
    assert!(!times.is_empty());
    // A day that a stretch has named is not named again.
    assert!(times.iter().all(|t| !t.contains("Dec")), "{times:?}");
}

#[test]
fn a_breaks_length_is_always_written_and_now_gives_way() {
    let day = "2026-12-23T";
    let at = |clock: &str| format!("{day}{clock}:00Z");
    let named = |from: &str, to: &str, width: f64| {
        let found = labels(
            &at("08:00"),
            &at("14:00"),
            &[(&at(from), &at(to))],
            width,
            true,
        );
        let one = |kind| {
            found
                .iter()
                .find(|l| l.0 == kind)
                .map(|l| (l.1.clone(), l.2))
        };
        (one(TickKind::Break), one(TickKind::Now))
    };
    let (break_at_end, now) = named("09:00", "13:59", 600.0);
    // Moved left of "now".
    let (words, x) = break_at_end.unwrap();
    assert_eq!(words, "5 h");
    assert!(x < 570.0, "{x}");
    assert_eq!(now.unwrap().1, 600.0);
    // No room for both.
    let (words, now) = named("08:00", "13:59", 40.0);
    assert!(words.is_some());
    assert_eq!(now, None);
}

#[test]
fn a_piece_says_from_to_how_long_why_the_step_and_the_events() {
    let data = timeline::read(fixture()).unwrap();
    let lane = &data.lanes[0];
    let axis = timeline::axis(&data, &[lane], zone()).unwrap();
    let bar = timeline::bar(&data, lane, &Scale::new(&axis, 2000.0));
    let said = |bar: &[timeline::Segment], at, dated| {
        timeline::segment_words(&data, lane, bar, at, dated, zone())
    };
    assert_eq!(
        said(&bar, 1, false).unwrap(),
        "15:14 to 16:02 (48 min): waited for you: it asked in its terminal\n\
         15:14 asked: Allow terraform fmt?"
    );
    assert_eq!(
        said(&bar, 0, true).unwrap(),
        "23 Dec 14:00 to 23 Dec 15:14 (1 h 14 min): worked\nStep: Retry the upstream call"
    );
    // The first four events; subagents are none.
    let mut all = vec![bar[0].clone()];
    all[0].to = bar.last().unwrap().to;
    let words = said(&all, 0, false).unwrap();
    let events: Vec<&str> = words.lines().skip(2).collect();
    assert_eq!(
        events,
        [
            "15:14 asked: Allow terraform fmt?",
            "16:30 went in circles: The same test failed 4 times",
            "16:55 step finished: Retry the upstream call",
            "18:00 pull request opened: #41 Retry the upstream call"
        ]
    );
}

#[test]
fn only_what_core_says_was_not_recorded_is_said_so() {
    let mut data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "10:00", "worked"),
            piece("10:30", "11:00", "worked"),
        ],
    )]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    };
    let bar = timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0));
    let said =
        |data: &Answer| timeline::segment_words(data, &data.lanes[0], &bar, 1, false, zone());
    assert_eq!(said(&data), None);
    data.gaps = vec![switchyard_proto::timeline::TimeSpan {
        from: t("10:00"),
        to: t("10:30"),
    }];
    assert_eq!(
        said(&data).as_deref(),
        Some("12:00 to 12:30 (30 min): not recorded")
    );
}

#[test]
fn a_newer_cores_words_are_said_as_they_are() {
    let mut value = fixture();
    value["lanes"][0]["pieces"][0]["kind"] = "dreaming".into();
    value["lanes"][0]["pieces"][1]["reason"] = "lunch".into();
    value["lanes"][0]["marks"][1]["kind"] = "party".into();
    let data = timeline::read(value).unwrap();
    let lane = &data.lanes[0];
    let axis = timeline::axis(&data, &[lane], zone()).unwrap();
    let bar = timeline::bar(&data, lane, &Scale::new(&axis, 2000.0));
    assert_eq!(bar[0].look, Look::Unknown);
    let said = |at| timeline::segment_words(&data, lane, &bar, at, false, zone()).unwrap();
    assert!(said(0).starts_with("14:00 to 15:14 (1 h 14 min): dreaming"));
    assert_eq!(
        said(1),
        "15:14 to 16:02 (48 min): waited for you: lunch\n15:14 party: Allow terraform fmt?"
    );
}

#[test]
fn where_the_record_begins_is_said_when_the_span_begins_before_it() {
    let mut data = timeline::read(fixture()).unwrap();
    data.more_lanes = None;
    data.notes.clear();
    data.states_since = Some(t("16:06"));
    data.asked_from = Some(t("08:00"));
    assert_eq!(
        timeline::note(&data, zone()).as_deref(),
        Some("Nothing recorded before 23 Dec 18:06.")
    );
    data.asked_from = Some(t("17:00"));
    assert_eq!(timeline::note(&data, zone()), None);
    data.more_lanes = Some(3);
    assert_eq!(
        timeline::note(&data, zone()).as_deref(),
        Some("3 less busy agents are not shown.")
    );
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

fn day_axis() -> timeline::Axis {
    timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![],
    }
}

#[test]
fn a_fitting_core_has_made_the_parts_and_none_is_joined() {
    let step = |from, to, step: &str| {
        let mut p = piece(from, to, "worked");
        p["step"] = step.into();
        p
    };
    let mut data = answer(vec![lane(
        "a",
        vec![
            step("09:00", "10:00", "Write tests"),
            step("10:00", "11:00", "Deploy"),
            piece("11:00", "11:06", "failed"),
            // Not recorded from 11:06 to 11:10.
            piece("11:10", "12:00", "worked"),
        ],
    )]);
    data.fit = true;
    let found = timeline::bar(&data, &data.lanes[0], &Scale::new(&day_axis(), 600.0));
    let steps: Vec<_> = found.iter().map(|p| p.step.as_deref()).collect();
    assert_eq!(
        steps,
        [Some("Write tests"), Some("Deploy"), None, None, None]
    );
    assert_eq!(found[2].look, Look::Failed);
    assert_eq!(found[3].look, Look::Unrecorded);
}

#[test]
fn a_tiny_bar_is_hit_where_it_is_painted() {
    for pieces in [
        vec![piece("17:59", "18:00", "worked")],
        vec![
            piece("17:58", "17:59", "waited"),
            piece("17:59", "18:00", "worked"),
        ],
    ] {
        let data = answer(vec![lane("a", pieces)]);
        let axis = day_axis();
        let scale = Scale::new(&axis, 600.0);
        let found = timeline::bar(&data, &data.lanes[0], &scale);
        let (left, _) = timeline::extent(&found, 0, &scale);
        let (_, right) = timeline::extent(&found, found.len() - 1, &scale);
        assert_eq!((left, right), (592.0, 600.0));
        assert_eq!(timeline::segment_at(&found, &scale, 592.5), Some(0));
        assert_eq!(timeline::segment_at(&found, &scale, 591.0), None);
    }
}

#[test]
fn the_chosen_moment_finds_its_part_on_any_scale() {
    let data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "09:05", "worked"),
            piece("09:05", "09:08", "your_turn"),
            piece("09:08", "12:00", "review"),
        ],
    )]);
    let wide = timeline::bar(&data, &data.lanes[0], &Scale::new(&day_axis(), 6000.0));
    let moment = timeline::middle(&wide[2]);
    let narrow = timeline::bar(&data, &data.lanes[0], &Scale::new(&day_axis(), 100.0));
    assert!(narrow.len() < wide.len());
    let at = timeline::picked(&narrow, moment).unwrap();
    assert_eq!(narrow[at].look, Look::Review);
    assert_eq!(timeline::picked(&narrow, t("13:00")), None);
}

#[test]
fn a_failure_or_a_hole_is_not_swallowed_by_a_joined_wait() {
    let looks = |pieces| bar(pieces).into_iter().map(|p| p.0).collect::<Vec<_>>();
    assert_eq!(
        looks(vec![
            piece("09:00", "09:02", "waited"),
            piece("09:02", "09:03", "failed"),
            piece("09:03", "09:05", "waited"),
        ]),
        [Look::Waited, Look::Failed, Look::Waited]
    );
    assert_eq!(
        looks(vec![
            piece("09:00", "09:02", "waited"),
            piece("09:03", "09:05", "waited"),
        ]),
        [Look::Waited, Look::Unrecorded, Look::Waited]
    );
}

#[test]
fn the_stretch_after_a_short_break_still_begins_with_its_time() {
    let found = labels(
        "2026-12-23T08:00:00Z",
        "2026-12-23T10:00:00Z",
        &[("2026-12-23T08:40:00Z", "2026-12-23T09:36:00Z")],
        700.0,
        false,
    );
    let starts: Vec<&str> = found
        .iter()
        .filter(|l| l.0 == TickKind::Start)
        .map(|l| l.1.as_str())
        .collect();
    assert_eq!(starts, ["10:00", "11:36"]);
}

#[test]
fn a_wait_joined_from_several_names_no_plan_step() {
    let mut joined = piece("09:00", "09:30", "waited");
    joined["waits"] = 3.into();
    joined["step"] = "Deploy".into();
    let data = answer(vec![lane("a", vec![joined])]);
    let axis = day_axis();
    let found = timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0));
    let said = timeline::segment_words(&data, &data.lanes[0], &found, 0, false, zone()).unwrap();
    assert!(!said.contains("Step:"), "{said}");
}

#[test]
fn the_pointer_is_told_of_the_hole_it_is_on() {
    let mut data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "10:00", "worked"),
            piece("13:00", "14:00", "worked"),
        ],
    )]);
    data.gaps = [("10:10", "10:20"), ("12:00", "12:30")]
        .map(|(a, b)| switchyard_proto::timeline::TimeSpan {
            from: t(a),
            to: t(b),
        })
        .to_vec();
    let axis = day_axis();
    let scale = Scale::new(&axis, 600.0);
    let found = timeline::bar(&data, &data.lanes[0], &scale);
    let said = |x| timeline::said_at(&data, &data.lanes[0], &found, &scale, x, false, zone());
    assert!(said(140.0).unwrap().starts_with("12:10 to 12:20"));
    assert!(said(250.0).unwrap().starts_with("14:00 to 14:30"));
}

#[test]
fn over_a_band_a_short_agents_own_bar_tells_its_piece() {
    let data = answer(vec![lane("a", vec![piece("09:00", "12:00", "worked")])]);
    let axis = timeline::Axis {
        from: t("08:00"),
        to: t("18:00"),
        breaks: vec![(t("10:00"), t("11:00"))],
    };
    let scale = Scale::new(&axis, 600.0);
    let found = timeline::bar(&data, &data.lanes[0], &scale);
    let (left, right, ..) = scale.breaks()[0];
    let said = |x, short| {
        timeline::said_at(&data, &data.lanes[0], &found, &scale, x, short, zone()).unwrap()
    };
    let middle = (left + right) / 2.0;
    assert!(said(middle, false).starts_with("Nothing happened"));
    assert!(said(middle, true).contains("worked"));
}

#[test]
fn cores_notes_are_said_on_the_quiet_line() {
    let mut data = answer(vec![]);
    data.states_since = Some(t("09:00"));
    data.asked_from = Some(t("08:00"));
    data.notes = vec!["Old waits are not told apart.".into()];
    data.more_lanes = Some(1);
    assert_eq!(
        timeline::note(&data, zone()).unwrap(),
        "Nothing recorded before 23 Dec 11:00. Old waits are not told apart. \
         1 less busy agent is not shown."
    );
}

#[test]
fn a_joined_wait_is_one_line() {
    let mut joined = piece("09:00", "09:30", "waited");
    joined["waits"] = 3.into();
    joined["waited_seconds"] = 900.into();
    let mut one = lane("a", vec![joined]);
    one["marks"] = json!([{"at": t("09:10"), "kind": "question", "text": "Which?"}]);
    let data = answer(vec![one]);
    let axis = day_axis();
    let found = timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0));
    assert_eq!(
        timeline::segment_words(&data, &data.lanes[0], &found, 0, false, zone()).unwrap(),
        "11:00 to 11:30: 3 waits, 15 min in all"
    );
}

#[test]
fn an_ended_piece_inside_a_bar_has_no_words() {
    let mut data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "10:00", "worked"),
            piece("10:00", "12:00", "ended"),
            piece("12:00", "13:00", "worked"),
        ],
    )]);
    data.gaps = vec![switchyard_proto::timeline::TimeSpan {
        from: t("11:30"),
        to: t("12:00"),
    }];
    let axis = day_axis();
    let found = timeline::bar(&data, &data.lanes[0], &Scale::new(&axis, 600.0));
    assert_eq!(
        timeline::segment_words(&data, &data.lanes[0], &found, 1, false, zone()),
        None
    );
}

#[test]
fn a_short_agent_says_when_it_first_did_something() {
    let data = answer(vec![lane(
        "a",
        vec![
            piece("09:00", "09:01", "ended"),
            piece("10:00", "10:01", "worked"),
        ],
    )]);
    assert_eq!(
        timeline::row_words(&data.lanes[0], true, zone()),
        "23 Dec 12:00"
    );
}

#[test]
fn a_row_with_nothing_on_the_axis_stays_and_is_not_counted_as_short() {
    let data = answer(vec![
        lane("before", vec![piece("06:00", "07:00", "your_turn")]),
        lane("on", vec![piece("09:30", "10:00", "worked")]),
    ]);
    let rows = timeline::rows(&data);
    assert_eq!((rows.shown.len(), rows.short.len()), (2, 0));
    assert!(timeline::off_axis(&data.lanes[0], data.from));
    assert!(!timeline::off_axis(&data.lanes[1], data.from));
    // It moves the axis back to nothing: that begins with what is on it.
    let axis = timeline::axis(&data, &rows.shown, zone()).unwrap();
    assert!(axis.from > t("09:00"), "{}", axis.from);
    let alone = timeline::axis(&data, &[&data.lanes[0]], zone());
    assert!(alone.is_some(), "a row alone still has its axis");
}

#[test]
fn the_apps_own_short_rule_is_only_for_an_older_core_and_a_lane_it_saw_begin() {
    let gone = |id: &str, from: &str, to: &str| {
        let mut piece = piece(from, to, "worked");
        piece["to"] = (t(to) + Duration::seconds(30)).to_rfc3339().into();
        let mut lane = lane(id, vec![piece]);
        lane["removed"] = true.into();
        lane
    };
    // The answer begins at 08:00: "cut" was there before it.
    let mut data = answer(vec![
        gone("cut", "08:00", "08:00"),
        gone("moment", "09:00", "09:00"),
    ]);
    let short = |data: &Answer| {
        let rows = timeline::rows(data);
        rows.short
            .iter()
            .map(|l| l.session_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(short(&data), ["moment"]);
    data.fit = true;
    assert!(short(&data).is_empty());
}

#[test]
fn a_time_beside_a_break_stays_inside_the_axis() {
    let found = labels(
        "2026-12-23T08:00:00Z",
        "2026-12-23T10:00:00Z",
        &[("2026-12-23T08:20:00Z", "2026-12-23T09:59:00Z")],
        700.0,
        false,
    );
    for (kind, words, x) in &found {
        if *kind == TickKind::Start {
            let right = x + 4.0 + 7.0 * words.len() as f64;
            assert!(right <= 700.0, "{words} ends at {right}");
        }
    }
}
