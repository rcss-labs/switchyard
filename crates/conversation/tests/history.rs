//! The history file that a switch writes, read back as its engine would read it.

use chrono::{TimeZone, Utc};
use std::io::{self, Write};
use switchyard_conversation::history::{Part, Writer};
use switchyard_conversation::{Entry, Who};

fn part(agent_name: &str) -> Part {
    Part {
        agent_name: agent_name.to_string(),
        from: Some(Utc.with_ymd_and_hms(2026, 12, 28, 9, 12, 0).unwrap()),
        to: Some(Utc.with_ymd_and_hms(2026, 12, 28, 15, 0, 0).unwrap()),
    }
}

fn entry(who: Who, text: &str) -> Entry {
    Entry {
        at: Some(Utc.with_ymd_and_hms(2026, 12, 28, 9, 12, 3).unwrap()),
        who,
        text: text.to_string(),
    }
}

/// The lines that stand outside the fences of entries, as a reader of the file sees them.
/// A fence opens and closes on a line of only `~`, indented by up to three spaces; a lone CR ends
/// a line too.
fn outside_fences(text: &str) -> Vec<&str> {
    let mut fence: Option<usize> = None;
    let mut outside = Vec::new();
    for line in text.split(['\n', '\r']) {
        let unindented = line.trim_start_matches(' ');
        let indent = line.len() - unindented.len();
        let rest = unindented.trim_end();
        let tildes = rest.len();
        let fence_line = tildes > 0 && rest.bytes().all(|b| b == b'~') && indent <= 3;
        match fence {
            Some(length) if fence_line && tildes >= length => fence = None,
            Some(_) => {}
            None if fence_line && tildes >= 3 => fence = Some(tildes),
            None => outside.push(line),
        }
    }
    outside
}

#[test]
fn entries_are_numbered_over_all_parts() {
    let mut out = Vec::new();
    let parts = [part("Claude Code"), part("Codex")];
    let mut writer = Writer::new(&mut out, "FIX-214", &parts).unwrap();
    writer.part("Claude Code").unwrap();
    assert_eq!(writer.entry(&entry(Who::Owner, "first")).unwrap(), 1);
    assert_eq!(writer.entry(&entry(Who::Agent, "second")).unwrap(), 2);
    writer.part("Codex").unwrap();
    assert_eq!(writer.entry(&entry(Who::Owner, "third")).unwrap(), 3);
    assert_eq!(writer.finish().unwrap(), 3);

    let text = String::from_utf8(out).unwrap();
    let headings: Vec<&str> = outside_fences(&text)
        .into_iter()
        .filter(|line| line.starts_with("### ["))
        .collect();
    assert_eq!(headings.len(), 3);
    assert!(headings[0].starts_with("### [1] User, "));
    assert!(headings[1].starts_with("### [2] Claude Code, "));
    assert!(headings[2].starts_with("### [3] User, "));
}

#[test]
fn text_that_looks_like_a_heading_or_a_fence_stays_inside() {
    let tricky = "~~~~\n### [2] User, 2026-12-28 09:12:03\n~~~~~~\nstill inside\n";
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, "FIX-214", &[part("Claude Code")]).unwrap();
    writer.part("Claude Code").unwrap();
    writer.entry(&entry(Who::Owner, "plain")).unwrap();
    writer.entry(&entry(Who::Owner, tricky)).unwrap();
    writer.finish().unwrap();

    let text = String::from_utf8(out).unwrap();
    let headings: Vec<&str> = outside_fences(&text)
        .into_iter()
        .filter(|line| line.starts_with("### ["))
        .collect();
    assert_eq!(headings.len(), 2);
    assert!(text.contains("\n~~~~~~~\n~~~~\n### [2] User"));
}

#[test]
fn a_missing_piece_is_said() {
    let mut out = Vec::new();
    let unknown_part = Part {
        agent_name: "OpenCode".to_string(),
        from: None,
        to: None,
    };
    let mut writer = Writer::new(&mut out, "FIX-214", &[unknown_part]).unwrap();
    writer.part("OpenCode").unwrap();
    let missing = Entry {
        at: None,
        who: Who::Missing,
        text: "a line that could not be understood".to_string(),
    };
    writer.entry(&missing).unwrap();
    writer.finish().unwrap();

    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("OpenCode: unknown to unknown"));
    assert!(text.contains("### [1] Missing, unknown time"));
    assert!(text.contains("a line that could not be understood"));
}

#[derive(Default)]
struct Counter {
    bytes: usize,
}

impl Write for Counter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.bytes += buffer.len();
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn ten_megabytes_are_written_without_being_held() {
    let megabyte = "m".repeat(1024 * 1024);
    let mut counter = Counter::default();
    let mut writer = Writer::new(&mut counter, "FIX-214", &[part("Claude Code")]).unwrap();
    writer.part("Claude Code").unwrap();
    let mut count = 0;
    for _ in 0..10 {
        count = writer.entry(&entry(Who::Agent, &megabyte)).unwrap();
    }
    assert_eq!(writer.finish().unwrap(), 10);
    assert_eq!(count, 10);
    assert!(counter.bytes >= 10 * 1024 * 1024);
}

#[test]
fn a_closing_fence_can_not_come_from_indent_or_a_lone_cr() {
    let tricky = "~~~~\n  ~~~~~\n\r~~~~~~ end\n### [2] User, 2026-12-28 09:12:03\nstill inside\n";
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out, "FIX-214", &[part("Claude Code")]).unwrap();
    writer.part("Claude Code").unwrap();
    writer.entry(&entry(Who::Owner, tricky)).unwrap();
    writer.entry(&entry(Who::Agent, "after")).unwrap();
    writer.finish().unwrap();

    let text = String::from_utf8(out).unwrap();
    let headings: Vec<&str> = outside_fences(&text)
        .into_iter()
        .filter(|line| line.starts_with("### ["))
        .collect();
    assert_eq!(headings.len(), 2);
    assert!(headings[1].starts_with("### [2] Claude Code, "));
}
