//! The reader for big logs (docs/api.md, "Logs").

use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use switchyard_proto::{
    LogFile, LogFilter, LogFilterState, LogLevel, LogLine, LogState, LogsAt, LogsFilter, LogsLines,
};
use switchyard_workspace::logread::{Logs, Refusal, Selection};

struct Rig {
    dir: tempfile::TempDir,
    logs: Logs,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            dir: tempfile::tempdir().unwrap(),
            logs: Logs::default(),
        }
    }

    fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    fn open(&self, path: &Path) -> LogFile {
        self.logs
            .open("l", path.to_str().unwrap(), &self.cache())
            .unwrap()
    }

    /// Opens and waits until all of it is read.
    fn read(&self, content: &[u8]) -> LogFile {
        self.open(&self.file("app.log", content));
        self.wait(|f| f.state != LogState::Reading)
    }

    fn wait(&self, done: impl Fn(&LogFile) -> bool) -> LogFile {
        let until = Instant::now() + Duration::from_secs(300);
        loop {
            let file = self.logs.now("l", None).unwrap().file;
            if done(&file) {
                return file;
            }
            assert!(Instant::now() < until, "{file:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn lines(&self, from_line: u64, count: u32, filter_id: Option<&str>) -> Vec<LogLine> {
        let ask = LogsLines {
            id: "l".into(),
            from_line,
            count,
            filter_id: filter_id.map(Into::into),
            generation: None,
        };
        self.logs.lines(&ask).unwrap().lines
    }

    fn start_filter(&self, filter_id: &str, query: LogsFilter) -> Result<LogFilter, Refusal> {
        self.logs.filter(filter_id, &query)
    }

    /// Searches to the end.
    fn filter(&self, query: LogsFilter) -> LogFilter {
        self.start_filter("f", query).unwrap();
        self.searched("f")
    }

    fn searched(&self, filter_id: &str) -> LogFilter {
        let until = Instant::now() + Duration::from_secs(300);
        loop {
            let filter = self.logs.now("l", Some(filter_id)).unwrap().filter.unwrap();
            if filter.state != LogFilterState::Searching {
                return filter;
            }
            assert!(Instant::now() < until, "{filter:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn given(&self, selection: Selection) -> (Vec<u8>, bool) {
        let (mut all, mut cursor) = (Vec::new(), None);
        loop {
            let part = self.logs.part("l", &selection, cursor, 512 * 1024).unwrap();
            assert!(part.data.len() <= 512 * 1024);
            all.extend(part.data);
            match part.next {
                Some(next) => cursor = Some(next),
                None => return (all, part.cut),
            }
        }
    }
}

fn query() -> LogsFilter {
    LogsFilter {
        id: "l".into(),
        words: None,
        pattern: None,
        levels: Vec::new(),
        from: None,
        to: None,
    }
}

fn words(text: &str) -> LogsFilter {
    LogsFilter {
        words: Some(text.into()),
        ..query()
    }
}

fn pattern(text: &str) -> LogsFilter {
    LogsFilter {
        pattern: Some(text.into()),
        ..query()
    }
}

fn texts(lines: &[LogLine]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

fn time(text: &str) -> chrono::DateTime<chrono::Utc> {
    text.parse().unwrap()
}

#[test]
#[ignore = "reads more than 4 GB: full.yml runs it"]
fn a_line_far_into_a_big_file_is_found_by_its_number() {
    let rig = Rig::new();
    let path = rig.dir.path().join("big.log");
    let mut file = std::fs::File::create(&path).unwrap();
    for n in 1..=1000 {
        writeln!(file, "2026-12-23 00:00:00 INFO early {n}").unwrap();
    }
    // A hole of more than 4 GB, which is one line.
    file.seek(SeekFrom::Start(4_400_000_000)).unwrap();
    file.write_all(b"\n").unwrap();
    for n in 1002..=3000 {
        writeln!(file, "2026-12-23 01:00:00 INFO late {n}").unwrap();
    }
    drop(file);
    rig.open(&path);
    let read = rig.wait(|f| f.state != LogState::Reading);
    assert_eq!(read.state, LogState::Ready, "{read:?}");
    assert!(read.bytes > 4_400_000_000);
    assert_eq!(read.lines, 3000);
    let asked = Instant::now();
    assert_eq!(
        texts(&rig.lines(2500, 2, None)),
        [
            "2026-12-23 01:00:00 INFO late 2500",
            "2026-12-23 01:00:00 INFO late 2501"
        ]
    );
    // The huge line is not read again for it, nor to show its beginning.
    let hole = rig.lines(1001, 2, None);
    assert!(hole[0].cut.unwrap() > 4_000_000_000);
    assert_eq!(hole[1].text, "2026-12-23 01:00:00 INFO late 1002");
    assert!(
        asked.elapsed() < Duration::from_secs(5),
        "{:?}",
        asked.elapsed()
    );
}

#[test]
#[ignore = "reads more than 4 GB: full.yml runs it"]
fn a_file_that_is_one_endless_line_answers_at_once() {
    let rig = Rig::new();
    let path = rig.file("one.log", "x".repeat(16 * 1024).as_bytes());
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(4_400_000_000).unwrap();
    rig.open(&path);
    let read = rig.wait(|f| f.state != LogState::Reading);
    assert_eq!(read.lines, 1);
    let asked = Instant::now();
    let line = &rig.lines(1, 10, None)[0];
    assert_eq!(line.cut, Some(4_400_000_000));
    assert!(
        asked.elapsed() < Duration::from_millis(500),
        "{:?}",
        asked.elapsed()
    );
}

#[test]
fn a_long_last_line_without_an_end_is_cut() {
    let rig = Rig::new();
    let file = rig.read(format!("first\n{}", "x".repeat(600_000)).as_bytes());
    assert_eq!(file.lines, 2);
    let lines = rig.lines(1, 10, None);
    assert_eq!(lines[1].cut, Some(600_000));
    assert_eq!(rig.lines(2, 1, None)[0].n, 2);
    let (given, _) = rig.given(Selection {
        from_line: Some(2),
        ..Default::default()
    });
    assert_eq!(given.len(), 600_000);
}

#[test]
fn a_line_without_a_time_belongs_to_the_entry_before() {
    let rig = Rig::new();
    rig.read(
        b"2026-12-23T10:00:00+02:00 ERROR request failed\n    at handler (a.js:1)\nCaused by: x\n2026-12-23T10:00:01+02:00 INFO ok\n",
    );
    let lines = rig.lines(1, 10, None);
    assert_eq!(
        lines.iter().map(|l| l.more).collect::<Vec<_>>(),
        [false, true, true, false]
    );
    // The clock as the log wrote it: the offset is not applied.
    assert_eq!(lines[0].at, Some(time("2026-12-23T10:00:00Z")));
    assert_eq!(lines[1].at, None);
    assert_eq!(lines[0].level, Some(LogLevel::Error));
    // A level filter keeps the whole entry.
    let filter = rig.filter(LogsFilter {
        levels: vec![LogLevel::Error],
        ..query()
    });
    assert_eq!(filter.matches, 3);
    assert_eq!(rig.lines(1, 10, Some("f")).last().unwrap().n, 3);
}

#[test]
fn the_histogram_counts_errors_apart() {
    let rig = Rig::new();
    let file = rig.read(
        b"2026-12-23 10:00:00 INFO a\n2026-12-23 10:00:00 ERROR b\n  trace\n2026-12-23 10:00:01 WARN c\n2026-12-23 12:00:00 FATAL d",
    );
    let buckets = file.buckets.unwrap();
    assert!(buckets.counts.len() <= 600);
    assert!(buckets.start <= time("2026-12-23T10:00:00Z"));
    let sum = |at: usize| buckets.counts.iter().map(|c| c[at]).sum::<u64>();
    assert_eq!([sum(0), sum(1), sum(2)], [5, 2, 1]);
    assert_eq!(file.from, Some(time("2026-12-23T10:00:00Z")));
    assert_eq!(file.to, Some(time("2026-12-23T12:00:00Z")));
    assert_eq!(file.format.time.as_deref(), Some("iso"));
    assert_eq!(file.format.level.as_deref(), Some("word"));
    // A click jumps there.
    let at = |t: &str| {
        let ask = LogsAt {
            id: "l".into(),
            time: time(t),
            filter_id: None,
        };
        rig.logs.at(&ask).unwrap().line
    };
    assert_eq!(at("2026-12-23T10:00:01Z"), 4);
    assert_eq!(at("2026-12-23T11:00:00Z"), 5);
    assert_eq!(at("2027-01-01T00:00:00Z"), 5);
    // Drag across it to keep only that time.
    let span = rig.filter(LogsFilter {
        from: Some(time("2026-12-23T10:00:01Z")),
        to: Some(time("2026-12-23T11:00:00Z")),
        ..query()
    });
    assert_eq!(span.matches, 1);
}

#[test]
fn words_are_found_whatever_their_case() {
    let rig = Rig::new();
    rig.read(
        "Timeout talking to DB\nנכשל: Время вышло\nfine\n\x1b[31mti\x1b[0mmeout db\n".as_bytes(),
    );
    let found = rig.filter(words("db TIMEOUT"));
    assert_eq!(found.matches, 2);
    assert_eq!(
        rig.lines(1, 10, Some("f"))
            .iter()
            .map(|l| l.n)
            .collect::<Vec<_>>(),
        [1, 4]
    );
    assert_eq!(rig.lines(2, 10, Some("f"))[0].n, 4);
    assert!(found.matched_bytes > 20);
    assert_eq!(rig.filter(words("время")).matches, 1);
    assert_eq!(rig.filter(words("(")).matches, 0);
    assert_eq!(rig.filter(pattern(r"^fin.$")).matches, 1);
}

#[test]
fn a_pattern_too_large_is_refused() {
    let rig = Rig::new();
    rig.read(format!("{}b\n", "a".repeat(1_000_000)).as_bytes());
    for bad in [r"\w{1000}{1000}".to_string(), "x".repeat(1001), "(".into()] {
        match rig.start_filter("f", pattern(&bad)) {
            Err(Refusal::Refused(why)) => assert!(!why.is_empty()),
            other => panic!("{bad}: {other:?}"),
        }
    }
    // Nor does a pattern that backtracking libraries choke on take long.
    assert_eq!(rig.filter(pattern("(a*)*b")).matches, 1);
}

#[test]
fn a_new_filter_ends_the_old_search() {
    let rig = Rig::new();
    let text = "one two\n".repeat(400_000);
    rig.read(text.as_bytes());
    rig.start_filter("old", words("one")).unwrap();
    rig.start_filter("new", words("absent")).unwrap();
    assert!(matches!(
        rig.logs.now("l", Some("old")),
        Ok(now) if now.filter.is_none()
    ));
    let ask = LogsLines {
        id: "l".into(),
        from_line: 1,
        count: 1,
        filter_id: Some("old".into()),
        generation: None,
    };
    assert!(matches!(rig.logs.lines(&ask), Err(Refusal::Missing(_))));
    assert_eq!(rig.searched("new").matches, 0);
}

#[test]
fn more_than_a_million_matches_keep_the_first() {
    let rig = Rig::new();
    let text: String = (1..=1_200_000).map(|n| format!("row {n}\n")).collect();
    rig.read(text.as_bytes());
    let found = rig.filter(words("row"));
    assert_eq!(found.state, LogFilterState::TooMany);
    assert_eq!(found.matches, 1_200_000);
    assert_eq!(texts(&rig.lines(1_000_000, 10, Some("f"))), ["row 1000000"]);
    assert_eq!(texts(&rig.lines(1, 1, Some("f"))), ["row 1"]);
}

#[test]
fn a_line_of_two_megabytes_is_cut_on_screen_and_whole_when_given() {
    let rig = Rig::new();
    let long = format!("start {} needle", "x".repeat(2 * 1024 * 1024));
    rig.read(format!("before\n{long}\nafter\n").as_bytes());
    let line = &rig.lines(2, 1, None)[0];
    assert_eq!(line.text.len(), 64 * 1024);
    assert_eq!(line.cut, Some(long.len() as u64));
    // The words at its end are found.
    assert_eq!(rig.filter(words("needle")).matches, 1);
    let (given, cut) = rig.given(Selection {
        from_line: Some(2),
        to_line: Some(3),
        ..Default::default()
    });
    assert!(!cut);
    assert_eq!(given, format!("{long}\nafter\n").into_bytes());
    let (matches, _) = rig.given(Selection {
        filter_id: Some("f".into()),
        ..Default::default()
    });
    assert_eq!(matches, format!("{long}\n").into_bytes());
}

#[test]
fn colour_codes_are_taken_out_and_other_control_characters_shown() {
    let rig = Rig::new();
    rig.read(b"\x1b[1;31mERROR\x1b[0m <b>a\tb</b> \x07 \x1b]0;title\x07end\r\n\xff\xfe bad\n");
    let lines = rig.lines(1, 2, None);
    assert_eq!(lines[0].text, "ERROR <b>a\tb</b> \\x07 end");
    assert_eq!(lines[0].level, Some(LogLevel::Error));
    assert_eq!(lines[1].text, "\u{fffd}\u{fffd} bad");
}

#[test]
fn a_json_line_shows_its_message_and_all_fields() {
    let rig = Rig::new();
    let file = rig.read(
        b"{\"ts\":\"2026-12-23T10:00:00Z\",\"level\":\"warn\",\"msg\":\"slow\",\"ms\":900}\n{\"time\":1766484001000,\"level\":30,\"message\":\"ok\"}\n",
    );
    assert!(file.format.json);
    assert_eq!(file.format.level.as_deref(), Some("field"));
    let lines = rig.lines(1, 2, None);
    assert_eq!(texts(&lines), ["slow", "ok"]);
    assert_eq!(lines[0].level, Some(LogLevel::Warning));
    assert_eq!(lines[1].level, Some(LogLevel::Info));
    assert_eq!(lines[0].at, Some(time("2026-12-23T10:00:00Z")));
    assert_eq!(lines[1].at, Some(time("2025-12-23T10:00:01Z")));
    assert_eq!(lines[0].fields.as_ref().unwrap()["ms"], 900);
}

#[test]
fn an_answer_of_lines_stays_under_half_a_megabyte() {
    let rig = Rig::new();
    let line = format!("{}\n", "\u{1}".repeat(3000));
    rig.read(line.repeat(600).as_bytes());
    let ask = LogsLines {
        id: "l".into(),
        from_line: 1,
        count: 5000,
        filter_id: None,
        generation: None,
    };
    let answer = rig.logs.lines(&ask).unwrap();
    assert!(serde_json::to_vec(&answer).unwrap().len() <= 512 * 1024);
    assert!(!answer.lines.is_empty() && answer.lines.len() < 600);
    assert_eq!(answer.total, Some(600));
}

#[test]
fn a_file_with_a_zero_byte_is_refused() {
    let rig = Rig::new();
    let open = |path: &Path| rig.logs.open("l", path.to_str().unwrap(), &rig.cache());
    assert!(matches!(
        open(&rig.file("a.bin", b"ab\0cd")),
        Err(Refusal::Refused(_))
    ));
    assert!(matches!(open(rig.dir.path()), Err(Refusal::Refused(_))));
    assert!(matches!(
        open(Path::new("/no/such.log")),
        Err(Refusal::Missing(_))
    ));
}

#[test]
fn a_growing_file_gets_its_new_lines() {
    let rig = Rig::new();
    rig.read(b"one\nhal");
    assert_eq!(texts(&rig.lines(1, 10, None)), ["one", "hal"]);
    rig.filter(words("half"));
    let path = rig.dir.path().join("app.log");
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(b"f\nthree half\n").unwrap();
    let grown = rig.wait(|f| f.lines == 3);
    assert!(grown.growing);
    assert_eq!(texts(&rig.lines(2, 10, None)), ["half", "three half"]);
    // The filter goes on with them.
    let until = Instant::now() + Duration::from_secs(30);
    while rig.searched("f").matches != 2 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Waits for the reader to say it read the file anew, and to have these first lines.
fn read_anew(rig: &Rig, lines: u64) {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        let file = rig.logs.now("l", None).unwrap().file;
        let anew = file.notes.iter().any(|n| n.contains("read anew"));
        if anew && file.lines == lines && file.state == LogState::Ready {
            return;
        }
        assert!(Instant::now() < until, "{file:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_file_emptied_and_filled_further_is_read_anew() {
    // As logrotate's copytruncate does it: the same file, longer than before at the next look.
    let same = "x".repeat(100);
    let rig = Rig::new();
    rig.read(format!("{same} A\nold\n").as_bytes());
    rig.file("app.log", format!("{same} B\nnew\nmore\n").as_bytes());
    read_anew(&rig, 3);
    assert_eq!(texts(&rig.lines(2, 2, None)), ["new", "more"]);
}

#[test]
fn a_file_refilled_under_the_same_first_line_is_read_anew() {
    let rig = Rig::new();
    let banner = "=== api server ===".repeat(6);
    rig.read(format!("{banner}\nold one\nold two\n").as_bytes());
    let new = format!("{banner}\nnew one\nnew two\nnew three\n");
    rig.file("app.log", new.as_bytes());
    read_anew(&rig, 4);
    assert_eq!(texts(&rig.lines(2, 1, None)), ["new one"]);
}

#[test]
fn a_file_that_became_shorter_is_read_anew() {
    let rig = Rig::new();
    rig.read(b"one\ntwo\nthree\n");
    rig.file("app.log", b"one\n");
    read_anew(&rig, 1);
}

#[test]
fn a_replaced_file_is_read_anew() {
    let rig = Rig::new();
    rig.read(b"old one\nold two\n");
    let new = rig.file("new.log", b"new one\nnew two\nnew three\n");
    std::fs::rename(new, rig.dir.path().join("app.log")).unwrap();
    let again = rig.wait(|f| f.lines == 3 && f.state == LogState::Ready);
    assert!(again.notes.iter().any(|n| n.contains("read anew")));
    assert_eq!(texts(&rig.lines(1, 1, None)), ["new one"]);
}

#[test]
fn a_gz_is_unpacked_into_the_cache_and_removed_on_close() {
    let rig = Rig::new();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(b"one\ntwo\n").unwrap();
    rig.open(&rig.file("app.log.gz", &gz.finish().unwrap()));
    let read = rig.wait(|f| f.state != LogState::Reading);
    assert_eq!(
        (read.state, read.lines, read.bytes),
        (LogState::Ready, 2, 8)
    );
    assert_eq!(texts(&rig.lines(1, 5, None)), ["one", "two"]);
    assert_eq!(std::fs::read_dir(rig.cache()).unwrap().count(), 1);
    rig.logs.close("l");
    assert_eq!(std::fs::read_dir(rig.cache()).unwrap().count(), 0);
    assert!(matches!(rig.logs.now("l", None), Err(Refusal::Missing(_))));
}

#[test]
fn a_fifth_log_of_a_computer_closes_the_one_not_looked_at_longest() {
    let rig = Rig::new();
    let path = rig.file("a.log", b"one\n");
    let open = |id: &str| {
        rig.logs
            .open(id, path.to_str().unwrap(), &rig.cache())
            .unwrap();
        std::thread::sleep(Duration::from_millis(5));
    };
    for id in ["a", "b", "c", "d"] {
        open(id);
    }
    let ask = LogsLines {
        id: "a".into(),
        from_line: 1,
        count: 1,
        filter_id: None,
        generation: None,
    };
    rig.logs.lines(&ask).unwrap();
    open("e");
    assert!(rig.logs.now("b", None).is_err());
    assert!(rig.logs.now("a", None).is_ok());
}

fn jump(rig: &Rig, to: &str, filter_id: Option<&str>) -> u64 {
    let ask = LogsAt {
        id: "l".into(),
        time: time(to),
        filter_id: filter_id.map(Into::into),
    };
    rig.logs.at(&ask).unwrap().line
}

#[test]
fn a_line_with_its_own_level_is_an_entry_of_its_own() {
    let rig = Rig::new();
    rig.read(
        b"2026-12-23 10:00:00 INFO start\nERROR no time here\n  at a (x.js:1)\nat b (x.js:2)\nCaused by: ERROR inner\nplain text\nWARN again\n",
    );
    let lines = rig.lines(1, 10, None);
    assert_eq!(
        lines.iter().map(|l| l.more).collect::<Vec<_>>(),
        [false, false, true, true, true, true, false]
    );
    assert_eq!(lines[1].level, Some(LogLevel::Error));
    assert_eq!(lines[1].at, None);
    assert_eq!(lines[6].level, Some(LogLevel::Warning));
    let errors = rig.filter(LogsFilter {
        levels: vec![LogLevel::Error],
        ..query()
    });
    assert_eq!(errors.matches, 5);
    // It happened after the entry before it: a time filter keeps it.
    let timed = rig.filter(LogsFilter {
        from: Some(time("2026-12-23T10:00:00Z")),
        ..query()
    });
    assert_eq!(timed.matches, 7);
}

#[test]
fn one_odd_time_spoils_neither_the_chart_nor_the_jump() {
    let rig = Rig::new();
    let mut content = String::new();
    for n in 0..1000 {
        match n {
            2 => content.push_str("1970-01-01 00:00:05 INFO odd\n"),
            4 => content.push_str("9999-12-31 23:59:59 INFO odd\n"),
            _ => content.push_str(&format!(
                "2026-03-01 10:{:02}:{:02} INFO line\n",
                n / 60,
                n % 60
            )),
        }
    }
    let file = rig.read(content.as_bytes());
    let buckets = file.buckets.unwrap();
    assert!(buckets.seconds <= 30, "{}", buckets.seconds);
    assert_eq!(buckets.counts.iter().map(|c| c[0]).sum::<u64>(), 998);
    assert!(
        file.notes
            .iter()
            .any(|n| n.contains("2 lines") && n.contains("chart")),
        "{:?}",
        file.notes
    );
    assert_eq!(jump(&rig, "2026-03-01T10:10:00Z", None), 601);
    assert_eq!(jump(&rig, "2026-03-01T10:00:00Z", None), 1);
    assert_eq!(jump(&rig, "2027-01-01T00:00:00Z", None), 1000);
    rig.filter(words("line"));
    assert_eq!(jump(&rig, "2026-03-01T10:10:00Z", Some("f")), 599);
    rig.filter(words("INFO"));
    assert_eq!(jump(&rig, "2026-03-01T10:10:00Z", Some("f")), 601);
}

#[test]
fn a_byte_order_mark_is_no_text() {
    let rig = Rig::new();
    rig.read("\u{feff}2026-03-01T10:00:00Z ERROR first\n".as_bytes());
    let line = &rig.lines(1, 1, None)[0];
    assert_eq!(line.text, "2026-03-01T10:00:00Z ERROR first");
    assert_eq!(rig.filter(pattern("^2026")).matches, 1);
    let rig = Rig::new();
    rig.read("\u{feff}{\"level\":\"error\",\"msg\":\"m\"}\n".as_bytes());
    assert_eq!(rig.lines(1, 1, None)[0].text, "m");
}

#[test]
fn utf_16_with_a_byte_order_mark_is_read() {
    let text = "2026-03-01T10:00:00Z ERROR שלום 😀\r\nsecond\r\n";
    for big in [false, true] {
        let rig = Rig::new();
        let bytes: Vec<u8> = std::iter::once(0xfeff)
            .chain(text.encode_utf16())
            .flat_map(|unit: u16| match big {
                true => unit.to_be_bytes(),
                false => unit.to_le_bytes(),
            })
            .collect();
        rig.open(&rig.file("win.log", &bytes));
        let file = rig.wait(|f| f.state != LogState::Reading);
        assert_eq!((file.state, file.lines), (LogState::Ready, 2), "{file:?}");
        assert_eq!(
            rig.lines(1, 1, None)[0].text,
            &text[..text.find('\r').unwrap()]
        );
        let (given, _) = rig.given(Selection::default());
        assert_eq!(given, text.as_bytes());
    }
}

#[test]
fn a_deleted_file_is_said() {
    let rig = Rig::new();
    rig.read(b"one\ntwo\n");
    let path = rig.dir.path().join("app.log");
    std::fs::remove_file(&path).unwrap();
    rig.wait(|f| f.notes.iter().any(|n| n.contains("no longer there")));
    assert_eq!(texts(&rig.lines(1, 5, None)), ["one", "two"]);
    std::fs::write(&path, b"new\n").unwrap();
    let file = rig.wait(|f| f.state == LogState::Ready && f.lines == 1);
    assert!(
        !file.notes.iter().any(|n| n.contains("no longer there")),
        "{:?}",
        file.notes
    );
}

#[test]
fn a_damaged_gz_shows_what_could_be_read() {
    let content: String = (0..20_000)
        .map(|n| format!("line {n} {}\n", n * 7919 % 10007))
        .collect();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(content.as_bytes()).unwrap();
    let whole = gz.finish().unwrap();
    let cut = whole[..whole.len() / 2].to_vec();
    let mut junk = whole.clone();
    junk.extend_from_slice(b"not a gz at all, just junk after it");
    for (bytes, at_least) in [(cut, 1000), (junk, 20_000)] {
        let rig = Rig::new();
        rig.open(&rig.file("app.log.gz", &bytes));
        let file = rig.wait(|f| f.state != LogState::Reading);
        assert_eq!(file.state, LogState::Ready, "{file:?}");
        assert!(file.lines >= at_least, "{file:?}");
        assert!(file.notes.iter().any(|n| n.contains("damaged")), "{file:?}");
        assert_eq!(rig.lines(1, 1, None)[0].text, "line 0 0");
    }
}

#[test]
fn a_year_the_log_does_not_write_is_said() {
    let rig = Rig::new();
    let file = rig.read(b"Jan  1 10:00:00 host app: up\n");
    assert!(file.notes.iter().any(|n| n.contains("no year")), "{file:?}");
    let rig = Rig::new();
    let file = rig.read(b"2026-01-01 10:00:00 up\n");
    assert!(
        !file.notes.iter().any(|n| n.contains("no year")),
        "{file:?}"
    );
}

#[test]
fn a_huge_line_is_cut_when_given_and_the_lines_after_it_follow() {
    let rig = Rig::new();
    let huge = "x".repeat(30 * 1024 * 1024);
    rig.read(format!("before\n{huge}\nafter\nlast\n").as_bytes());
    let (given, cut) = rig.given(Selection::default());
    assert!(cut);
    let given = String::from_utf8(given).unwrap();
    let lines: Vec<&str> = given.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!([lines[0], lines[2], lines[3]], ["before", "after", "last"]);
    assert!(lines[1].len() < 70_000, "{}", lines[1].len());
    let tail = &lines[1][lines[1].len() - 80..];
    assert!(
        tail.contains("line cut") && tail.contains("31457280"),
        "{tail}"
    );
}

#[test]
fn a_filter_of_nothing_ends_the_search_without_reading_the_file() {
    let rig = Rig::new();
    rig.read(b"one\ntwo\n");
    assert_eq!(rig.filter(words("one")).matches, 1);
    let none = rig
        .start_filter(
            "g",
            LogsFilter {
                words: Some("  ".into()),
                pattern: Some(String::new()),
                ..query()
            },
        )
        .unwrap();
    assert_eq!(
        (none.state, none.matches, none.searched_bytes, none.buckets),
        (LogFilterState::Ready, 0, 0, None)
    );
    for filter_id in ["f", "g"] {
        let ask = LogsLines {
            id: "l".into(),
            from_line: 1,
            count: 1,
            filter_id: Some(filter_id.into()),
            generation: None,
        };
        assert!(matches!(rig.logs.lines(&ask), Err(Refusal::Missing(_))));
        assert!(rig.logs.now("l", Some(filter_id)).unwrap().filter.is_none());
    }
}

#[test]
fn json_of_other_loggers_has_its_time_and_level() {
    let rig = Rig::new();
    rig.read(b"{\"@t\":\"2026-03-01T10:11:12Z\",\"@l\":\"Error\"}\n{\"levelname\":\"WARNING\",\"asctime\":\"2026-03-01 10:11:13,000\"}\n");
    let lines = rig.lines(1, 2, None);
    assert_eq!(lines[0].at, Some(time("2026-03-01T10:11:12Z")));
    assert_eq!(lines[0].level, Some(LogLevel::Error));
    assert_eq!(lines[1].at, Some(time("2026-03-01T10:11:13Z")));
    assert_eq!(lines[1].level, Some(LogLevel::Warning));
}

fn lines_of(rig: &Rig, generation: Option<u64>) -> Result<(u64, Vec<String>), Refusal> {
    let ask = LogsLines {
        id: "l".into(),
        from_line: 1,
        count: 10,
        filter_id: None,
        generation,
    };
    let answer = rig.logs.lines(&ask)?;
    let texts = answer.lines.into_iter().map(|l| l.text).collect();
    Ok((answer.generation, texts))
}

/// Another file at the path, as rotation by renaming leaves it.
fn replace(rig: &Rig, content: &[u8]) {
    let new = rig.file("new.log", content);
    std::fs::rename(new, rig.dir.path().join("app.log")).unwrap();
}

fn at_generation(rig: &Rig, generation: u64, lines: u64) -> LogFile {
    rig.wait(|f| f.generation == generation && f.lines == lines && f.state == LogState::Ready)
}

#[test]
fn every_new_reading_raises_the_generation() {
    let rig = Rig::new();
    assert_eq!(rig.read(b"a\n").generation, 1);
    assert_eq!(rig.filter(words("a")).generation, 1);
    assert_eq!(lines_of(&rig, Some(1)).unwrap().0, 1);
    replace(&rig, b"b\nc\n");
    at_generation(&rig, 2, 2);
    assert_eq!(rig.searched("f").generation, 2);
    // Replaced again before the next look: the call itself notices.
    replace(&rig, b"d\ne\nf\n");
    assert_eq!(lines_of(&rig, Some(2)), Err(Refusal::Replaced));
    at_generation(&rig, 3, 3);
    assert_eq!(lines_of(&rig, Some(3)).unwrap().1, ["d", "e", "f"]);
    assert_eq!(lines_of(&rig, None).unwrap().0, 3);
    // Growth is no new reading.
    let path = rig.dir.path().join("app.log");
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(b"g\n").unwrap();
    at_generation(&rig, 3, 4);
}

#[test]
fn nothing_is_given_for_an_old_generation() {
    let rig = Rig::new();
    rig.read(b"one\ntwo\n");
    let of = |generation| Selection {
        from_line: Some(1),
        to_line: Some(1),
        filter_id: None,
        generation,
    };
    let part = |generation| rig.logs.part("l", &of(generation), None, 1000);
    assert_eq!(part(Some(1)).unwrap().data, b"one\n");
    // Rewritten in place, and asked for before anyone looked.
    rig.file("app.log", b"new\nlines\nmore\n");
    assert_eq!(part(Some(1)).unwrap_err(), Refusal::Replaced);
    at_generation(&rig, 2, 3);
    assert_eq!(part(Some(2)).unwrap().data, b"new\n");
    assert_eq!(part(None).unwrap().data, b"new\n");
    assert_eq!(part(Some(1)).unwrap_err(), Refusal::Replaced);
}

#[test]
fn a_log_that_failed_takes_no_filter() {
    let rig = Rig::new();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(b"binary\0content\n").unwrap();
    rig.open(&rig.file("app.log.gz", &gz.finish().unwrap()));
    // Asked for while it is still being unpacked, or already refused.
    let early = rig.start_filter("e", words("content"));
    let file = rig.wait(|f| f.state == LogState::Failed);
    let why = file.notes.last().unwrap().clone();
    if early.is_ok() {
        assert!(rig.logs.now("l", Some("e")).unwrap().filter.is_none());
    }
    assert_eq!(
        rig.start_filter("f", words("content")),
        Err(Refusal::Refused(why))
    );
}

#[test]
fn a_mongodb_line_has_its_time_and_level() {
    let rig = Rig::new();
    let file =
        rig.read(b"{\"t\":{\"$date\":\"2026-03-01T10:11:12Z\"},\"s\":\"E\",\"msg\":\"down\"}\n");
    assert_eq!(file.format.level.as_deref(), Some("field"));
    let line = &rig.lines(1, 1, None)[0];
    assert_eq!(
        (line.at, line.level, line.text.as_str()),
        (
            Some(time("2026-03-01T10:11:12Z")),
            Some(LogLevel::Error),
            "down"
        )
    );
}
