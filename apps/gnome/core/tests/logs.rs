//! The reader for big logs: what it holds, asks and says.

mod common;

use app_core::logs::{self, Reader};
use app_core::testing::{sample_data, sample_tools, FakeData};
use common::*;
use serde_json::{json, Value};
use switchyard_proto::logs::{LogFile, LogFilter, LogLines};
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
    // Let the read that follows the opening be answered first: an answer and an event are taken on
    // different threads, and the next look at the file puts right an answer taken late.
    wait_until("the read after opening", || gets(&r) > 0);
    std::thread::sleep(std::time::Duration::from_millis(200));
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
