use chrono::{DateTime, Duration, TimeZone, Utc};
use serde_json::{json, Value};
use switchyard_intake::calendar::{
    calendar_list, calendar_list_request, events, events_request, google_error, is_meeting,
    meetings, next_after, running, CalendarEvent, EventKind, GoogleCalendar, GoogleError,
    MeetingRules, OwnAnswer,
};

const API: &str = "https://www.googleapis.com/calendar/v3";

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/calendar/", $name, ".json"))
    };
}

fn at(hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 28, hour, minute, 0).unwrap()
}

/// An event of 09:00 to 10:00 with one guest, changed by `change`.
fn raw(change: Value) -> Value {
    let mut event = json!({
        "id": "e", "iCalUID": "e@google.com", "summary": "Sprint review", "status": "confirmed",
        "start": {"dateTime": "2026-12-28T09:00:00Z"},
        "end": {"dateTime": "2026-12-28T10:00:00Z"},
        "attendees": [
            {"email": "dana@example.com", "self": true, "responseStatus": "accepted"},
            {"email": "robin@example.com", "responseStatus": "accepted"}
        ]
    });
    for (key, value) in change.as_object().unwrap() {
        if value.is_null() {
            event.as_object_mut().unwrap().remove(key);
        } else {
            event[key] = value.clone();
        }
    }
    event
}

fn read(items: Vec<Value>) -> Vec<CalendarEvent> {
    events(&json!({ "items": items }).to_string())
        .unwrap()
        .items
}

fn one(change: Value) -> CalendarEvent {
    read(vec![raw(change)]).remove(0)
}

fn span(uid: &str, title: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> CalendarEvent {
    one(json!({
        "iCalUID": uid, "summary": title,
        "start": {"dateTime": from.to_rfc3339()}, "end": {"dateTime": to.to_rfc3339()}
    }))
}

#[test]
fn the_question_is_the_one_of_the_plan() {
    let list = calendar_list_request(API, None);
    assert_eq!(
        list.url,
        format!("{API}/users/me/calendarList?maxResults=100")
    );
    assert!(list.headers.is_empty() && list.body.is_none());
    assert_eq!(
        calendar_list_request(API, Some("a+b/=")).url,
        format!("{API}/users/me/calendarList?maxResults=100&pageToken=a%2Bb%2F%3D")
    );

    let request = events_request(API, "dana@example.com", at(9, 0), at(13, 0), None);
    let query = "singleEvents=true&orderBy=startTime&maxResults=250\
                 &timeMin=2026-12-28T09%3A00%3A00Z&timeMax=2026-12-28T13%3A00%3A00Z";
    assert_eq!(
        request.url,
        format!("{API}/calendars/dana%40example.com/events?{query}")
    );
    assert!(request.headers.is_empty() && request.body.is_none());
    assert_eq!(
        events_request(API, "dana@example.com", at(9, 0), at(13, 0), Some("p&q=1")).url,
        format!("{API}/calendars/dana%40example.com/events?{query}&pageToken=p%26q%3D1")
    );
    for (id, segment) in [
        (
            "team#work@group.calendar.google.com",
            "team%23work%40group.calendar.google.com",
        ),
        ("a/b?c", "a%2Fb%3Fc"),
        ("100%#/x", "100%25%23%2Fx"),
    ] {
        let url = events_request(API, id, at(9, 0), at(13, 0), None).url;
        assert_eq!(url, format!("{API}/calendars/{segment}/events?{query}"));
        let parsed = reqwest::Url::parse(&url).unwrap();
        let path: Vec<_> = parsed.path_segments().unwrap().collect();
        assert_eq!(path, ["calendar", "v3", "calendars", segment, "events"]);
    }
}

#[test]
fn the_list_of_calendars_is_read() {
    let page = calendar_list(fixture!("calendar_list")).unwrap();
    let calendar = |id: &str, name: &str, primary| GoogleCalendar {
        id: id.into(),
        name: name.into(),
        primary,
    };
    assert_eq!(
        page.items,
        [
            calendar("dana@example.com", "Dana", true),
            calendar("team@group.calendar.google.com", "Team plans", false),
            calendar(
                "plain@group.calendar.google.com",
                "plain@group.calendar.google.com",
                false
            ),
        ]
    );
    assert_eq!(page.next, None);
}

#[test]
fn each_rule_of_a_meeting_at_its_edge() {
    let off = MeetingRules {
        without_guests: false,
        focus_time: false,
    };
    let alone = MeetingRules {
        without_guests: true,
        ..off
    };
    let focus = MeetingRules {
        focus_time: true,
        ..off
    };
    let me = |status: &str| json!([{"self": true, "responseStatus": status}, {"email": "robin@example.com"}]);
    let video =
        json!({"entryPoints": [{"entryPointType": "video", "uri": "https://meet.example.com/x"}]});

    // Never events at all.
    for change in [
        json!({"start": {"date": "2026-12-28"}, "end": {"date": "2026-12-29"}}),
        json!({"status": "cancelled"}),
    ] {
        assert!(read(vec![raw(change.clone())]).is_empty(), "{change}");
    }

    let cases = [
        (json!({}), off, true),
        (json!({"transparency": "opaque"}), off, true),
        (json!({"transparency": "transparent"}), alone, false),
        (json!({"attendees": me("declined")}), alone, false),
        (json!({"attendees": me("needsAction")}), off, true),
        (json!({"attendees": me("tentative")}), off, true),
        (json!({"attendees": null}), off, false),
        (json!({"attendees": null}), alone, true),
        (
            json!({"attendees": null, "hangoutLink": "https://meet.google.com/abc"}),
            off,
            true,
        ),
        (
            json!({"attendees": null, "conferenceData": video}),
            off,
            true,
        ),
        (
            json!({"attendees": [{"self": true, "responseStatus": "accepted"}]}),
            off,
            false,
        ),
        // A booked room is nobody to meet.
        (
            json!({"attendees": [{"self": true}, {"email": "room@resource.calendar.google.com", "resource": true}]}),
            off,
            false,
        ),
        // A long guest list that Google left out is still a guest list.
        (
            json!({"attendees": [{"self": true}], "attendeesOmitted": true}),
            off,
            true,
        ),
        (json!({"eventType": "default"}), off, true),
        (json!({"eventType": "focusTime"}), off, false),
        (json!({"eventType": "focusTime"}), alone, false),
        (json!({"eventType": "focusTime"}), focus, true),
        // Google allows no guests on focus time, so its switch is enough.
        (
            json!({"eventType": "focusTime", "attendees": null}),
            focus,
            true,
        ),
        (
            json!({"eventType": "focusTime", "transparency": "transparent"}),
            focus,
            false,
        ),
        (
            json!({"end": {"dateTime": "2026-12-28T13:00:00Z"}}),
            off,
            true,
        ),
        (
            json!({"end": {"dateTime": "2026-12-28T13:01:00Z"}}),
            off,
            false,
        ),
    ];
    for (change, rules, expected) in cases {
        assert_eq!(
            is_meeting(&one(change.clone()), &rules),
            expected,
            "{change} {rules:?}"
        );
    }
    let everything = MeetingRules {
        without_guests: true,
        focus_time: true,
    };
    for kind in [
        "outOfOffice",
        "workingLocation",
        "birthday",
        "fromGmail",
        "somethingNew",
    ] {
        let event = one(json!({ "eventType": kind }));
        assert_eq!(event.kind, EventKind::Other);
        assert!(!is_meeting(&event, &everything), "{kind}");
    }
}

#[test]
fn what_the_owner_answered_is_read() {
    for (status, answer) in [
        ("accepted", OwnAnswer::Accepted),
        ("tentative", OwnAnswer::Tentative),
        ("needsAction", OwnAnswer::NeedsAction),
        ("declined", OwnAnswer::Declined),
    ] {
        let event = one(json!({"attendees": [{"self": true, "responseStatus": status}]}));
        assert_eq!(event.answer, answer);
        assert!(!event.guests);
    }
    assert_eq!(one(json!({"attendees": null})).answer, OwnAnswer::NotAsked);
}

#[test]
fn a_repeated_event_with_one_moved_and_one_cancelled() {
    let page = events(fixture!("events_repeated")).unwrap();
    let starts: Vec<_> = page.items.iter().map(|e| e.start).collect();
    assert_eq!(
        starts,
        [
            Utc.with_ymd_and_hms(2026, 12, 28, 8, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 12, 29, 10, 0, 0).unwrap(),
        ]
    );
    let rules = MeetingRules {
        without_guests: false,
        focus_time: false,
    };
    // One uid, two times: two meetings.
    assert_eq!(meetings(page.items, &rules).len(), 2);
}

#[test]
fn two_that_overlap_and_two_that_touch_are_one() {
    let overlap = [
        span("a", "First", at(9, 0), at(10, 0)),
        span("b", "Second", at(9, 30), at(11, 0)),
    ];
    let found = running(&overlap, at(9, 45)).unwrap();
    assert_eq!(
        (found.title.as_str(), found.starts, found.until),
        ("Second", at(9, 0), at(11, 0))
    );
    assert_eq!(running(&overlap, at(9, 0)).unwrap().title, "First");

    let touch = [
        span("b", "Second", at(10, 0), at(10, 30)),
        span("a", "First", at(9, 0), at(10, 0)),
    ];
    let found = running(&touch, at(9, 0)).unwrap();
    assert_eq!((found.title.as_str(), found.until), ("First", at(10, 30)));
    assert_eq!(running(&touch, at(10, 0)).unwrap().title, "Second");
    assert_eq!(running(&touch, at(10, 30)), None);
    assert_eq!(running(&touch, at(8, 59)), None);

    // A short one inside a long one does not end the chain.
    let inside = [
        span("a", "Long", at(9, 0), at(12, 0)),
        span("b", "Short", at(9, 30), at(10, 0)),
    ];
    assert_eq!(running(&inside, at(11, 0)).unwrap().until, at(12, 0));
    assert_eq!(running(&inside, at(9, 45)).unwrap().title, "Long");
}

#[test]
fn a_minute_between_two_are_two() {
    let apart = [
        span("a", "First", at(9, 0), at(10, 0)),
        span("b", "Second", at(10, 1), at(11, 0)),
    ];
    assert_eq!(running(&apart, at(9, 30)).unwrap().until, at(10, 0));
    assert_eq!(running(&apart, at(10, 0)), None);
    assert_eq!(running(&apart, at(10, 1)).unwrap().starts, at(10, 1));
    assert_eq!(next_after(&apart, at(8, 0)).unwrap().title, "First");
    assert_eq!(next_after(&apart, at(9, 0)).unwrap().title, "Second");
    assert_eq!(next_after(&apart, at(10, 1)), None);
}

#[test]
fn the_same_meeting_on_two_accounts_is_one() {
    let rules = MeetingRules {
        without_guests: false,
        focus_time: false,
    };
    let later = span("z", "Later", at(11, 0), at(12, 0));
    let mine = span("a", "Sprint review", at(9, 0), at(10, 0));
    let found = meetings([later.clone(), mine.clone(), mine.clone()], &rules);
    assert_eq!(found, [mine.clone(), later]);

    // Events without a uid cannot be told to be the same.
    let unnamed = one(json!({"iCalUID": null, "id": null}));
    assert_eq!(meetings([unnamed.clone(), unnamed], &rules).len(), 2);

    // Declined on one account and not on the other: it counts.
    let declined = one(
        json!({"iCalUID": "a", "attendees": [{"self": true, "responseStatus": "declined"}, {}]}),
    );
    assert_eq!(meetings([declined, mine], &rules).len(), 1);
}

#[test]
fn another_time_zone_and_a_clock_change_are_instants() {
    let items = events(fixture!("events_time_zones")).unwrap().items;
    for event in &items[..3] {
        assert_eq!((event.start, event.end), (at(9, 0), at(10, 0)), "{event:?}");
    }
    assert_eq!(items[3].end - items[3].start, Duration::hours(1));
}

#[test]
fn a_title_is_cut_and_plain() {
    let long = format!("Sprint\nreview <a href=\"x\">\u{7}{}", "é".repeat(500));
    let title = one(json!({ "summary": long })).title;
    assert_eq!(title.chars().count(), 80);
    assert!(
        title.starts_with("Sprint review <a href=\"x\">é"),
        "{title}"
    );
    assert!(!title.contains(char::is_control));

    let hidden = "Pay\u{202e}day\u{200b}\u{200f}\u{2066}\u{2069}\u{feff}\u{ad}\u{2060}\u{61c}\u{180e}\u{e0041}\u{3164} now\u{2028}ok\r\n\t\u{1b}[2J";
    assert_eq!(one(json!({ "summary": hidden })).title, "Payday now ok [2J");
    for empty in [json!(null), json!(""), json!(" \n\u{200b} ")] {
        assert_eq!(one(json!({ "summary": empty })).title, "(No title)");
    }
}

#[test]
fn only_googles_https_link_is_a_join_link() {
    let entry = |kind: &str, uri: &str| json!({"entryPointType": kind, "uri": uri});
    let join = |change: Value| one(change).join_url;
    assert_eq!(
        join(json!({
            "hangoutLink": "https://meet.google.com/abc",
            "conferenceData": {"entryPoints": [entry("video", "https://zoom.example.com/j/1")]}
        })),
        Some("https://meet.google.com/abc".into())
    );
    assert_eq!(
        join(json!({"conferenceData": {"entryPoints": [
            entry("phone", "tel:+1-000"),
            entry("video", "http://zoom.example.com/j/1"),
            entry("video", "https://zoom.example.com/j/2"),
            entry("video", "https://zoom.example.com/j/3")
        ]}})),
        Some("https://zoom.example.com/j/2".into())
    );
    for bad in [
        "http://meet.google.com/abc",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "meet.google.com/abc",
        "https://",
    ] {
        assert_eq!(join(json!({ "hangoutLink": bad })), None, "{bad}");
    }
    assert_eq!(
        join(
            json!({"conferenceData": {"entryPoints": [entry("phone", "https://dial.example.com")]}})
        ),
        None
    );
    assert_eq!(
        join(json!({
            "location": "https://meet.google.com/abc",
            "description": "Join https://meet.google.com/abc"
        })),
        None
    );

    let page = |link: &str| one(json!({ "htmlLink": link })).url;
    for good in [
        "https://www.google.com/calendar/event?eid=ZXhhbXBsZQ",
        "https://calendar.google.com/event?eid=1",
        "https://google.com/x",
    ] {
        assert_eq!(page(good), Some(good.into()));
    }
    for bad in [
        "http://www.google.com/calendar/event",
        "https://evilgoogle.com/calendar",
        "https://google.com.evil.example/x",
        "https://www.google.com@evil.example/x",
        "https://evil.example/?u=google.com",
        "https://evil.example#.google.com",
        "https://evil.example\\@www.google.com/x",
        "javascript://www.google.com/%0aalert(1)",
    ] {
        assert_eq!(page(bad), None, "{bad}");
    }
}

#[test]
fn an_answer_in_two_pages_names_the_next() {
    let first = events(fixture!("events_page_1")).unwrap();
    assert_eq!(first.next.as_deref(), Some("CigKGjBxa2Jm"));
    assert_eq!(first.items[0].title, "Sprint review");
    let second = events(fixture!("events_page_2")).unwrap();
    assert_eq!(second.next, None);
    assert_eq!(second.items[0].title, "Design talk");
    let list = calendar_list(r#"{"nextPageToken": "n", "items": []}"#).unwrap();
    assert_eq!(list.next.as_deref(), Some("n"));
}

#[test]
fn unknown_fields_and_an_empty_answer_do_no_harm() {
    for empty in ["{}", r#"{"kind": "calendar#events", "items": []}"#] {
        assert!(events(empty).unwrap().items.is_empty());
        assert!(calendar_list(empty).unwrap().items.is_empty());
    }
    // Not an answer, or one whose rest could not be asked: not read.
    for broken in [
        "",
        "not json",
        "[]",
        "null",
        r#"{"items": "Sprint review"}"#,
        r#"{"items": [], "nextPageToken": 3}"#,
    ] {
        for message in [
            events(broken).unwrap_err().to_string(),
            calendar_list(broken).unwrap_err().to_string(),
        ] {
            assert!(!message.contains("Sprint"), "{message}");
        }
    }
}

#[test]
fn one_odd_event_does_not_lose_the_others() {
    let items = events(fixture!("events_odd")).unwrap().items;
    let titles: Vec<_> = items.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["(No title)", "(No title)", "Sprint review"]);
    let odd = &items[0];
    assert_eq!(odd.uid, "odd");
    assert_eq!(odd.kind, EventKind::Other);
    assert_eq!((&odd.join_url, &odd.url, odd.guests), (&None, &None, false));
    assert_eq!(items[1].answer, OwnAnswer::NeedsAction);
}

#[test]
fn a_debug_text_shows_nothing_of_an_event() {
    let event = one(json!({
        "summary": "Secret plan", "iCalUID": "secretuid",
        "hangoutLink": "https://meet.google.com/secretroom",
        "htmlLink": "https://www.google.com/calendar/secretpage"
    }));
    let now = running(std::slice::from_ref(&event), at(9, 30)).unwrap();
    for text in [format!("{event:?}"), format!("{now:?}")] {
        assert!(!text.to_lowercase().contains("secret"), "{text}");
    }
}

#[test]
fn what_google_refuses_is_told_apart() {
    let table: Vec<Value> = serde_json::from_str(fixture!("errors")).unwrap();
    for case in table {
        let status = case["status"].as_u64().unwrap() as u16;
        let expected = match case["expected"].as_str().unwrap() {
            "expired" => GoogleError::Expired,
            "limited" => GoogleError::Limited,
            "blocked" => GoogleError::Blocked(case["sentence"].as_str().unwrap().into()),
            _ => GoogleError::Other(status),
        };
        assert_eq!(
            google_error(status, &case["body"].to_string()),
            expected,
            "{}",
            case["name"]
        );
    }
    assert_eq!(google_error(401, "<html>"), GoogleError::Expired);
    assert_eq!(google_error(403, ""), GoogleError::Other(403));
    let long =
        json!({"error": {"message": "x".repeat(900), "errors": [{"reason": "domainPolicy"}]}});
    assert_eq!(
        google_error(403, &long.to_string()),
        GoogleError::Blocked("x".repeat(200))
    );
}
