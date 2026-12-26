//! The contract of the desktop's search. `fixtures/launcher.json` is the one table that every
//! reader of a place is tested with (helper, KDE, GNOME, Mac).

use serde_json::{json, Value};
use switchyard_proto::*;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/launcher.json")).unwrap()
}

fn entry(kind: &str, id: Option<&str>, waiting: bool) -> LauncherEntry {
    LauncherEntry {
        kind: kind.into(),
        id: id.map(Into::into),
        title: "t".into(),
        note: String::new(),
        waiting,
    }
}

#[test]
fn the_entries_read_as_the_fixture() {
    let entries = json!({"entries": fixture()["entries"]});
    let read: LauncherEntries = serde_json::from_value(entries.clone()).unwrap();
    let kinds: Vec<&str> = read.entries.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [KIND_AGENT, KIND_ITEM, KIND_NEW, KIND_QUESTIONS, KIND_OPEN]
    );
    assert_eq!(serde_json::to_value(&read).unwrap(), entries);
}

#[test]
fn a_kind_of_a_newer_core_is_kept() {
    let sent = json!({"kind": "host", "id": "h", "title": "t", "note": "", "waiting": false});
    let read: LauncherEntry = serde_json::from_value(sent.clone()).unwrap();
    assert_eq!(read.kind, "host");
    assert_eq!(serde_json::to_value(&read).unwrap(), sent);
    assert_eq!(Place::of(&read), Place::Show);
}

#[test]
fn every_good_place_is_read_and_written_back_the_same() {
    for case in fixture()["places"]["good"].as_array().unwrap() {
        let text = case["text"].as_str().unwrap();
        let id = || case["id"].as_str().unwrap().to_string();
        let expected = match case["kind"].as_str().unwrap() {
            "agent" => Place::Agent(id()),
            "ask" => Place::Ask(id()),
            "item" => Place::Item(id()),
            "new" => Place::New,
            "questions" => Place::Questions,
            "show" => Place::Show,
            other => panic!("kind {other}"),
        };
        assert_eq!(Place::parse(text), Some(expected.clone()), "{text}");
        assert_eq!(expected.to_string(), text);
    }
}

#[test]
fn no_bad_place_is_read() {
    for case in fixture()["places"]["bad"].as_array().unwrap() {
        let text = case.as_str().unwrap();
        assert_eq!(Place::parse(text), None, "{text:?}");
    }
}

#[test]
fn an_agent_that_waits_opens_at_its_question() {
    let of = |kind, id, waiting| Place::of(&entry(kind, id, waiting));
    assert_eq!(of(KIND_AGENT, Some("a"), true), Place::Ask("a".into()));
    assert_eq!(of(KIND_AGENT, Some("a"), false), Place::Agent("a".into()));
    assert_eq!(
        of(KIND_ITEM, Some("jira:A-1"), false),
        Place::Item("jira:A-1".into())
    );
    assert_eq!(of(KIND_NEW, None, false), Place::New);
    assert_eq!(of(KIND_QUESTIONS, None, false), Place::Questions);
    assert_eq!(of(KIND_OPEN, None, false), Place::Show);
    assert_eq!(of(KIND_AGENT, None, true), Place::Show);
    assert_eq!(of(KIND_AGENT, Some("a/b"), false), Place::Show);
}

#[test]
fn a_text_is_cut_and_cleaned() {
    let long = format!(" a\nb\u{1b}c\u{0}d\r\te{} ", "é".repeat(5000));
    let clean = clean_text(&long);
    assert!(clean.starts_with("a bcd  e"), "{:?}", &clean[..12]);
    assert_eq!(clean.chars().count(), LAUNCHER_TEXT_MOST);
    assert!(!clean.chars().any(char::is_control));
    assert_eq!(clean_text("\n a\u{2028}b \n"), "a b");
    // No space is left at the end by the cut.
    let cut = format!("{} b", "a".repeat(LAUNCHER_TEXT_MOST - 1));
    assert_eq!(clean_text(&cut), "a".repeat(LAUNCHER_TEXT_MOST - 1));
}

#[test]
fn settings_without_launcher_have_names_on_and_inbox_off() {
    let settings: Settings = serde_json::from_value(json!({})).unwrap();
    assert_eq!(
        settings.launcher,
        LauncherSettings {
            agents: true,
            inbox: false
        }
    );
    let part: LauncherSettings = serde_json::from_value(json!({"inbox": true})).unwrap();
    assert!(part.agents && part.inbox);
}
