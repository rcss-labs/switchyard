use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use switchyard_proto::*;

#[test]
fn calendar_settings_from_an_older_core_have_defaults() {
    let settings: Settings = serde_json::from_value(json!({})).unwrap();
    let expected = json!({"hold": true, "without_guests": false, "focus_time": false,
        "before_minutes": 10, "calendars": []});
    assert_eq!(serde_json::to_value(&settings.calendar).unwrap(), expected);
    let partly: CalendarSettings = serde_json::from_value(json!({"hold": false})).unwrap();
    assert!(!partly.hold);
    assert_eq!(partly.before_minutes, 10);
}

fn reads_as_its_fixture<T: DeserializeOwned + Serialize>(text: &str) {
    let wanted: Value = serde_json::from_str(text).unwrap();
    let read: T = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), wanted);
}

#[test]
fn the_three_answers_read_as_their_fixtures() {
    reads_as_its_fixture::<CalendarAccounts>(include_str!("fixtures/calendar_accounts.json"));
    reads_as_its_fixture::<CalendarNow>(include_str!("fixtures/calendar_now.json"));
    reads_as_its_fixture::<Hold>(include_str!("fixtures/hold.json"));
    // What is not there is left out, not null.
    let off = serde_json::to_value(Hold::default()).unwrap();
    assert_eq!(off, json!({"on": false, "held": 0}));
    assert_eq!(
        serde_json::to_value(CalendarNow::default()).unwrap(),
        json!({})
    );
}

#[test]
fn the_new_notice_kinds_and_events_are_snake_case_on_the_wire() {
    for (kind, word) in [
        (NoticeKind::MeetingSoon, "meeting_soon"),
        (NoticeKind::HoldSummary, "hold_summary"),
    ] {
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(word));
    }
    for (event, word) in [
        (Event::CalendarChanged {}, "calendar_changed"),
        (Event::HoldChanged {}, "hold_changed"),
    ] {
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            json!({"type": word, "data": {}})
        );
    }
    assert_eq!(CAPABILITY_CALENDAR, "calendar");
    assert_eq!(CAPABILITY_HOLD, "hold");
}

#[test]
fn a_client_secret_is_in_no_debug_output_or_error() {
    let params: SetClientParams =
        serde_json::from_value(json!({"client_id": "c", "secret": "hunter2-value"})).unwrap();
    assert!(!format!("{params:?}").contains("hunter2-value"));
    let refused =
        serde_json::from_value::<SetClientParams>(json!({"client_id": "c", "secret": 918273645}))
            .unwrap_err();
    assert!(!refused.to_string().contains("918273645"), "{refused}");
}
