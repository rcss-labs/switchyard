//! The last totals an agent reported of a conversation, and what they grew by.

use chrono::NaiveDate;
use switchyard_store::{Store, Totals};

fn day(n: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 3, n).unwrap()
}

fn totals(conversation: &str, input: u64) -> Totals {
    Totals {
        conversation_id: conversation.into(),
        model: "acme/large".into(),
        input_tokens: input,
        cost_usd: Some(input as f64 / 100.0),
        ..Totals::default()
    }
}

#[test]
fn totals_are_kept_by_session_and_conversation() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.usage_seen("s1", "ses_1").unwrap(), None);
    store.set_usage_seen("s1", &totals("ses_1", 5)).unwrap();
    store.set_usage_seen("s1", &totals("ses_1", 7)).unwrap();
    store.set_usage_seen("s2", &totals("ses_1", 9)).unwrap();
    assert_eq!(
        store.usage_seen("s1", "ses_1").unwrap(),
        Some(totals("ses_1", 7))
    );
    assert_eq!(store.usage_seen("s1", "ses_2").unwrap(), None);
}

#[test]
fn growth_is_added_to_the_day_and_the_model() {
    let store = Store::open_in_memory().unwrap();
    for input in [100, 100, 150] {
        store
            .count_usage(
                "s1",
                switchyard_proto::AgentKind::Opencode,
                day(1),
                &totals("ses_1", input),
            )
            .unwrap();
    }
    store
        .count_usage(
            "s1",
            switchyard_proto::AgentKind::Opencode,
            day(2),
            &totals("ses_1", 160),
        )
        .unwrap();
    let on = |n| store.usage_for_session_day("s1", day(n)).unwrap().unwrap();
    assert_eq!(on(1).input_tokens, 150);
    assert_eq!(on(2).input_tokens, 10);
    assert!((store.usage_for_session("s1").unwrap().estimated_cost_usd - 1.6).abs() < 1e-9);
}

#[test]
fn the_hosted_model_is_noted_once_for_a_session() {
    let store = Store::open_in_memory().unwrap();
    assert!(store.first_hosted_model("s1").unwrap());
    assert!(!store.first_hosted_model("s1").unwrap());
    assert!(store.first_hosted_model("s2").unwrap());
}

#[test]
fn an_older_file_gets_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let version = Store::open(&path).unwrap().schema_version().unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE agent_usage_seen;").unwrap();
    drop(conn);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), version);
    store.set_usage_seen("s1", &totals("ses_1", 5)).unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(store.usage_seen("s1", "ses_1").unwrap().is_some());
}

#[test]
fn the_schema_version_is_unchanged() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), 4);
}
