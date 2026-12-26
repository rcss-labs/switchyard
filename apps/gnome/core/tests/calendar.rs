//! The calendar and the hold: the view model, and the talk with a fake Core.

mod common;
use app_core::calendar::*;
use app_core::testing::{enable_calendar, sample_data, FakeData};
use app_core::RpcResult;
use chrono::{DateTime, FixedOffset, TimeZone, Utc};
use common::*;
use serde_json::{json, Value};
use std::sync::mpsc;
use std::time::Duration;
use switchyard_proto::*;

const ACCOUNTS: &str =
    include_str!("../../../../crates/proto/tests/fixtures/calendar_accounts.json");
const NOW: &str = include_str!("../../../../crates/proto/tests/fixtures/calendar_now.json");
const HOLD: &str = include_str!("../../../../crates/proto/tests/fixtures/hold.json");

fn with_calendar() -> FakeData {
    let mut data = sample_data();
    enable_calendar(&mut data);
    data
}

fn ready(data: FakeData) -> Rig {
    let rig = rig(data);
    start_and_load(&rig);
    rig
}

fn asked(rig: &Rig, method: &str) -> usize {
    let called = rig.core.methods_called();
    called.iter().filter(|m| *m == method).count()
}

/// Two hours ahead of UTC, so that a time shown as UTC would be seen.
fn at(hour: u32, minute: u32, second: u32) -> DateTime<FixedOffset> {
    let zone = FixedOffset::east_opt(2 * 3600).unwrap();
    let utc = Utc
        .with_ymd_and_hms(2026, 12, 26, hour, minute, second)
        .unwrap();
    utc.with_timezone(&zone)
}

#[test]
fn the_answers_read_as_the_fixtures() {
    let rig = ready(with_calendar());
    wait_for_state(&rig.controller, "the calendar", |s| {
        s.calendar.accounts.is_some() && s.calendar.now.is_some() && s.calendar.hold.is_some()
    });
    let state = rig.controller.snapshot();
    let accounts: CalendarAccounts = serde_json::from_str(ACCOUNTS).unwrap();
    let now: CalendarNow = serde_json::from_str(NOW).unwrap();
    let hold: Hold = serde_json::from_str(HOLD).unwrap();
    assert_eq!(state.calendar.accounts.as_ref(), Some(&accounts));
    assert_eq!(state.calendar.now.as_ref(), Some(&now));
    assert_eq!(state.calendar.hold.as_ref(), Some(&hold));
}

#[test]
fn each_event_asks_once() {
    let rig = ready(with_calendar());
    wait_for_state(&rig.controller, "the calendar", |s| {
        s.calendar.accounts.is_some() && s.calendar.now.is_some() && s.calendar.hold.is_some()
    });
    let counts = |rig: &Rig| {
        [
            "calendar.accounts",
            "calendar.now",
            "settings.get",
            "hold.get",
        ]
        .map(|m| asked(rig, m))
    };
    let before = counts(&rig);
    // Events are taken in order on one connection: what the first asks for is written before
    // what the second asks for.
    rig.core.push_event(&Event::CalendarChanged {});
    rig.core.push_event(&Event::HoldChanged {});
    wait_until("the hold", || asked(&rig, "hold.get") > before[3]);
    assert_eq!(counts(&rig), before.map(|n| n + 1));
}

#[test]
fn the_row_has_four_forms() {
    let fixture: CalendarNow = serde_json::from_str(NOW).unwrap();
    let meeting_hold: Hold = serde_json::from_str(HOLD).unwrap();
    let row = |now: Option<&CalendarNow>, hold: Option<&Hold>, clock| row_text(now, hold, &clock);
    let said = |now: Option<&CalendarNow>, hold: Option<&Hold>, clock| {
        row(now, hold, clock).map(|r| (r.text, r.button))
    };
    let release = Some(RowButton::Release);
    let clock = at(13, 12, 0);

    // A meeting holds. A later end of the hold does not change the meeting's time.
    let mut later = meeting_hold.clone();
    later.until = Some(at(15, 0, 0).with_timezone(&Utc));
    assert_eq!(
        said(Some(&fixture), Some(&later), clock),
        Some((
            "In a meeting until 15:30: Sprint review \u{b7} 3 notifications held".into(),
            release.clone()
        ))
    );
    for (held, end) in [(1, "1 notification held"), (0, "notifications are held")] {
        let hold = Hold {
            held,
            ..meeting_hold.clone()
        };
        assert_eq!(
            said(Some(&fixture), Some(&hold), clock).unwrap().0,
            format!("In a meeting until 15:30: Sprint review \u{b7} {end}")
        );
    }

    // Held by hand, or no meeting known.
    let manual = Hold {
        on: true,
        reason: Some(HoldReason::Manual),
        until: Some(at(14, 10, 0).with_timezone(&Utc)),
        held: 3,
    };
    assert_eq!(
        said(Some(&fixture), Some(&manual), clock),
        Some((
            "Notifications are held until 16:10 \u{b7} 3 held".into(),
            release.clone()
        ))
    );
    let none_held = Hold {
        held: 0,
        ..manual.clone()
    };
    assert_eq!(
        said(None, Some(&none_held), clock).unwrap().0,
        "Notifications are held until 16:10"
    );

    let off = Hold::default();
    assert_eq!(
        said(Some(&fixture), Some(&off), clock),
        Some((
            "Google Calendar: dana@work.example must sign in again. Its meetings hold nothing."
                .into(),
            Some(RowButton::Settings)
        ))
    );
    let mut now = fixture.clone();
    now.problem = None;
    assert_eq!(
        said(Some(&now), Some(&off), clock),
        Some(("In a meeting until 15:30: Sprint review".into(), None))
    );

    // The next meeting; the minutes are counted by this clock, not taken from Core.
    now.meeting = None;
    assert_eq!(
        said(Some(&now), None, clock),
        Some((
            "Free for 48 minutes \u{b7} Design talk at 16:00 (30 min)".into(),
            Some(RowButton::Join(
                "https://meet.google.com/abc-defg-hij".into()
            ))
        ))
    );
    let words = |now: &CalendarNow, clock| said(Some(now), None, clock).unwrap().0;
    assert!(words(&now, at(13, 58, 30)).starts_with("Free for 1 minute \u{b7}"));
    assert!(words(&now, at(13, 59, 30)).starts_with("Now \u{b7} Design talk"));
    assert!(words(&now, at(14, 10, 0)).starts_with("Now \u{b7}"));
    assert_eq!(said(Some(&now), None, at(14, 30, 0)), None);
    for link in [None, Some("http://meet.example/x".to_string())] {
        let mut bare = now.clone();
        bare.next.as_mut().unwrap().join_url = link;
        assert_eq!(said(Some(&bare), None, clock).unwrap().1, None);
    }
    // A title is plain words, whatever it holds.
    now.next.as_mut().unwrap().title = "<b>& co</b>".into();
    assert!(words(&now, clock).contains("\u{b7} <b>& co</b> at 16:00"));

    assert_eq!(said(Some(&CalendarNow::default()), Some(&off), clock), None);
    assert_eq!(said(None, None, clock), None);
}

#[test]
fn a_meeting_that_is_over_is_not_named_by_the_row() {
    let now: CalendarNow = serde_json::from_str(NOW).unwrap();
    let hold: Hold = serde_json::from_str(HOLD).unwrap();
    let until = now.meeting.as_ref().unwrap().until;
    let zone = FixedOffset::east_opt(2 * 3600).unwrap();
    // The hold still says "meeting": Core has not looked again yet.
    for minutes in [0, 1] {
        let clock = (until + chrono::Duration::minutes(minutes)).with_timezone(&zone);
        let said = row_text(Some(&now), Some(&hold), &clock).unwrap();
        assert!(
            said.text.starts_with("Notifications are held"),
            "{}",
            said.text
        );
        assert_eq!(said.button, Some(RowButton::Release));
    }
}

#[test]
fn only_googles_address_is_opened() {
    assert!(may_open("https://accounts.google.com/o/oauth2/v2/auth?x=1"));
    assert!(may_open("http://127.0.0.1:4100/o/oauth2/v2/auth"));
    for url in [
        "http://accounts.google.com/",
        "https://accounts.google.com.example/",
        "https://accounts.google.com@example.org/",
        "https://example.org/?https://accounts.google.com/",
        "http://localhost:4100/",
        "http://127.0.0.1.example.org/",
        "http://127.0.0.1:80@example.org/",
        "file:///etc/passwd",
        "",
    ] {
        assert!(!may_open(url), "{url}");
    }
}

fn wait<T: Send + 'static>(start: impl FnOnce(Box<dyn FnOnce(RpcResult<T>) + Send>)) -> T {
    blocking(start).unwrap()
}

#[test]
fn a_switch_saves_the_whole_of_calendar() {
    let mut data = with_calendar();
    data.settings.calendar.before_minutes = 0;
    data.settings.calendar.calendars = vec![CalendarChoice {
        account: "dana@work.example".into(),
        id: "dana@work.example".into(),
        on: false,
    }];
    let rig = ready(data);
    let sent = |rig: &Rig, count: usize| -> Value {
        wait_until("the save", || asked(rig, "settings.save") == count);
        rig.core.last_params("settings.save").unwrap()["settings"].clone()
    };
    let save = |change| wait(|done| rig.controller.save_calendar(change, done));
    save(CalendarChange::Calendar {
        account: "dana@example.com".into(),
        id: "team@group.calendar.google.com".into(),
        on: true,
    });
    let choices = json!([
        {"account": "dana@work.example", "id": "dana@work.example", "on": false},
        {"account": "dana@example.com", "id": "team@group.calendar.google.com", "on": true},
    ]);
    assert_eq!(
        sent(&rig, 1),
        json!({"calendar": {"hold": true, "without_guests": false, "focus_time": false,
               "before_minutes": 0, "calendars": choices}})
    );
    // What another app stored meanwhile is read before the next switch is stored.
    rig.core.data().settings.calendar.focus_time = true;
    save(CalendarChange::BeforeMeeting(true));
    assert_eq!(
        sent(&rig, 2),
        json!({"calendar": {"hold": true, "without_guests": false, "focus_time": true,
               "before_minutes": 10, "calendars": choices}})
    );
}

#[test]
fn the_hold_is_started_and_ended() {
    let mut data = with_calendar();
    data.calendar.as_mut().unwrap().hold = Hold::default();
    let rig = ready(data);
    wait(|done| rig.controller.hold_start(60, done));
    assert_eq!(
        rig.core.last_params("hold.start").unwrap(),
        json!({"minutes": 60})
    );
    assert!(rig.controller.snapshot().calendar.hold.unwrap().on);
    wait(|done| rig.controller.hold_release(done));
    assert!(!rig.controller.snapshot().calendar.hold.unwrap().on);
}

#[test]
fn a_sign_in_keeps_a_connection_until_it_ends() {
    let rig = ready(with_calendar());
    let open = rig.core.open_connections();
    let sign_in = || {
        let (tx, rx) = mpsc::channel::<RpcResult<String>>();
        rig.controller.sign_in(move |r| {
            let _ = tx.send(r);
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap()
    };
    assert!(may_open(&sign_in()));
    wait_for_state(&rig.controller, "waiting", |s| {
        CalendarView::of(s).is_some_and(|v| v.waiting && v.can_cancel)
    });
    assert_eq!(rig.core.open_connections(), open + 1);
    // "Cancel" closes it.
    rig.controller.cancel_sign_in();
    wait_until("the connection to close", || {
        rig.core.open_connections() == open
    });
    wait_for_state(&rig.controller, "no sign-in", |s| {
        CalendarView::of(s).is_some_and(|v| !v.waiting)
    });

    // Core ends it: the connection goes too.
    sign_in();
    rig.core.data().calendar.as_mut().unwrap().accounts.sign_in = Some(SignInState {
        state: SignInStep::Failed,
        problem: Some("Sign-in was not finished.".into()),
    });
    rig.core.push_event(&Event::CalendarChanged {});
    wait_until("the connection to close", || {
        rig.core.open_connections() == open
    });
    wait_for_state(&rig.controller, "failed", |s| {
        CalendarView::of(s)
            .is_some_and(|v| v.failed.as_deref() == Some("Sign-in was not finished."))
    });
}

fn sign_in(rig: &Rig) {
    let (tx, rx) = mpsc::channel::<RpcResult<String>>();
    rig.controller.sign_in(move |r| {
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
}

fn set_client(rig: &Rig, secret: &str) -> RpcResult<()> {
    blocking(|done| {
        rig.controller.set_calendar_client(
            "1-new.apps.googleusercontent.com".into(),
            app_core::Secret::new(secret),
            done,
        )
    })
}

#[test]
fn a_new_client_waits_until_the_sign_in_is_gone() {
    let mut data = with_calendar();
    data.calendar.as_mut().unwrap().linger = 3;
    let rig = ready(data);
    rig.controller.set_sign_in_step(Duration::from_millis(1));
    sign_in(&rig);
    // "Cancel" first, then "Save": Core still says it waits.
    rig.controller.cancel_sign_in();
    set_client(&rig, "made-up-secret").unwrap();
    assert_eq!(
        rig.core.last_params("calendar.set_client").unwrap(),
        json!({"client_id": "1-new.apps.googleusercontent.com", "secret": "made-up-secret"})
    );
    assert_eq!(asked(&rig, "calendar.set_client"), 1);
    let state = rig.controller.snapshot();
    assert!(!format!("{:?}", state.calendar).contains("made-up-secret"));
}

#[test]
fn a_sign_in_that_never_ends_is_given_up() {
    let mut data = with_calendar();
    data.calendar.as_mut().unwrap().linger = u32::MAX;
    let rig = ready(data);
    rig.controller.set_sign_in_step(Duration::from_millis(1));
    sign_in(&rig);
    let answer = set_client(&rig, "");
    assert!(
        matches!(answer, Err(app_core::RpcError::Rpc { .. })),
        "{answer:?}"
    );
    assert!(!rig.controller.snapshot().calendar.saving_client);
}

#[test]
fn a_second_save_of_the_client_is_not_sent() {
    let mut data = with_calendar();
    data.silent = vec!["calendar.set_client".into()];
    let rig = ready(data);
    rig.controller.set_calendar_client(
        "1-new.apps.googleusercontent.com".into(),
        app_core::Secret::new("made-up-secret"),
        |_| {},
    );
    assert!(set_client(&rig, "").is_err());
    wait_until("the first", || asked(&rig, "calendar.set_client") == 1);
    assert_eq!(
        rig.core.last_params("calendar.set_client").unwrap()["secret"],
        "made-up-secret"
    );
}

#[test]
fn cores_answer_wins_over_a_stored_choice() {
    let mut data = with_calendar();
    data.settings.calendar.calendars = vec![CalendarChoice {
        account: "dana@example.com".into(),
        id: "team@group.calendar.google.com".into(),
        on: true,
    }];
    let rig = ready(data);
    wait_for_state(&rig.controller, "the accounts", |s| {
        s.calendar.accounts.is_some()
    });
    let view = CalendarView::of(&rig.controller.snapshot()).unwrap();
    assert!(!view.accounts[0].calendars[1].on, "Core says off");
}

#[test]
fn switches_on_their_way_lie_over_the_answer_and_both_are_stored() {
    let rig = ready(with_calendar());
    wait_for_state(&rig.controller, "the accounts", |s| {
        s.calendar.accounts.is_some()
    });
    let (tx, rx) = mpsc::channel::<RpcResult<()>>();
    let other = tx.clone();
    rig.controller.save_calendar(
        CalendarChange::Calendar {
            account: "dana@example.com".into(),
            id: "team@group.calendar.google.com".into(),
            on: true,
        },
        move |r| {
            let _ = tx.send(r);
        },
    );
    rig.controller
        .save_calendar(CalendarChange::FocusTime(true), move |r| {
            let _ = other.send(r);
        });
    let view = CalendarView::of(&rig.controller.snapshot()).unwrap();
    assert!(view.accounts[0].calendars[1].on && view.settings.focus_time);
    for _ in 0..2 {
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    }
    let stored = rig.core.data().settings.calendar.clone();
    assert!(
        stored.focus_time && stored.calendars.len() == 1,
        "{stored:?}"
    );
}

#[test]
fn the_other_saves_leave_the_calendar_alone() {
    let rig = ready(with_calendar());
    wait_for_state(&rig.controller, "a current Core", |s| s.connect_supported);
    let base = rig.controller.snapshot().settings.unwrap();
    let mut draft = base.clone();
    draft.calendar.hold = false;
    draft.slack_trigger_emoji = "eyes".into();
    wait(|done| rig.controller.save_settings(draft, base, done));
    let sent = rig.core.last_params("settings.save").unwrap();
    assert_eq!(sent, json!({"settings": {"slack_trigger_emoji": "eyes"}}));
}

#[test]
fn a_list_that_fails_is_said_and_offers_no_form() {
    let mut data = with_calendar();
    data.failing_methods = vec!["calendar.accounts".into()];
    let rig = ready(data);
    wait_for_state(&rig.controller, "the error", |s| s.calendar.error.is_some());
    let view = CalendarView::of(&rig.controller.snapshot()).unwrap();
    assert_eq!(view.words.as_deref(), Some("injected failure"));
}

#[test]
fn a_sign_in_lost_with_the_connection_is_said() {
    let rig = ready(with_calendar());
    sign_in(&rig);
    rig.core.stop_accepting();
    rig.core.kick_clients();
    wait_for_state(&rig.controller, "the loss", |s| !s.is_connected());
    let state = rig.controller.snapshot();
    assert!(!state.calendar.signing_in);
    assert!(state.calendar.lost);
}

#[test]
fn one_capability_without_the_other() {
    for (calendar, hold) in [(true, false), (false, true)] {
        let mut data = with_calendar();
        let fake = data.calendar.as_mut().unwrap();
        fake.offers_calendar = calendar;
        fake.offers_hold = hold;
        let rig = ready(data);
        wait_for_state(&rig.controller, "what there is", |s| {
            (s.calendar.accounts.is_some() || !calendar) && (s.calendar.hold.is_some() || !hold)
        });
        let state = rig.controller.snapshot();
        assert_eq!(CalendarView::of(&state).is_some(), calendar);
        assert_eq!(tray_entry(&state).is_some(), hold);
        let called = rig.core.methods_called();
        let any = |start: &str| called.iter().any(|m| m.starts_with(start));
        assert_eq!((any("calendar."), any("hold.")), (calendar, hold));
    }
}

#[test]
fn without_the_capability_nothing_is_shown() {
    let rig = ready(sample_data());
    wait_until("the list", || asked(&rig, "connectors.list") > 0);
    let before = asked(&rig, "connectors.list");
    rig.core.push_event(&Event::CalendarChanged {});
    rig.core.push_event(&Event::HoldChanged {});
    rig.core.push_event(&Event::ConnectorsChanged {});
    wait_until("the events", || asked(&rig, "connectors.list") > before);
    wait(|done| {
        rig.controller
            .save_calendar(CalendarChange::Hold(false), done)
    });
    let called = rig.core.methods_called();
    assert!(!called
        .iter()
        .any(|m| m.starts_with("calendar.") || m.starts_with("hold.") || m == "settings.save"));
    let state = rig.controller.snapshot();
    assert!(CalendarView::of(&state).is_none());
    assert!(tray_entry(&state).is_none());
    let row = row_text(
        state.calendar.now.as_ref(),
        state.calendar.hold.as_ref(),
        &at(13, 0, 0),
    );
    assert!(row.is_none());
}

/// Cuts Core off and waits until the app knows.
fn lose_core(rig: &Rig) {
    rig.core.stop_accepting();
    rig.core.kick_clients();
    wait_for_state(&rig.controller, "the loss", |s| !s.is_connected());
}

#[test]
fn a_client_saved_without_core_is_answered_and_does_not_hang() {
    let rig = ready(with_calendar());
    lose_core(&rig);
    let (tx, rx) = mpsc::channel::<RpcResult<()>>();
    let controller = rig.controller.clone();
    // Its own thread: a hang stops that one, not the test.
    std::thread::spawn(move || {
        controller.set_calendar_client(
            "1-new.apps.googleusercontent.com".into(),
            app_core::Secret::new("made-up-secret"),
            move |r| {
                let _ = tx.send(r);
            },
        );
    });
    let answer = rx.recv_timeout(Duration::from_secs(5)).expect("an answer");
    assert!(
        matches!(answer, Err(app_core::RpcError::Disconnected)),
        "{answer:?}"
    );
}

#[test]
fn a_switch_pressed_as_the_one_before_is_answered_is_sent_once() {
    let rig = ready(with_calendar());
    let before = asked(&rig, "settings.save");
    let (tx, rx) = mpsc::channel::<RpcResult<()>>();
    let controller = rig.controller.clone();
    rig.controller
        .save_calendar(CalendarChange::FocusTime(true), move |_| {
            controller.save_calendar(CalendarChange::WithoutGuests(true), move |r| {
                let _ = tx.send(r);
            });
        });
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    // Whatever was sent before this call is answered before it.
    wait(|done| rig.controller.hold_release(done));
    assert_eq!(asked(&rig, "settings.save"), before + 2);
}

/// A Core that gives the address of a sign-in only after a while.
fn slow_sign_in() -> Rig {
    let mut data = with_calendar();
    data.method_delays
        .insert("calendar.sign_in".into(), Duration::from_millis(500));
    ready(data)
}

fn start_sign_in(rig: &Rig) -> mpsc::Receiver<RpcResult<String>> {
    let (tx, rx) = mpsc::channel();
    rig.controller.sign_in(move |r| {
        let _ = tx.send(r);
    });
    rx
}

#[test]
fn a_second_sign_in_replaces_one_that_waits_for_its_address() {
    let rig = slow_sign_in();
    let open = rig.core.open_connections();
    let first = start_sign_in(&rig);
    wait_until("the first", || asked(&rig, "calendar.sign_in") == 1);
    let second = start_sign_in(&rig);
    assert!(may_open(
        &second
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
    ));
    // Dropped unanswered: the first says nothing.
    assert_eq!(
        first
            .recv_timeout(Duration::from_secs(5))
            .map(|r| r.is_ok()),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    wait_until("one connection for it", || {
        rig.core.open_connections() == open + 1
    });
    let state = rig.controller.snapshot();
    assert!(state.calendar.signing_in && !state.calendar.lost);
}

#[test]
fn core_lost_before_the_address_is_said() {
    let rig = slow_sign_in();
    let answer = start_sign_in(&rig);
    wait_until("the question", || asked(&rig, "calendar.sign_in") == 1);
    lose_core(&rig);
    let answer = answer.recv_timeout(Duration::from_secs(5)).expect("said");
    assert!(
        matches!(answer, Err(app_core::RpcError::Disconnected)),
        "{answer:?}"
    );
    wait_for_state(&rig.controller, "no sign-in", |s| !s.calendar.signing_in);
}

#[test]
fn a_sign_in_whose_own_connection_closed_is_said() {
    // Before the address.
    let rig = slow_sign_in();
    let answer = start_sign_in(&rig);
    wait_until("the question", || asked(&rig, "calendar.sign_in") == 1);
    rig.core.kick_newest_client();
    let answer = answer.recv_timeout(Duration::from_secs(5)).expect("said");
    assert!(
        matches!(answer, Err(app_core::RpcError::Disconnected)),
        "{answer:?}"
    );
    assert!(rig.controller.snapshot().is_connected());

    // After it.
    let rig = ready(with_calendar());
    sign_in(&rig);
    rig.core.kick_newest_client();
    wait_for_state(&rig.controller, "the loss", |s| s.calendar.lost);
    let state = rig.controller.snapshot();
    assert!(state.is_connected() && !state.calendar.signing_in);
}

#[test]
fn removing_an_account_clears_what_was_lost() {
    let rig = ready(with_calendar());
    sign_in(&rig);
    rig.core.kick_newest_client();
    wait_for_state(&rig.controller, "the loss", |s| s.calendar.lost);
    wait(|done| {
        rig.controller
            .remove_calendar_account("dana@work.example", done)
    });
    assert!(!rig.controller.snapshot().calendar.lost);
}
