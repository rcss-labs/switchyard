//! The reader for big logs: what it holds, asks and says.

mod common;

use app_core::logs::{self, Reader};
use app_core::state::AppState;
use app_core::testing::{sample_data, sample_tools, FakeData};
use common::*;
use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_proto::logs::{LogFile, LogFilter, LogFilterState, LogLines};
use switchyard_proto::Event;

const LINES: &str = include_str!("../../../../crates/core/tests/fixtures/log_lines.json");
const FILES: &str = include_str!("../../../../crates/core/tests/fixtures/log_files.json");
const FILTER: &str = include_str!("../../../../crates/core/tests/fixtures/log_filter.json");

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn file(lines: u64) -> LogFile {
    let mut file = logs::read_file(json_of(FILES)[0].clone()).unwrap();
    file.lines = lines;
    // As of a Core that does not number its readings; `read_anew` numbers them.
    file.generation = 0;
    file
}

fn answer(first: u64, count: u64) -> LogLines {
    let lines: Vec<Value> = (first..first + count)
        .map(|n| json!({"n": n, "text": format!("line {n}")}))
        .collect();
    logs::read_lines(json!({"lines": lines, "first": first})).unwrap()
}

#[test]
fn times_are_the_clock_as_the_log_wrote_it() {
    let lines = logs::read_lines(json_of(LINES)).unwrap();
    let at = lines.lines[0].at.unwrap();
    assert_eq!(logs::clock(at), "2026-12-23 00:00:12");
    assert_eq!(logs::short_clock(at), "12-23 00:00:12");
}

#[test]
fn a_line_is_plain_text_and_says_when_it_is_cut() {
    let lines = logs::read_lines(json_of(LINES)).unwrap().lines;
    assert_eq!(
        logs::row_text(&lines[0]),
        "2026-12-23 00:00:12 ERROR <b>request failed</b> \\x1b \u{5e9}\u{5dc}\u{5d5}\u{5dd}"
    );
    assert_eq!(logs::row_text(&lines[1]), "    at handler (server.js:12)");
    assert_eq!(
        logs::row_text(&lines[3]),
        "2026-12-23 00:00:14 WARN payload: aaaaaaaa \u{2026} (cut, 1.2 MB in all)"
    );
    assert_eq!(logs::whole_text(&lines[2]), "request served\n\nlevel: info\nmsg: request served\nstatus: 200\ntime: 2026-12-23T00:00:13Z");
    let long =
        logs::read_lines(json!({"lines": [{"n": 1, "text": "x".repeat(70_000)}], "first": 1}))
            .unwrap();
    assert!(logs::row_text(&long.lines[0]).chars().count() < 2100);
}

#[test]
fn sizes_and_progress_are_in_words() {
    assert_eq!(logs::size(48_211), "48 KB");
    assert_eq!(logs::size(9_400_000_000), "9.4 GB");
    let file = file(21_000_000);
    assert_eq!(logs::progress(&file), Some("read 3.1 of 9.4 GB".into()));
    assert_eq!(logs::give_words(Some(310_000)), "Give to an agent");
    assert_eq!(
        logs::give_words(Some(310_000_000)),
        "Give the first 25 MB of 310 MB"
    );
    assert_eq!(logs::give_words(None), "Give to an agent");
}

#[test]
fn the_reader_holds_only_what_is_near_the_screen_of_ten_million_lines() {
    let mut reader = Reader::new(file(10_000_000));
    reader.set_rows(40);
    let (from, count, generation) = reader.want().expect("the first lines");
    assert_eq!((from, count), (1, 120));
    assert!(reader.want().is_none(), "one question at a time");
    assert!(reader.take(generation, answer(1, 120)));
    assert_eq!(reader.line(1).unwrap().text, "line 1");
    assert!(reader.want().is_none(), "all on screen is held");

    reader.scroll_to(9_999_999);
    assert_eq!(reader.top(), 9_999_961, "the last line is at the bottom");
    assert!(reader.line(9_999_961).is_none());
    let (from, count, generation) = reader.want().unwrap();
    assert_eq!((from, count), (9_999_921, 120));
    assert!(reader.take(generation, answer(from, 80)));
    assert_eq!(reader.held(), 80);
}

#[test]
fn a_late_answer_never_lands_on_another_filter_or_place() {
    let mut reader = Reader::new(file(1_000));
    reader.set_rows(10);
    let (.., old) = reader.want().unwrap();
    let filter: LogFilter = logs::read_filter(json_of(FILTER)).unwrap();
    reader.set_filter(Some(filter));
    assert!(
        !reader.take(old, answer(1, 30)),
        "of the lines before the filter"
    );
    assert_eq!(reader.held(), 0);
    assert_eq!(reader.total(), 1240);
    let (from, _, generation) = reader.want().unwrap();
    assert_eq!(from, 1);
    reader.scroll_to(500);
    // The answer of the place it left is kept, and the new place is asked for.
    assert!(reader.take(generation, answer(1, 30)));
    assert_eq!(reader.want().unwrap().0, 490);
}

#[test]
fn a_growing_file_is_followed_and_a_replaced_one_read_anew() {
    let mut reader = Reader::new(file(100));
    reader.set_rows(10);
    let (.., generation) = reader.want().unwrap();
    reader.take(generation, answer(1, 30));
    reader.follow(true);
    assert_eq!(reader.top(), 91);
    reader.update(file(150));
    assert_eq!(reader.top(), 141);
    reader.follow(false);
    reader.update(file(160));
    assert_eq!(reader.top(), 141, "nothing moves unasked");
    reader.update(file(5));
    assert_eq!((reader.top(), reader.held()), (1, 0));
}

#[test]
fn the_selection_is_kept_by_number_and_the_keyboard_moves_it() {
    let mut reader = Reader::new(file(1_000));
    reader.set_rows(10);
    assert_eq!(reader.selection(), None);
    reader.select(5, false);
    reader.select(8, true);
    assert_eq!(reader.selection(), Some((5, 8)));
    reader.select(3, true);
    assert_eq!(reader.selection(), Some((3, 5)));
    reader.step(1, false);
    assert_eq!(reader.selection(), Some((4, 4)));
    reader.step(20, false);
    assert_eq!((reader.selection(), reader.top()), (Some((24, 24)), 15));
    reader.step(-100, false);
    assert_eq!((reader.cursor(), reader.top()), (Some(1), 1));
}

#[test]
fn a_typed_time_is_the_logs_own() {
    let base = logs::read_file(json_of(FILES)[0].clone()).unwrap().from;
    let at = |text| logs::parse_time(text, base).map(logs::clock);
    assert_eq!(at("07:30"), Some("2026-12-23 07:30:00".into()));
    assert_eq!(at("07:30:12"), Some("2026-12-23 07:30:12".into()));
    assert_eq!(at("2026-12-22 23:59"), Some("2026-12-22 23:59:00".into()));
    assert_eq!(at("12-22 23:59:01"), Some("2026-12-22 23:59:01".into()));
    assert_eq!(at("noon"), None);
}

#[test]
fn the_histogram_gives_times_for_places() {
    let file = file(10);
    let buckets = file.buckets.unwrap();
    let (from, to) = logs::bucket_span(&buckets, 0.6, 0.9);
    assert_eq!(
        (logs::clock(from), logs::clock(to)),
        ("2026-12-23 01:00:00".into(), "2026-12-23 02:00:00".into())
    );
}

#[test]
fn levels_and_states_of_a_later_core_never_break() {
    let lines =
        logs::read_lines(json!({"lines": [{"n": 1, "text": "x", "level": "fatal"}], "first": 1}))
            .unwrap();
    assert_eq!(
        lines.lines[0].level,
        Some(switchyard_proto::logs::LogLevel::Other)
    );
    let mut value = json_of(FILES)[0].clone();
    value["state"] = "napping".into();
    assert!(logs::read_file(value).is_ok());
    let mut value = json_of(FILTER);
    value["state"] = "napping".into();
    assert!(logs::read_filter(value).is_ok());
}

fn data() -> FakeData {
    let mut data = sample_data();
    sample_tools(&mut data);
    data
}

fn gets(r: &Rig) -> usize {
    let called = r.core.methods_called();
    called.iter().filter(|m| *m == "logs.get").count()
}

#[test]
fn an_open_log_is_known_by_its_events_and_read_again_after_a_reconnect() {
    let r = rig(data());
    start_and_load(&r);
    let (tx, rx) = std::sync::mpsc::channel();
    r.controller
        .open_log("/var/log/app/api.log", None, move |answer| {
            let _ = tx.send(answer);
        });
    let id = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .unwrap();
    wait_for_state(&r.controller, "the log", |s| s.logs.contains_key(&id));
    let mut file = (*r.controller.snapshot().logs[&id]).clone();
    file.lines += 7;
    let lines = file.lines;
    // As Core does it: the file is so before it says so, and a later `logs.get` says the same.
    r.core.data().tools.as_mut().unwrap().lines = lines;
    r.core.push_event(&Event::LogChanged {
        file: Box::new(file),
    });
    wait_for_state(&r.controller, "the event", |s| s.logs[&id].lines == lines);

    let before = gets(&r);
    r.core.kick_clients();
    wait_until("read again", || gets(&r) > before);

    r.controller.close_log(&id);
    wait_for_state(&r.controller, "closed", |s| s.logs.is_empty());
    wait_until("Core told", || {
        r.core.methods_called().iter().any(|m| m == "logs.close")
    });
}

#[test]
fn clearing_a_search_tells_core_to_end_it() {
    let mut data = sample_data();
    sample_tools(&mut data);
    let r = rig(data);
    start_and_load(&r);
    let (tx, rx) = std::sync::mpsc::channel();
    r.controller.open_log("/var/log/api.log", None, move |id| {
        let _ = tx.send(id);
    });
    let id = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap()
        .unwrap();
    r.controller.clear_filter(&id);
    wait_until("Core told", || {
        r.core.methods_called().iter().any(|m| m == "logs.filter")
    });
    assert_eq!(
        r.core.last_params("logs.filter"),
        Some(serde_json::json!({"id": id}))
    );
    assert!(r.controller.snapshot().log_filters.is_empty());
}

fn search(matches: u64) -> LogFilter {
    let mut filter = logs::read_filter(json_of(FILTER)).unwrap();
    filter.matches = matches;
    filter.state = LogFilterState::Ready;
    filter.generation = 0;
    filter
}

/// Match `p` is line `p * 100`.
fn matched(first: u64, count: u64) -> LogLines {
    let lines: Vec<Value> = (first..first + count)
        .map(|p| json!({"n": p * 100, "text": format!("line {}", p * 100)}))
        .collect();
    logs::read_lines(json!({"lines": lines, "first": first})).unwrap()
}

#[test]
fn a_replaced_file_forgets_lines_selection_and_place_also_under_a_search() {
    let mut reader = Reader::new(file(1000));
    reader.set_rows(10);
    reader.set_filter(Some(search(50)));
    let (.., generation) = reader.want().unwrap();
    reader.take(generation, matched(1, 30));
    reader.scroll_to(20);
    reader.select(21, false);
    reader.update(file(5));
    assert_eq!(
        (reader.top(), reader.held(), reader.selection()),
        (1, 0, None)
    );
    // The answer to a question of the old file is not taken.
    assert!(!reader.take(generation, matched(1, 30)));
}

#[test]
fn taking_the_search_away_goes_to_the_line_of_the_chosen_or_the_top_match() {
    let mut reader = Reader::new(file(100_000));
    reader.set_rows(10);
    for (chosen, expected) in [(Some(5), 500), (None, 300)] {
        reader.set_filter(Some(search(100)));
        let (.., generation) = reader.want().unwrap();
        reader.take(generation, matched(1, 30));
        reader.scroll_to(3);
        if let Some(place) = chosen {
            reader.select(place, false);
        }
        reader.set_filter(None);
        assert_eq!(reader.top(), expected);
        assert_eq!(reader.cursor(), chosen.map(|_| expected));
    }
}

#[test]
fn an_answer_cut_short_is_not_asked_for_again_and_again() {
    let mut reader = Reader::new(file(1000));
    reader.set_rows(40);
    reader.scroll_to(100);
    let (from, _, generation) = reader.want().unwrap();
    assert_eq!(from, 60);
    // Long lines: the answer ends above the screen.
    reader.take(generation, answer(60, 10));
    let (from, _, generation) = reader.want().unwrap();
    assert_eq!(from, 100, "from the top of the screen");
    reader.take(generation, answer(100, 10));
    let (from, _, generation) = reader.want().unwrap();
    assert_eq!(from, 110, "and on from what is held");
    reader.take(generation, answer(110, 10));
    assert!(reader.line(100).is_some() && reader.line(119).is_some());
    let (.., generation) = reader.want().unwrap();
    reader.take(generation, answer(120, 0));
    assert!(reader.want().is_none(), "nothing more comes");
    assert!(reader.line(119).is_some());
}

#[test]
fn a_date_alone_is_its_midnight_on_the_clock_of_the_log() {
    let base = "2026-12-23T12:00:00Z".parse().unwrap();
    let day = |text| logs::parse_time(text, Some(base)).map(logs::clock);
    assert_eq!(day("2026-12-22"), Some("2026-12-22 00:00:00".into()));
    assert_eq!(day("12-22"), Some("2026-12-22 00:00:00".into()));
}

#[test]
fn turned_text_is_spelled_out() {
    let lines = logs::read_lines(json!({"lines": [{"n": 1, "text": "user \u{202e}gnp.exe"}],
        "first": 1}))
    .unwrap()
    .lines;
    assert_eq!(logs::row_text(&lines[0]), "user \\u{202e}gnp.exe");
    assert_eq!(logs::whole_text(&lines[0]), "user \\u{202e}gnp.exe");
    assert_eq!(app_core::plan::plain("a\u{202e}b", 20), "a\\u{202e}b");
}

fn read_anew(generation: u64, lines: u64) -> LogFile {
    let mut file = file(lines);
    file.generation = generation;
    file
}

fn of_generation(generation: u64, first: u64, count: u64) -> LogLines {
    let mut lines = answer(first, count);
    lines.generation = generation;
    lines
}

/// Shows ten rows from line 41 with a chosen line, all of it held.
fn reading_at_41(reader: &mut Reader, generation: u64) {
    reader.scroll_to(41);
    let (from, count, token) = reader.want().expect("the lines on screen");
    assert!(reader.take(token, of_generation(generation, from, u64::from(count))));
    reader.select(42, false);
}

#[test]
fn a_file_read_anew_by_a_bigger_one_is_forgotten_twice_in_a_row() {
    let mut reader = Reader::new(read_anew(1, 100));
    reader.set_rows(10);
    reading_at_41(&mut reader, 1);
    let (.., old) = {
        reader.scroll_to(80);
        reader.want().expect("a question under way")
    };
    reader.scroll_to(41);
    // Bigger, and no "reading" state was seen: only the generation tells.
    for (generation, lines) in [(2, 200), (5, 300)] {
        reader.update(read_anew(generation, lines));
        assert_eq!(reader.file_generation(), Some(generation));
        assert_eq!(
            (reader.top(), reader.held(), reader.selection()),
            (41, 0, None)
        );
        assert!(!reader.take(old, of_generation(1, 70, 30)), "a late answer");
        reading_at_41(&mut reader, generation);
    }
    // The place is brought back into a file that is smaller.
    reader.update(read_anew(6, 20));
    let (from, ..) = reader.want().expect("asked again");
    assert_eq!((reader.top(), from), (11, 1));
}

#[test]
fn answers_and_states_of_an_older_generation_are_dropped() {
    let mut reader = Reader::new(read_anew(3, 100));
    reader.set_rows(10);
    let (.., token) = reader.want().unwrap();
    assert!(!reader.take(token, of_generation(2, 1, 30)));
    assert_eq!(reader.held(), 0);
    let (.., token) = reader.want().expect("asked again");
    assert!(reader.take(token, of_generation(3, 1, 30)));
    reader.update(read_anew(2, 500));
    assert_eq!((reader.total(), reader.held()), (100, 30));
    // An answer that is of a newer file than the one shown: nothing of the old one stays.
    reader.scroll_to(60);
    let (.., token) = reader.want().unwrap();
    assert!(!reader.take(token, of_generation(4, 50, 30)));
    assert_eq!((reader.file_generation(), reader.held()), (Some(4), 0));
}

#[test]
fn a_file_read_anew_forgets_the_counts_of_the_search() {
    let mut reader = Reader::new(read_anew(1, 100_000));
    reader.set_rows(10);
    let mut found = search(100);
    found.generation = 1;
    reader.set_filter(Some(found.clone()));
    reader.scroll_to(50);
    reader.update(read_anew(2, 200_000));
    assert_eq!(reader.total(), 0);
    // The same search, run again over the new file, with fewer matches.
    found.generation = 2;
    found.matches = 80;
    reader.set_filter(Some(found));
    assert_eq!((reader.total(), reader.top()), (80, 50));
}

fn state_with(file: LogFile, filter: LogFilter) -> AppState {
    let mut state = AppState::default();
    state.log_filters.insert(file.id.clone(), Arc::new(filter));
    state.logs.insert(file.id.clone(), Arc::new(file));
    state
}

#[test]
fn a_late_event_of_an_older_generation_does_not_land() {
    let file = read_anew(2, 100);
    let id = file.id.clone();
    let mut found = search(100);
    found.generation = 2;
    let mut state = state_with(file, found.clone());

    state.apply_event(Event::LogChanged {
        file: Box::new(read_anew(1, 900)),
    });
    assert_eq!(state.logs[&id].lines, 100);
    let mut late = found.clone();
    (late.generation, late.matches) = (1, 900);
    state.apply_event(Event::LogFilterChanged {
        id: id.clone(),
        filter: Box::new(late),
    });
    assert_eq!(state.log_filters[&id].matches, 100);
    // A search's event may come before the file's: an older one after it is dropped too.
    for (generation, matches) in [(5, 7), (4, 900)] {
        let mut event = found.clone();
        (event.generation, event.matches) = (generation, matches);
        state.apply_event(Event::LogFilterChanged {
            id: id.clone(),
            filter: Box::new(event),
        });
    }
    assert_eq!(state.log_filters[&id].matches, 7);
    state.apply_event(Event::LogChanged {
        file: Box::new(read_anew(5, 100)),
    });
    assert_eq!(state.log_filters[&id].matches, 7, "of this very file");

    state.apply_event(Event::LogChanged {
        file: Box::new(read_anew(6, 50)),
    });
    let kept = state.log_filters[&id].clone();
    assert_eq!((kept.generation, kept.matches), (6, 0));
    // Within one generation a file and a search only grow: what has less came late.
    let mut grown = found.clone();
    (grown.generation, grown.matches, grown.searched_bytes) = (6, 40, 4000);
    state.apply_event(Event::LogFilterChanged {
        id: id.clone(),
        filter: Box::new(grown.clone()),
    });
    (grown.matches, grown.searched_bytes) = (10, 1000);
    state.apply_event(Event::LogFilterChanged {
        id: id.clone(),
        filter: Box::new(grown),
    });
    state.apply_event(Event::LogChanged {
        file: Box::new(read_anew(6, 40)),
    });
    assert_eq!(
        (state.log_filters[&id].matches, state.logs[&id].lines),
        (40, 50)
    );
    assert_eq!(kept.state, LogFilterState::Searching);
}

#[test]
fn a_time_format_of_a_later_core_is_read() {
    for format in ["apache", "redis", "day_month", "klog", "stardate"] {
        let mut value = json_of(FILES)[0].clone();
        value["format"]["time"] = format.into();
        assert!(logs::read_file(value).is_ok(), "{format}");
    }
}

#[test]
fn a_search_told_before_its_file_forgets_the_old_one_once() {
    let mut reader = Reader::new(read_anew(1, 100_000));
    reader.set_rows(10);
    reader.scroll_to(50);
    let mut found = search(80);
    found.generation = 2;
    reader.set_filter(Some(found));
    reader.scroll_to(30);
    // Its file, with fewer lines than the old one had: that is known already.
    reader.update(read_anew(2, 900));
    assert_eq!(reader.top(), 30);
}

#[test]
fn where_the_file_begins_is_not_what_it_is() {
    let mut reader = Reader::new(file(100));
    reader.set_rows(10);
    let (.., token) = reader.want().unwrap();
    reader.take(token, answer(1, 30));
    reader.scroll_to(20);
    // While a file is read, an earlier time may turn up.
    let mut grown = file(200);
    grown.from = grown.from.map(|t| t - chrono::Duration::hours(1));
    reader.update(grown);
    assert_eq!((reader.top(), reader.held()), (20, 30));
}

fn of_state(state: &str, lines: u64) -> LogFile {
    let mut file = file(lines);
    file.state = serde_json::from_value(json!(state)).unwrap();
    file
}

#[test]
fn a_log_that_is_opened_again_gets_its_place_its_lines_chosen_and_follow() {
    let mut reader = Reader::new(file(1000));
    reader.set_rows(10);
    reader.scroll_to(300);
    reader.select(302, false);
    reader.select(305, true);
    let place = reader.place();

    let mut again = Reader::new(of_state("reading", 0));
    again.set_rows(10);
    again.restore(place, false);
    again.update(of_state("reading", 100));
    assert_eq!((again.top(), again.selection()), (1, None), "not there yet");
    again.update(of_state("ready", 1000));
    assert_eq!((again.top(), again.selection()), (300, Some((302, 305))));

    reader.follow(true);
    let mut again = Reader::new(of_state("ready", 2000));
    again.set_rows(10);
    again.restore(reader.place(), false);
    assert_eq!((again.following(), again.top()), (true, 1991));
}

#[test]
fn a_log_that_is_opened_again_under_a_search_waits_for_its_matches() {
    let mut reader = Reader::new(file(100_000));
    reader.set_rows(10);
    reader.set_filter(Some(search(100)));
    reader.scroll_to(40);
    reader.select(41, false);
    let mut again = Reader::new(of_state("ready", 100_000));
    again.set_rows(10);
    again.restore(reader.place(), true);
    let mut searching = search(3);
    searching.state = LogFilterState::Searching;
    again.set_filter(Some(searching));
    assert_eq!(again.selection(), None);
    again.set_filter(Some(search(100)));
    assert_eq!((again.top(), again.selection()), (40, Some((41, 41))));
    // What the owner does before the answer comes is kept instead.
    let mut again = Reader::new(of_state("ready", 1000));
    again.set_rows(10);
    again.restore(reader.place(), true);
    again.scroll_to(1);
    again.set_filter(Some(search(100)));
    assert_eq!((again.top(), again.selection()), (1, None));
}

#[test]
fn the_app_that_goes_has_ended_its_logs_when_it_is_gone() {
    let r = rig(data());
    start_and_load(&r);
    let (tx, rx) = std::sync::mpsc::channel();
    r.controller.open_log("/var/log/api.log", None, move |id| {
        let _ = tx.send(id);
    });
    rx.recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .unwrap();
    r.controller.close_logs_now();
    assert!(r.core.methods_called().iter().any(|m| m == "logs.close"));
}
